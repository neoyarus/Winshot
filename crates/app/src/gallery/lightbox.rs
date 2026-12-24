//! A large preview (Quick Look). Space or Escape closes it.
use super::picture::{self, Picture};
use crate::{
    host::{Flow, Host, Layout, Role, View},
    operations::Task,
    platform::desktop,
    style,
};
use anyhow::Result;
use crossbeam_channel::{Receiver, bounded};
use egui::{Color32, ColorImage, Context, Key, TextureHandle, TextureOptions, pos2};
use image::{AnimationDecoder, RgbaImage, codecs::gif::GifDecoder};
use std::{
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use winshot_resources::tr;

pub fn open(host: &mut Host, image: Arc<RgbaImage>, scale: f32) {
    open_with(host, image, scale, None);
}

/// Shows the first frame at once and plays the rest from the file.
pub fn open_gif(host: &mut Host, path: PathBuf) {
    host.job(
        move || Ok((Arc::new(winshot_storage::load_image(&path)?), path)),
        |host, (image, path)| {
            open_with(host, image, 1., Some(path));
            Ok(())
        },
    );
}

fn open_with(host: &mut Host, image: Arc<RgbaImage>, scale: f32, gif: Option<PathBuf>) {
    host.open(Lightbox {
        size: image.dimensions(),
        scale,
        picture: Picture::new(image),
        movie: gif.map(Movie::play),
    });
}

struct Lightbox {
    size: (u32, u32),
    scale: f32,
    picture: Picture,
    movie: Option<Movie>,
}

impl View for Lightbox {
    fn layout(&self) -> Layout {
        let here = desktop::monitor(desktop::cursor());
        let work = here.work;
        let room = (
            (work.w as f32 * 0.88 / here.scale) as u32,
            (work.h as f32 * 0.82 / here.scale) as u32,
        );
        // Small images open at their own size, inside the smallest window.
        let own = |side: u32| (side as f32 / self.scale).ceil().max(1.) as u32;
        let own = (own(self.size.0), own(self.size.1));
        let fitted = picture::fit(own, room);
        let (w, h) = if fitted.0 > own.0 { own } else { fitted };
        let (w, h) = (w.clamp(320, room.0.max(320)), h.clamp(200, room.1.max(200)));
        let (w, h) = (w as f32, h as f32);
        let mut layout = Layout::window(Role::Result, tr("Quick Look"), w, h);
        let left = work.x as f32 / here.scale + (work.w as f32 / here.scale - w) / 2.;
        let top = work.y as f32 / here.scale + (work.h as f32 / here.scale - h) / 2.;
        layout.builder = layout
            .builder
            .with_min_inner_size([160., 100.])
            .with_position([left, top])
            .with_taskbar(false);
        layout
    }

    fn show(&mut self, ctx: &Context, _: &mut Host) -> Result<Flow> {
        if ctx.input(|i| i.key_pressed(Key::Escape) || i.key_pressed(Key::Space)) {
            return Ok(Flow::Close);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::BLACK))
            .show(ctx, |ui| {
                let own = egui::vec2(self.size.0 as f32, self.size.1 as f32) / self.scale;
                let mut rect = style::fit(ui.max_rect(), self.size);
                if rect.width() > own.x {
                    rect = egui::Rect::from_center_size(rect.center(), own);
                }
                // Whole pixels keep an image at its own size sharp.
                let ppp = ctx.pixels_per_point();
                let min = pos2(
                    (rect.min.x * ppp).round() / ppp,
                    (rect.min.y * ppp).round() / ppp,
                );
                let rect = egui::Rect::from_min_size(min, rect.size());
                match self.movie.as_mut().and_then(|movie| movie.frame(ctx)) {
                    Some(frame) => {
                        ui.painter()
                            .image(frame.id(), rect, style::UV, Color32::WHITE);
                    }
                    None => self.picture.paint(ctx, ui.painter(), rect),
                }
            });
        Ok(Flow::Keep)
    }
}

type Frame = (ColorImage, Duration);

/// Decodes a GIF a few frames ahead, never all of it. Dropping the receiver
/// ends the decoder.
struct Movie {
    frames: Receiver<Frame>,
    _decoder: Task<()>,
    shown: Option<TextureHandle>,
    next: Instant,
}

impl Movie {
    fn play(path: PathBuf) -> Self {
        let (tx, frames) = bounded(3);
        let _decoder = Task::start(move || {
            decode(&path, |frame| tx.send(frame).is_ok())?;
            Ok(())
        });
        Self {
            frames,
            _decoder,
            shown: None,
            next: Instant::now(),
        }
    }

    fn frame(&mut self, ctx: &Context) -> Option<&TextureHandle> {
        let now = Instant::now();
        if now >= self.next
            && let Ok((image, delay)) = self.frames.try_recv()
        {
            self.next = now + delay;
            match &mut self.shown {
                Some(texture) => texture.set(image, TextureOptions::LINEAR),
                None => {
                    let texture = ctx.load_texture("gif", image, TextureOptions::LINEAR);
                    self.shown = Some(texture);
                }
            }
        }
        let wait = self.next.saturating_duration_since(now);
        ctx.request_repaint_after(wait.max(Duration::from_millis(10)));
        self.shown.as_ref()
    }
}

/// Decodes in a loop until the frames are no longer wanted. A still image has
/// nothing to play.
fn decode(path: &Path, mut send: impl FnMut(Frame) -> bool) -> Result<()> {
    loop {
        let decoder = GifDecoder::new(BufReader::new(File::open(path)?))?;
        let mut count = 0;
        for frame in decoder.into_frames() {
            let frame = frame?;
            let delay = frame_delay(frame.delay().into());
            let image = frame.into_buffer();
            let size = [image.width() as usize, image.height() as usize];
            if !send((
                ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
                delay,
            )) {
                return Ok(());
            }
            count += 1;
        }
        if count < 2 {
            return Ok(());
        }
    }
}

/// Like browsers, play frames without a usable delay at 10 per second.
fn frame_delay(delay: Duration) -> Duration {
    if delay <= Duration::from_millis(10) {
        Duration::from_millis(100)
    } else {
        delay
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Delay, Frame, Rgba, codecs::gif::GifEncoder};

    #[test]
    fn gifs_loop_until_closed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("two.gif");
        let mut encoder = GifEncoder::new(File::create(&path).unwrap());
        for (color, delay) in [([255, 0, 0, 255], 50), ([0, 0, 255, 255], 0)] {
            let image = RgbaImage::from_pixel(4, 3, Rgba(color));
            let delay = Delay::from_numer_denom_ms(delay, 1);
            encoder
                .encode_frame(Frame::from_parts(image, 0, 0, delay))
                .unwrap();
        }
        drop(encoder);
        let mut frames = vec![];
        decode(&path, |frame| {
            frames.push(frame);
            frames.len() < 5
        })
        .unwrap();
        assert_eq!(frames.len(), 5);
        assert_eq!(frames[0].0.size, [4, 3]);
        assert_eq!(frames[0].1, Duration::from_millis(50));
        assert_eq!(frames[1].1, Duration::from_millis(100));
        assert_eq!(frames[0].0, frames[2].0);
        assert_ne!(frames[0].0, frames[1].0);
    }
}
