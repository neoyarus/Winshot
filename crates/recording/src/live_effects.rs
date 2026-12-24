//! A recording-only preview of the same effects the encoder receives.
use crate::{
    Region, clock,
    effects::Effects,
    input::{Event, Input},
    pixels::{Area, Patch},
};
use anyhow::{Result, ensure};
use std::sync::mpsc::Receiver;

/// One clipped click or shortcut overlay in physical desktop coordinates.
pub struct OverlayFrame {
    patch: Patch,
    area: Area,
    pub rect: Region,
}

impl OverlayFrame {
    /// Write the visible portion into a top-down, premultiplied BGRA surface.
    pub fn write_bgra(&self, pixels: &mut [u8]) -> Result<()> {
        ensure!(
            pixels.len() == self.area.width * self.area.height * 4,
            "Invalid overlay size"
        );
        pixels.fill(0);
        self.patch.blend(pixels, self.area.width * 4, self.area);
        Ok(())
    }
}

/// The UI-thread receiver. Slow presentation cannot block capture or encoding.
pub struct LiveEffects {
    incoming: Receiver<Input>,
    region: Region,
    effects: Effects,
    clicks: bool,
    shortcuts: bool,
    show_all: bool,
    last: u64,
}

impl LiveEffects {
    pub(crate) fn new(
        incoming: Receiver<Input>,
        region: Region,
        scale: f32,
        clicks: bool,
        shortcuts: bool,
        show_all: bool,
    ) -> Self {
        Self {
            incoming,
            region,
            effects: Effects::new(
                region.width as usize,
                region.height as usize,
                if scale.is_finite() {
                    scale.clamp(0.5, 8.)
                } else {
                    1.
                },
            ),
            clicks,
            shortcuts,
            show_all,
            last: 0,
        }
    }

    /// None means unchanged. An empty vector hides previously visible effects.
    pub fn update(&mut self) -> Option<Vec<OverlayFrame>> {
        self.at(clock::now())
    }

