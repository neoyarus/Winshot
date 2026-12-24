use super::{Purpose, Settings, config, widgets::*};
use crate::{host::Host, platform, style};
use anyhow::{Context as _, Result};
use egui::*;
use winshot_canvas::{Color, Theme};
use winshot_resources::{LANGUAGES, select_language, tr};

const TRAY_SYMBOLS: [&str; 12] = [
    "camera.viewfinder",
    "camera",
    "camera.fill",
    "camera.aperture",
    "viewfinder",
    "crop",
    "crop.rotate",
    "scissors",
    "rectangle.dashed",
    "square.dashed",
    "photo",
    "record.circle",
];

const URL_COMMANDS: [(&str, &str); 14] = [
    ("winshot://capture", "Start area capture"),
    ("winshot://capture-fullscreen", "Capture the full screen"),
    (
        "winshot://capture-last",
        "Re-capture the last selected area",
    ),
    (
        "winshot://quick-capture",
        "Quick capture (uses your Enter action)",
    ),
    ("winshot://ocr", "Capture area and read text/QR codes"),
    (
        "winshot://ocr-translate?target=zh-CN",
        "Capture, translate, and overlay the text on the image",
    ),
    ("winshot://record", "Start area recording"),
    ("winshot://record-fullscreen", "Start full-screen recording"),
    ("winshot://stop-recording", "Stop the current recording"),
    ("winshot://scroll-capture", "Start scroll capture"),
    ("winshot://history", "Open the recent captures overlay"),
    ("winshot://settings", "Open this settings window"),
    (
        "winshot://open?file=C:/path.png",
        "Open an image file in the editor",
    ),
    (
        "winshot://edit?id=<id>",
        "Open a history entry in the editor (keeps annotations editable)",
    ),
];

const fn theme(accent: Color, background: Color) -> Theme {
    Theme {
        accent,
        icon: Color::WHITE,
        background,
    }
}
const THEMES: [(&str, Theme); 6] = [
    ("Default", Theme::DARK),
    (
        "Classic",
        theme(Color::rgb(0, 122, 255), Color::rgb(31, 31, 31)),
    ),
    (
        "Ocean",
        theme(Color::rgb(51, 178, 191), Color::rgb(20, 31, 46)),
    ),
    (
        "Sunset",
        theme(Color::rgb(255, 140, 51), Color::rgb(38, 26, 31)),
    ),
    (
        "Forest",
        theme(Color::rgb(76, 191, 115), Color::rgb(20, 36, 26)),
    ),
    (
        "Mono",
        theme(Color::rgb(76, 76, 76), Color::rgb(26, 26, 26)),
    ),
];

/// The saved colors can be off by rounding.
fn preset(theme: &Theme) -> Option<usize> {
    let close = |a: Color, b: Color| {
        [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
            .iter()
            .all(|(a, b)| a.abs_diff(*b) <= 2)
    };
    THEMES.iter().position(|(_, p)| {
        close(theme.accent, p.accent)
            && close(theme.icon, p.icon)
            && close(theme.background, p.background)
    })
}

/// Changes the language at once, with the fonts it needs.
pub fn apply_language(ctx: &Context, code: &str) {
    select_language(code);
    style::apply(ctx);
}

/// Languages in scripts whose fonts are loaded only while they are in use.
fn language_name(ui: &Ui, code: &str, name: &str) -> String {
    let english = match code {
        "bn" => "Bangla",
        "hi" => "Hindi",
        "ja" => "Japanese",
        "ko" => "Korean",
        "ta" => "Tamil",
        "th" => "Thai",
        "zh-Hans" => "Chinese (Simplified)",
        "zh-Hant" => "Chinese (Traditional)",
        _ => return name.into(),
    };
    let shown =
        ui.fonts_mut(|fonts| fonts.has_glyphs(&TextStyle::Button.resolve(ui.style()), name));
    if shown { name.into() } else { english.into() }
}

/// Show a pending check while connecting. Only the host can persist the
/// setting, so declining the Windows prompt restores the previous state.
fn administrator(ui: &mut Ui, enabled: bool, busy: bool, connected: bool) -> Option<bool> {
    let help = tr(
        "Windows asks once for permission to install a helper. Shortcuts, recording overlays and scroll capture then work in apps running as administrator. Winshot keeps its normal permissions.",
    );
    indented(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let mut requested = enabled || busy;
            let toggle = ui
                // Initial setup is a single explicit consent request. An
                // existing connection can still be disabled during a retry.
                .add_enabled_ui(!busy || enabled, |ui| {
                    check(ui, &mut requested, tr("Run as administrator"))
                })
                .inner;
            if toggle.on_hover_text(help).changed() {
                return Some(requested);
            }
            if busy {
                ui.spinner();
                hint(ui, tr("Waiting..."));
            } else if enabled && connected {
                hint(ui, tr("Connected"));
            } else if enabled {
                hint(ui, tr("Disconnected"));
                if ui.button(tr("Retry")).clicked() {
                    return Some(true);
                }
            }
            None
        })
        .inner
    })
}

