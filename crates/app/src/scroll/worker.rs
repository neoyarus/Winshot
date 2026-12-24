//! One worker owns the capture device, the reference frame and the stitcher.
//! Only the latest thumbnail crosses to the UI, even if drawing is suspended.

use super::input::Desktop;
use crate::platform::desktop::Region;
use anyhow::{Context, Result, anyhow};
use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use image::RgbaImage;
use std::{
    hash::{DefaultHasher, Hasher},
    sync::{Arc, Mutex},
    time::Duration,
};
use winshot_imaging::{Axis, Outcome, ScrollStitcher};

#[derive(Clone, Copy)]
pub(super) struct Options {
    pub area: Region,
    pub scale: f32,
    pub automatic: bool,
    pub speed: u8,
    pub max_length: u32,
    pub pinned: bool,
    pub preview: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Cancel,
    Stop { copy: bool },
    Toggle,
}

#[derive(Default)]
pub(super) struct Progress {
    pub size: (u32, u32),
    pub automatic: bool,
    pub thumbnail: Option<RgbaImage>,
    pub preview_ctx: Option<egui::Context>,
}

pub(super) type Updates = Arc<Mutex<Progress>>;

pub(super) struct Finished {
    pub image: RgbaImage,
    pub copy: bool,
    pub warning: Option<anyhow::Error>,
}

pub(super) struct Worker {
    pub send: Sender<Command>,
    pub result: Receiver<Result<Option<Finished>>>,
}

impl Worker {
    pub fn start(options: Options, updates: Updates) -> Result<Self> {
        let (send, commands) = unbounded();
        let (done, result) = bounded(1);
        std::thread::Builder::new()
            .name("Winshot scroll capture".into())
            .spawn(move || {
                let outcome = run(&mut Desktop::new(options.area, commands), options, &updates);
                // Only this HUD holds the receiver. A late frame or error from a
                // dismissed session cannot affect a replacement session.
                let _ = done.send(outcome);
            })
            .context("Could not start scroll capture")?;
        Ok(Self { send, result })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.send.send(Command::Cancel);
    }
}

pub(super) trait Source {
    fn wait(&mut self, duration: Duration, manual: bool) -> Option<Command>;
    fn initial_axis(&self) -> Axis;
    fn capture(&mut self) -> Result<RgbaImage>;
    fn cursor(&self) -> (i32, i32);
    fn center_cursor(&mut self) -> bool;
    fn scroll(&self, axis: Axis, ticks: u8) -> bool;
}

enum Event {
    Frame(RgbaImage),
    Command(Command),
}

/// Sample at least two display refreshes apart. Animated regions may never
/// match pixel-for-pixel, so bound the wait and let the matcher mask them.
fn sample(io: &mut impl Source, delay_ms: u64, settle: bool) -> Result<Event> {
    if let Some(command) = io.wait(Duration::from_millis(delay_ms), !settle) {
        return Ok(Event::Command(command));
    }
    let mut last = io.capture()?;
    if settle {
        let mut delay = Duration::from_millis(34);
        for _ in 1..30 {
            if let Some(command) = io.wait(delay, false) {
                return Ok(Event::Command(command));
            }
            let next = io.capture()?;
            if next == last {
                break;
            }
            last = next;
            delay = delay.mul_f32(1.5).min(Duration::from_millis(80));
        }
    }
    Ok(Event::Frame(last))
}

fn pointer(options: Options, (x, y): (i32, i32)) -> Option<[i32; 4]> {
    let area = options.area;
    let pad = (40. * options.scale).round() as i32;
    if x < area.x - pad || x > area.right() + pad || y < area.y - pad || y > area.bottom() + pad {
        return None;
    }
    // GDI omits the mouse pointer but list views highlight its entire row.
    let half = (28. * options.scale).round() as i32;
    Some([0, y - area.y - half, area.w as i32, 2 * half])
}

fn publish(stitcher: &ScrollStitcher, options: Options, updates: &Updates, automatic: bool) {
    let thumbnail = options
        .preview
        .then(|| stitcher.preview((720. * options.scale).clamp(480., 1440.) as u32));
    let mut progress = updates.lock().unwrap();
    progress.size = stitcher.dimensions();
    progress.automatic = automatic;
    progress.thumbnail = thumbnail;
    let preview = progress.preview_ctx.clone();
    drop(progress);
    if let Some(ctx) = preview {
        // The preview owns a different viewport. Repainting the controls
        // alone never wakes a click-through window with no mouse events.
        ctx.request_repaint();
    }
}

fn fingerprint(image: &RgbaImage) -> u64 {
    // An unchanged screen accounts for most manual polls. Avoid retaining
    // another full-resolution frame or running registration for each one.
    let mut hash = DefaultHasher::new();
    hash.write(image.as_raw());
    hash.finish()
}

#[derive(Default)]
struct Motion {
    misses: u8,
    still: u8,
}

impl Motion {
    fn ticks(&self, speed: u8) -> u8 {
        let normal = speed.clamp(1, 4);
        let burst = if self.misses.is_multiple_of(2) {
            normal
        } else if normal > 1 {
            normal - 1
        } else {
            2
        };
        if normal == 4 { burst * 2 } else { burst }
    }

