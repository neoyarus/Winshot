//! Fixed, bounded messages. No arbitrary commands, input sequences, files,
//! process launches or typed text are accepted over this connection.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

pub(crate) const VERSION: u16 = 1;
pub(crate) const MAX_MANIFEST: usize = 8 << 20;
pub(crate) const MAX_FRAME: usize = 16 << 10;
pub(crate) const MAX_KEYS: usize = 64;
pub(crate) type Area = [i32; 4];

pub(crate) fn valid_area([l, t, r, b]: Area) -> bool {
    matches!(r.checked_sub(l), Some(1..=131072)) && matches!(b.checked_sub(t), Some(1..=131072))
}
pub(crate) fn inside([l, t, r, b]: Area, x: i32, y: i32) -> bool {
    (l..r).contains(&x) && (t..b).contains(&y)
}
pub(crate) fn center([l, t, r, b]: Area) -> (i32, i32) {
    (l + (r - l) / 2, t + (b - t) / 2)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hotkey {
    pub id: u16,
    pub key: u8,
    /// Alt = 1, Control = 2, Shift = 4, Windows = 8.
    pub modifiers: u8,
}
impl Hotkey {
    pub fn allowed(&self) -> bool {
        !matches!(self.key,0|0xff|0x10..=0x12|0x5b|0x5c|0xa0..=0xa5)
            && self.modifiers < 16
            && (self.modifiers & 11 != 0 || matches!(self.key, 0x2c | 0x70..=0x87))
    }
}

pub(crate) fn valid_keys(keys: &[Hotkey]) -> bool {
    keys.len() <= MAX_KEYS
        && keys.iter().enumerate().all(|(i, k)| {
            k.allowed()
                && keys[..i]
                    .iter()
                    .all(|b| b.id != k.id && (b.key, b.modifiers) != (k.key, k.modifiers))
        })
}

pub(crate) fn valid_wheel(notches: i8, count: u8) -> bool {
    notches != 0 && (-20..=20).contains(&notches) && (1..=50).contains(&count)
}

// The signed envelope follows Hello in its own frame, avoiding JSON escapes
// and a second, larger allocation for an already serialized manifest.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Hello {
    pub version: u16,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub(crate) enum Welcome {
    Ready { version: u16, sha256: String },
    Updated,
    Refused { reason: String },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Capture {
    pub token: u64,
    pub area: Area,
    pub clicks: bool,
    pub shortcuts: bool,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub(crate) enum Request {
    Hotkeys {
        token: u64,
        keys: Vec<Hotkey>,
    },
    Recording {
        capture: Option<Capture>,
    },
    BeginScroll {
        token: u64,
        area: Area,
    },
    EndScroll {
        token: u64,
    },
    Center {
        token: u64,
        target: isize,
        request: u64,
    },
    Wheel {
        token: u64,
        target: isize,
        horizontal: bool,
        notches: i8,
        count: u8,
        request: u64,
    },
    Activate {
        window: isize,
    },
}
impl Request {
    pub(crate) fn check(&self) -> Result<()> {
        ensure!(
            match self {
                Self::Hotkeys { keys, token } => *token != 0 && valid_keys(keys),
                Self::Recording { capture } => capture.is_none_or(|c| c.token != 0
                    && valid_area(c.area)
                    && (c.shortcuts || c.clicks)),
                Self::BeginScroll { area, token } => *token != 0 && valid_area(*area),
                Self::EndScroll { token } => *token != 0,
                Self::Center {
                    target,
                    request,
                    token,
                } => *token != 0 && *request != 0 && *target != 0,
                Self::Wheel {
                    target,
                    request,
                    token,
                    notches,
                    count,
                    ..
                } => *token != 0 && *request != 0 && *target != 0 && valid_wheel(*notches, *count),
                Self::Activate { window } => *window != 0,
            },
            "Invalid administrator request"
        );
        Ok(())
    }
}

/// Only overlay-ready recording effects can cross the privilege boundary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "effect", deny_unknown_fields)]
pub enum RecordingEvent {
    Click { x: i32, y: i32, button: u8 },
    Shortcut { keys: Vec<String> },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub(crate) enum Event {
    Hotkey { token: u64, id: u16 },
    Escape { token: u64 },
    ManualWheel { token: u64, horizontal: bool },
    Recording { token: u64, event: RecordingEvent },
    Applied { request: u64, ok: bool },
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chords_are_bounded_and_cannot_claim_ordinary_typing() {
        for key in 0..=u8::MAX {
            let allowed = |modifiers| {
                Hotkey {
                    id: 0,
                    key,
                    modifiers,
                }
                .allowed()
            };
            let special = key == 0x2c || (0x70..=0x87).contains(&key);
            assert_eq!(allowed(0), special);
            assert_eq!(allowed(4), special);
            assert!(!allowed(16));
            for modifiers in [1, 2, 8, 15] {
                assert_eq!(
                    allowed(modifiers),
                    !matches!(key,0|16..=18|91|92|160..=165|255)
                );
            }
        }
        let mut keys: Vec<_> = (32..96)
            .filter(|k| !matches!(k, 91 | 92))
            .map(|key| Hotkey {
                id: key as u16,
                key,
                modifiers: 2,
            })
            .collect();
        keys.extend([
            Hotkey {
                id: 96,
                key: 96,
                modifiers: 2,
            },
            Hotkey {
                id: 97,
                key: 97,
                modifiers: 2,
            },
        ]);
        assert_eq!(keys.len(), MAX_KEYS);
        assert!(valid_keys(&keys));
        keys.push(Hotkey {
            id: 99,
            key: 99,
            modifiers: 2,
        });
        assert!(!valid_keys(&keys));
        assert!(!valid_keys(&[keys[0], keys[0]]));
        assert!(valid_keys(&[]));
    }

    #[test]
    fn scroll_limits_and_negative_coordinates() {
        assert!(valid_wheel(-20, 50) && valid_wheel(20, 1));
        for (n, c) in [(0, 1), (-21, 1), (21, 50), (1, 51), (1, 0), (i8::MIN, 1)] {
            assert!(!valid_wheel(n, c));
        }
        assert!(valid_area([-400, -400, 30, 52]));
        assert_eq!(center([-400, -400, 31, 53]), (-185, -174));
        assert!(!valid_area([i32::MIN, 0, i32::MAX, 100]));
        assert!(!valid_area([0, 0, 1, 0]));
        assert!(!inside([-1, 0, 1, 2], 1, 1));
    }
    #[test]
    fn strict_schema_rejects_unknown_verbs_and_fields() {
        for data in [
            r#"{"type":"Run","cmd":"x"}"#,
            r#"{"type":"Activate","window":3,"cmd":"x"}"#,
            r#"{"type":"Wheel","notches":1000}"#,
        ] {
            assert!(serde_json::from_str::<Request>(data).is_err());
        }
        assert!(serde_json::from_str::<Event>(r#"{"type":"Key","vk":70}"#).is_err());
        assert!(Request::Activate { window: 0 }.check().is_err());
    }
}
