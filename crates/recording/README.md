# winshot-recording

Records part of a screen to MP4 or GIF on Windows: Windows Graphics Capture for the picture, WASAPI for sound, FFmpeg's
x264 for the video, Media Foundation for AAC and the MP4 file, and a built-in GIF encoder. Without FFmpeg, Windows' own
H.264 encoder does the work and takes about three times the CPU time.

```rust,no_run
use winshot_recording::{Config, Interrupted, Recorder};

fn main() -> anyhow::Result<()> {
    let config = Config { fps: 60, system_audio: true, ..Config::default() };
    // Physical pixels of the virtual desktop. `.gif` makes a GIF, anything else an MP4.
    let recorder = Recorder::start(config, "take.mp4".into(), 100, 100, 1280, 720)?;
    recorder.pause();
    recorder.resume();
    println!("{:?}", recorder.elapsed());
    match recorder.stop() {
        Ok(path) => println!("saved {}", path.display()),
        Err(error) => match error.downcast_ref::<Interrupted>() {
            Some(kept) => println!("{}, but {} was kept", kept.reason, kept.path.display()),
            None => println!("nothing was saved: {error:#}"),
        },
    }
    Ok(())
}
```

## Recorder

| Call | What it does |
| --- | --- |
| `Recorder::start(config, path, x, y, width, height) -> Result<Recorder>` | Returns once capturing has begun. Refuses to overwrite a file and creates missing folders. |
| `pause(&self)`, `resume(&self)`, `is_paused(&self)` | Paused time is absent from the video, the sound and the sidecar. |
| `elapsed(&self) -> Duration` | Length so far, without pauses. |
| `live_camera(&self) -> Option<LiveCamera>` | Access the recording's own camera stream and adjust its placement. |
| `live_effects(&self, highlight, scale) -> Option<LiveEffects>` | Preview the already enabled recording effects. A recording has one preview receiver. |
| `region(&self) -> Region` | What is really recorded: clipped to one screen, with even sides. |
| `is_finished(&self) -> bool` | True when the recording ended by itself. Poll it, then call `stop` to get the reason. |
| `warnings(&self) -> Vec<String>` | Problems that did not end the recording, such as a missing camera or an unplugged microphone. |
| `stop(self) -> Result<PathBuf>` | Finishes the file. |
| `stop_with_warnings(self)` | Returns the result and all warnings, including those from the last samples. |
| `stop_with_progress(self, FnMut(f64)) -> Result<PathBuf>` | The same, with 0 to 1 while a GIF is made. |
| `cancel(self)` | Stops and deletes everything. |

- `Recorder` is `Send + Sync`. `start` and `stop` block, so call them away from the UI thread.
- Dropping a `Recorder` stops it and keeps the MP4.
- If the screen is unplugged or changes resolution, the disk has less than 256 MB free, or the computer goes to sleep,
  the file is completed and `stop` returns an `Interrupted` error with its path.
- Windows of the app itself appear in the recording unless they use
  `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)`.

## Winshot sessions

The desktop app records each take to `Recordings/<id>/<name>.mp4` under its local data directory.
The adjacent `session.json` records the original filename, creation time and status. Save and Reveal copy
from that private take to the chosen destination. GIF conversion also preserves the take. Opening a GIF
recording in Studio loads the editable MP4 and selects GIF for export. A recording with microphone and
system tracks offers independent volume controls, Merge Audio and Keep Separate.

Calling `Recorder::start` directly with a GIF path still produces a standalone GIF. The application uses
the MP4 entry point and calls the conversion or mixing functions separately for cancellation and recovery.

## Config

`Config` is `Default + Clone + Serialize + Deserialize`, and missing JSON fields use the defaults.

| Field | Default | |
| --- | --- | --- |
| `fps` | 30 | 1 to 120. |
| `quality`, `bitrate` | `High`, `None` | x264 keeps the quality constant and `bitrate` is its limit. `None` picks one from the size, rate and quality. |
| `hardware_encoder` | true | AMD drivers from 32.0.32029.2010 on crash while encoding and always use a software encoder. |
| `system_audio`, `microphone` | false | System sound leaves out this process's own sounds where Windows supports it. |
| `microphone_device` | `None` | An ID from `microphones()`. |
| `audio_tracks` | `Separate` | Microphone first, then system. `Mixed` combines both into one track in `stop`. |
| `microphone_volume`, `system_volume` | 1.0 | Used by `Mixed`, 0 to 2. |
| `show_cursor` | true | Draws the pointer into the video. |
| `highlight_clicks` | false | Draws a ring at each click into the video. |
| `show_shortcuts` | false | Draws shortcut labels into the video. |
| `show_all_keystrokes` | false | Includes ordinary keys and held modifiers in the live and baked overlays when keystrokes are enabled. |
| `write_sidecar` | true | Writes the JSON file described below. |
| `record_shortcuts` | false | Adds completed keystrokes to that file for Studio. |
| `webcam` | `None` | Device, shape, position, size, mirroring, and `Baked` or `SeparateFile`. |
| `gif` | 15 fps, scale 1 | Used for `.gif` paths, which have no sound and no sidecar. |

For a recording that opens in Studio, use `show_cursor: false`, `highlight_clicks: false`, `show_shortcuts: false` and
`WebcamOutput::SeparateFile`, so Studio can draw them itself.

## Live camera

