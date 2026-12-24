//! 16-bit, 48 kHz PCM blocks stamped with host time.

use crate::clock::SECOND;
use std::collections::VecDeque;

pub const RATE: i64 = 48_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Pcm {
    pub start: i64,
    pub channels: usize,
    /// Interleaved.
    pub samples: Vec<i16>,
}

pub fn ticks(frames: i64) -> i64 {
    frames * SECOND / RATE
}

pub fn frames(ticks: i64) -> i64 {
    ticks * RATE / SECOND
}

impl Pcm {
    pub fn frames(&self) -> i64 {
        (self.samples.len() / self.channels.max(1)) as i64
    }

    pub fn end(&self) -> i64 {
        self.start + ticks(self.frames())
    }

    /// Keeps only what lies in `[from, to)`.
    pub fn clip(mut self, from: i64, to: i64) -> Option<Self> {
        if from >= to || self.start >= to || self.end() <= from {
            return None;
        }
        if self.end() > to {
            let keep = frames(to - self.start).max(0) as usize;
            self.samples.truncate(keep * self.channels);
        }
        if self.start < from {
            // Round up so nothing before the boundary is kept.
            let skip = ((from - self.start) * RATE + SECOND - 1) / SECOND;
            let skip = skip.min(self.frames());
            self.samples.drain(..skip as usize * self.channels);
            self.start += ticks(skip);
        }
        (!self.samples.is_empty()).then_some(self)
    }
}

/// Sound that arrives before the first video frame. Holds at most five seconds.
#[derive(Default)]
pub struct Preroll {
    blocks: VecDeque<Pcm>,
}

impl Preroll {
    pub fn push(&mut self, pcm: Pcm) {
        let end = pcm.end();
        self.blocks.push_back(pcm);
        while self
            .blocks
            .front()
            .is_some_and(|first| end - first.start > 5 * SECOND)
        {
            self.blocks.pop_front();
        }
    }

    pub fn take(&mut self) -> VecDeque<Pcm> {
        std::mem::take(&mut self.blocks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(start: i64, count: usize) -> Pcm {
        Pcm {
            start,
            channels: 2,
            samples: (0..count * 2).map(|i| (i / 2) as i16).collect(),
        }
    }

    #[test]
    fn clips_both_ends() {
        // 480 frames are 10 ms.
        let clipped = block(0, 480).clip(25_000, 75_000).unwrap();
        assert_eq!(clipped.start, 25_000);
        assert_eq!(clipped.frames(), 240);
        assert_eq!(clipped.samples[0], 120);
        assert_eq!(block(0, 480).clip(0, 100_000).unwrap(), block(0, 480));
        assert_eq!(block(0, 480).clip(100_000, 200_000), None);
        assert_eq!(block(100_000, 480).clip(0, 100_000), None);
        assert_eq!(block(0, 480).clip(50_000, 50_000), None);
    }

    #[test]
    fn preroll_is_bounded() {
        let mut preroll = Preroll::default();
        for i in 0..2000 {
            preroll.push(block(i * 100_000, 480));
        }
        let kept = preroll.take();
        assert!(kept.len() <= 500);
        assert_eq!(kept.back().unwrap().start, 1999 * 100_000);
    }
}
