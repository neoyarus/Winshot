//! Runs views without windows, against a host whose files are all temporary.
use crate::{
    host::{Flow, Host, Layout, Role, View},
    preferences::{Paths, Prefs},
};
use anyhow::Result;
use egui::{Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
use image::{Rgba, RgbaImage};
use winshot_storage::Project;

pub fn host() -> (tempfile::TempDir, Host) {
    let folder = tempfile::tempdir().unwrap();
    let paths = Paths::isolated(folder.path());
    let host = Host::create(paths, Prefs::default(), true).unwrap();
    (folder, host)
}

pub fn save(host: &Host, width: u32) -> String {
    let image = RgbaImage::from_pixel(width, 8, Rgba([90, 120, 200, 255]));
    let project = Project::new(image);
    host.history.save(&project, None, 50, true).unwrap()
}

/// Stands in for an open editor.
pub struct Editor;
impl View for Editor {
    fn layout(&self) -> Layout {
        Layout::window(Role::Editor, "", 1., 1.)
    }
    fn show(&mut self, _: &Context, _: &mut Host) -> Result<Flow> {
        Ok(Flow::Keep)
    }
}

pub struct Ui {
    pub ctx: Context,
    size: egui::Vec2,
    time: f64,
}

impl Ui {
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            ctx: Context::default(),
            size: vec2(width, height),
            time: 0.,
        }
    }

    pub fn run(
        &mut self,
        view: &mut dyn View,
        host: &mut Host,
        events: Vec<Event>,
    ) -> (Flow, egui::FullOutput) {
        self.time += 0.02;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            max_texture_side: Some(8192),
            events,
            ..Default::default()
        };
        let mut flow = Flow::Keep;
        let output = self.ctx.run(input, |ctx| {
            flow = view.show(ctx, host).unwrap();
        });
        (flow, output)
    }

    pub fn frame(&mut self, view: &mut dyn View, host: &mut Host) -> Flow {
        self.run(view, host, vec![]).0
    }

    pub fn key(&mut self, view: &mut dyn View, host: &mut Host, key: Key) -> Flow {
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        self.run(view, host, vec![event(true), event(false)]).0
    }

    pub fn click(&mut self, view: &mut dyn View, host: &mut Host, pos: Pos2) -> Flow {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.run(view, host, vec![Event::PointerMoved(pos)]);
        self.run(view, host, vec![button(true)]);
        self.run(view, host, vec![button(false)]).0
    }
}
