//! Winshot and WPF camera placements use top-left normalized coordinates
//! and seconds on a timeline that already excludes pauses.

use super::{Point, Rect, mix, read_bounded};
use serde::de::{Deserializer, SeqAccess, Visitor};
use std::{collections::BTreeMap, fmt, path::Path, sync::Arc};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_SAMPLES: usize = 50_000;
const INTERPOLATION_GAP: f64 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placement {
    time: f64,
    pub center: Point,
    /// Fraction of the shorter dimension of the uncropped recording.
    pub size: f64,
}

impl Placement {
    fn parse(value: &serde_json::Value) -> Option<Self> {
        let number = |key: &str| value.get(key)?.as_f64().filter(|n| n.is_finite());
        let (time, size) = (number("t")?, number("s")?);
        if time < 0.0 || size <= 0.0 {
            return None;
        }
        Some(Self {
            time: time.abs(), // Canonicalize negative zero for deduplication.
            center: Point::new(number("x")?.clamp(0., 1.), number("y")?.clamp(0., 1.)),
            size: size.clamp(0.01, 1.),
        })
    }
}

/// Immutable and shared between preview and export. A track is never empty.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CameraTrack(Arc<[Placement]>);

struct Samples;

impl<'de> Visitor<'de> for Samples {
    type Value = Option<CameraTrack>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an array of camera placements")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        // Keep only the earliest 50,000 distinct times, even for unordered
        // input. Last valid entry wins at a repeated time, as in the recorder.
        let mut by_time = BTreeMap::new();
        while let Some(entry) = seq.next_element::<serde_json::Value>()? {
            if let Some(sample) = Placement::parse(&entry) {
                // For nonnegative finite doubles, bit order is time order.
                by_time.insert(sample.time.to_bits(), sample);
                if by_time.len() > MAX_SAMPLES {
                    by_time.pop_last();
                }
            }
        }
        Ok((!by_time.is_empty()).then(|| CameraTrack(by_time.into_values().collect())))
    }
}

impl CameraTrack {
    pub fn load(path: &Path, width: f64, height: f64) -> Option<Self> {
        if !width.is_finite() || !height.is_finite() || width < 1. || height < 1. {
            return None;
        }
        Self::decode(&read_bounded(path, MAX_BYTES)?)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() as u64 > MAX_BYTES {
            return None;
        }
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let mut reader = serde_json::Deserializer::from_slice(bytes);
        let track = (&mut reader).deserialize_seq(Samples).ok()?;
        reader.end().ok()?;
        track
    }

    pub fn first_frame(&self, width: f64, height: f64) -> Rect {
        let sample = self.0[0];
        let side = sample.size * width.min(height);
        let (w, h) = (side / width, side / height);
        Rect::new(sample.center.x - w / 2., sample.center.y - h / 2., w, h)
    }

    pub fn at(&self, time: f64) -> Placement {
        let samples = &self.0;
        if !time.is_finite() || time <= samples[0].time {
            return samples[0];
        }
        let next = samples.partition_point(|s| s.time <= time);
        let a = samples[next - 1];
        let Some(b) = samples.get(next) else { return a };
        let span = b.time - a.time;
        if span > INTERPOLATION_GAP {
            return a;
        }
        let fraction = (time - a.time) / span;
        Placement {
            time,
            center: mix(a.center, b.center, fraction),
            size: a.size + (b.size - a.size) * fraction,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_placement_salvages_valid_rows_and_holds_across_gaps() {
        let data = br#"[{"t":3,"x":0.2,"y":0.9,"s":4},7,null,{"t":-1,"x":0,"y":1,"s":1},
            {"t":1,"x":0.25,"y":0.4,"s":0.12},{"t":1,"x":-3,"y":0.5,"s":0.2},
            {"t":1.25,"x":1.5,"y":0.7,"s":0.4},{"t":0,"x":0,"y":0,"s":0},
            {"x":3,"y":3,"s":1},{"t":"0","x":0.1,"y":0.1,"s":1}]"#;
        let track = CameraTrack::decode(data).unwrap();
        assert_eq!(track.0.len(), 3);
        assert_eq!(track.at(0.).center, Point::new(0., 0.5));
        assert_eq!(track.at(f64::NAN), track.at(0.));
        let midway = track.at(1.125);
        assert_eq!(midway.center, Point::new(0.5, 0.6));
        assert!((midway.size - 0.3).abs() < 1e-9);
        assert_eq!(track.at(2.), track.0[1]);
        assert_eq!(track.at(3.).size, 1.);
        assert_eq!(track.at(4.), track.0[2]);
        assert_eq!(track.at(1.25).center, Point::new(1., 0.7));
        // A single malformed array must not be partially interpreted.
        for bad in [
            b"[]".as_slice(),
            b"{}",
            b"[7,null]",
            &data[..data.len() - 1],
            &[data.as_slice(), b"junk"].concat(),
        ] {
            assert!(CameraTrack::decode(bad).is_none());
        }
        assert_eq!(
            CameraTrack::decode(&[b"\xef\xbb\xbf".as_slice(), data].concat()),
            Some(track)
        );
    }

    #[test]
    fn camera_placement_cap_preserves_early_frames_and_late_corrections() {
        use std::fmt::Write;
        let mut data = String::from("[");
        for t in (0..MAX_SAMPLES + 4).rev() {
            write!(data, r#"{{"t":{t},"x":1,"y":0,"s":1}},"#).unwrap();
        }
        data.push_str(r#"{"t":-0.0,"x":0,"y":1,"s":0.001}]"#);
        let track = CameraTrack::decode(data.as_bytes()).unwrap();
        assert_eq!(track.0.len(), MAX_SAMPLES);
        assert_eq!(track.0.last().unwrap().time, (MAX_SAMPLES - 1) as f64);
        assert_eq!(track.at(0.).center, Point::new(0., 1.));
        assert_eq!(track.at(0.).size, 0.01);
    }
}
