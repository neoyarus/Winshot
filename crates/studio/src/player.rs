//! The preview: a thread that draws whichever moment is wanted next and hands it to the UI.

use crate::audio::{Mixer, Speaker, Track};
use crate::model::Project;
use crate::render::Options;
use crate::source::{Picture, Quality, Renderer, Source};
use crate::timing::TimeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A texture that egui draws under this id for as long as the box is kept.
pub type Shown = (egui::TextureId, Box<dyn Send + Sync>);
/// Opens a shared Direct3D texture, given by its handle, in the device that draws the window.
pub type OpenTexture = Box<dyn Fn(isize) -> Option<Shown> + Send>;

enum Command {
    Show(Arc<Project>, Options),
    Seek(f64),
    Play(u64),
    Pause,
    Sound(Arc<Track>),
    #[cfg(test)]
    AfterDraw(Sender<()>),
}

#[derive(Default)]
struct Shared {
    picture: Mutex<Option<egui::ColorImage>>,
    /// Takes the place of `picture` when the window can draw Studio's textures.
    shown: Mutex<Option<Arc<Shown>>>,
    error: Mutex<Option<String>>,
    /// The moment of the recording being played, as the bits of an `f64`.
    time: AtomicU64,
    /// The number of the last playback that ended by itself.
    ended: AtomicU64,
}

pub struct Player {
    commands: Sender<Command>,
    thread: JoinHandle<()>,
    shared: Arc<Shared>,
    /// Where the user last put the playhead. Playback reports its own position.
    seeked: f64,
    playing: bool,
    /// Numbers each playback, so the end of one is not mistaken for the end of the next.
    playback: u64,
}

impl Player {
    pub fn new(
        source: Arc<Source>,
        project: Arc<Project>,
        options: Options,
        window: Option<OpenTexture>,
        repaint: impl Fn() + Send + 'static,
    ) -> Self {
        let (commands, receiver) = channel();
        let shared = Arc::new(Shared::default());
        let seeked = project.trim_start;
        shared.time.store(seeked.to_bits(), Ordering::Relaxed);
        let state = shared.clone();
        let thread = std::thread::Builder::new()
            .name("studio preview".into())
            .spawn(move || {
                let errors = state.clone();
                let work = std::panic::AssertUnwindSafe(|| {
                    let mut renderer = Renderer::new(source, project, options, Quality::Preview);
                    renderer.window = window;
                    Worker::new(renderer, state, repaint).run(receiver);
                });
                if std::panic::catch_unwind(work).is_err() {
                    let message = "The preview stopped unexpectedly. Your edits are safe: close Studio and open the video again.";
                    *errors.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(message.into());
                }
            })
            .expect("a thread can start");
        Self {
            commands,
            thread,
            shared,
            seeked,
            playing: false,
            playback: 0,
        }
    }

    fn send(&self, command: Command) {
        // The thread only ends after this sender is gone.
        let _ = self.commands.send(command);
    }

    pub fn show(&self, project: Arc<Project>, options: Options) {
        self.send(Command::Show(project, options));
    }

    pub fn set_sound(&self, track: Arc<Track>) {
        self.send(Command::Sound(track));
    }

    pub fn seek(&mut self, time: f64) {
        self.seeked = time;
        self.shared.time.store(time.to_bits(), Ordering::Relaxed);
        self.send(Command::Seek(time));
    }

    pub fn play(&mut self) {
        self.playing = true;
        self.playback += 1;
        self.send(Command::Play(self.playback));
    }

    pub fn pause(&mut self) {
        if self.playing {
            self.seeked = self.time();
            self.playing = false;
            self.send(Command::Pause);
        }
    }

    /// Notices that playback reached the end.
    pub fn is_playing(&mut self) -> bool {
        if self.playing && self.shared.ended.load(Ordering::Acquire) == self.playback {
            self.playing = false;
            self.seeked = f64::from_bits(self.shared.time.load(Ordering::Relaxed));
        }
        self.playing
    }

    /// The playhead's position in the recording.
    pub fn time(&self) -> f64 {
        if self.playing {
            f64::from_bits(self.shared.time.load(Ordering::Relaxed))
        } else {
            self.seeked
        }
    }

    pub fn take_picture(&self) -> Option<egui::ColorImage> {
        self.shared.picture.lock().unwrap().take()
    }

    pub fn take_shown(&self) -> Option<Arc<Shown>> {
        self.shared.shown.lock().unwrap().take()
    }

    #[cfg(test)]
    pub fn wait_for_picture(&self) {
        let (done, receiver) = channel();
        self.send(Command::AfterDraw(done));
        receiver
            .recv_timeout(Duration::from_secs(30))
            .expect("preview finished");
    }

