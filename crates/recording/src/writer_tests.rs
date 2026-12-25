use crate::{
    clock::SECOND,
    config::Quality,
    convert_to_gif,
    gpu::Gpu,
    media::FrameReader,
    mix_audio,
    pcm::Pcm,
    testing::{TempDir, bars, tone},
    video_info,
    writer::{Mp4Writer, Options, Track},
};
use std::{path::Path, time::Duration};
use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::*};

fn options(width: u32, height: u32) -> Options {
    Options {
        width,
        height,
        fps: 30,
        quality: Quality::High,
        bitrate: 4_000_000,
        hardware: false,
        microphone: false,
        system: false,
    }
}

fn close(actual: Duration, expected: f64) {
    let difference = (actual.as_secs_f64() - expected).abs();
    assert!(difference < 0.08, "{actual:?}, expected {expected}");
}

/// Reads the frame shown at `time` and compares its colours with the test pattern.
fn assert_pattern(path: &Path, time: i64, step: usize) {
    let mut reader = FrameReader::open(path).unwrap();
    let mut shown = reader.next().unwrap().unwrap();
    while let Some(next) = reader.next().unwrap().filter(|next| next.0 <= time) {
        shown = next;
    }
    let picture = reader.picture(&shown.1).unwrap();
    let expected = bars(picture.width, picture.height, step);
    let error: u64 = picture
        .data
        .iter()
        .zip(&expected)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    let average = error as f64 / expected.len() as f64;
    assert!(average < 6.0, "frame at {time} differs by {average}");
}

#[test]
fn encodes_video_with_both_audio_tracks_and_mixes_them() {
    let dir = TempDir::new("av");
    let path = dir.file("take.mp4");
    // A size whose coded height differs from its visible height.
    let (w, h) = (322, 182);
    let mut options = options(w, h);
    options.microphone = true;
    options.system = true;
    let mut writer = Mp4Writer::new(&path, &options, None).unwrap();
    for i in 0..60 {
        let time = i * SECOND / 30;
        let frame = bars(w as usize, h as usize, i as usize / 20);
        writer.push_bgra(&frame, w as usize * 4, time).unwrap();
        for part in 0..3 {
            let start = time + part * SECOND / 90;
            // The system goes quiet for the second second, as loopback does.
            if i < 30 {
                writer
                    .push_audio(Track::System, tone(start, SECOND / 90, 2))
                    .unwrap();
            }
            writer
                .push_audio(Track::Microphone, tone(start, SECOND / 90, 1))
                .unwrap();
        }
        writer.fill_audio(time, SECOND / 2).unwrap();
    }
    assert_eq!(writer.finish(2 * SECOND).unwrap(), 60);

    let info = video_info(&path).unwrap();
    assert_eq!((info.width, info.height, info.audio_tracks), (w, h, 2));
    assert_eq!(crate::cadence::read(&path), Some((1, 30)));
    assert!(mix_audio(&path, &path, &[1., 1.]).is_err());
    assert!(convert_to_gif(&path, &path, 15, 1., |_| true).is_err());
    assert_eq!(video_info(&path).unwrap().audio_tracks, 2);
    close(info.duration, 2.0);
    assert_pattern(&path, SECOND / 2, 0);
    assert_pattern(&path, SECOND * 19 / 10, 2);

    let mixed = dir.file("mixed.mp4");
    let existing = dir.file("mixed.partial.mp4");
    std::fs::write(&existing, b"mine").unwrap();
    std::fs::write(&mixed, b"previous").unwrap();
    for cutoff in [0.25, 1.0] {
        let cancelled = crate::mix_audio_with_progress(&path, &mixed, &[1., 0.5], |p| p < cutoff);
        assert!(cancelled.is_err());
        assert_eq!(std::fs::read(&mixed).unwrap(), b"previous");
        assert_eq!(video_info(&path).unwrap().audio_tracks, 2);
    }
    mix_audio(&path, &mixed, &[1.0, 0.5]).unwrap();
    assert_eq!(std::fs::read(existing).unwrap(), b"mine");
    let info = video_info(&mixed).unwrap();
    assert_eq!((info.width, info.height, info.audio_tracks), (w, h, 1));
    assert_eq!(crate::cadence::read(&mixed), Some((1, 30)));
    close(info.duration, 2.0);
    assert_pattern(&mixed, SECOND, 1);
}

