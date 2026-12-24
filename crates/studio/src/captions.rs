//! Captions: speech recognition on this computer, and SRT files.

use crate::model::Caption;
use crate::timing::TimeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

/// Groups words into captions, breaking at sentences and pauses.
pub fn group(words: &[Word], max_words: usize) -> Vec<Caption> {
    let mut captions: Vec<Caption> = vec![];
    let mut current: Vec<&Word> = vec![];
    let flush = |current: &mut Vec<&Word>, captions: &mut Vec<Caption>| {
        if let (Some(first), Some(last)) = (current.first(), current.last()) {
            captions.push(Caption {
                start_time: first.start,
                end_time: last.end.max(first.start + 0.4),
                text: current
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
                ..Caption::default()
            });
        }
        current.clear();
    };
    for word in words.iter().filter(|w| !w.text.trim().is_empty()) {
        if current
            .last()
            .is_some_and(|last| word.start - last.end > 0.9 || current.len() >= max_words)
        {
            flush(&mut current, &mut captions);
        }
        current.push(word);
        if word.text.ends_with(['.', '!', '?']) {
            flush(&mut current, &mut captions);
        }
    }
    flush(&mut current, &mut captions);
    for i in 1..captions.len() {
        captions[i - 1].end_time = captions[i - 1].end_time.min(captions[i].start_time);
    }
    captions
}

