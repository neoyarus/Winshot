//! Winshot Studio: a video editor for recordings, as an egui widget. See the README.

// Pixels and samples read better as `chunks_exact(4)` than through `as_chunks`.
#![allow(clippy::chunks_exact_to_as_chunks)]

mod audio;
mod captions;
#[cfg(windows)]
mod card;
mod document;
mod export;
#[cfg(windows)]
mod gpu;
mod gradients;
mod media;
mod model;
mod player;
mod raster;
mod render;
mod scene;
mod source;
mod telemetry;
mod text;
mod timing;
mod ui;

pub use media::{FileStamp, sweep_temp};
pub use telemetry::{Telemetry, is_recording_take};
pub use ui::{PreparedVideo, Studio, StudioAction, StudioFile, WindowCommand};
