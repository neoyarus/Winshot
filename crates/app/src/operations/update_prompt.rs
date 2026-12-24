use super::{Flow, Host, Layout, Release, Role, VERSION, View, notes, platform, style};
use anyhow::Result;
use egui::{
    Align2, Button, Color32, Context, FontId, Key, Rect, RichText, ScrollArea, Stroke, StrokeKind,
    TextureHandle, UiBuilder, pos2, vec2,
};
use winshot_resources::{tr, tr_format};

pub(super) struct UpdatePrompt {
    release: Release,
    dialog: Dialog,
}

impl UpdatePrompt {
    pub(super) fn new(release: Release, installed: bool) -> Self {
        let dialog = Dialog::new(
            &release.version().to_string(),
            release.notes(),
            installed && release.is_installable(),
        );
        Self { release, dialog }
    }
}

impl View for UpdatePrompt {
    fn layout(&self) -> Layout {
        self.dialog.layout()
    }

    fn show(&mut self, ctx: &Context, app: &mut Host) -> Result<Flow> {
        if app.is_quitting() {
            return Ok(Flow::Close);
        }
        let dark = ctx.system_theme().unwrap_or(egui::Theme::Dark) == egui::Theme::Dark;
        match self.dialog.paint(ctx, dark) {
            Choice::None => return Ok(Flow::Keep),
            Choice::Link(url) => {
                platform::open_web(&url)?;
                return Ok(Flow::Keep);
            }
            Choice::Skip => app
                .prefs
                .set("rustSkippedVersion", self.release.version().to_string()),
            Choice::Later => {}
            Choice::Accept if self.dialog.install => app.install_update(self.release.clone())?,
            Choice::Accept => platform::open_web(&self.release.page_url())?,
        }
        Ok(Flow::Close)
    }
}

#[derive(Debug, PartialEq)]
enum Choice {
    None,
    Skip,
    Later,
    Accept,
    Link(String),
}

struct Dialog {
    question: String,
    blocks: Vec<notes::Block>,
    install: bool,
    icon: Option<TextureHandle>,
}

impl Dialog {
    fn new(version: &str, notes: &str, install: bool) -> Self {
        let key = if install {
            "macshot %@ is now available (you have %@). Would you like to install it now?"
        } else {
            "macshot %@ is now available (you have %@). Would you like to download it now?"
        };
        Self {
            question: tr_format(key, &[version.into(), VERSION.into()]),
            blocks: notes::parse(notes),
            install,
            icon: None,
        }
    }
    fn layout(&self) -> Layout {
        let notes = !self.blocks.is_empty();
        let mut layout = Layout::window(
            Role::Update,
            tr("Software Update"),
            680.,
            if notes { 387. } else { 140. },
        );
        layout.builder = if notes {
            layout.builder.with_min_inner_size([532., 352.])
        } else {
            layout.builder.with_resizable(false)
        };
        layout
    }

