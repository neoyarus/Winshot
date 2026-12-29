//! Windows moves the pointer at the last moment before a refresh, but a window needs its frame done
//! earlier. What is dragged stays with the pointer only if it is drawn where the pointer will be.
use super::desktop;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Long enough for four reports of a mouse that sends 125 per second.
const WINDOW: Duration = Duration::from_millis(24);

/// Follows the mouse while it exists.
pub struct Motion(Arc<Mutex<Track>>);
#[derive(Default)]
struct Track(VecDeque<(Instant, (i32, i32))>);

impl Motion {
    pub fn new() -> Self {
        let track = Arc::new(Mutex::new(Track::default()));
        let shared = Arc::downgrade(&track);
        // Windows merges the moves that a window has not asked for yet, and they are needed one
        // by one.
        std::thread::spawn(move || {
            while let Some(track) = shared.upgrade() {
                track.lock().unwrap().add(Instant::now(), desktop::cursor());
                drop(track);
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        Self(track)
    }
    /// Whether it has moved lately.
    pub fn moving(&self) -> bool {
        self.0.lock().unwrap().0.len() > 1
    }
    /// Where the pointer is, and where it will probably be at a later time.
    pub fn at(&self, time: Instant) -> [(i32, i32); 2] {
        let (now, here) = (Instant::now(), desktop::cursor());
        let mut track = self.0.lock().unwrap();
        track.add(now, here);
        [here, track.at(now, time)]
    }
}

impl Track {
    fn add(&mut self, now: Instant, at: (i32, i32)) {
        if self.0.back().is_none_or(|(_, last)| *last != at) {
            self.0.push_back((now, at));
        }
        while (self.0.front()).is_some_and(|(at, _)| self.0.len() > 1 && now - *at > WINDOW) {
            self.0.pop_front();
        }
    }
    fn at(&self, now: Instant, time: Instant) -> (i32, i32) {
        let last = self.0.back().unwrap().1;
        let points: Vec<_> = (self.0.iter())
            .map(|&(at, (x, y))| (-(now - at).as_secs_f64(), [f64::from(x), f64::from(y)]))
            .collect();
        let ahead = time.saturating_duration_since(now).as_secs_f64();
        let [x, y] = distance(&points, ahead).map(|d| d.round() as i32);
        (last.0 + x, last.1 + y)
    }
}

/// How far the pointer will have moved from its last position after `ahead` seconds. The times of
/// the points are relative to now.
fn distance(points: &[(f64, [f64; 2])], ahead: f64) -> [f64; 2] {
    if points.len() < 3 {
        return [0.; 2];
    }
    let mut pauses: Vec<_> = points.windows(2).map(|p| p[1].0 - p[0].0).collect();
    pauses.sort_by(f64::total_cmp);
    let pause = pauses[pauses.len() / 2];
    let last = points[points.len() - 1].0;
    if -last > (2.5 * pause).max(0.006) {
        // It has stopped.
        return [0.; 2];
    }
    // The pointer itself only moves with each report, so it is half a pause late on average.
    let ahead = (ahead - last - pause / 2.).clamp(0., 0.04);
    let middle = points.len() / 2;
    let (before, after) = (&points[..=middle], &points[middle..]);
    let speeds = [0, 1].map(|axis| speed(points, axis));
    // Small movements are aimed, and guessing would make them tremble.
    let trust = ((speeds[0].hypot(speeds[1]) - 60.) / 120.).clamp(0., 1.);
    [0, 1].map(|axis| {
        let (early, late) = (speed(before, axis), speed(after, axis));
        if early * late <= 0. {
            return 0.;
        }
        let change = (late - early) / (middle_time(after) - middle_time(before));
        if change * speeds[axis] >= 0. {
            return trust * speeds[axis] * ahead;
        }
        // It is slowing down and will not go back.
        let now = late - change * middle_time(after);
        if now * late <= 0. {
            return 0.;
        }
        let time = ahead.min(-now / change);
        trust * (now * time + change * time * time / 2.)
    })
}
fn middle_time(points: &[(f64, [f64; 2])]) -> f64 {
    points.iter().map(|(time, _)| time).sum::<f64>() / points.len() as f64
}
/// The slope of the line that fits best, in pixels per second.
fn speed(points: &[(f64, [f64; 2])], axis: usize) -> f64 {
    let middle = middle_time(points);
    let place = points.iter().map(|(_, at)| at[axis]).sum::<f64>() / points.len() as f64;
    let parts = points.iter().map(|(time, at)| {
        let time = time - middle;
        (time * (at[axis] - place), time * time)
    });
    let (a, b) = parts.fold((0., 0.), |sum, part| (sum.0 + part.0, sum.1 + part.1));
    if b > 0. { a / b } else { 0. }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Follows a mouse with this many reports per second for 60 ms and guesses 20 ms ahead.
    fn follow(rate: f64, path: impl Fn(f64) -> f64) -> (f64, f64) {
        let (zero, end, ahead) = (Instant::now(), 0.06, 0.02);
        let report = |time: f64| path((time * rate).floor() / rate).round() as i32;
        let mut track = Track::default();
        for i in 0..=60 {
            let time = f64::from(i) / 1000.;
            track.add(zero + Duration::from_secs_f64(time), (report(time), 500));
        }
        let [now, then] = [end, end + ahead].map(|time| zero + Duration::from_secs_f64(time));
        let (x, y) = track.at(now, then);
        assert_eq!(y, 500);
        (f64::from(x), f64::from(report(end + ahead)))
    }

    #[test]
    fn a_steady_movement_goes_on() {
        for speed in [400., 1500., -3000.] {
            for rate in [125., 500., 1000.] {
                let (guess, real) = follow(rate, |time| 900. + speed * time);
                let report: f64 = speed / rate;
                assert!(
                    (guess - real).abs() <= report.abs() * 0.75 + 2.,
                    "{speed} px/s at {rate} Hz: {guess} instead of {real}"
                );
            }
        }
    }
    #[test]
    fn a_pointer_that_stops_turns_or_is_aimed_is_left_alone() {
        // It stood still for the last 12 ms.
        let (guess, real) = follow(1000., |time| 2000. * time.min(0.048));
        assert_eq!(guess, real);
        // It turned back 12 ms ago.
        let turned = |time: f64| 2000. * (0.048 - (time - 0.048).abs());
        assert_eq!(follow(1000., turned).0, turned(0.06).round());
        // One pixel every 25 ms.
        let (guess, _) = follow(1000., |time| 40. * time);
        assert!((guess - 2.).abs() <= 1.);
    }
    #[test]
    fn braking_ends_where_the_movement_does() {
        // From 2000 px/s to rest within 60 ms, 10 ms of which are left.
        let path = |time: f64| {
            let time = time.clamp(0.01, 0.07) - 0.01;
            2000. * time - 2000. / 0.06 * time * time / 2.
        };
        let (guess, real) = follow(1000., path);
        assert!((guess - real).abs() <= 3., "{guess} instead of {real}");
    }
}
