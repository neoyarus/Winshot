//! The frame rate a recording was made with, stored in the file.
//!
//! Frames appear with the screen's refreshes, so their times look like a much higher rate. The other
//! editions of Winshot write and read the same text.

use anyhow::{Context, Result, ensure};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    ops::Range,
    path::Path,
};

const PREFIX: &str = "macshot; frame-duration=";
const USER_DATA: &[u8; 4] = b"udta";
const SOFTWARE: &[u8; 4] = b"\xa9swr";

/// A box of an MP4: its kind, where it starts and its content.
type Part = ([u8; 4], u64, Range<u64>);

fn boxes(file: &mut File, range: Range<u64>) -> Result<Vec<Part>> {
    let mut found = Vec::new();
    let mut at = range.start;
    while at + 8 <= range.end {
        let mut head = [0; 8];
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut head)?;
        let [a, b, c, d, kind @ ..] = head;
        let mut content = at + 8;
        let end = match u32::from_be_bytes([a, b, c, d]) {
            0 => range.end,
            1 => {
                file.read_exact(&mut head)?;
                content += 8;
                at.saturating_add(u64::from_be_bytes(head))
            }
            size => at + u64::from(size),
        };
        ensure!((content..=range.end).contains(&end), "a damaged MP4");
        found.push((kind, at, content..end));
        at = end;
    }
    Ok(found)
}

/// How long a frame lasts, as a fraction of a second.
pub fn read(path: &Path) -> Option<(u32, u32)> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let mut places = Vec::new();
    for (kind, _, content) in boxes(&mut file, 0..length).ok()? {
        match &kind {
            USER_DATA => places.push(content),
            b"moov" => {
                let inner = boxes(&mut file, content).ok()?.into_iter();
                places.extend(inner.filter(|b| &b.0 == USER_DATA).map(|b| b.2));
            }
            _ => {}
        }
    }
    places.into_iter().find_map(|place| {
        let items = boxes(&mut file, place).ok()?;
        items.into_iter().find_map(|(kind, _, content)| {
            if &kind != SOFTWARE || !(4..=100).contains(&(content.end - content.start)) {
                return None;
            }
            // The length of the text and its language come first.
            let mut text = vec![0; (content.end - content.start) as usize];
            file.seek(SeekFrom::Start(content.start)).ok()?;
            file.read_exact(&mut text).ok()?;
            let size = u16::from_be_bytes([text[0], text[1]]) as usize;
            let text = std::str::from_utf8(text.get(4..4 + size)?).ok()?;
            let (value, scale) = text.strip_prefix(PREFIX)?.split_once('/')?;
            let (value, scale) = (value.parse().ok()?, scale.parse().ok()?);
            (0.001..=1.0)
                .contains(&(f64::from(value) / f64::from(scale)))
                .then_some((value, scale))
        })
    })
}

/// Adds the length of a frame to a finished file.
pub fn write(path: &Path, (value, scale): (u32, u32)) -> Result<()> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let length = file.metadata()?.len();
    let (kind, start, _) = boxes(&mut file, 0..length)?.pop().context("an empty MP4")?;
    // Players look for the index of the fragments at the end.
    let (at, mut index) = (if &kind == b"mfra" { start } else { length }, Vec::new());
    file.seek(SeekFrom::Start(at))?;
    file.read_to_end(&mut index)?;
    let text = format!("{PREFIX}{value}/{scale}");
    let size = text.len() as u32;
    let mut tag = Vec::new();
    tag.extend((size + 20).to_be_bytes());
    tag.extend(USER_DATA);
    tag.extend((size + 12).to_be_bytes());
    tag.extend(SOFTWARE);
    tag.extend((size as u16).to_be_bytes());
    tag.extend([0, 0]);
    tag.extend(text.as_bytes());
    file.seek(SeekFrom::Start(at))?;
    file.write_all(&[tag, index].concat())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn make(kind: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let size = (content.len() as u32 + 8).to_be_bytes();
        [&size, kind.as_slice(), content].concat()
    }

    #[test]
    fn the_rate_is_kept_before_the_index_and_found_where_other_editions_put_it() {
        let dir = TempDir::new("cadence");
        let path = dir.file("a.mp4");
        let start = [make(b"ftyp", b"isom"), make(b"mdat", &[7; 50])].concat();
        for end in [make(b"mfra", &[1; 12]), make(b"moov", &[])] {
            let before = [start.clone(), end.clone()].concat();
            std::fs::write(&path, &before).unwrap();
            assert_eq!(read(&path), None);
            write(&path, (1001, 60000)).unwrap();
            assert_eq!(read(&path), Some((1001, 60000)));
            let after = std::fs::read(&path).unwrap();
            assert!(after.starts_with(&start));
            let has_index = &end[4..8] == b"mfra";
            assert_eq!(after.ends_with(&end), has_index);
        }
        // In the movie's own user data, as the first edition writes it.
        let text = b"macshot; frame-duration=1/60";
        let software = [&[0, text.len() as u8, 0, 0], text.as_slice()].concat();
        let movie = make(b"moov", &make(b"udta", &make(b"\xa9swr", &software)));
        std::fs::write(&path, [start.clone(), movie].concat()).unwrap();
        assert_eq!(read(&path), Some((1, 60)));
        // Nothing is added to a file that was cut off, and nothing is read from other files.
        for bytes in [&start[..40], b"", b"GIF89a, not a video at all"] {
            std::fs::write(&path, bytes).unwrap();
            assert!(read(&path).is_none() && write(&path, (1, 60)).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }
}
