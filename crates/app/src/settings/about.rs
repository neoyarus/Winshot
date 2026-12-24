use super::{Settings, widgets::*};
use crate::{
    host::{Host, VERSION},
    operations::Task,
    platform::{
        clipboard,
        desktop::{self, Monitor, Region},
    },
    style,
};
use anyhow::Result;
use egui::*;
use std::{
    fmt::Write,
    ptr::null,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::SystemInformation::{GetVersionExW, OSVERSIONINFOW},
};
use winshot_resources::{tr, tr_format};

fn build_number() -> String {
    // Matches the numeric FILEVERSION written by build.rs.
    format!("{}.0", VERSION.split(['-', '+']).next().unwrap_or(VERSION))
}

unsafe extern "system" fn add_monitor(
    handle: HMONITOR,
    _: HDC,
    bounds: *mut RECT,
    list: LPARAM,
) -> i32 {
    // EnumDisplayMonitors calls this synchronously with the vector passed below.
    let list = unsafe { &mut *(list as *mut Vec<(String, Monitor)>) };
    let monitor = desktop::monitor(Region::from_rect(unsafe { *bounds }).center());
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let name = if unsafe { GetMonitorInfoW(handle, &mut info.monitorInfo) } != 0 {
        let len = info
            .szDevice
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(info.szDevice.len());
        String::from_utf16_lossy(&info.szDevice[..len])
    } else {
        format!("Display {}", list.len() + 1)
    };
    list.push((name, monitor));
    1
}

/// The displays and their scales, for bug reports.
fn screen_info() -> Result<String> {
    let mut monitors: Vec<(String, Monitor)> = vec![];
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            null(),
            Some(add_monitor),
            (&raw mut monitors) as LPARAM,
        )
    };
    let mut os = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    let os = if unsafe { GetVersionExW(&mut os) } != 0 {
        format!(
            "Microsoft Windows NT {}.{}.{}",
            os.dwMajorVersion, os.dwMinorVersion, os.dwBuildNumber
        )
    } else {
        "Microsoft Windows".into()
    };
    // Retain only dimensions. Drop each screen before capturing the next.
    Ok(describe(&os, &monitors, |area| {
        Ok(desktop::capture(area, false)?.dimensions())
    }))
}

fn describe(
    os: &str,
    monitors: &[(String, Monitor)],
    capture: impl Fn(Region) -> Result<(u32, u32)>,
) -> String {
    let mut text = format!(
        "Winshot {VERSION} ({})\n{os}\n\n=== Monitor Info ===\n",
        build_number()
    );
    for (name, monitor) in monitors {
        let area = |r: Region| format!("{}, {}, {} × {}", r.x, r.y, r.w, r.h);
        let _ = writeln!(text, "{name}:");
        let _ = writeln!(text, "  Bounds: {}", area(monitor.bounds));
        let _ = writeln!(text, "  Work area: {}", area(monitor.work));
        let _ = writeln!(text, "  Scale: {}\n", monitor.scale);
    }
    text.push_str("=== Screen Capture Info ===\n");
    for (name, monitor) in monitors {
        let _ = writeln!(text, "{name}:");
        match capture(monitor.bounds) {
            Ok((width, height)) => {
                let dpi = (monitor.scale * 96.).round();
                let _ = writeln!(text, "  Bitmap size: {width} × {height}");
                let _ = writeln!(text, "  DPI: {dpi} × {dpi}");
                text.push_str("  Pixel format: Rgba8\n  Bits per pixel: 32\n\n");
            }
            Err(error) => {
                let _ = writeln!(text, "  Capture error: {error:#}\n");
            }
        }
    }
    text
}

impl Settings {
    pub(super) fn poll_screen_info(&mut self, ctx: &Context, host: &Host) -> Result<()> {
        let Some(task) = &self.screen_info else {
            return Ok(());
        };
        let Some(result) = task.poll() else {
            ctx.request_repaint_after(Duration::from_millis(50));
            return Ok(());
        };
        self.screen_info = None;
        let text = result?;
        if !host.isolated {
            clipboard::copy_text(&text)?;
        }
        self.diagnostics_copied = Some(Instant::now());
        ctx.request_repaint_after(Duration::from_millis(1500));
        Ok(())
    }

    pub(super) fn about(&mut self, ui: &mut Ui, host: &mut Host) -> Result<()> {
        ui.vertical_centered(|ui| {
            let id = Id::new("settings app icon");
            let icon = ui.data(|data| data.get_temp::<TextureHandle>(id)).unwrap_or_else(|| {
                let icon = style::app_icon();
                let size = [icon.width as usize, icon.height as usize];
                let image = ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
                let texture = ui.ctx().load_texture("app icon", image, TextureOptions::LINEAR);
                ui.data_mut(|data| data.insert_temp(id, texture.clone()));
                texture
            });
            ui.add(Image::new((icon.id(), Vec2::splat(80.))));
            ui.add_space(6.);
            ui.label(RichText::new("Winshot").font(super::appearance::emphasis(ui, 22.)));
            let version = tr_format("Version %@ (%@)", &[VERSION.into(), build_number().into()]);
            ui.label(RichText::new(version).size(12.).weak());
            ui.add_space(14.);
            ui.label(tr("A free, open-source screenshot & screen recording tool for macOS.\nFully native, built with Swift and AppKit."));
            ui.add_space(14.);
            ui.label(RichText::new(tr("Licensed under the GPLv3")).size(11.).weak());
            ui.add_space(14.);
            let copied = self.diagnostics_copied.is_some_and(|when| when.elapsed() < Duration::from_millis(1500));
            let label = tr(if copied { "Copied!" } else { "Copy Screen Info" });
            if ui.add_enabled(self.screen_info.is_none() && !copied, Button::new(RichText::new(label).size(11.))).clicked() {
                self.screen_info = Some(if host.isolated { Task::start(|| Ok(String::new())) } else { Task::start(screen_info) });
                ui.ctx().request_repaint();
            }
            hint(ui, tr("Copies display and capture diagnostics to clipboard"));
            ui.add_space(14.);
            if ui.add_enabled(!host.update_busy, Button::new(tr("Check for Updates..."))).clicked() {
                host.check_updates(true);
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_report_real_capture_dimensions_and_failures_without_copying_pixels() {
        let screen = Monitor {
            bounds: Region::new(-1920, 0, 1920, 1080),
            work: Region::new(-1920, 0, 1920, 1020),
            scale: 1.5,
        };
        let displays = [("Display A".to_owned(), screen)];
        let info = describe("Windows test", &displays, |_| Ok((1919, 1079)));
        for part in [
            VERSION,
            &build_number(),
            "Windows test",
            "Display A",
            "-1920, 0",
            "1919 × 1079",
            "144 × 144",
            "Rgba8",
            "Bits per pixel: 32",
        ] {
            assert!(info.contains(part), "{info}");
        }
        let info = describe("Windows test", &displays, |_| {
            anyhow::bail!("not available")
        });
        assert!(info.contains("Capture error: not available"));
    }
}
