//! Encodes with x264 in an FFmpeg process, which takes a third of the CPU time of Windows' software encoder.
//!
//! FFmpeg gets raw frames without times and returns one picture for each, in the same order. Slices let several
//! threads share a frame, so no frame waits in the encoder for later ones.

use crate::{
    config::Quality,
    ffmpeg::{self, Process},
    writer::Options,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::VecDeque,
    io::{BufReader, Read, Write},
    process::Stdio,
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::Duration,
};

/// How long to wait for FFmpeg before it counts as stuck.
pub const PATIENCE: Duration = Duration::from_secs(5);

/// How many frames FFmpeg gets at once. More would only take their memory a second time.
const AHEAD: usize = 4;

/// A frame in memory as NV12.
pub type Nv12 = Arc<Vec<u8>>;

pub struct Frame {
    pub nv12: Nv12,
    pub start: i64,
    pub duration: i64,
}

pub struct Picture {
    /// H.264 with start codes.
    pub data: Vec<u8>,
    pub is_key: bool,
    pub frame: Frame,
}

enum Answer {
    /// The stream's parameter sets with start codes.
    Parameters(Vec<u8>),
    Picture(Vec<u8>, bool),
}

struct Running {
    input: Sender<Nv12>,
    output: Receiver<Answer>,
    process: Process,
}

pub struct Encoder {
    options: Options,
    running: Running,
    /// Whether the running process has returned a picture since it was started again.
    works: bool,
    /// Frames without a picture yet, and how many of them FFmpeg has. They are sent again if it ends.
    frames: VecDeque<Frame>,
    sent: usize,
    pub parameters: Vec<u8>,
}

impl Encoder {
    /// Fails if FFmpeg is missing, cannot encode H.264 or does not answer.
    pub fn start(options: &Options) -> Result<Self> {
        let mut running = launch(options)?;
        let parameters = match running.output.recv_timeout(PATIENCE) {
            Ok(Answer::Parameters(parameters)) => parameters,
            Err(RecvTimeoutError::Disconnected) => bail!("{}", running.process.message()),
            _ => bail!("FFmpeg does not answer"),
        };
        Ok(Self {
            options: *options,
            running,
            works: true,
            frames: VecDeque::new(),
            sent: 0,
            parameters,
        })
    }

    pub fn push(&mut self, nv12: Nv12, start: i64, duration: i64) {
        self.frames.push_back(Frame {
            nv12,
            start,
            duration,
        });
        self.send();
    }

    fn send(&mut self) {
        while self.sent < self.frames.len().min(AHEAD) {
            // If the process has ended, `next` starts another one and sends the frame again.
            let _ = self.running.input.send(self.frames[self.sent].nv12.clone());
            self.sent += 1;
        }
    }

    /// How many frames have no picture yet.
    pub fn waiting(&self) -> usize {
        self.frames.len()
    }

    /// The next picture, or `None` if there is none after waiting for `patience`. Once FFmpeg fails for good, every
    /// call returns an error.
    pub fn next(&mut self, patience: Duration) -> Result<Option<Picture>> {
        while !self.frames.is_empty() {
            match self.running.output.recv_timeout(patience) {
                Ok(Answer::Picture(data, is_key)) => {
                    self.works = true;
                    let frame = self.frames.pop_front();
                    self.sent -= 1;
                    self.send();
                    return Ok(frame.map(|frame| Picture {
                        data,
                        is_key,
                        frame,
                    }));
                }
                Ok(Answer::Parameters(parameters)) => ensure!(
                    parameters == self.parameters,
                    "the video encoder changed its format"
                ),
                Err(RecvTimeoutError::Timeout) if patience.is_zero() => return Ok(None),
                Err(RecvTimeoutError::Timeout) => bail!("the video encoder does not answer"),
                Err(RecvTimeoutError::Disconnected) => self.restart()?,
            }
        }
        Ok(None)
    }

    fn restart(&mut self) -> Result<()> {
        let reason = self.running.process.message();
        ensure!(
            std::mem::take(&mut self.works),
            "the video encoder stopped: {reason}"
        );
        log::warn!(target: "winshot_diagnostics", "FFmpeg stopped while recording and is started again");
        self.running = launch(&self.options).context("the video encoder stopped")?;
        self.sent = 0;
        self.send();
        Ok(())
    }

    #[cfg(test)]
    pub fn kill(&mut self, for_good: bool) -> u32 {
        if for_good {
            self.options.width = 0;
        }
        self.running.process.kill()
    }
}