    fn done(&mut self, outcome: Outcome, automatic: bool, has_strips: bool) -> bool {
        if outcome == Outcome::LimitReached {
            return true;
        }
        if !automatic || outcome == Outcome::Appended {
            *self = Self::default();
            return false;
        }
        self.misses += 1;
        self.still = if outcome == Outcome::NoMovement {
            self.still + 1
        } else {
            0
        };
        self.misses >= 8 || (has_strips && self.still >= 6)
    }
}

fn reached_limit(stitcher: &ScrollStitcher, max_length: u32) -> bool {
    if max_length == 0 || stitcher.appended_strips() == 0 {
        // Until movement establishes the axis, even a tall selection may
        // be the start of a short horizontal capture.
        return false;
    }
    let (w, h) = stitcher.dimensions();
    let length = if stitcher.axis() == Some(Axis::Horizontal) {
        w
    } else {
        h
    };
    length >= max_length
}

fn run(io: &mut impl Source, options: Options, updates: &Updates) -> Result<Option<Finished>> {
    let mut automatic = options.automatic;
    let mut copy = false;
    // Let the selection overlay disappear before taking the first reference.
    let first = loop {
        match sample(io, 60, true)? {
            Event::Command(Command::Cancel) => return Ok(None),
            Event::Command(Command::Stop { copy }) => {
                return Ok(Some(Finished {
                    image: io.capture()?,
                    copy,
                    warning: None,
                }));
            }
            Event::Command(Command::Toggle) => automatic = !automatic,
            Event::Frame(frame) => break frame,
        }
    };
    let new_stitcher = |image| ScrollStitcher::new(image).with_pinned_content(options.pinned);
    let mut last = fingerprint(&first);
    let mut stitcher = new_stitcher(first);
    publish(&stitcher, options, updates, automatic);
    let mut center = automatic;
    let mut motion = Motion::default();
    let mut idle = 0_u8;
    let mut warning = None;
    loop {
        // Waiting for hover to settle is not a wheel burst. It must not
        // consume a no-movement retry or suggest forward displacement.
        let stepped = automatic && !center;
        let reseed = center && stitcher.axis().is_none();
        let pause = if stepped && (motion.misses > 0 || stitcher.appended_strips() > 0) {
            Duration::from_millis(10)
        } else {
            Duration::ZERO
        };
        let event = if let Some(command) = io.wait(pause, false) {
            Ok(Event::Command(command))
        } else if center {
            center = false;
            if !io.center_cursor() {
                automatic = false;
                updates.lock().unwrap().automatic = false;
                continue;
            }
            // Keep the hover highlight in the same place for every frame.
            sample(io, 300, true)
        } else if automatic {
            let axis = stitcher.axis().unwrap_or_else(|| io.initial_axis());
            if !io.scroll(axis, motion.ticks(options.speed)) {
                // Leaving the selected rectangle or holding a modifier
                // pauses automatic input. The manual session remains valid.
                automatic = false;
                updates.lock().unwrap().automatic = false;
                continue;
            }
            sample(io, 50, true)
        } else {
            // Polling also handles scrollbars, Page Down and touch gestures.
            // Once moving, keep up with smooth scrolling and the inertia tail.
            sample(io, if idle > 10 { 110 } else { 45 }, false)
        };
        let image = match event {
            Ok(Event::Command(Command::Cancel)) => return Ok(None),
            Ok(Event::Command(Command::Toggle)) => {
                automatic = !automatic;
                updates.lock().unwrap().automatic = automatic;
                center = automatic;
                motion = Motion::default();
                idle = 0;
                continue;
            }
            Ok(Event::Command(Command::Stop { copy: requested })) => {
                copy = requested;
                // Include a small final displacement between the last poll
                // and pressing Stop. Preserve the last good frame on failure.
                if let Ok(frame) = io.capture()
                    && fingerprint(&frame) != last
                {
                    stitcher.push_with(frame, pointer(options, io.cursor()), stepped);
                }
                break;
            }
            Ok(Event::Frame(frame)) => frame,
            Err(err) => {
                warning = Some(err.context("Scroll capture stopped early"));
                break;
            }
        };
        let hash = fingerprint(&image);
        if reseed {
            last = hash;
            stitcher = new_stitcher(image);
            publish(&stitcher, options, updates, automatic);
            continue;
        }
        let outcome = if last == hash {
            idle = idle.saturating_add(1);
            Outcome::NoMovement
        } else {
            last = hash;
            idle = 0;
            stitcher.push_with(image, pointer(options, io.cursor()), stepped)
        };
        if outcome == Outcome::Appended {
            publish(&stitcher, options, updates, automatic);
        }
        if outcome == Outcome::LimitReached {
            warning = Some(anyhow!(
                "Scroll capture reached the image size limit. The last complete image was kept."
            ));
        }
        if motion.done(outcome, stepped, stitcher.appended_strips() > 0)
            || reached_limit(&stitcher, options.max_length)
        {
            break;
        }
    }
    Ok(Some(Finished {
        image: stitcher.finish(),
        copy,
        warning,
    }))
}

#[cfg(test)]
mod tests;