impl Settings {
    pub(super) fn general(&mut self, ui: &mut Ui, host: &mut Host) -> Result<()> {
        let prefs = &mut host.prefs;
        section(ui, "Language");
        let mut language = prefs.language().to_owned();
        let mut languages = vec![(String::new(), "System Default".to_owned())];
        languages.extend(
            LANGUAGES
                .iter()
                .map(|(code, name)| ((*code).into(), language_name(ui, code, name))),
        );
        if row(ui, "Language:", |ui| {
            choose(ui, "language", &mut language, &languages)
        }) {
            prefs.set(
                "appLanguage",
                if language.is_empty() {
                    "system"
                } else {
                    &language
                },
            );
            apply_language(ui.ctx(), &language);
            self.appearance = None;
        }
        indented(ui, |ui| {
            hint(ui, tr("Restart the app to fully apply the new language."))
        });

        section(ui, "Application");
        let mut startup = Ok(());
        if indented_toggle(ui, prefs, "Launch at login", "rustLaunchAtLogin", true)
            && !host.isolated
        {
            let on = prefs.flag("rustLaunchAtLogin", true);
            startup = platform::startup(on);
            if startup.is_err() {
                prefs.set("rustLaunchAtLogin", !on);
            }
        }
        if host.admin.supported()
            && let Some(enabled) = administrator(
                ui,
                host.admin.enabled(),
                host.admin.busy(),
                host.admin.connected(),
            )
        {
            host.set_administrator(enabled);
        }
        let prefs = &mut host.prefs;
        indented_toggle(ui, prefs, "Hide menu bar icon", "hideMenuBarIcon", false);
        indented(ui, |ui| {
            hint(
                ui,
                tr("Hotkeys still work. To show the icon again, re-launch macshot."),
            )
        });
        let mode = [("default", "Default"), ("symbol", "Custom symbol")];
        choice(ui, prefs, "Menu bar icon:", "statusBarIconMode", &mode);
        let custom = prefs.text("statusBarIconMode", "default") == "symbol";
        indented(ui, |ui| {
            ui.add_enabled_ui(custom, |ui| {
                let mut current = prefs.string("statusBarIconSymbolName", "");
                let mut presets = vec![(String::new(), tr("Presets"))];
                presets.extend(TRAY_SYMBOLS.map(|name| (name.to_owned(), name.to_owned())));
                if !TRAY_SYMBOLS.contains(&current.as_str()) {
                    current.clear();
                }
                if choose(ui, "statusBarIconSymbolName", &mut current, &presets)
                    && !current.is_empty()
                {
                    prefs.set("statusBarIconSymbolName", current);
                }
            });
        });
        indented(ui, |ui| {
            ui.horizontal(|ui| {
                let label = tr("Enable macshot:// URL scheme").replace("Winshot://", "winshot://");
                let mut on = prefs.flag("urlSchemeEnabled", true);
                if check(ui, &mut on, label).changed() {
                    prefs.set("urlSchemeEnabled", on);
                }
                info(
                    ui,
                    "Show supported URL scheme commands",
                    "Supported URL Scheme Commands",
                    "Trigger macshot from Raycast, Alfred, Shortcuts, or any tool that opens URLs.",
                    &URL_COMMANDS,
                );
            })
        });
        indented_toggle(
            ui,
            prefs,
            "Check for updates automatically",
            "SUEnableAutomaticChecks",
            true,
        );
        indented_toggle(
            ui,
            prefs,
            "Check for beta updates",
            "betaUpdatesEnabled",
            false,
        );

        self.appearance(ui, host);
        startup.and_then(|()| self.backup(ui, host))
    }