Use `WebcamPreview` for the setup screen. Stop it and wait for `poll_finished` before starting a recording.
During recording, clone the handle returned by `Recorder::live_camera()`. It shares the existing stream.

- `region()` returns the effective recording bounds in physical desktop pixels. `frame()` returns the bubble's
  square in physical pixels relative to that rectangle's upper-left corner.
- `set_frame(frame)` moves and resizes the bubble. Its shorter side determines its size, limited to 2–4096 pixels
  and the available recording area. Baked recordings use this position on subsequent camera frames.
- `take_preview()` takes the latest `WebcamPreviewFrame`. Its premultiplied RGBA pixels already include the
  configured shape and mirroring. The preview worker accepts frames only while idle and keeps one result up
  to 640 × 640. A slow UI can skip frames without holding up the camera writer.
- `is_finished()` becomes true on stop, cancellation or camera failure. An unavailable camera leaves the screen
  recording running. Check `Recorder::warnings()` for details.

## Other functions

- `microphones()` and `cameras()` list devices as `Device { id, name }` without opening them.
- `EndpointMeter::start(device)` reads the existing Windows peak indicator without opening a microphone stream.
- `LevelMeter::start(device, on_level)` reports the microphone's peak level until dropped.
- `convert_to_gif(source, output, fps, scale, progress)`: `progress` returns false to cancel.
- `mix_audio(source, output, volumes)` combines the audio tracks without re-encoding the video.
- `mix_audio_with_progress(source, output, volumes, progress)` also supports cancellation before publication.
- `video_info(path)` returns the size, duration and number of audio tracks.
- `Sidecar::load(video)` and `Sidecar::path_for(video)` read the file below.

## Sidecar

Saved beside an MP4 as `video.with_extension("winshot.json")`:

```json
{
  "cursor": [{ "ms": 0, "x": 640, "y": 360, "click": false }],
  "keys": [{ "ms": 1200, "label": "Ctrl+C" }],
  "version": 1, "width": 1280, "height": 720, "fps": 60, "scale": 1.5, "duration_ms": 5000,
  "cursor_in_video": false, "clicks_in_video": false, "shortcuts_in_video": false,
  "audio": ["microphone", "system"],
  "camera": "take.camera.mp4",
  "camera_frame": { "x": 1088, "y": 528, "width": 180, "height": 180 }, "camera_shape": "circle",
  "camera_placement": [
    { "t": 0, "x": 0.9203125, "y": 0.8583333333333333, "s": 0.25 },
    { "t": 2.5, "x": 0.35, "y": 0.7, "s": 0.3 }
  ]
}
```

- `ms` counts from the first frame, without pauses. `x` and `y` are video pixels and can lie outside the video.
- The pointer rests at a sample until the next one. `click` is true only where a button goes down.
- Editable pointers may include `cursor_shapes`. Its `images` array contains small base64 PNGs with a two-coordinate
  `hotspot` in physical pixels. Each `events` entry gives `ms` and a one-based image `id`. Zero means the default
  arrow. Only icons inside the capture region are sampled. Winshot stores up to 128 shapes and 100,000 changes.
- `scale` is the recorded screen's scale. The `camera` fields exist only for a separate camera file, which starts at
  the same moment as the video.
- `camera_frame` is the initial rectangle. `camera_placement` starts at time zero even for a stationary camera.
  Each `t` is in **seconds** excluding pauses. The center `x` and `y` are fractions of the video width and height,
  measured from the top left. The side `s` is a fraction of the shorter dimension. Moves during a pause share
  one timestamp. Long tracks are thinned to at most 50,000 samples, keeping the first and last positions.
- Readers should ignore fields they do not know.

### Keystroke recording

Winshot follows keystrokes during a recording when you enable `show_shortcuts` or both `write_sidecar` and
`record_shortcuts`. The overlay shows combinations with Ctrl, Alt or Win by default. The all-keystrokes mode
also shows typing, standalone commands and held modifiers. Editable recordings store completed keys, including
ordinary typing, for Studio. Held modifier indicators are shown during recording.

The optional administrator helper supplies shortcut and special-key labels, plus clicks inside the recording
region. Local recording continues if the helper is unavailable.

## How it works

One thread owns the graphics device and the encoder. Capture threads only send it messages.

- **Frames** are cropped and converted to NV12 on the graphics card. A still screen writes one frame a second. Effects
  read back only the pixels they cover.
- **Memory** is bounded: two captured frames, at most 1024 queued messages, five seconds of sound before the first
  frame, and 128 MB of frames waiting for the encoder. After that, frames are skipped. Pointer samples go to disk.
- **Sound** is stamped with the same clock as the frames. Gaps become silence, so tracks stay in sync.
- **Encoding** runs in an `ffmpeg.exe` that gets raw frames through a pipe and returns one picture for each, before the
  next frame is due. The recording thread adds the times and writes the file. If FFmpeg ends, it is started again and gets
  the unfinished frames once more. If that fails too, the recording ends with everything up to then.
- **Crashes** lose at most about the last ten seconds, because the MP4 is written in fragments.

## Dependencies

`windows` and `windows-core` 0.62, `anyhow` 1, `serde` 1 and `serde_json` 1. Tests also use `image` 0.25 to decode GIFs.

`cargo test -p winshot-recording` encodes synthetic frames and tones. It never captures the screen, sound, a camera or
input.
