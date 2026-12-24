//! Window animations in physical pixels, with macshot's curves and durations.
use crate::platform::desktop::Region;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// Fast, then settling. For windows that arrive.
    Out,
    /// Slow, then leaving.
    In,
    Smooth,
}

impl Curve {
    fn at(self, t: f32) -> f32 {
        let t = t.clamp(0., 1.);
        match self {
            Self::Out => 1. - (1. - t).powi(3),
            Self::In => t.powi(3),
            Self::Smooth => t * t * (3. - 2. * t),
        }
    }
}

/// Where a window is and how opaque.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub frame: Region,
    pub alpha: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Motion {
    from: Pose,
    pub to: Pose,
    start: Instant,
    seconds: f32,
    curve: Curve,
}

impl Motion {
    pub fn new(from: Pose, to: Pose, seconds: f32, curve: Curve) -> Self {
        Self {
            from,
            to,
            start: Instant::now(),
            seconds,
            curve,
        }
    }

    /// The pose at a time, and whether it is the last one.
    pub fn at(&self, now: Instant) -> (Pose, bool) {
        let t = now.saturating_duration_since(self.start).as_secs_f32() / self.seconds;
        if t >= 1. {
            return (self.to, true);
        }
        let k = self.curve.at(t);
        let mix = |a: f32, b: f32| a + (b - a) * k;
        let (a, b) = (self.from.frame, self.to.frame);
        let frame = Region::new(
            mix(a.x as f32, b.x as f32).round() as i32,
            mix(a.y as f32, b.y as f32).round() as i32,
            mix(a.w as f32, b.w as f32).round() as u32,
            mix(a.h as f32, b.h as f32).round() as u32,
        );
        let alpha = mix(self.from.alpha, self.to.alpha);
        (Pose { frame, alpha }, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn starts_and_ends_exactly() {
        let from = Pose {
            frame: Region::new(-300, 7, 240, 160),
            alpha: 0.,
        };
        let to = Pose {
            frame: Region::new(16, 9, 240, 160),
            alpha: 1.,
        };
        for curve in [Curve::Out, Curve::In, Curve::Smooth] {
            let motion = Motion::new(from, to, 0.4, curve);
            assert_eq!(motion.at(motion.start), (from, false));
            let end = motion.start + Duration::from_millis(400);
            assert_eq!(motion.at(end), (to, true));
        }
    }

    #[test]
    fn curves_lead_or_lag() {
        assert!(Curve::Out.at(0.5) > 0.8);
        assert!(Curve::In.at(0.5) < 0.2);
        assert_eq!(Curve::Smooth.at(0.5), 0.5);
        assert_eq!(Curve::In.at(9.), 1.);
    }
}