    fn paint(&mut self, ctx: &Context, dark: bool) -> Choice {
        let mut choice = Choice::None;
        let icon = self.icon.get_or_insert_with(|| {
            crate::settings::install_weights(ctx);
            let data = style::app_icon();
            ctx.load_texture(
                "update icon",
                egui::ColorImage::from_rgba_unmultiplied(
                    [data.width as usize, data.height as usize],
                    &data.rgba,
                ),
                egui::TextureOptions::LINEAR,
            )
        });
        let gray = |dark_value, light_value| {
            Color32::from_gray(if dark { dark_value } else { light_value })
        };
        let ink = gray(0xf1, 0x19);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(gray(0x27, 0xec)))
            .show(ctx, |ui| {
                let area = ui.max_rect();
                let top = pos2(20., 16.);
                let header = Rect::from_min_size(top, vec2(64., 64.));
                ui.painter()
                    .image(icon.id(), header, style::UV, Color32::WHITE);
                let question = ui.painter().layout(
                    self.question.clone(),
                    FontId::proportional(11.),
                    ink,
                    (area.width() - 112.).max(96.),
                );
                let y = header.center().y - (question.size().y + 23.) * 0.5;
                ui.painter().text(
                    pos2(92., y),
                    Align2::LEFT_TOP,
                    tr("A new version of macshot is available!"),
                    crate::settings::emphasis(ui, 13.),
                    ink,
                );
                ui.painter().galley(pos2(92., y + 23.), question, ink);
                if !self.blocks.is_empty() {
                    let outer =
                        Rect::from_min_max(pos2(20., 92.), area.right_bottom() - vec2(20., 60.));
                    ui.painter().rect(
                        outer,
                        6.,
                        gray(0x1e, 0xff),
                        Stroke::new(1_f32, gray(0x52, 0xc4)),
                        StrokeKind::Inside,
                    );
                    ui.scope_builder(UiBuilder::new().max_rect(outer.shrink(1.)), |ui| {
                        ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                egui::Frame::NONE.inner_margin(12).show(ui, |ui| {
                                    if let Some(url) = notes::show(ui, &self.blocks, ink, dark) {
                                        choice = Choice::Link(url);
                                    }
                                });
                            });
                    });
                }
                let labels = [
                    tr("Skip This Version"),
                    tr("Remind Me Later"),
                    tr(if self.install {
                        "Install Update"
                    } else {
                        "Download"
                    }),
                ];
                let width = labels
                    .iter()
                    .map(|s| {
                        ui.painter()
                            .layout_no_wrap(s.clone(), FontId::proportional(12.), ink)
                            .size()
                            .x
                            + 24.
                    })
                    .fold(120., f32::max)
                    .min(((area.width() - 64.) / 3.).max(80.));
                let x = [
                    20.,
                    area.right() - 32. - 2. * width,
                    area.right() - 20. - width,
                ];
                for (index, (title, x)) in labels.into_iter().zip(x).enumerate() {
                    let rect = Rect::from_min_size(pos2(x, area.bottom() - 48.), vec2(width, 28.));
                    let primary = index == 2;
                    let fill = if primary {
                        style::ACCENT
                    } else {
                        gray(0x48, 0xff)
                    };
                    let label = RichText::new(title).size(12.).color(if primary {
                        Color32::WHITE
                    } else {
                        ink
                    });
                    let response = ui.put(
                        rect,
                        Button::new(label).fill(fill).corner_radius(6.).truncate(),
                    );
                    if response.clicked() {
                        choice = match index {
                            0 => Choice::Skip,
                            1 => Choice::Later,
                            _ => Choice::Accept,
                        };
                    }
                }
            });
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            return Choice::Later;
        }
        if choice == Choice::None
            && ctx.input(|i| i.key_pressed(Key::Enter))
            && ctx.memory(|m| m.focused().is_none())
        {
            return Choice::Accept;
        }
        choice
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::raster::Raster;
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};

    const BODY: &str = "### New\n- **Studio**: a redesigned video editor (#429)\n* Press `R` to bring back the last area\n\n## Fixed\n1. One\n2) Two\n<!-- hidden -->\nThanks to [someone](https://github.com/someone) and https://example.com/a.";
    #[test]
    fn empty_notes_collapse_the_box_and_installer_wording_tracks_availability() {
        let empty = Dialog::new("1.0.12", "<!-- -->", false);
        assert!(empty.blocks.is_empty());
        assert!(empty.question.contains("Winshot"));
        assert!(empty.question.contains("1.0.12"));
        assert!(empty.question.contains(VERSION));
        assert_eq!(empty.layout().builder.resizable, Some(false));
        assert_eq!(empty.layout().builder.inner_size, Some(vec2(680., 140.)));
        let active = Dialog::new("1.0.12", BODY, true);
        assert_eq!(active.blocks.len(), 7);
        assert_ne!(empty.question, active.question);
        assert_eq!(
            active.layout().builder.min_inner_size,
            Some(vec2(532., 352.))
        );
    }

    #[test]
    fn simulated_clicks_reach_all_three_choices_and_only_the_link_opens_a_url() {
        for (name, body, dark, point, expected) in [
            ("update", BODY, true, pos2(588., 353.), Choice::Accept),
            ("light", BODY, false, pos2(453., 353.), Choice::Later),
            ("skip", "", true, pos2(72., 106.), Choice::Skip),
            (
                "link",
                "[docs](https://example.com/reference) text",
                true,
                pos2(46., 111.),
                Choice::Link("https://example.com/reference".into()),
            ),
        ] {
            let ctx = Context::default();
            style::apply(&ctx);
            let mut raster = Raster::default();
            let mut dialog = Dialog::new("1.0.12", body, name != "skip");
            let size = dialog.layout().builder.inner_size.unwrap();
            let mut choice = Choice::None;
            for press in [None, None, Some(true), Some(false)] {
                let mut events = Vec::new();
                if let Some(pressed) = press {
                    events.push(Event::PointerMoved(point));
                    events.push(Event::PointerButton {
                        pos: point,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::default(),
                    });
                }
                let output = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                        events,
                        ..Default::default()
                    },
                    |ctx| choice = dialog.paint(ctx, dark),
                );
                let image = raster
                    .frame(&ctx, output, [size.x as u32, size.y as u32], true)
                    .unwrap()
                    .unwrap();
                if press.is_none() {
                    assert_eq!(choice, Choice::None);
                    if let Some(folder) = std::env::var_os("WINSHOT_OPERATIONS_SNAPSHOTS") {
                        image
                            .save(std::path::Path::new(&folder).join(format!("prompt-{name}.png")))
                            .unwrap();
                    }
                }
            }
            assert_eq!(choice, expected, "{name}");
        }
    }
}
