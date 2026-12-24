//! The worker is driven by a deterministic stream of synthetic frames and
//! commands. These tests never open a desktop DC, move a cursor or send input.

use super::*;
use image::Rgba;
use std::{cell::RefCell, collections::VecDeque};

#[derive(Default)]
struct Synthetic {
    frames: VecDeque<(u32, u32)>,
    commands: VecDeque<(usize, Command)>,
    captured: usize,
    wheels: RefCell<Vec<(Axis, u8)>>,
    refuse_wheel: bool,
    first_axis: Option<Axis>,
}

fn pixels(w: u32, h: u32, left: u32, top: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| {
        let k = ((x + left) as u64 * 32177 + (y + top) as u64 * 104729)
            .wrapping_mul(6364136223846793005);
        Rgba([(k >> 56) as u8, (k >> 46) as u8, (k >> 36) as u8, 255])
    })
}

impl Synthetic {
    fn vertical(steps: &[u32], commands: &[(usize, Command)]) -> Self {
        Self {
            frames: steps.iter().map(|&y| (0, y)).collect(),
            commands: commands.iter().copied().collect(),
            ..Self::default()
        }
    }
}

impl Source for Synthetic {
    fn wait(&mut self, _: Duration, _manual: bool) -> Option<Command> {
        if self
            .commands
            .front()
            .is_some_and(|&(at, _)| at <= self.captured)
        {
            return self.commands.pop_front().map(|(_, command)| command);
        }
        None
    }
    fn initial_axis(&self) -> Axis {
        self.first_axis.unwrap_or(Axis::Vertical)
    }
    fn capture(&mut self) -> Result<RgbaImage> {
        self.captured += 1;
        let (x, y) = self
            .frames
            .pop_front()
            .context("Synthetic source interrupted")?;
        Ok(pixels(240, 260, x, y))
    }
    fn cursor(&self) -> (i32, i32) {
        (1000, 1000)
    }
    fn center_cursor(&mut self) -> bool {
        true
    }
    fn scroll(&self, axis: Axis, ticks: u8) -> bool {
        self.wheels.borrow_mut().push((axis, ticks));
        !self.refuse_wheel
    }
}

fn options() -> Options {
    Options {
        area: Region::new(-320, 0, 240, 260),
        scale: 1.,
        automatic: false,
        speed: 3,
        max_length: 30_000,
        pinned: true,
        preview: true,
    }
}

const COPY: Command = Command::Stop { copy: true };
const STOP: Command = Command::Stop { copy: false };

#[test]
fn a_slow_animation_must_settle_before_the_reference_is_published() {
    let mut source = Synthetic::vertical(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 9], &[]);
    let Event::Frame(frame) = sample(&mut source, 0, true).unwrap() else {
        panic!("missing frame")
    };
    assert_eq!(source.captured, 11);
    assert!(frame == pixels(240, 260, 0, 9));
}

#[test]
fn publishing_a_new_strip_wakes_the_separate_preview_viewport() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let ctx = egui::Context::default();
    let repaint = Arc::new(AtomicBool::new(false));
    let signal = repaint.clone();
    ctx.set_request_repaint_callback(move |_| signal.store(true, Ordering::Relaxed));
    for _ in 0..3 {
        let _ = ctx.run(egui::RawInput::default(), |_| {});
    }
    repaint.store(false, Ordering::Relaxed);
    let updates = Updates::default();
    updates.lock().unwrap().preview_ctx = Some(ctx);
    let stitcher = ScrollStitcher::new(pixels(240, 260, 0, 0));
    publish(&stitcher, options(), &updates, false);
    assert!(repaint.load(Ordering::Relaxed));
    assert!(updates.lock().unwrap().thumbnail.is_some());
}

#[test]
fn manual_idle_never_stops_and_copy_includes_the_last_substep() {
    let mut steps = vec![0, 0, 56, 122];
    steps.extend([122; 18]);
    steps.push(125);
    let mut source = Synthetic::vertical(&steps, &[(22, COPY)]);
    let updates = Updates::default();
    let done = run(&mut source, options(), &updates).unwrap().unwrap();
    assert!(done.image == pixels(240, 385, 0, 0));
    assert!(done.copy && done.warning.is_none());
    assert!(source.wheels.borrow().is_empty());
    let preview = updates.lock().unwrap();
    assert_eq!(preview.size, (240, 382));
    assert!(preview.thumbnail.as_ref().unwrap() == &pixels(240, 382, 0, 0));
}

