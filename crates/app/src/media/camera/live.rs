//! The recorder owns the only camera stream. The live bubble is a consumer
//! of its masked frames and publishes placement in recording-relative pixels.

mod native;

use super::{Dimensions, Gesture, centered, direction, save, size_pixels};
use crate::preferences::Prefs;
use anyhow::{Result, ensure};
use egui::{Pos2, Rect, Vec2, pos2};
use std::time::{Duration, Instant};
use winshot_recording::{LiveCamera, Region, WebcamPreviewFrame};

pub(in crate::media) struct LiveBubble {
    window: Option<native::Window>,
    source: LiveCamera,
    controls: Controls,
    picture: Picture,
}

#[derive(Default)]
struct Picture {
    image: Option<WebcamPreviewFrame>,
    drawn: Option<(Region, Option<Grip>)>,
}

enum Refresh<'a> {
    Hide,
    Wait,
    Draw(&'a WebcamPreviewFrame),
}

impl Picture {
    /// Stay hidden before the first frame. While paused, a placement or
    /// handle change still needs to redraw the most recent image.
    fn refresh(
        &mut self,
        finished: bool,
        fresh: Option<WebcamPreviewFrame>,
        screen: Region,
        grip: Option<Grip>,
    ) -> Refresh<'_> {
        if finished {
            *self = Self::default();
            return Refresh::Hide;
        }
        if fresh.is_some() {
            self.image = fresh;
        } else if self.drawn == Some((screen, grip)) {
            return Refresh::Wait;
        }
        let Some(image) = &self.image else {
            return Refresh::Wait;
        };
        self.drawn = Some((screen, grip));
        Refresh::Draw(image)
    }
}

impl LiveBubble {
    pub(in crate::media) fn new(source: LiveCamera, scale: f32) -> Self {
        let controls = Controls::new(source.region(), source.frame(), scale);
        Self {
            window: None,
            source,
            controls,
            picture: Picture::default(),
        }
    }

    /// Run on the same UI thread as the recording controls, even if the
    /// user has hidden that toolbar. Never create a window for a failed feed.
    pub(in crate::media) fn update(&mut self, prefs: &mut Prefs) -> Result<bool> {
        if self.source.is_finished() {
            return Ok(false);
        }
        let bounds = self.source.region();
        let now = Instant::now();
        if let Some(window) = &self.window {
            if window.closed() {
                return Ok(false);
            }
            for event in window.events() {
                self.controls.handle(event, prefs, now);
            }
        }
        let frame = self.controls.frame();
        let screen = global(bounds, frame)?;
        if self.source.frame() != frame {
            self.source.set_frame(frame);
        }
        let grip = self.controls.grip(now);
        let fresh = self.source.take_preview();
        let image = match self
            .picture
            .refresh(self.source.is_finished(), fresh, screen, grip)
        {
            Refresh::Hide => return Ok(false),
            Refresh::Wait => return Ok(true),
            Refresh::Draw(image) => image,
        };
        let window = match &mut self.window {
            Some(window) => window,
            none => none.insert(native::Window::new(bounds, screen)?),
        };
        if self.source.is_finished() {
            return Ok(false);
        }
        window.draw(screen, image, grip)?;
        Ok(true)
    }
}

