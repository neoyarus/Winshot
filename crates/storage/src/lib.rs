//! Winshot editable snapshots, transactional history and image export.
//!
//! No global preferences or current-directory changes. All APIs are blocking and
//! can be called from a worker thread. Only flattened pixels belong in exports.

mod bounded_json;
mod files;
mod history;
mod imaging;
mod names;
mod project;
#[cfg(windows)]
mod wic;

pub use files::create_subdirs;
pub use history::{Entry, History};
pub use imaging::{
    Export, Format, clipboard_formats, decode_image_with_scale, decode_png, encode_image,
    load_image, load_image_with_scale, save_image, save_image_with_fallback, save_unique,
    save_unique_with,
};
pub use names::{
    DEFAULT_RECORDING_TEMPLATE, DEFAULT_TEMPLATE, NameContext, format_filename, sanitize,
};
pub use project::Project;
