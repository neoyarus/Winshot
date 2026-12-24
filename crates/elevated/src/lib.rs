//! Winshot's opt-in administrator integration for Windows.
mod bridge;
mod client;
mod controls;
mod identity;
mod labels;
mod pipe;
mod protected;
mod server;
mod setup;
mod task;
mod trust;
mod wire;

const HELPER: &str = "WinshotRust-Elevated.exe";
const VERSION: &str = env!("WINSHOT_VERSION");
pub const MAX_HOTKEYS: usize = wire::MAX_KEYS;
pub use bridge::{
    RecordingGuard, ScrollGuard, activate, bind_hotkeys, session_id, subscribe_recording,
};
pub use client::{Client, Status};
pub use identity::supported;
pub use labels::{command_keycap, valid_shortcut};
pub use setup::helper_main;
pub use wire::{Hotkey, RecordingEvent};