fn arguments(options: &Options) -> String {
    let Options {
        width,
        height,
        fps,
        bitrate,
        ..
    } = options;
    // Chosen by comparing text, video and games with Windows' encoder at the same level. The lower levels must save bits,
    // and these two features do so for a quarter more CPU time.
    let (crf, extra) = match options.quality {
        Quality::Low => (22, ":cabac=1:deblock=0,0"),
        Quality::Medium => (20, ":cabac=1:deblock=0,0"),
        Quality::High => (18, ""),
    };
    // One for every 80 million pixels a second. It manages more than twice that, but other programs are busy too.
    let threads = (width * height / 1000 * fps / 80_000 + 1).min(12);
    let colour = "-color_range tv -colorspace bt709 -color_primaries bt709 -color_trc bt709";
    // The preset's motion search is too short for scrolling text, whose files get up to a third smaller with this one.
    format!(
        "-probesize 32 -thread_queue_size 1 -f rawvideo -pix_fmt nv12 {colour} -s {width}x{height} -r {fps} -i pipe:0 \
         -fps_mode passthrough -c:v libx264 -preset ultrafast -tune zerolatency -threads {threads} \
         -crf {crf} -x264-params me=umh:merange=32{extra} -maxrate {bitrate} -bufsize {bitrate} \
         -g {fps} -force_key_frames expr:eq(n,1) {colour} -f flv -flush_packets 1 pipe:1"
    )
}

fn launch(options: &Options) -> Result<Running> {
    let mut command = ffmpeg::ffmpeg();
    command
        .args(arguments(options).split_whitespace())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut process = Process::spawn(command)?;
    let (mut stdin, stdout) = (process.stdin()?, process.stdout()?);
    let (input, frames) = channel::<Nv12>();
    let (answers, output) = channel();
    // Both threads end with the process, whose pipes break then.
    let spawn = |name: &str| thread::Builder::new().name(format!("winshot {name}"));
    spawn("video input")
        .spawn(move || frames.iter().all(|frame| stdin.write_all(&frame).is_ok()))?;
    spawn("video output").spawn(move || read(BufReader::new(stdout), &answers))?;
    // The first frame only shows that FFmpeg works. Its picture is thrown away, so the second one is a key frame.
    let frame_bytes = options.width * options.height * 3 / 2;
    input
        .send(Arc::new(vec![128; frame_bytes as usize]))
        .context("the video encoder did not start")?;
    Ok(Running {
        input,
        output,
        process,
    })
}

/// Takes FFmpeg's FLV stream apart. Unlike plain H.264 it tells how long every picture is.
fn read(mut stream: impl Read, answers: &Sender<Answer>) -> Result<()> {
    stream.read_exact(&mut [0; 13])?;
    let mut is_first = true;
    loop {
        // Every part starts with its kind and size. In a video part, five bytes about its content follow.
        let mut head = [0; 16];
        stream.read_exact(&mut head)?;
        let size = u32::from_be_bytes([0, head[1], head[2], head[3]]) as usize;
        let mut data = vec![0; size.checked_sub(5).context("an unknown stream")?];
        stream.read_exact(&mut data)?;
        stream.read_exact(&mut [0; 4])?;
        const VIDEO: u8 = 9;
        let answer = match (head[0], head[12]) {
            (VIDEO, 0) => Answer::Parameters(parameter_sets(&data)?),
            (VIDEO, 1) if !std::mem::take(&mut is_first) => {
                start_codes(&mut data)?;
                Answer::Picture(data, head[11] >> 4 == 1)
            }
            _ => continue,
        };
        answers.send(answer)?;
    }
}

const START_CODE: [u8; 4] = [0, 0, 0, 1];

/// Replaces the length in front of every unit with a start code.
fn start_codes(data: &mut [u8]) -> Result<()> {
    let mut rest = data;
    while let Some((length, units)) = rest.split_first_chunk_mut::<4>() {
        let size = u32::from_be_bytes(*length) as usize;
        *length = START_CODE;
        rest = units.get_mut(size..).context("a picture was incomplete")?;
    }
    Ok(())
}

/// The sequence and the picture parameters from an AVC decoder configuration.
fn parameter_sets(configuration: &[u8]) -> Result<Vec<u8>> {
    let mut sets = Vec::new();
    let mut rest = configuration;
    // Six bytes come before the first length and one before the second.
    for skip in [6, 1] {
        let set = rest.get(skip..).and_then(|rest| {
            let (size, rest) = rest.split_first_chunk::<2>()?;
            rest.split_at_checked(u16::from_be_bytes(*size) as usize)
        });
        let (set, after) = set.context("the video has no parameters")?;
        sets.extend_from_slice(&START_CODE);
        sets.extend_from_slice(set);
        rest = after;
    }
    Ok(sets)
}
