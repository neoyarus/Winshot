#![doc = include_str!("../README.md")]
// Pixel loops read better with `chunks_exact`, and it is just as fast.
#![allow(clippy::chunks_exact_to_as_chunks)]

#[cfg(not(windows))]
compile_error!("winshot-recording only supports Windows");

mod audio;
pub mod cadence;
mod clock;
mod config;
mod effects;
mod engine;
pub mod ffmpeg;
mod gif;
mod gpu;
mod input;
mod live_effects;
mod media;
pub mod mf;
mod pcm;
mod pixels;
mod policy;
mod power;
mod recorder;
mod screen;
mod sidecar;
mod webcam;
mod writer;
mod x264;

#[cfg(test)]
mod recorder_tests;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod writer_tests;

pub use audio::{Device, EndpointMeter, LevelMeter, microphone_id, microphones};
pub use config::*;
pub use live_effects::{LiveEffects, OverlayFrame};
pub use media::{VideoInfo, convert_to_gif, mix_audio, mix_audio_with_progress, video_info};
pub use policy::{set_hardware_encoder_blocklist, studio_hardware_encoder};
pub use recorder::{Interrupted, Recorder, StartCancellation};
pub use sidecar::{
    CameraPlacement, CursorChange, CursorImage, CursorSample, CursorShapes, KeyLabel, Sidecar,
    SidecarInfo,
};
pub use webcam::cameras;
pub use webcam::live::LiveCamera;
pub use webcam::preview::{WebcamPreview, WebcamPreviewFrame};
