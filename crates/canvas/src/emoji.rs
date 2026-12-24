//! The emoji to choose from, and pictures of them.

use std::sync::OnceLock;

use egui::ColorImage;

use crate::text::{emoji_font_has, emoji_picture};

pub(crate) const COMMON: [&str; 17] =
    ["👆", "👇", "👈", "👉", "✅", "❌", "⚠️", "❓", "🔥", "🐛", "👀", "💡", "🎯", "⭐", "❤️", "👍", "👎"];

pub(crate) const CATEGORIES: [&[&str]; 5] = [
    &[
        "😀", "😂", "🤣", "😍", "🤔", "😎", "🤯", "😱", "😤", "🥳", "🤡", "💩", "👻", "🤖", "👽", "😈", "🙈", "🙉",
        "🙊", "💪", "👏", "🙌", "🤝", "🫡",
    ],
    &["👆", "👇", "👈", "👉", "👍", "👎", "✊", "👊", "🤞", "✌️", "🤟", "🫵", "☝️", "👋", "🖐️", "✋"],
    &[
        "✅", "❌", "⚠️", "❓", "❗", "⛔", "🚫", "💯", "✏️", "🗑️", "📌", "🔒", "🔓", "🏷️", "📎", "🔗", "⬆️", "⬇️",
        "⬅️", "➡️", "↩️", "🔄", "➕", "➖",
    ],
    &[
        "🔥", "💡", "⭐", "❤️", "💀", "🐛", "🎯", "🚀", "🎉", "💣", "🧨", "⚡", "💥", "🔔", "📢", "🏆", "🛑", "🚧",
        "🏗️", "🧪", "🔬", "💻", "📱", "🖥️",
    ],
    &["🚩", "🏁", "📍", "💬", "💭", "🗯️", "👁️", "👀", "🔍", "🔎", "📝", "📋", "📊", "📈", "📉", "🗂️"],
];

pub(crate) struct Emoji {
    pub text: String,
    /// The Unicode name in lower case.
    pub name: String,
}

// The Unicode library that is part of Windows.
#[link(name = "icu", kind = "raw-dylib")]
unsafe extern "C" {
    fn u_hasBinaryProperty(c: i32, which: i32) -> i8;
    fn u_charName(c: i32, choice: i32, buffer: *mut u8, length: i32, error: *mut i32) -> i32;
}

/// Every emoji the Windows font can draw.
pub(crate) fn all() -> &'static [Emoji] {
    static ALL: OnceLock<Vec<Emoji>> = OnceLock::new();
    ALL.get_or_init(|| {
        const EMOJI: i32 = 57;
        const PRESENTATION: i32 = 58;
        const MODIFIER: i32 = 59;
        let has = |c: char, property| unsafe { u_hasBinaryProperty(c as i32, property) != 0 };
        let chars: Vec<char> = (0xA9..=0xAE)
            .chain(0x203C..=0x3299)
            .chain(0x1F000..=0x1FAFF)
            // Regional letters only mean something in pairs, which the Windows font does not draw as flags.
            .filter(|c| !(0x1F1E6..=0x1F1FF).contains(c))
            .filter_map(char::from_u32)
            .filter(|c| has(*c, EMOJI) && !has(*c, MODIFIER))
            .collect();
        let drawable = emoji_font_has(chars.iter().copied());
        chars
            .iter()
            .zip(drawable)
            .filter(|(_, drawable)| *drawable)
            .map(|(&c, _)| {
                let mut text = c.to_string();
                if !has(c, PRESENTATION) {
                    text.push('\u{FE0F}');
                }
                let (mut buffer, mut error) = ([0u8; 256], 0);
                let length = unsafe { u_charName(c as i32, 0, buffer.as_mut_ptr(), 256, &mut error) };
                let length = if error <= 0 { length.clamp(0, 256) as usize } else { 0 };
                Emoji { text, name: String::from_utf8_lossy(&buffer[..length]).to_lowercase() }
            })
            .collect()
    })
}

pub(crate) fn search(query: &str) -> Vec<&'static str> {
    let query = query.trim().to_lowercase();
    let matches = |e: &&Emoji| e.text == query || query.split_whitespace().all(|word| e.name.contains(word));
    all().iter().filter(matches).map(|e| e.text.as_str()).collect()
}

/// A square picture of an emoji in Windows' own color font.
pub fn emoji_image(emoji: &str, pixels: u32) -> image::RgbaImage {
    emoji_picture(emoji, pixels).image().clone()
}

pub(crate) fn paint(painter: &egui::Painter, emoji: &str, rect: egui::Rect, tint: egui::Color32) {
    let pixels = (rect.width().min(rect.height()) * painter.ctx().pixels_per_point()).round().max(1.0) as u32;
    let texture = crate::icons::cached_texture(painter.ctx(), emoji, pixels, || {
        let picture = emoji_picture(emoji, pixels);
        ColorImage::from_rgba_unmultiplied([pixels as usize; 2], picture.image())
    });
    crate::icons::paint_centered(painter, &texture, rect, tint);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_covers_the_font_and_emoji_are_in_color() {
        assert!(all().len() > 1000, "{}", all().len());
        assert!(search("face smil").contains(&"😄"));
        assert_eq!(search("🎯"), ["🎯"]);
        assert!(COMMON.iter().all(|e| CATEGORIES.iter().any(|c| c.contains(e))));
        let image = emoji_image("🎯", 96);
        assert!(image.pixels().any(|p| p[3] > 64 && p[0] > p[2].saturating_add(60)));
        assert_eq!(image.get_pixel(0, 0)[3], 0);
    }
}
