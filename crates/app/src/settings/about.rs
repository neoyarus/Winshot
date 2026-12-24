use super::{Settings, widgets::*};
use crate::{
    host::{Host, VERSION},
    platform::desktop::{self, Region},
    style,
};
use anyhow::Result;
use egui::*;
use std::{fmt::Write, ptr::null};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*};
use winshot_resources::{tr, tr_format};

unsafe extern "system" fn add_monitor(_: HMONITOR, _: HDC, bounds: *mut RECT, list: LPARAM) -> i32 {
    unsafe { (*(list as *mut Vec<Region>)).push(Region::from_rect(*bounds)) };
    1
}

/// The displays and their scales, for bug reports.
fn screen_info() -> String {
    let mut monitors: Vec<Region> = vec![];
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            null(),
            Some(add_monitor),
            (&raw mut monitors) as LPARAM,
        )
    };
    let mut text = format!("Winshot {VERSION}\n\n=== Monitor Info ===\n");
    for (index, bounds) in monitors.into_iter().enumerate() {
        let monitor = desktop::monitor(bounds.center());
        let area = |r: Region| format!("{}, {}, {} × {}", r.x, r.y, r.w, r.h);
        let _ = writeln!(text, "Display {}:", index + 1);
        let _ = writeln!(text, "  Bounds: {}", area(monitor.bounds));
        let _ = writeln!(text, "  Work area: {}", area(monitor.work));
        let _ = writeln!(text, "  Scale: {}", monitor.scale);
    }
    text
}

impl Settings {
    pub(super) fn about(&mut self, ui: &mut Ui, host: &mut Host) -> Result<()> {
        ui.vertical_centered(|ui| {
            ui.add_space(24.);
            let id = Id::new("settings app icon");
            let icon = ui.data(|data| data.get_temp::<TextureHandle>(id)).unwrap_or_else(|| {
                let icon = style::app_icon();
                let size = [icon.width as usize, icon.height as usize];
                let image = ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
                let texture = ui.ctx().load_texture("app icon", image, TextureOptions::LINEAR);
                ui.data_mut(|data| data.insert_temp(id, texture.clone()));
                texture
            });
            ui.add(Image::new((icon.id(), Vec2::splat(88.))));
            ui.add_space(6.);
            ui.label(RichText::new("Winshot").size(24.).strong());
            let version = tr_format("Version %@ (%@)", &[VERSION.into(), "Rust".into()]);
            ui.label(RichText::new(version).color(style::SOFT));
            ui.add_space(12.);
            ui.label(tr("A free, open-source screenshot & screen recording tool for macOS.\nFully native, built with Swift and AppKit."));
            ui.add_space(12.);
            if ui.add_enabled(!host.update_busy, Button::new(tr("Check for Updates..."))).clicked() {
                host.check_updates(true);
            }
            ui.add_space(12.);
            ui.label(RichText::new(tr("Licensed under the GPLv3")).size(12.).color(style::SOFT));
            ui.add_space(12.);
            let copied = self.copy_button(ui, host, "Copy Screen Info", screen_info);
            hint(ui, tr("Copies display and capture diagnostics to clipboard"));
            copied
        })
        .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_info_names_the_version() {
        let info = screen_info();
        assert!(
            info.starts_with("Winshot ") && info.contains(VERSION),
            "{info}"
        );
    }
}