#[test]
fn cancel_drops_the_session_even_when_frames_are_ready() {
    for when in [0, 1, 2, 4] {
        let mut source = Synthetic::vertical(&[0, 0, 65, 130], &[(when, Command::Cancel)]);
        assert!(
            run(&mut source, options(), &Updates::default())
                .unwrap()
                .is_none()
        );
        assert_eq!(source.captured, when);
    }
}

#[test]
fn auto_reseeds_after_hover_and_alternates_bursts_until_the_end() {
    let mut frames = vec![0, 0, 12, 12, 62, 62, 126, 126];
    frames.extend([126; 12]);
    let mut source = Synthetic::vertical(&frames, &[]);
    let opts = Options {
        automatic: true,
        preview: false,
        ..options()
    };
    let updates = Updates::default();
    let done = run(&mut source, opts, &updates).unwrap().unwrap();
    assert!(done.warning.is_none());
    assert!(done.image == pixels(240, 374, 0, 12));
    assert!(updates.lock().unwrap().thumbnail.is_none());
    let ticks: Vec<_> = source
        .wheels
        .borrow()
        .iter()
        .map(|&(_, count)| count)
        .collect();
    assert_eq!(ticks, [3, 3, 3, 2, 3, 2, 3, 2]);
}

#[test]
fn manual_wheel_direction_is_used_before_the_first_measured_strip() {
    let mut source = Synthetic::vertical(&[0, 0, 0, 0, 0, 0], &[(2, Command::Toggle), (5, STOP)]);
    source.first_axis = Some(Axis::Horizontal);
    let done = run(&mut source, options(), &Updates::default())
        .unwrap()
        .unwrap();
    assert!(done.warning.is_none());
    assert_eq!(*source.wheels.borrow(), [(Axis::Horizontal, 3)]);
}

#[test]
fn horizontal_manual_to_auto_keeps_the_origin_and_obeys_the_length_preference() {
    let mut source = Synthetic {
        frames: [0, 0, 66, 66, 66, 127, 127].map(|x| (x, 0)).into(),
        commands: [(3, Command::Toggle)].into(),
        ..Synthetic::default()
    };
    let opts = Options {
        max_length: 360,
        speed: 4,
        ..options()
    };
    let done = run(&mut source, opts, &Updates::default())
        .unwrap()
        .unwrap();
    assert!(done.warning.is_none());
    assert!(done.image == pixels(367, 260, 0, 0));
    assert_eq!(*source.wheels.borrow(), [(Axis::Horizontal, 8)]);
}

#[test]
fn auto_pauses_on_refused_wheel_then_allows_manual_capture() {
    let mut source = Synthetic::vertical(&[0, 0, 0, 0, 45, 45], &[(5, STOP)]);
    source.refuse_wheel = true;
    let opts = Options {
        automatic: true,
        ..options()
    };
    let updates = Updates::default();
    let done = run(&mut source, opts, &updates).unwrap().unwrap();
    assert!(done.image == pixels(240, 305, 0, 0));
    assert!(!updates.lock().unwrap().automatic);
    assert_eq!(*source.wheels.borrow(), [(Axis::Vertical, 3)]);
}

#[test]
fn failures_after_a_good_reference_preserve_pixels_and_report_a_warning() {
    let mut empty = Synthetic::default();
    assert!(run(&mut empty, options(), &Updates::default()).is_err());
    let mut interrupted = Synthetic::vertical(&[0, 0, 64], &[]);
    let done = run(&mut interrupted, options(), &Updates::default())
        .unwrap()
        .unwrap();
    assert!(done.warning.is_some());
    assert!(done.image == pixels(240, 324, 0, 0));
}

#[test]
fn hover_bounds_are_in_local_physical_pixels() {
    let opts = Options {
        scale: 1.5,
        ..options()
    };
    assert_eq!(pointer(opts, (-200, 135)), Some([0, 93, 240, 84]));
    assert_eq!(pointer(opts, (-331, 20)), Some([0, -22, 240, 84]));
    assert_eq!(pointer(opts, (0, 60)), None);
}

#[test]
fn tall_idle_selection_waits_for_horizontal_motion_before_applying_the_limit() {
    let mut source = Synthetic {
        frames: [0, 0, 0, 0, 66].map(|x| (x, 0)).into(),
        ..Synthetic::default()
    };
    let opts = Options {
        max_length: 250,
        ..options()
    };
    let done = run(&mut source, opts, &Updates::default())
        .unwrap()
        .unwrap();
    assert!(done.warning.is_none());
    assert!(done.image == pixels(306, 260, 0, 0));
}
