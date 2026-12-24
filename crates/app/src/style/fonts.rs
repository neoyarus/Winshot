//! Windows font fallbacks for content in a different language from the UI.
use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
use egui::{Context, FontData, FontFamily, Id};
use std::{
    collections::HashMap,
    fs::{self, File},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    sync::{LazyLock, Mutex},
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ},
    System::Memory::{CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY},
};

pub(super) fn directory() -> std::path::PathBuf {
    std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| r"C:\Windows".into())
        .join("Fonts")
}

struct MappedFont {
    _file: File,
    bytes: &'static [u8],
}

impl MappedFont {
    fn open(path: &Path) -> Option<Self> {
        let file = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .open(path)
            .ok()?;
        let len = isize::try_from(file.metadata().ok()?.len()).ok()? as usize;
        unsafe {
            let mapping = CreateFileMappingW(
                file.as_raw_handle(),
                std::ptr::null(),
                PAGE_READONLY,
                0,
                0,
                std::ptr::null(),
            );
            if mapping.is_null() {
                return None;
            }
            let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, len);
            CloseHandle(mapping);
            if view.Value.is_null() {
                return None;
            }
            // The mapping stays valid until exit. The cached file handle denies writes.
            let bytes = std::slice::from_raw_parts(view.Value.cast(), len);
            Some(Self { _file: file, bytes })
        }
    }
}

pub(super) fn system_font(name: &'static str) -> Option<FontData> {
    // egui can use static bytes directly instead of cloning the file per window.
    static FONTS: LazyLock<Mutex<HashMap<&str, MappedFont>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let mut fonts = FONTS.lock().unwrap();
    if let Some(font) = fonts.get(name) {
        return Some(FontData::from_static(font.bytes));
    }
    let path = directory().join(name);
    if let Some(font) = MappedFont::open(&path) {
        let data = FontData::from_static(font.bytes);
        fonts.insert(name, font);
        return Some(data);
    }
    drop(fonts);
    fs::read(path).ok().map(FontData::from_owned)
}

const GROUPS: [&[&str]; 7] = [
    &["YuGothM.ttc", "meiryo.ttc"],
    &["malgun.ttf"],
    &["msyh.ttc", "msjh.ttc", "simsun.ttc", "YuGothM.ttc"],
    &["Nirmala.ttc", "Nirmala.ttf"],
    &["LeelawUI.ttf"],
    &["ebrima.ttf"],
    &["himalaya.ttf"],
];

/// Load the large collections only in windows displaying these scripts.
pub fn ensure_script_fonts(ctx: &Context, text: &str) {
    if text.is_ascii() {
        return;
    }
    let mut needed = [false; GROUPS.len()];
    for ch in text.chars() {
        let group = match ch as u32 {
            0x3040..=0x30ff => 0,
            0x1100..=0x11ff | 0x3130..=0x318f | 0xac00..=0xd7af => 1,
            0x2e80..=0x303f
            | 0x3100..=0x312f
            | 0x3190..=0x31ff
            | 0x3400..=0x9fff
            | 0xf900..=0xfaff
            | 0xff00..=0xffef
            | 0x20000..=0x3134f => 2,
            0x0900..=0x0dff | 0x1c50..=0x1c7f => 3,
            0x0e00..=0x0eff | 0x1780..=0x17ff => 4,
            0x1200..=0x139f | 0x2d80..=0x2ddf => 5,
            0x0f00..=0x0fff => 6,
            _ => continue,
        };
        needed[group] = true;
    }
    for (needed, names) in needed.into_iter().zip(GROUPS) {
        if !needed {
            continue;
        }
        let key = Id::new(("winshot script font", names[0]));
        let tried = ctx.data_mut(|d| {
            let tried = d.get_temp::<bool>(key).unwrap_or(false);
            if !tried {
                d.insert_temp(key, true);
            }
            tried
        });
        if tried {
            continue;
        }
        for &name in names {
            if let Some(data) = system_font(name) {
                let families = [FontFamily::Proportional, FontFamily::Monospace]
                    .into_iter()
                    .map(|family| InsertFontFamily {
                        family,
                        priority: FontPriority::Lowest,
                    })
                    .collect();
                ctx.add_font(FontInsert::new(name, data, families));
                ctx.request_repaint();
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_share_the_same_font_bytes() {
        let file = "segoeui.ttf";
        let original = fs::read(directory().join(file)).unwrap();
        let first = system_font(file).unwrap();
        let second = system_font(file).unwrap();
        assert!(std::ptr::eq(first.as_ref(), second.as_ref()));
        assert_eq!(first.as_ref(), original);
    }

    #[test]
    fn both_families_can_show_recognized_text_in_other_scripts() {
        let ctx = Context::default();
        super::super::apply(&ctx);
        let check = [('あ', 0), ('한', 1), ('龍', 2), ('ह', 3), ('ก', 4)];
        for frame in 0..3 {
            let _ = ctx.run(Default::default(), |ctx| {
                if frame == 0 {
                    ensure_script_fonts(ctx, "あ한龍हก");
                }
                if frame == 2 {
                    for (ch, group) in check {
                        if GROUPS[group].iter().any(|n| directory().join(n).is_file()) {
                            ctx.fonts_mut(|f| {
                                for font in [
                                    egui::FontId::proportional(14.),
                                    egui::FontId::monospace(14.),
                                ] {
                                    assert!(f.has_glyph(&font, ch), "{font:?} missing {ch}");
                                }
                            });
                        }
                    }
                }
            });
        }
    }
}