/// Captions as an SRT file, timed for the edited video. Captions that were cut are left out.
pub fn to_srt(captions: &[Caption], map: &TimeMap) -> String {
    let stamp = |seconds: f64| {
        let ms = (seconds.max(0.0) * 1000.0).round() as u64;
        format!(
            "{:02}:{:02}:{:02},{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    };
    let mut ordered: Vec<_> = captions.iter().collect();
    ordered.sort_by(|a, b| a.start_time.total_cmp(&b.start_time));
    let mut out = String::new();
    for (index, caption) in ordered.into_iter().enumerate() {
        let (start, end) = (map.output(caption.start_time), map.output(caption.end_time));
        if end > start {
            // Keep the source cue number and text, even if intervening
            // material was removed. This matches CaptionTimeline.Srt.
            let number = index + 1;
            if !out.is_empty() {
                out.push('\n');
            }
            out += &format!(
                "{number}\n{} --> {}\n{}\n",
                stamp(start),
                stamp(end),
                caption.text
            );
        }
    }
    out
}

/// Reads an SRT file. Its times are taken as times in the recording.
pub fn from_srt(text: &str) -> Vec<Caption> {
    let time = |text: &str| -> Option<f64> {
        let (clock, ms) = text.trim().split_once([',', '.'])?;
        let ms = ms.split_whitespace().next()?.parse::<f64>().ok()?;
        let seconds = clock.split(':').try_fold(0.0, |total, part| {
            Some(total * 60.0 + part.trim().parse::<f64>().ok()?)
        })?;
        Some(seconds + ms / 1000.0)
    };
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    text.split("\n\n")
        .filter_map(|block| {
            let mut lines = block.lines().skip_while(|line| !line.contains("-->"));
            let (start, end) = lines.next()?.split_once("-->")?;
            let (start_time, end_time) = (time(start)?, time(end)?);
            let text = lines.collect::<Vec<_>>().join("\n").trim().to_owned();
            (end_time > start_time && !text.is_empty()).then(|| Caption {
                start_time,
                end_time,
                text,
                ..Caption::default()
            })
        })
        .collect()
}

/// The two local transcription messages in the shared tables still name
/// the original platform. Adapt these keys only, never recognized speech.
pub(crate) fn device_text(key: &str) -> String {
    let text = winshot_resources::tr(key);
    match winshot_resources::language().as_str() {
        "he" => text.replace("במק הזה", "במחשב הזה"),
        "fi" => text
            .replace("Macilla", "PC:llä")
            .replace("Macissa", "PC:ssä"),
        "hu" => text.replace("Macen", "PC-n"),
        "nb" => text.replace("Macen", "PC-en"),
        "sv" => text.replace("Mac-datorn", "datorn"),
        "tr" => text.replace("Mac'te", "PC'de"),
        _ => text.replace("Macu", "PC").replace("Mac", "PC"),
    }
}

/// Recognizes speech in a video with the recognizer built into Windows. Nothing leaves the computer.
#[cfg(windows)]
pub fn transcribe(
    track: &crate::audio::Track,
    cancel: &std::sync::atomic::AtomicBool,
) -> anyhow::Result<Vec<Word>> {
    transcribe_chunks(track, cancel, |wave| sapi::recognize(wave, cancel))
}

#[cfg(windows)]
fn transcribe_chunks(
    track: &crate::audio::Track,
    cancel: &std::sync::atomic::AtomicBool,
    mut recognize: impl FnMut(&std::path::Path) -> anyhow::Result<Vec<Word>>,
) -> anyhow::Result<Vec<Word>> {
    use crate::audio::RATE;
    const CHUNK: usize = 50 * RATE;
    let wave = crate::media::Temp::new("speech.wav")?;
    let mut words = vec![];
    for start in (0..track.len().saturating_sub(RATE / 20)).step_by(CHUNK) {
        crate::media::check(cancel)?;
        track.write_speech(&wave.0, start, CHUNK, cancel)?;
        let offset = start as f64 / RATE as f64;
        words.extend(recognize(&wave.0)?.into_iter().map(|word| Word {
            start: word.start + offset,
            end: word.end + offset,
            ..word
        }));
    }
    words.sort_by(|a, b| a.start.total_cmp(&b.start));
    Ok(words)
}

#[cfg(not(windows))]
pub fn transcribe(
    _: &crate::audio::Track,
    _: &std::sync::atomic::AtomicBool,
) -> anyhow::Result<Vec<Word>> {
    anyhow::bail!("Speech recognition is only available on Windows.")
}

#[cfg(windows)]
mod sapi {
    use super::Word;
    use anyhow::{Context, Result};
    use std::path::Path;
    use std::sync::atomic::AtomicBool;
    use windows::Win32::Globalization::{
        GetLocaleInfoW, GetThreadUILanguage, LOCALE_SISO639LANGNAME,
    };
    use windows::Win32::Media::Speech::*;
    use windows::Win32::System::Com::*;
    use windows::core::{HSTRING, Interface, PCWSTR, w};

    struct Apartment;

    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: balances the CoInitializeEx in `recognize`, on the same thread.
            unsafe { CoUninitialize() }
        }
    }

    const TICKS: f64 = 1e-7;

    fn language(id: u32) -> Option<[u16; 9]> {
        let mut name = [0; 9];
        // SAFETY: Windows fills at most the supplied buffer length.
        (unsafe { GetLocaleInfoW(id, LOCALE_SISO639LANGNAME, Some(&mut name)) } > 1).then_some(name)
    }

    pub(super) fn language_match(ui: u32, languages: &str) -> u8 {
        let ui_language = language(ui);
        languages
            .split(';')
            .filter_map(|id| u32::from_str_radix(id.trim(), 16).ok())
            .map(|id| {
                if id == ui {
                    2
                } else {
                    u8::from(ui_language.is_some() && language(id) == ui_language)
                }
            })
            .max()
            .unwrap_or_default()
    }

    fn recognizer_token() -> Result<Option<ISpObjectToken>> {
        // SAFETY: COM is initialized by the caller. The token attribute is
        // copied before releasing the string allocated by SAPI.
        unsafe {
            let ui = u32::from(GetThreadUILanguage());
            let category: ISpObjectTokenCategory =
                CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL)?;
            category.SetId(SPCAT_RECOGNIZERS, false)?;
            let tokens = category.EnumTokens(PCWSTR::null(), PCWSTR::null())?;
            let mut same_language = None;
            let mut count = 0;
            tokens.GetCount(&mut count)?;
            for index in 0..count {
                let token = tokens.Item(index)?;
                let Ok(value) = token
                    .OpenKey(w!("Attributes"))
                    .and_then(|attributes| attributes.GetStringValue(w!("Language")))
                else {
                    continue;
                };
                if value.is_null() {
                    continue;
                }
                let languages = value.to_string();
                CoTaskMemFree(Some(value.0.cast()));
                if let Ok(languages) = languages {
                    match language_match(ui, &languages) {
                        2 => return Ok(Some(token)),
                        1 if same_language.is_none() => same_language = Some(token),
                        _ => {}
                    }
                }
            }
            Ok(same_language)
        }
    }

    pub fn recognize(wave: &Path, cancel: &AtomicBool) -> Result<Vec<Word>> {
        // SAFETY: plain COM calls. Every interface is dropped before the apartment closes, and
        // every pointer SAPI hands over is checked and freed once.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .context("Speech recognition could not start.")?;
            let _apartment = Apartment;
            let unavailable = || {
                super::device_text(
                    "On-device speech recognition isn't available for your language on this Mac.",
                )
            };
            let recognizer: ISpRecognizer = CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_ALL)
                .with_context(unavailable)?;
            let token = recognizer_token()
                .with_context(unavailable)?
                .with_context(unavailable)?;
            recognizer.SetRecognizer(&token).with_context(unavailable)?;
            let stream: ISpStream =
                CoCreateInstance(&SpStream, None, CLSCTX_ALL).with_context(unavailable)?;
            stream.BindToFile(
                &HSTRING::from(wave.as_os_str()),
                SPFM_OPEN_READONLY,
                None,
                None,
                0,
            )?;
            recognizer
                .SetInput(&stream, true)
                .with_context(unavailable)?;
            let context = recognizer.CreateRecoContext().with_context(unavailable)?;
            context.SetNotifyWin32Event()?;
            // SAPI rejects a mask without its two marker bits.
            let flag = |event: SPEVENTENUM| 1u64 << event.0;
            let events = flag(SPEI_RECOGNITION)
                | flag(SPEI_END_SR_STREAM)
                | flag(SPEI_RESERVED1)
                | flag(SPEI_RESERVED2);
            context.SetInterest(events, events)?;
            let grammar = context.CreateGrammar(0).with_context(unavailable)?;
            grammar
                .LoadDictation(None, SPLO_STATIC)
                .with_context(unavailable)?;
            grammar
                .SetDictationState(SPRS_ACTIVE)
                .with_context(unavailable)?;

            let mut words = vec![];
            loop {
                crate::media::check(cancel)?;
                // Times out with S_FALSE, which is not an error.
                let _ = context.WaitForNotifyEvent(100);
                loop {
                    let (mut event, mut count) = (SPEVENT::default(), 0);
                    context.GetEvents(1, &mut event, &mut count)?;
                    if count == 0 {
                        break;
                    }
                    let kind = event._bitfield & 0xffff;
                    if kind == SPEI_END_SR_STREAM.0 {
                        return Ok(words);
                    }
                    if kind == SPEI_RECOGNITION.0 && event.lParam.0 != 0 {
                        // The event owns a reference to the result, taken over here.
                        let result = ISpRecoResult::from_raw(event.lParam.0 as *mut _);
                        read(&result, &mut words)?;
                    }
                }
            }
        }
    }

    unsafe fn read(result: &ISpRecoResult, words: &mut Vec<Word>) -> Result<()> {
        unsafe {
            let mut times = SPRECORESULTTIMES::default();
            result.GetResultTimes(&mut times)?;
            let start = times.ullStart as f64 * TICKS;
            let phrase = result.GetPhrase()?;
            if phrase.is_null() {
                return Ok(());
            }
            let base = &(*phrase).Base;
            for i in 0..base.Rule.ulCountOfElements as usize {
                let element = &*base.pElements.add(i);
                let from = start + element.ulAudioTimeOffset as f64 * TICKS;
                let text = element.pszDisplayText.to_string().unwrap_or_default();
                let end = from + element.ulAudioSizeTime as f64 * TICKS;
                match words.last_mut() {
                    // Punctuation belongs to the word before it.
                    Some(last) if text.chars().all(|c| c.is_ascii_punctuation()) => {
                        last.text += &text
                    }
                    _ => words.push(Word {
                        text,
                        start: from,
                        end,
                    }),
                }
            }
            CoTaskMemFree(Some(phrase as *const _));
            Ok(())
        }
    }

    #[cfg(test)]
    pub fn speak(text: &str, wave: &Path) -> windows::core::Result<()> {
        // SAFETY: as above.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let _apartment = Apartment;
            let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
            let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
            let format = windows::Win32::Media::Audio::WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: 1,
                nSamplesPerSec: 22_050,
                nAvgBytesPerSec: 44_100,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let wave_format =
                windows::core::GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
            stream.BindToFile(
                &HSTRING::from(wave.as_os_str()),
                SPFM_CREATE_ALWAYS,
                Some(&wave_format),
                Some(&format),
                0,
            )?;
            voice.SetOutput(&stream, true)?;
            voice.Speak(&HSTRING::from(text), 0, None)?;
            stream.Close()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Cut, Look, Project};

    #[cfg(windows)]
    #[test]
    fn recognizers_rank_exact_ui_culture_above_same_language() {
        assert_eq!(sapi::language_match(0x0409, "809"), 1);
        assert_eq!(sapi::language_match(0x0409, "809;409"), 2);
        assert_eq!(sapi::language_match(0x0409, "419;bad-value"), 0);
        assert_eq!(
            sapi::language_match(0x0814, "414"),
            0,
            "Nynorsk is not Bokmål"
        );
    }

    #[test]
    fn captions_break_at_sentences_pauses_and_length() {
        let words: Vec<_> = [
            ("Hello", 0.0),
            ("there.", 0.4),
            ("This", 1.0),
            ("is", 1.2),
            ("long", 1.4),
            ("pause", 5.0),
        ]
        .map(|(text, start)| Word {
            text: text.into(),
            start,
            end: start + 0.2,
        })
        .into();
        let texts = |max| {
            group(&words, max)
                .into_iter()
                .map(|c| c.text)
                .collect::<Vec<_>>()
        };
        assert_eq!(texts(7), ["Hello there.", "This is long", "pause"]);
        assert_eq!(texts(2), ["Hello there.", "This is", "long", "pause"]);
    }

    #[test]
    #[cfg(windows)]
    fn transcription_limits_waves_to_fifty_seconds_and_keeps_absolute_times() {
        use std::sync::atomic::AtomicBool;
        let track = crate::audio::Track::silent_fixture(51);
        let mut lengths = vec![];
        let words = transcribe_chunks(&track, &AtomicBool::new(false), |path| {
            lengths.push(std::fs::metadata(path)?.len());
            Ok(vec![Word {
                text: "marker".into(),
                start: 0.25,
                end: 0.5,
            }])
        })
        .unwrap();
        assert_eq!(lengths, [44 + 50 * 32_000, 44 + 32_000]);
        assert_eq!((words[1].start, words[1].end), (50.25, 50.5));
        assert!(transcribe_chunks(&track, &AtomicBool::new(true), |_| unreachable!()).is_err());
    }

    #[test]
    fn subtitles_follow_cuts_and_can_be_read_back() {
        let caption = |start_time, end_time, text: &str| Caption {
            start_time,
            end_time,
            text: text.into(),
            ..Default::default()
        };
        let captions = [
            caption(6.5, 8.25, "Second\nline"),
            caption(1.0, 2.0, "First"),
            caption(3.0, 4.0, "Cut"),
        ];
        let mut project = Project::new(10.0, Look::default());
        project.cuts.push(Cut {
            start_time: 2.5,
            end_time: 5.0,
            ..Default::default()
        });
        let srt = to_srt(&captions, &TimeMap::new(&project));
        assert_eq!(
            srt,
            "1\n00:00:01,000 --> 00:00:02,000\nFirst\n\n3\n00:00:04,000 --> 00:00:05,750\nSecond\nline\n"
        );
        let read = from_srt(&format!("\u{feff}{}", srt.replace('\n', "\r\n")));
        assert_eq!(read.len(), 2);
        assert_eq!(
            (read[1].start_time, read[1].end_time, &*read[1].text),
            (4.0, 5.75, "Second\nline")
        );
        assert!(from_srt("nothing here").is_empty());
    }

    /// Windows speaks a sentence into a file and has to understand it again.
    #[test]
    #[cfg(windows)]
    fn speech_becomes_words_with_times() {
        let wave = crate::media::Temp::new("spoken.wav").unwrap();
        if sapi::speak("Open the window and close the door.", &wave.0).is_err() {
            eprintln!("skipped: this PC has no voice");
            return;
        }
        match sapi::recognize(&wave.0, &crate::media::testing::NEVER) {
            Ok(words) => {
                let text = words
                    .iter()
                    .map(|w| w.text.to_lowercase())
                    .collect::<Vec<_>>()
                    .join(" ");
                assert!(text.contains("window") || text.contains("door"), "{text}");
                assert!(words.windows(2).all(|w| w[0].start <= w[1].start));
                assert!(
                    words[0].start < 1.5 && words[words.len() - 1].end > 1.0,
                    "{words:?}"
                );
            }
            Err(error) => eprintln!("skipped: {error:#}"),
        }
    }
}
