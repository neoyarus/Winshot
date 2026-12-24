use std::{ptr::null_mut, sync::OnceLock};
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

const RATE: u32 = 44_100;
const SAMPLES: u32 = 4_851;

pub fn notify_capture() {
    static WAVE: OnceLock<Vec<u8>> = OnceLock::new();
    let wave = WAVE.get_or_init(shutter_wave);
    unsafe {
        PlaySoundW(
            wave.as_ptr().cast(),
            null_mut(),
            SND_ASYNC | SND_MEMORY | SND_NODEFAULT,
        );
    }
}

fn shutter_wave() -> Vec<u8> {
    let mut wave = Vec::with_capacity(44 + SAMPLES as usize * 2);
    wave.extend(b"RIFF");
    wave.extend((36 + SAMPLES * 2).to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16u32.to_le_bytes());
    wave.extend([1, 0, 1, 0]); // Mono PCM.
    wave.extend(RATE.to_le_bytes());
    wave.extend((RATE * 2).to_le_bytes());
    wave.extend([2, 0, 16, 0]);
    wave.extend(b"data");
    wave.extend((SAMPLES * 2).to_le_bytes());
    let mut noise = noise();
    let mut previous = 0.;
    for i in 0..SAMPLES {
        let t = f64::from(i) / f64::from(RATE);
        let n = noise() * 2. - 1.;
        let click = (n - previous) * (-t * 115.).exp() * (t * 1800.).min(1.);
        let release = (t - 0.037).max(0.);
        let ring = (n * 0.3 + (release * 2600.).sin() * 0.22)
            * (-release * 88.).exp()
            * (release * 1600.).min(1.);
        wave.extend(((8500. * (click + ring)) as i16).to_le_bytes());
        previous = n;
    }
    wave
}

// The seeded System.Random sequence used by the original shutter.
fn noise() -> impl FnMut() -> f64 {
    let mut buffer = [0; 55];
    let mut previous = 161_803_398 - 2671;
    let mut next = 1;
    buffer[54] = previous;
    for i in 1..55 {
        buffer[(21 * i % 55) - 1] = next;
        next = subtract(previous, next);
        previous = buffer[(21 * i % 55) - 1];
    }
    for _ in 0..4 {
        for i in 0..55 {
            buffer[i] = subtract(buffer[i], buffer[(i + 31) % 55]);
        }
    }
    let mut i = 0;
    move || {
        let value = subtract(buffer[i], buffer[(i + 21) % 55]);
        let value = if value == i32::MAX { value - 1 } else { value };
        buffer[i] = value;
        i = (i + 1) % 55;
        f64::from(value) * (1. / f64::from(i32::MAX))
    }
}

fn subtract(a: i32, b: i32) -> i32 {
    let delta = a - b;
    if delta < 0 { delta + i32::MAX } else { delta }
}

#[test]
fn shutter_matches_the_original_pcm() {
    let wave = shutter_wave();
    assert_eq!(&wave[..4], b"RIFF");
    assert_eq!(&wave[24..28], &RATE.to_le_bytes());
    assert_eq!(&wave[36..40], b"data");
    assert_eq!(wave.len(), 44 + SAMPLES as usize * 2);
    let samples = |start: usize, count: usize| {
        wave[44 + start * 2..44 + (start + count) * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|sample| i16::from_le_bytes(*sample))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        samples(0, 9),
        [0, 286, 312, -208, -1482, 2107, -305, -1069, -88]
    );
    assert_eq!(samples(1656, 5), [3614, 1553, -563, 1098, 3740]);
}
