//! Winshot's user-facing text and icons.
//!
//! # Text
//!
//! Keys are macshot's English strings. The 40 `.strings` tables in
//! `src/Winshot/Resources/Localization` are embedded in the binary, and every looked-up string is
//! adapted to Windows (app name, File Explorer, `⌘` to `Ctrl`, menu bar to tray, ...).
//!
//! ```
//! use winshot_resources::{language, select_language, tr, tr_format};
//!
//! select_language("de"); // "" or "system" follows the Windows language list
//! assert_eq!(language(), "de");
//! assert_eq!(tr("Copy"), "Kopieren");
//! assert_eq!(tr("Not a key"), "Not a key");
//!
//! select_language("en");
//! assert_eq!(tr("Quit macshot"), "Quit Winshot");
//! assert_eq!(tr_format("%d seconds", &[5.into()]), "5 seconds");
//! ```
//!
//! The selection is process-wide, may be used from any thread, and starts as the system language.
//! It is not saved: the application stores its own setting and calls [`select_language`] at
//! startup. [`language`] returns the resolved locale, never `"system"`.
//!
//! # Icons
//!
//! Icons keep the SF Symbol names macshot uses (`"pin.fill"`). `"ph:push-pin-fill"` asks for a
//! Phosphor glyph directly, and `"_app.statusbar"` is Winshot's tray glyph. [`icon`] returns
//! `None` for an unknown name, while [`icon_button`] shows a question mark instead.
//!
//! ```
//! let image = winshot_resources::icon("pin.fill", 32, [255, 0, 0, 255]).unwrap();
//! assert_eq!(image.dimensions(), (32, 32));
//! assert!(winshot_resources::icon("no.such.symbol", 32, [0; 4]).is_none());
//! ```

mod icons;
mod languages;
mod localization;
mod platform_text;
mod printf;
mod symbols;

pub use icons::{
    ICON_BUTTON_ICON_SIZE, ICON_BUTTON_SIZE, MAX_ICON_SIZE, has_icon, icon, icon_button,
};
pub use languages::LANGUAGES;
pub use localization::{is_right_to_left, language, parse_strings, select_language, tr, tr_format};
pub use platform_text::{APP_NAME, convert_shortcut_glyphs, shortcut_display};
pub use printf::{FormatArg, format_printf};