    pub fn take_error(&self) -> Option<String> {
        self.shared.error.lock().unwrap().take()
    }
}

impl Drop for Player {
    /// Waits until the decoder has closed the private copy of the recording. It would stay behind if
    /// Winshot exits first.
    fn drop(&mut self) {
        // The thread ends when nobody can send it commands.
        self.commands = channel().0;
        let start = Instant::now();
        while !self.thread.is_finished() && start.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// Playback's clock: the speakers when there is sound, the system otherwise.
struct Clock {
    speaker: Option<Speaker>,
    start: (f64, Instant),
}

impl Clock {
    fn new(mixer: Option<Arc<Mixer>>, from: f64) -> Self {
        let speaker = mixer.and_then(|mixer| Speaker::play(mixer, from).ok());
        Self {
            speaker,
            start: (from, Instant::now()),
        }
    }

    fn time(&mut self) -> f64 {
        if let Some(speaker) = &self.speaker {
            if let Some(time) = speaker.time() {
                // Kept up to date so that losing the sound device does not make the picture jump.
                self.start = (time, Instant::now());
                return time;
            }
            self.speaker = None;
        }
        self.start.0 + self.start.1.elapsed().as_secs_f64()
    }
}

struct Worker<R> {
    renderer: Renderer,
    shared: Arc<Shared>,
    repaint: R,
    map: TimeMap,
    track: Option<Arc<Track>>,
    clock: Option<Clock>,
    playback: u64,
    time: f64,
    #[cfg(test)]
    after_draw: Option<Sender<()>>,
}

impl<R: Fn()> Worker<R> {
    fn new(renderer: Renderer, shared: Arc<Shared>, repaint: R) -> Self {
        let map = TimeMap::new(renderer.project());
        let time = renderer.project().trim_start;
        Self {
            renderer,
            shared,
            repaint,
            map,
            track: None,
            clock: None,
            playback: 0,
            time,
            #[cfg(test)]
            after_draw: None,
        }
    }

    fn mixer(&self) -> Option<Arc<Mixer>> {
        let track = self
            .track
            .clone()
            .filter(|_| !self.renderer.project().muted)?;
        Some(Arc::new(Mixer::new(track, self.map.clone())))
    }

    /// Starts, or restarts, playing from the current position.
    fn play(&mut self) {
        let mut from = self.map.output(self.time);
        if from >= self.map.duration() - 0.02 {
            from = 0.0;
        }
        self.clock = Some(Clock::new(self.mixer(), from));
    }

    fn stop(&mut self) {
        self.clock = None;
        self.shared.ended.store(self.playback, Ordering::Release);
    }

    fn apply(&mut self, command: Command) {
        match command {
            Command::Show(project, options) => {
                self.renderer.update(project, options);
                let map = TimeMap::new(self.renderer.project());
                let moved = map != self.map;
                self.map = map;
                let mixer = self.mixer();
                match &mut self.clock {
                    Some(Clock {
                        speaker: Some(speaker),
                        ..
                    }) if !moved => speaker.set_mixer(mixer),
                    Some(_) => self.play(),
                    None => {}
                }
            }
            Command::Seek(time) => {
                self.time = time;
                self.renderer.seek(time);
                if self.clock.is_some() {
                    self.play();
                }
            }
            Command::Play(number) => {
                self.playback = number;
                self.play();
            }
            Command::Pause => self.clock = None,
            #[cfg(test)]
            Command::AfterDraw(done) => self.after_draw = Some(done),
            Command::Sound(track) => {
                self.track = Some(track);
                if let Some(clock) = &mut self.clock {
                    self.time = self.map.source(clock.time());
                    self.play();
                }
            }
        }
    }

    fn run(mut self, commands: Receiver<Command>) {
        let rate = 60f64.min(self.renderer.rate());
        loop {
            let started = Instant::now();
            self.advance();
            self.draw();
            // Only the newest state matters: drop the moments a drag has already left behind.
            let first = if self.clock.is_some() {
                // Halfway through the next frame, so that a small delay never skips or repeats one.
                // Waiting for commands instead could take 15 ms longer than asked.
                let wait = Duration::from_secs_f64((1.5 - (self.time * rate).fract()) / rate);
                std::thread::sleep(wait.saturating_sub(started.elapsed()));
                commands.try_recv().map_err(|error| match error {
                    TryRecvError::Empty => RecvTimeoutError::Timeout,
                    TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                })
            } else {
                commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match first {
                Ok(first) => {
                    let mut pending: Vec<_> =
                        [first].into_iter().chain(commands.try_iter()).collect();
                    let latest = |wanted: fn(&Command) -> bool, pending: &[Command]| {
                        pending.iter().rposition(wanted)
                    };
                    let (seek, show) = (
                        latest(|c| matches!(c, Command::Seek(_)), &pending),
                        latest(|c| matches!(c, Command::Show(..)), &pending),
                    );
                    let mut index = 0;
                    pending.retain(|c| {
                        index += 1;
                        match c {
                            Command::Seek(_) => seek == Some(index - 1),
                            Command::Show(..) => show == Some(index - 1),
                            _ => true,
                        }
                    });
                    pending.into_iter().for_each(|c| self.apply(c));
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Moves the playhead along with the clock.
    fn advance(&mut self) {
        let Some(clock) = &mut self.clock else { return };
        let now = clock.time();
        if now >= self.map.duration() {
            self.time = self.map.pieces.last().map_or(self.time, |p| p.src_end());
            self.shared
                .time
                .store(self.time.to_bits(), Ordering::Relaxed);
            self.stop();
            return;
        }
        let index = self.map.index_at(now);
        self.time = self.map.source(now);
        self.shared
            .time
            .store(self.time.to_bits(), Ordering::Relaxed);
        // Opening a decoder takes a moment, so start the next one before a cut is reached.
        if let (Some(piece), Some(next)) =
            (self.map.pieces.get(index), self.map.pieces.get(index + 1))
            && piece.out_end - now < 1.0
            && (next.src_start - piece.src_end()).abs() > 1e-6
        {
            self.renderer.prepare(next.src_start);
        }
    }

    fn draw(&mut self) {
        match self.renderer.draw(self.time) {
            Ok(Picture::Shown(shown)) => *self.shared.shown.lock().unwrap() = Some(shown),
            Ok(Picture::Rgb(rgb)) => {
                let layout = &self.renderer.scene.layout;
                let size = [layout.width as usize, layout.height as usize];
                let picture = egui::ColorImage::from_rgb(size, &rgb);
                *self.shared.picture.lock().unwrap() = Some(picture);
            }
            Err(error) => {
                *self.shared.error.lock().unwrap() = Some(error.to_string());
                self.stop();
            }
        }
        (self.repaint)();
        #[cfg(test)]
        if let Some(done) = self.after_draw.take() {
            let _ = done.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{Media, testing};
    use crate::model::{Cut, Look};
    use crate::telemetry::Telemetry;

    fn number(picture: &egui::ColorImage) -> i64 {
        let [w, h] = picture.size;
        testing::number(&crate::raster::Image {
            w,
            h,
            px: picture.pixels.iter().flat_map(|p| p.to_array()).collect(),
        })
    }

    fn wait<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            if let Some(value) = ready() {
                return value;
            }
            assert!(
                start.elapsed().as_secs() < 20,
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn seeks_show_their_frame_and_playback_skips_cuts() {
        let file = testing::video(3);
        let media = Media::prepare(&file.0, |_| true).unwrap();
        let copy = media.input_path().to_owned();
        let mut project = Project::new(media.duration, Look::default());
        project.cuts.push(Cut {
            start_time: 0.5,
            end_time: 2.5,
            ..Default::default()
        });
        let source = Arc::new(Source {
            media,
            telemetry: Telemetry::default(),
            directory: "".into(),
        });
        let mut player = Player::new(source, Arc::new(project), Options::export(1.0), None, || {});
        wait("the first frame", || {
            player.take_picture().filter(|p| number(p) == 0)
        });
        for time in [1.0, 0.2, 2.0] {
            player.seek(time);
        }
        wait("the last seek", || {
            player.take_picture().filter(|p| number(p) == 60)
        });

        player.seek(0.0);
        player.play();
        let mut seen = vec![];
        wait("the end", || {
            seen.extend(player.take_picture().map(|p| number(&p)));
            (!player.is_playing()).then_some(())
        });
        // The last frame is drawn after playback has ended.
        wait("the last frame", || {
            seen.extend(player.take_picture().map(|p| number(&p)));
            seen.contains(&89).then_some(())
        });
        let cut = seen.iter().filter(|n| (16..74).contains(*n)).count();
        // The picture of the earlier seek can still be on its way.
        assert!(cut <= 1, "cut frames were shown: {seen:?}");
        assert!(seen.iter().any(|n| *n < 16), "{seen:?}");
        assert!(player.time() > 2.9, "{}", player.time());
        assert!(player.take_error().is_none());
        drop(player);
        assert!(!copy.exists());
    }
}
