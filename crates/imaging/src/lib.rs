//! Winshot's image effects, background compositor, boundary snapping, and scroll capture.
//! Geometry is expressed in physical pixels except for the appearance options in [Beautify].

#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]

mod beautify;
mod blur;
mod catalog;
mod effects;
mod gradient;
mod persistence;
mod preview;
pub mod scroll;
mod snap;

pub use beautify::{Beautify, BeautifyMode, FrameCorner, FramePreview, RenderError};
pub use blur::gaussian_blur_rgba;
pub use catalog::STYLE_NAMES;
pub use effects::{Effects, Preset};
pub use gradient::style_swatch;
pub use scroll::{Axis, Outcome, ScrollStitcher};
pub use snap::{BoundarySnapIndex, Hit};

fn bound(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}
