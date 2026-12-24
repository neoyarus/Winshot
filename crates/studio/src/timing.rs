//! Cuts, speed changes and freeze frames turn the recording into an output timeline.

use crate::model::{MAX_HOLD, MAX_SPEED, MIN_HOLD, MIN_SPEED, Project};

/// A run of output time that plays one stretch of the recording at a constant rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub out_start: f64,
    pub out_end: f64,
    pub src_start: f64,
    /// Recording seconds per output second. Zero holds one frame.
    pub factor: f64,
}

impl Piece {
    pub fn src_end(&self) -> f64 {
        self.src_start + (self.out_end - self.out_start) * self.factor
    }
}

/// Maps between output time and recording time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TimeMap {
    pub pieces: Vec<Piece>,
}

/// The parts of the trimmed recording that no cut covers.
pub fn kept_ranges(project: &Project) -> Vec<(f64, f64)> {
    let (start, end) = (project.trim_start, project.trim_end);
    let mut cuts: Vec<_> = project
        .cuts
        .iter()
        .map(|c| (c.start_time.max(start), c.end_time.min(end)))
        .filter(|c| c.1 > c.0)
        .collect();
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut kept = vec![];
    let mut cursor = start;
    for (from, to) in cuts {
        if from > cursor {
            kept.push((cursor, from));
        }
        cursor = cursor.max(to);
    }
    if cursor < end {
        kept.push((cursor, end));
    }
    kept
}

impl TimeMap {
    pub fn new(project: &Project) -> Self {
        let mut speeds: Vec<_> = project
            .speeds
            .iter()
            .filter(|s| s.end_time > s.start_time)
            .collect();
        speeds.sort_by(|a, b| a.start_time.total_cmp(&b.start_time));
        let mut pieces = vec![];
        let mut clock = 0.0;
        for (start, end) in kept_ranges(project) {
            let mut bounds = vec![start, end];
            for speed in &speeds {
                bounds.extend([speed.start_time, speed.end_time]);
            }
            bounds.extend(project.freezes.iter().map(|f| f.at_time));
            bounds.retain(|t| (start..=end).contains(t));
            bounds.sort_by(f64::total_cmp);
            bounds.dedup();
            for pair in bounds.windows(2) {
                let (left, right) = (pair[0], pair[1]);
                for freeze in project.freezes.iter().filter(|f| f.at_time == left) {
                    let hold = freeze.hold_duration.clamp(MIN_HOLD, MAX_HOLD);
                    pieces.push(Piece {
                        out_start: clock,
                        out_end: clock + hold,
                        src_start: left,
                        factor: 0.0,
                    });
                    clock += hold;
                }
                let factor = speeds
                    .iter()
                    .rev()
                    .find(|s| s.start_time <= left && s.end_time >= right)
                    .map_or(1.0, |s| s.speed_factor.clamp(MIN_SPEED, MAX_SPEED));
                let length = (right - left) / factor;
                pieces.push(Piece {
                    out_start: clock,
                    out_end: clock + length,
                    src_start: left,
                    factor,
                });
                clock += length;
            }
        }
        Self { pieces }
    }

    pub fn duration(&self) -> f64 {
        self.pieces.last().map_or(0.0, |p| p.out_end)
    }

    pub fn index_at(&self, out: f64) -> usize {
        if !out.is_finite() {
            return 0;
        }
        self.pieces
            .partition_point(|p| p.out_end <= out)
            .min(self.pieces.len().saturating_sub(1))
    }

    /// The recording time shown at an output time.
    pub fn source(&self, out: f64) -> f64 {
        let Some(piece) = self.pieces.get(self.index_at(out)) else {
            return out;
        };
        if !out.is_finite() {
            return piece.src_start;
        }
        piece.src_start
            + (out.clamp(piece.out_start, piece.out_end) - piece.out_start) * piece.factor
    }

    /// The first output time that shows `source`, or the next kept moment if it was cut.
    pub fn output(&self, source: f64) -> f64 {
        let Some(first) = self.pieces.first() else {
            return source;
        };
        if !source.is_finite() {
            return first.out_start;
        }
        for piece in &self.pieces {
            if source <= piece.src_start {
                return piece.out_start;
            }
            if piece.factor > 0.0 && source <= piece.src_end() {
                return piece.out_start + (source - piece.src_start) / piece.factor;
            }
        }
        self.duration()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Cut, Freeze, Look, Speed};

    fn project() -> Project {
        Project::new(10.0, Look::default())
    }

    #[test]
    fn overlapping_cuts_merge_and_respect_the_trim() {
        let mut p = project();
        (p.trim_start, p.trim_end) = (1.0, 9.0);
        for (start_time, end_time) in [(4.0, 6.0), (0.0, 2.0), (5.0, 7.0)] {
            p.cuts.push(Cut {
                start_time,
                end_time,
                ..Default::default()
            });
        }
        assert_eq!(kept_ranges(&p), vec![(2.0, 4.0), (7.0, 9.0)]);
        let map = TimeMap::new(&p);
        assert_eq!(map.duration(), 4.0);
        assert_eq!(map.source(1.0), 3.0);
        assert_eq!(map.source(2.0), 7.0);
        assert_eq!(
            map.output(5.0),
            2.0,
            "a cut moment maps to where playback resumes"
        );
    }

    #[test]
    fn speed_and_freeze_change_the_output_length() {
        let mut p = project();
        p.speeds.push(Speed {
            start_time: 2.0,
            end_time: 6.0,
            speed_factor: 2.0,
            ..Default::default()
        });
        p.freezes.push(Freeze {
            at_time: 4.0,
            hold_duration: 1.5,
            ..Default::default()
        });
        let map = TimeMap::new(&p);
        assert!((map.duration() - (10.0 - 4.0 + 2.0 + 1.5)).abs() < 1e-9);
        assert_eq!(map.source(3.0), 4.0);
        assert_eq!(map.source(4.4), 4.0, "the freeze holds its frame");
        assert!((map.source(5.0) - 5.0).abs() < 1e-9);
        for t in [0.5, 2.5, 4.0, 5.5, 8.0] {
            assert!((map.source(map.output(t)) - t).abs() < 1e-9);
        }
    }

    #[test]
    fn everything_cut_leaves_an_empty_timeline() {
        let mut p = project();
        p.cuts.push(Cut {
            start_time: 0.0,
            end_time: 10.0,
            ..Default::default()
        });
        assert_eq!(TimeMap::new(&p).duration(), 0.0);
        assert_eq!(TimeMap::new(&p).source(2.5), 2.5);
        assert_eq!(TimeMap::new(&p).output(2.5), 2.5);
    }

    #[test]
    fn invalid_times_resolve_to_the_first_kept_frame() {
        let mut p = project();
        p.trim_start = 1.5;
        p.cuts.push(Cut {
            start_time: 4.,
            end_time: 5.,
            ..Default::default()
        });
        let map = TimeMap::new(&p);
        for value in [f64::NAN, f64::NEG_INFINITY, f64::INFINITY] {
            assert_eq!(map.source(value), 1.5);
            assert_eq!(map.output(value), 0.);
        }
    }
}