    fn at(&mut self, now: i64) -> Option<Vec<OverlayFrame>> {
        let r = self.region;
        for input in self.incoming.try_iter().take(32) {
            match input.event {
                Event::Click {
                    x,
                    y,
                    button: 1 | 2,
                } if self.clicks => {
                    let x = x.saturating_sub(r.x);
                    let y = y.saturating_sub(r.y);
                    if x >= 0 && y >= 0 && (x as u32) < r.width && (y as u32) < r.height {
                        self.effects.click(input.time, x, y);
                    }
                }
                event if self.shortcuts => {
                    self.effects.keystroke(input.time, &event, self.show_all);
                }
                _ => {}
            }
        }
        let signature = self.effects.signature(now);
        if self.last == signature {
            return None;
        }
        self.last = signature;
        Some(
            self.effects
                .patches(now)
                .into_iter()
                .filter_map(|patch| {
                    let area = patch.area(r.width as usize, r.height as usize)?;
                    Some(OverlayFrame {
                        patch,
                        area,
                        rect: Region {
                            x: r.x.saturating_add_unsigned(area.x as u32),
                            y: r.y.saturating_add_unsigned(area.y as u32),
                            width: area.width as u32,
                            height: area.height as u32,
                        },
                    })
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::SECOND;
    use crate::input::Modifiers;
    use std::sync::mpsc::{Sender, channel};
    use winshot_elevated::RecordingEvent;

    fn fixture(clicks: bool, keys: bool, all: bool) -> (Sender<Input>, LiveEffects) {
        let (tx, rx) = channel();
        let r = Region {
            x: -720,
            y: -160,
            width: 720,
            height: 320,
        };
        (tx, LiveEffects::new(rx, r, 2., clicks, keys, all))
    }
    fn event(tx: &Sender<Input>, event: RecordingEvent) {
        let mut sample = Input::local(event);
        sample.time = 0;
        tx.send(sample).unwrap();
    }
    fn click(x: i32, y: i32) -> RecordingEvent {
        RecordingEvent::Click { x, y, button: 1 }
    }
    fn shortcut() -> RecordingEvent {
        RecordingEvent::Shortcut {
            keys: vec!["Ctrl".into(), "Shift".into(), "R".into()],
        }
    }
    fn snapshot(frame: &OverlayFrame, name: &str, size: [u32; 2], left: i32, top: i32) {
        let Some(root) = std::env::var_os("WINSHOT_RECORDING_SNAPSHOTS") else {
            return;
        };
        let r = frame.rect;
        let mut data = vec![0; (r.width * r.height * 4) as usize];
        frame.write_bgra(&mut data).unwrap();
        for p in data.chunks_exact_mut(4) {
            p.swap(0, 2);
            let alpha = u32::from(p[3]);
            for channel in &mut p[..3] {
                *channel = (u32::from(*channel) * 255 + alpha / 2)
                    .checked_div(alpha)
                    .unwrap_or(0)
                    .min(255) as u8;
            }
        }
        let patch = image::RgbaImage::from_raw(r.width, r.height, data).unwrap();
        let mut image = image::RgbaImage::new(size[0], size[1]);
        image::imageops::replace(
            &mut image,
            &patch,
            i64::from(r.x - left),
            i64::from(r.y - top),
        );
        image.save(std::path::Path::new(&root).join(name)).unwrap();
    }

    #[test]
    fn click_preview_clips_on_negative_displays_and_expires_in_300_ms() {
        let (tx, mut preview) = fixture(true, false, false);
        event(&tx, shortcut());
        event(&tx, click(-721, 5));
        assert!(preview.at(0).is_none());
        event(&tx, click(-360, 0));
        let frames = preview.at(9 * SECOND / 100).unwrap();
        assert_eq!(frames.len(), 1);
        snapshot(&frames[0], "recording-ripple.png", [256, 256], -488, -128);
        assert!(preview.at(3 * SECOND / 10).unwrap().is_empty());
        assert!(preview.at(SECOND).is_none());
        event(&tx, click(-720, -160));
        let frame = preview.at(100).unwrap().pop().unwrap();
        assert_eq!((frame.rect.x, frame.rect.y), (-720, -160));
        assert!(frame.write_bgra(&mut [0; 4]).is_err());
        let mut pixels = vec![0; (frame.rect.width * frame.rect.height * 4) as usize];
        frame.write_bgra(&mut pixels).unwrap();
        assert!(pixels[3] > 0);
        assert!(
            pixels
                .chunks_exact(4)
                .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3])
        );
    }

    #[test]
    fn preview_accepts_only_enabled_effects_and_reuses_the_unchanged_shortcut() {
        let (tx, mut preview) = fixture(false, true, false);
        event(&tx, click(-360, 0));
        assert!(preview.at(0).is_none());
        event(&tx, shortcut());
        let frame = preview.at(1).unwrap().pop().unwrap();
        snapshot(&frame, "recording-keystroke.png", [720, 320], -720, -160);
        assert_eq!(frame.rect.y + frame.rect.height as i32, 80);
        assert!(preview.at(SECOND).is_none());
        let fade = preview.at(2 * SECOND).unwrap().pop().unwrap();
        let mut pixels = vec![0; (fade.rect.width * fade.rect.height * 4) as usize];
        fade.write_bgra(&mut pixels).unwrap();
        assert!(pixels.iter().copied().max().unwrap() < 100);
        assert!(preview.at(3 * SECOND).unwrap().is_empty());
    }

    #[test]
    fn all_keys_preview_matches_baked_effects_and_preserves_a_fading_combination() {
        for all in [false, true] {
            let (tx, mut preview) = fixture(false, true, all);
            let mut baked = Effects::new(720, 320, 2.);
            let mut send = |time, event: Event| {
                let mut input = Input::local(event.clone());
                input.time = time;
                baked.keystroke(time, &event, all);
                tx.send(input).unwrap();
            };
            let shift = Modifiers(Modifiers::SHIFT);
            send(0, Event::Modifiers(shift));
            assert_eq!(preview.at(0).is_some(), all);
            assert!(
                preview.at(3 * SECOND).is_none(),
                "held labels should not fade"
            );
            send(
                3 * SECOND,
                Event::Key {
                    modifiers: shift,
                    text: "a".into(),
                },
            );
            let frames = preview.at(3 * SECOND);
            assert_eq!(frames.is_some(), all);
            send(4 * SECOND, Event::Modifiers(Modifiers::default()));
            assert!(
                preview.at(4 * SECOND).is_none(),
                "releasing Shift cannot replace a visible key"
            );
            assert_eq!(baked.patches(4 * SECOND).len(), usize::from(all));
            if let Some(frames) = frames {
                let frame = &frames[0];
                let patch = baked.patches(4 * SECOND).pop().unwrap();
                let mut live = vec![0; frame.area.width * frame.area.height * 4];
                let mut video = live.clone();
                frame.write_bgra(&mut live).unwrap();
                patch.blend(&mut video, frame.area.width * 4, frame.area);
                assert_eq!(live, video);
                assert!(preview.at(6 * SECOND).unwrap().is_empty());
            }
        }
    }
}