    fn appearance(&mut self, ui: &mut Ui, host: &mut Host) {
        let prefs = &mut host.prefs;
        section(ui, "Appearance");
        let appearances = [
            ("dark", "Dark"),
            ("light", "Light"),
            ("system", "Follow System"),
        ];
        choice(
            ui,
            prefs,
            "Toolbar appearance:",
            "hudAppearance",
            &appearances,
        );

        let before = config::stored_theme(prefs);
        let mut theme = before;
        let mut selected = preset(&theme);
        let mut items: Vec<_> = THEMES
            .iter()
            .enumerate()
            .map(|(i, (name, _))| (Some(i), tr(name)))
            .collect();
        items.push((None, tr("Custom")));
        ui.add_space(6.);
        if row(ui, "Theme:", |ui| {
            choose(ui, "theme", &mut selected, &items)
        }) && let Some(index) = selected
        {
            theme = THEMES[index].1;
        }
        // The light appearance has its own icon and background colors.
        let editable = prefs.text("hudAppearance", "dark") != "light";
        ui.add_space(6.);
        row_text(ui, "", |ui| {
            for (name, color, enabled) in [
                ("Accent", &mut theme.accent, true),
                ("Icon", &mut theme.icon, editable),
                ("Background", &mut theme.background, editable),
            ] {
                let label = tr(name);
                let caption = RichText::new(label).size(11.).weak();
                let text = WidgetText::from(caption).into_galley(ui, None, 112., TextStyle::Small);
                ui.allocate_ui_with_layout(
                    vec2(text.size().x.max(44.), 48.),
                    Layout::top_down(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 4.;
                        ui.add_enabled_ui(enabled, |ui| {
                            color_well(ui, Id::new(("theme color", name)), color, name, false);
                        });
                        ui.label(text);
                    },
                );
                ui.add_space(12.);
            }
        });
        for (key, old, new) in [
            ("toolbarAccentColor", before.accent, theme.accent),
            ("toolbarIconColor", before.icon, theme.icon),
            ("toolbarBgColor", before.background, theme.background),
        ] {
            if old != new {
                prefs.set(key, new);
            }
        }
    }

    fn backup(&mut self, ui: &mut Ui, host: &mut Host) -> Result<()> {
        section(ui, "Settings Backup");
        indented(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(self.picker.is_none(), |ui| {
                    if ui.button(tr("Export Settings…")).clicked() {
                        self.pick(Purpose::Export, host);
                    }
                    if ui.button(tr("Import Settings…")).clicked() {
                        self.pick(Purpose::Import, host);
                    }
                });
            });
            hint(
                ui,
                tr(
                    "Export your preferences to a file to move them to another Mac or a clean install. Upload credentials, your save folder, and screenshot history are not included. Settings are stored inside macshot's app container.",
                ),
            );
            if ui
                .link(RichText::new(tr("Reveal Settings File in Finder")).size(12.))
                .clicked()
            {
                let file = &host.paths.settings;
                let folder = file.parent().context("The settings file has no folder")?;
                std::fs::create_dir_all(folder)?;
                platform::reveal(if file.exists() { file } else { folder })?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exercise the actual controls without installing or starting a helper.
    #[test]
    fn administrator_requests_only_follow_available_controls() {
        let toggle = "Run as administrator";
        let disconnected = Some("Disconnected");
        for (enabled, busy, connected, status, click, expected) in [
            (false, false, false, None, toggle, Some(true)),
            (false, true, false, Some("Waiting..."), toggle, None),
            (true, true, false, Some("Waiting..."), toggle, Some(false)),
            (true, false, true, Some("Connected"), toggle, Some(false)),
            (true, false, false, disconnected, "Retry", Some(true)),
            (true, false, false, disconnected, toggle, Some(false)),
        ] {
            let ctx = Context::default();
            style::apply(&ctx);
            let frame = |events| {
                let input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(500., 200.))),
                    events,
                    ..Default::default()
                };
                let mut request = None;
                let output = ctx.run(input, |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        request = administrator(ui, enabled, busy, connected);
                    });
                });
                (request, output)
            };
            let (request, output) = frame(vec![]);
            assert_eq!(request, None);
            let find = |label: &str| {
                let label = tr(label);
                output.shapes.iter().find_map(|item| match &item.shape {
                    Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect()),
                    _ => None,
                })
            };
            if let Some(status) = status {
                assert!(find(status).unwrap().right() <= 500.);
            }
            assert_eq!(find("Retry").is_some(), enabled && !connected && !busy);
            let target = find(click).unwrap();
            assert!(target.right() <= 500.);
            let pos = target.center();
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            assert_eq!(frame(vec![Event::PointerMoved(pos), button(true)]).0, None);
            assert_eq!(frame(vec![button(false)]).0, expected, "{click} {status:?}");
        }
    }

    #[test]
    fn presets_are_found_despite_rounding() {
        for (index, (_, theme)) in THEMES.iter().enumerate() {
            assert_eq!(preset(theme), Some(index));
        }
        let near = Theme {
            accent: Color::rgb(2, 120, 253),
            ..THEMES[1].1
        };
        assert_eq!(preset(&near), Some(1));
        assert_eq!(
            preset(&Theme {
                accent: Color::rgb(3, 122, 255),
                ..THEMES[1].1
            }),
            None
        );
    }

    #[test]
    fn tray_symbols_exist() {
        assert!(
            TRAY_SYMBOLS
                .iter()
                .all(|name| winshot_resources::has_icon(name))
        );
    }

    #[test]
    fn every_listed_url_is_accepted() {
        for (url, _) in URL_COMMANDS {
            let url = url.replace("<id>", "abc");
            assert!(crate::action::argument(&url, true).is_some(), "{url}");
        }
    }
}
