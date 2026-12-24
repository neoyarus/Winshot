//! Host time and the recording's own timeline, both in 100 ns ticks.

use std::sync::{Mutex, MutexGuard, OnceLock};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

pub const SECOND: i64 = 10_000_000;

/// The clock that Windows Graphics Capture and WASAPI stamp their data with.
pub fn now() -> i64 {
    static FREQUENCY: OnceLock<i64> = OnceLock::new();
    let frequency = *FREQUENCY.get_or_init(|| {
        let mut value = 0;
        // Cannot fail on any supported Windows version.
        let _ = unsafe { QueryPerformanceFrequency(&mut value) };
        value.max(1)
    });
    let mut counter = 0;
    let _ = unsafe { QueryPerformanceCounter(&mut counter) };
    (i128::from(counter) * i128::from(SECOND) / i128::from(frequency)) as i64
}

/// Maps host time to media time. It starts at the first video frame, and paused time does not exist in it.
#[derive(Clone, Debug, Default)]
pub struct Timeline {
    origin: Option<i64>,
    paused_total: i64,
    paused_at: Option<i64>,
    resumed_at: i64,
    stopped_at: Option<i64>,
}

impl Timeline {
    pub fn origin(&self) -> Option<i64> {
        self.origin
    }

    /// Fixes media time zero, but not before the last resume. Only the first call counts.
    pub fn begin(&mut self, host: i64) {
        self.origin.get_or_insert(host.max(self.resumed_at));
    }

    pub fn pause(&mut self, host: i64) {
        if self.stopped_at.is_none() {
            self.paused_at.get_or_insert(host);
        }
    }

    pub fn resume(&mut self, host: i64) {
        if self.stopped_at.is_some() {
            return;
        }
        if let Some(paused) = self.paused_at.take() {
            let host = host.max(paused);
            if self.origin.is_some() {
                self.paused_total += host - paused;
            }
            self.resumed_at = host;
        }
    }

    pub fn stop(&mut self, host: i64) {
        self.stopped_at
            .get_or_insert(self.paused_at.map_or(host, |paused| paused.min(host)));
    }

    pub fn is_running(&self) -> bool {
        self.paused_at.is_none() && self.stopped_at.is_none()
    }

    /// The part of host time that is being recorded right now: `[start, end)`.
    pub fn window(&self) -> (i64, i64) {
        let start = self.origin.unwrap_or(i64::MAX).max(self.resumed_at);
        let end = self
            .stopped_at
            .unwrap_or(i64::MAX)
            .min(self.paused_at.unwrap_or(i64::MAX));
        (start, end)
    }

    /// `None` before the first frame, during a pause and after the stop.
    pub fn media(&self, host: i64) -> Option<i64> {
        let (start, end) = self.window();
        (host >= start && host < end).then(|| self.unchecked(host))
    }

    /// Host time inside [`Self::window`] as media time, without the check.
    pub fn unchecked(&self, host: i64) -> i64 {
        host - self.origin.unwrap_or(host) - self.paused_total
    }

    /// Length of the movie at a host time.
    pub fn duration(&self, host: i64) -> i64 {
        if self.origin.is_none() {
            return 0;
        }
        self.unchecked(host.min(self.window().1)).max(0)
    }
}

/// Locks shared state even if another thread panicked while holding it.
pub fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|e| e.into_inner())
}

/// Limits frames to a rate without drifting when they arrive slightly early or late.
#[derive(Debug)]
pub struct Pacer {
    interval: i64,
    next: i64,
}

impl Pacer {
    pub fn new(fps: u32) -> Self {
        Self {
            interval: SECOND / i64::from(fps.max(1)),
            next: i64::MIN / 2,
        }
    }

    pub fn is_due(&self, time: i64) -> bool {
        self.wait(time) == 0
    }

    /// Ticks until the next frame is due.
    pub fn wait(&self, time: i64) -> i64 {
        (self.next - time - self.interval / 20).max(0)
    }

    pub fn mark(&mut self, time: i64) {
        self.next = (self.next + self.interval).max(time + self.interval * 19 / 20);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_are_removed() {
        let mut time = Timeline::default();
        assert_eq!(time.media(5), None);
        time.begin(100);
        time.begin(500);
        assert_eq!(time.media(99), None);
        assert_eq!(time.media(150), Some(50));
        time.pause(200);
        time.pause(250);
        assert_eq!(time.media(199), Some(99));
        assert_eq!(time.media(200), None);
        assert_eq!(time.duration(900), 100);
        time.resume(300);
        assert_eq!(time.media(299), None);
        assert_eq!(time.media(300), Some(100));
        time.stop(400);
        assert_eq!(time.media(400), None);
        assert_eq!(time.duration(1000), 200);
    }

    #[test]
    fn pause_before_first_frame_costs_nothing() {
        let mut time = Timeline::default();
        time.pause(10);
        time.resume(50);
        time.begin(60);
        assert_eq!(time.media(70), Some(10));
    }

    #[test]
    fn stop_while_paused_ends_at_the_pause() {
        let mut time = Timeline::default();
        time.begin(0);
        time.pause(100);
        time.stop(900);
        time.resume(950);
        assert_eq!(time.duration(1000), 100);
        assert!(!time.is_running());
    }

    #[test]
    fn pacer_holds_the_average_rate() {
        let mut pacer = Pacer::new(30);
        let mut frames = 0;
        // A 144 Hz screen for ten seconds.
        for i in 0..1440 {
            let time = i * SECOND / 144;
            if pacer.is_due(time) {
                pacer.mark(time);
                frames += 1;
            }
        }
        assert!((285..=301).contains(&frames), "{frames}");
    }
}