/// Reject invalid geometry before allocating a DIB or moving any window.
fn global(bounds: Region, local: Region) -> Result<Region> {
    ensure!(
        local.x >= 0
            && local.y >= 0
            && (2..=4096).contains(&local.width)
            && local.height == local.width
            && local.x as u32 + local.width <= bounds.width
            && local.y as u32 + local.height <= bounds.height
            && bounds.x.checked_add_unsigned(bounds.width).is_some()
            && bounds.y.checked_add_unsigned(bounds.height).is_some(),
        "The webcam is outside the recording area"
    );
    Ok(Region {
        x: bounds.x + local.x,
        y: bounds.y + local.y,
        ..local
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Grip {
    center: Pos2,
    scale: f32,
    direction: Vec2,
}

impl Grip {
    fn contains(self, local: Pos2) -> bool {
        Rect::from_center_size(self.center, Vec2::splat(16. * self.scale)).contains(local)
    }
}

#[derive(Debug)]
enum Event {
    Enter,
    Leave,
    Press(Pos2),
    Move(Pos2),
    Release(Pos2),
    LostCapture,
    Wheel(f32),
    Zoom {
        distance: u32,
        begin: bool,
        end: bool,
    },
}

struct Controls {
    size: Dimensions,
    scale: f32,
    rect: Rect,
    drag: Option<Gesture>,
    pinch: Option<(Rect, u32)>,
    hovering: bool,
    left: Option<Instant>,
}

impl Controls {
    fn new(bounds: Region, frame: Region, scale: f32) -> Self {
        Self {
            size: (bounds.width, bounds.height),
            scale,
            rect: Rect::from_min_size(
                pos2(frame.x as f32, frame.y as f32),
                Vec2::splat(frame.width as f32),
            ),
            drag: None,
            pinch: None,
            hovering: false,
            left: None,
        }
    }

    fn frame(&self) -> Region {
        Region {
            x: self.rect.left() as i32,
            y: self.rect.top() as i32,
            width: self.rect.width() as u32,
            height: self.rect.height() as u32,
        }
    }

    fn grip(&self, now: Instant) -> Option<Grip> {
        let recent = self
            .left
            .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(1500));
        if self.rect.width() < 48. * self.scale
            || (!self.hovering && self.drag.is_none() && !recent)
        {
            return None;
        }
        let dir = self
            .drag
            .as_ref()
            .and_then(|d| d.resize)
            .unwrap_or_else(|| direction(self.rect, self.size));
        Some(Grip {
            center: (self.rect.size() * 0.5 + dir * self.rect.size() * 0.31).to_pos2(),
            scale: self.scale,
            direction: dir,
        })
    }

    fn motion(&mut self, pos: Pos2) {
        if let Some(drag) = &mut self.drag {
            drag.update(pos, self.size, self.scale);
            self.rect = drag.current;
        }
    }

    fn finish(&mut self, prefs: &mut Prefs, now: Instant) {
        if let Some(drag) = self.drag.take() {
            self.rect = save(
                prefs,
                self.rect,
                self.size,
                self.scale,
                drag.resize.is_some(),
            );
            if !self.hovering {
                self.left = Some(now);
            }
        }
    }

    fn handle(&mut self, event: Event, prefs: &mut Prefs, now: Instant) {
        match event {
            Event::Enter => self.hovering = true,
            Event::Leave => {
                self.hovering = false;
                self.left = Some(now);
            }
            Event::Press(pos) => {
                self.hovering = true;
                let dir = self
                    .grip(now)
                    .filter(|grip| grip.contains((pos - self.rect.min).to_pos2()))
                    .map(|g| g.direction);
                self.drag = Some(Gesture::new(self.rect, pos, dir));
            }
            Event::Move(pos) => self.motion(pos),
            Event::Release(pos) => {
                self.motion(pos);
                self.finish(prefs, now);
            }
            Event::LostCapture => self.finish(prefs, now),
            Event::Wheel(steps) if steps.is_finite() && self.drag.is_none() => {
                let side = size_pixels(self.rect.width() + 8. * steps * self.scale, self.scale);
                let rect = centered(self.rect.center(), side, self.size);
                self.rect = save(prefs, rect, self.size, self.scale, true);
            }
            Event::Wheel(_) => {}
            Event::Zoom {
                distance,
                begin,
                end,
            } => {
                if begin {
                    self.drag = None;
                    self.pinch = (distance > 0).then_some((self.rect, distance));
                }
                if distance != 0
                    && let Some((start, initial)) = self.pinch
                {
                    let side =
                        size_pixels(start.width() * distance as f32 / initial as f32, self.scale);
                    self.rect = centered(start.center(), side, self.size);
                }
                if end && self.pinch.take().is_some() {
                    self.rect = save(prefs, self.rect, self.size, self.scale, true);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::adjusted_config;
    use winshot_recording::{Webcam, WebcamPosition as Position};

    const BOUNDS: Region = Region {
        x: -1750,
        y: -460,
        width: 1600,
        height: 900,
    };

    fn corner(position: Position, size: u32) -> Region {
        Webcam {
            position,
            size,
            ..Webcam::default()
        }
        .frame(BOUNDS.width, BOUNDS.height)
    }

    fn settings() -> Prefs {
        let mut prefs = Prefs::default();
        prefs.set("recordWebcam", true);
        prefs.set("webcamSizePoints", 120);
        prefs
    }

    fn restored(prefs: &Prefs, scale: f32) -> Region {
        adjusted_config(prefs, false, scale)
            .webcam
            .unwrap()
            .frame(BOUNDS.width, BOUNDS.height)
    }

    #[test]
    fn waiting_pause_and_shutdown_never_show_a_stale_image() {
        let mut picture = Picture::default();
        let frame = corner(Position::TopLeft, 120);
        let moved = corner(Position::TopRight, 120);
        let sample = || {
            Some(WebcamPreviewFrame {
                side: 2,
                rgba: vec![220; 16],
            })
        };
        assert!(matches!(
            picture.refresh(false, None, frame, None),
            Refresh::Wait
        ));
        assert!(matches!(
            picture.refresh(false, sample(), frame, None),
            Refresh::Draw(_)
        ));
        assert!(matches!(
            picture.refresh(false, None, frame, None),
            Refresh::Wait
        ));
        assert!(matches!(
            picture.refresh(false, None, moved, None),
            Refresh::Draw(_)
        ));
        assert!(matches!(
            picture.refresh(true, sample(), moved, None),
            Refresh::Hide
        ));
        assert!(picture.image.is_none() && picture.drawn.is_none());
        assert!(matches!(
            picture.refresh(false, None, moved, None),
            Refresh::Wait
        ));
    }

    #[test]
    fn physical_bounds_reject_overflow_and_out_of_area_pixels() {
        let frame = corner(Position::TopLeft, 120);
        let screen = global(BOUNDS, frame).unwrap();
        assert_eq!((screen.x, screen.y), (-1738, -448));
        for bad in [
            Region { x: -1, ..frame },
            Region {
                x: i32::MAX,
                ..frame
            },
            Region { y: 781, ..frame },
            Region { width: 1, ..frame },
            Region {
                height: 119,
                ..frame
            },
        ] {
            assert!(global(BOUNDS, bad).is_err());
        }
        assert!(
            global(
                Region {
                    x: i32::MAX,
                    ..BOUNDS
                },
                frame
            )
            .is_err()
        );
    }

    #[test]
    fn dragging_snaps_only_on_release_and_persists_free_motion() {
        let mut prefs = settings();
        let now = Instant::now();
        let mut ui = Controls::new(BOUNDS, corner(Position::BottomRight, 180), 1.5);
        assert!(ui.grip(now).is_none());
        ui.handle(Event::Press(ui.rect.center()), &mut prefs, now);
        ui.handle(Event::Move(pos2(120., 110.)), &mut prefs, now);
        assert_eq!((ui.frame().x, ui.frame().y), (30, 20));
        ui.handle(Event::Release(pos2(120., 110.)), &mut prefs, now);
        assert_eq!(ui.frame(), corner(Position::TopLeft, 180));
        assert_eq!(restored(&prefs, 1.5), ui.frame());
        prefs.set("webcamSnapToCorners", false);
        ui.handle(Event::Press(ui.rect.center()), &mut prefs, now);
        ui.handle(Event::Move(pos2(120., 110.)), &mut prefs, now);
        ui.handle(Event::Leave, &mut prefs, now);
        ui.handle(Event::LostCapture, &mut prefs, now);
        assert_eq!((ui.frame().x, ui.frame().y), (30, 20));
        assert_eq!(restored(&prefs, 1.5), ui.frame());
        assert!(ui.grip(now).is_some());
        assert!(ui.grip(now + Duration::from_millis(1501)).is_none());
        let saved = ui.frame();
        ui.handle(Event::Move(pos2(-5000., -5000.)), &mut prefs, now);
        assert_eq!(ui.frame(), saved);
    }

    #[test]
    fn each_handle_resizes_towards_the_recording_interior() {
        let now = Instant::now();
        for position in [
            Position::TopLeft,
            Position::TopRight,
            Position::BottomLeft,
            Position::BottomRight,
        ] {
            let mut prefs = settings();
            let mut ui = Controls::new(BOUNDS, corner(position, 150), 1.25);
            ui.handle(Event::Enter, &mut prefs, now);
            let grip = ui.grip(now).unwrap();
            let start = ui.rect.min + grip.center.to_vec2();
            ui.handle(Event::Press(start), &mut prefs, now);
            ui.handle(
                Event::Release(start + grip.direction * 50.),
                &mut prefs,
                now,
            );
            assert_eq!(ui.frame(), corner(position, 200));
            assert_eq!(restored(&prefs, 1.25), ui.frame());
        }
    }

    #[test]
    fn wheel_and_pinch_use_logical_points_and_clip_to_small_recordings() {
        let now = Instant::now();
        let mut prefs = settings();
        let mut ui = Controls::new(BOUNDS, corner(Position::TopLeft, 240), 2.);
        ui.handle(Event::Wheel(1.), &mut prefs, now);
        assert_eq!(ui.frame().width, 256);
        assert_eq!(prefs.int("webcamSizePoints", 0), 128);
        ui.handle(
            Event::Zoom {
                distance: 100,
                begin: true,
                end: false,
            },
            &mut prefs,
            now,
        );
        ui.handle(
            Event::Zoom {
                distance: 150,
                begin: false,
                end: true,
            },
            &mut prefs,
            now,
        );
        assert_eq!(ui.frame().width, 384);
        assert_eq!(restored(&prefs, 2.), ui.frame());
        for width in [2, 20, 120, 300] {
            let bounds = Region { width, ..BOUNDS };
            let frame = Webcam::default().frame(width, bounds.height);
            let mut narrow = Controls::new(bounds, frame, 2.);
            narrow.handle(Event::Wheel(2500.), &mut prefs, now);
            assert!(global(bounds, narrow.frame()).is_ok());
        }
    }
}