/// The times of all video frames in a file.
fn times(path: &Path) -> Vec<i64> {
    let mut reader = FrameReader::open(path).unwrap();
    std::iter::from_fn(|| reader.next().unwrap())
        .map(|(time, _)| time)
        .collect()
}

#[test]
fn recording_goes_on_when_ffmpeg_ends() {
    let dir = TempDir::new("restart");
    let path = dir.file("restart.mp4");
    let mut options = options(320, 180);
    options.microphone = true;
    let mut writer = Mp4Writer::new(&path, &options, None).unwrap();
    let mut killed = Vec::new();
    for i in 0..90 {
        if i == 20 || i == 70 {
            killed.push(writer.kill_encoder(false));
        }
        let time = i * SECOND / 30;
        writer
            .push_bgra(&bars(320, 180, i as usize / 30), 1280, time)
            .unwrap();
        writer
            .push_audio(Track::Microphone, tone(time, SECOND / 30, 1))
            .unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_ne!(killed[0], killed[1]);
    assert_eq!(writer.finish(3 * SECOND).unwrap(), 90);
    close(video_info(&path).unwrap().duration, 3.0);
    let times = times(&path);
    assert_eq!(times.len(), 90);
    for (i, time) in times.iter().enumerate() {
        assert!((time - i as i64 * SECOND / 30).abs() < 100_000, "{times:?}");
    }
    for step in 0..3 {
        assert_pattern(&path, SECOND * (2 * step as i64 + 1) / 2, step);
    }
}

#[test]
fn a_file_is_completed_when_ffmpeg_cannot_go_on() {
    let dir = TempDir::new("stopped");
    let path = dir.file("stopped.mp4");
    let mut writer = Mp4Writer::new(&path, &options(320, 180), None).unwrap();
    let mut failed = None;
    for i in 0..1000 {
        if i == 30 {
            writer.kill_encoder(true);
        }
        let pushed = writer.push_bgra(&bars(320, 180, 0), 1280, i * SECOND / 30);
        if let Err(error) = pushed.and_then(|()| writer.hold(i * SECOND / 30)) {
            failed = Some((i, error.to_string()));
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let (frame, error) = failed.unwrap();
    assert!(error.contains("the video encoder stopped"), "{error}");
    assert!(writer.finish(frame * SECOND / 30).is_err());
    assert!(times(&path).len() >= 25);
    assert_pattern(&path, SECOND / 2, 0);
}

#[test]
fn windows_encodes_without_ffmpeg() {
    let dir = TempDir::new("windows");
    let path = dir.file("windows.mp4");
    let missing = |_: &Options| anyhow::bail!("FFmpeg was not found");
    let mut writer = Mp4Writer::with(&path, &options(320, 180), None, missing).unwrap();
    for i in 0..45 {
        let frame = bars(320, 180, i as usize / 15);
        writer.push_bgra(&frame, 1280, i * SECOND / 30).unwrap();
    }
    assert_eq!(writer.finish(3 * SECOND / 2).unwrap(), 45);
    assert_eq!(times(&path).len(), 45);
    assert_pattern(&path, SECOND * 14 / 10, 2);
}

#[test]
fn a_still_picture_keeps_its_length_and_becomes_a_gif() {
    let dir = TempDir::new("still");
    let path = dir.file("still.mp4");
    let mut writer = Mp4Writer::new(&path, &options(160, 120), None).unwrap();
    writer.push_bgra(&bars(160, 120, 0), 640, 0).unwrap();
    for i in 1..=12 {
        writer.hold(i * SECOND / 4).unwrap();
    }
    writer
        .push_bgra(&bars(160, 120, 1), 640, 7 * SECOND / 2)
        .unwrap();
    assert!(writer.finish(4 * SECOND).unwrap() >= 4);
    close(video_info(&path).unwrap().duration, 4.0);

    let gif = dir.file("still.gif");
    let mut last = 0.0;
    convert_to_gif(&path, &gif, 10, 0.5, |progress| {
        assert!(progress >= last);
        last = progress;
        true
    })
    .unwrap();
    assert_eq!(last, 1.0);
    let decoder =
        image::codecs::gif::GifDecoder::new(std::io::Cursor::new(std::fs::read(&gif).unwrap()))
            .unwrap();
    let frames = image::AnimationDecoder::into_frames(decoder)
        .collect_frames()
        .unwrap();
    assert_eq!(frames[0].buffer().dimensions(), (80, 60));
    let length: f64 = frames
        .iter()
        .map(|f| {
            let (n, d) = f.delay().numer_denom_ms();
            f64::from(n) / f64::from(d) / 1000.0
        })
        .sum();
    assert!((length - 4.0).abs() < 0.15, "{length}");

    assert!(convert_to_gif(&path, &dir.file("no.gif"), 10, 1.0, |_| false).is_err());
    assert!(!dir.file("no.gif").exists() && !dir.file("no.partial.gif").exists());
}

#[test]
fn textures_match_memory_frames() {
    // The graphics card when there is one, and Windows' software renderer.
    for (name, gpu) in [("gpu", Gpu::new()), ("warp", Gpu::software())] {
        let gpu = gpu.unwrap();
        let dir = TempDir::new(name);
        let path = dir.file("texture.mp4");
        let (w, h) = (320usize, 180usize);
        let mut writer = Mp4Writer::new(&path, &options(w as u32, h as u32), Some(&gpu)).unwrap();
        let bind = D3D11_BIND_FLAG(D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0);
        let texture = gpu
            .texture(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, bind, false)
            .unwrap();
        for i in 0..15 {
            let pixels = bars(w, h, i / 5);
            unsafe {
                gpu.context.UpdateSubresource(
                    &texture,
                    0,
                    None,
                    pixels.as_ptr().cast(),
                    w as u32 * 4,
                    0,
                )
            };
            writer
                .push_texture(&texture, i as i64 * SECOND / 30)
                .unwrap();
        }
        writer.finish(SECOND / 2).unwrap();
        assert_pattern(&path, SECOND * 4 / 10, 2);
    }
}

#[test]
fn late_and_overlapping_sound_stays_in_sync() {
    let dir = TempDir::new("sync");
    let path = dir.file("sync.mp4");
    let mut options = options(64, 64);
    options.microphone = true;
    let mut writer = Mp4Writer::new(&path, &options, None).unwrap();
    writer.push_bgra(&bars(64, 64, 0), 256, 0).unwrap();
    // Jitter, a gap, and a block that is sent twice.
    for start in [0, 101_000, 199_000, 3_000_000, 3_000_000, 5_000_000] {
        writer
            .push_audio(Track::Microphone, tone(start, 100_000, 1))
            .unwrap();
    }
    writer.fill_audio(SECOND, SECOND / 2).unwrap();
    writer.finish(SECOND).unwrap();
    close(video_info(&path).unwrap().duration, 1.0);
}

#[test]
fn invalid_input_is_refused() {
    let dir = TempDir::new("invalid");
    let path = dir.file("invalid.mp4");
    assert!(Mp4Writer::new(&path, &options(63, 64), None).is_err());
    let writer = Mp4Writer::new(&path, &options(64, 64), None).unwrap();
    assert!(writer.finish(SECOND).is_err());
    let mut writer = Mp4Writer::new(&path, &options(64, 64), None).unwrap();
    assert!(writer.push_bgra(&[0; 100], 256, 0).is_err());
    let stereo = Pcm {
        start: 0,
        channels: 2,
        samples: vec![0; 100],
    };
    // A track that is not recorded is ignored.
    writer.push_audio(Track::Microphone, stereo).unwrap();
    assert!(mix_audio(&path, &dir.file("x.mp4"), &[]).is_err());
}

#[test]
fn a_file_cut_off_by_a_crash_is_still_readable() {
    let dir = TempDir::new("crash");
    let path = dir.file("crash.mp4");
    let mut writer = Mp4Writer::new(&path, &options(160, 120), None).unwrap();
    for i in 0..750 {
        while writer.is_behind() {
            std::thread::sleep(Duration::from_millis(1));
        }
        let frame = bars(160, 120, i / 30);
        writer
            .push_bgra(&frame, 640, i as i64 * SECOND / 30)
            .unwrap();
    }
    // Copied while the writer is still open, as a crash would leave it.
    std::thread::sleep(Duration::from_millis(500));
    let copy = dir.file("copy.mp4");
    std::fs::copy(&path, &copy).unwrap();
    drop(writer);
    assert!(video_info(&copy).unwrap().duration > Duration::from_secs(9));
    let mut reader = FrameReader::open(&copy).unwrap();
    let mut last = 0;
    while let Ok(Some((time, _))) = reader.next() {
        last = time;
    }
    assert!(last > 9 * SECOND, "only {last} ticks survived");
}
