# winshot-studio

The Studio video editor for recordings: preview, timeline, inspector and export, drawn into any egui `Ui`.

## API

```rust
let mut studio = winshot_studio::Studio::open(path)?;   // reads the video with ffprobe
studio.show(ui);                                        // every frame, fills the available space
if let Some(file) = studio.take_export() { /* offer copy, upload, reveal */ }
studio.is_busy();    // an export or a transcription is running
studio.is_dirty();   // edited since it was opened or last exported
```

- `open` blocks for as long as ffprobe takes, usually about 0.1 s. Its error text can be shown to the user.
- `show` starts the background work on its first call and asks for repaints itself.
- `take_export` returns each finished export once.
- Dropping a `Studio` cancels an export, ends its child processes and saves the project. Its threads can hold the
  video open for a moment longer.
- `is_dirty` is about exporting, not about losing work: edits are saved on their own after 1.2 s and on drop.

The parent owns the window: size (980×640 or more works best), title bar, and closing. Studio uses the context's
proportional and monospace fonts and does not change any global style. Dialogs run on their own thread, without a
parent window.

## Needs

`ffmpeg` and `ffprobe`, looked for in `WINSHOT_FFMPEG_DIR`, then beside the app, in an `ffmpeg` folder beside the
app, and on the `PATH`. MP4 export uses libx264, or the Media Foundation software encoder when FFmpeg was built
without it. Hardware encoders are avoided on purpose, because a faulty driver would take the export down.

Captions use the speech recognizer built into Windows, and need a speech language to be installed.

## Recording files

Studio opens ordinary videos directly. For a recording called `name.mp4`, it also looks for two optional files.

- `name.winshot.json` contains pointer samples (`ms`, `x`, `y`, `click`) and keyboard shortcuts (`ms`, `label`).
  The recorder's `cursor_in_video`, `clicks_in_video` and `shortcuts_in_video` flags prevent duplicate overlays.
  The optional `scale` sizes the pointer, with 1.5 corresponding to 150%. Studio also reads the earlier
  `cursorInVideo`, `clicksInVideo`, `shortcutsInVideo` and `displayScale` keys. The Windows pointer style uses
  recorded icons and hot spots from `cursor_shapes`. Ring and Dot replace the icon while keeping the same motion.
- `name.camera.mp4` contains the separate camera track. The JSON can name a different file in the same folder
  and supply its `camera_frame` and `camera_shape`. A nested `camera` object with `file`, `frame` and `shape`
  also works. A `camera_placement` array records movement and resizing in seconds of recorded video.
  Each entry stores time `t`, center `x` and `y` as fractions from the top left, and size `s` as a fraction
  of the shorter side. Preview and export follow this track. A missing or unreadable track falls back
  to the fixed frame.

### Older WPF recordings

Keep the session folder and its original UUID name together when moving a WPF recording. Open the main MP4
named by the folder's version 1 `session.json`. A matching named JSON sidecar takes precedence. Otherwise Studio
reads the session's `cursor.mstl` v1 track, including pointer positions, clicks, display scale and pause timing.
This import is read-only. It ignores partial files and stops at the last complete event in a damaged stream.
The binary track limit is 64 MiB.

Studio builds labels from recognized shortcuts and non-text commands such as Tab, arrow keys and F5.
**Shortcuts only** hides standalone commands and commands modified only by Shift. Studio skips recorded text,
ordinary typing and ambiguous Ctrl+Alt combinations that could represent AltGr. Studio follows recorded pointer changes
and uses a standard arrow for missing or unreadable cursor images. If the
session has `camera.mp4`, Studio follows the position and size in `camera-placement.json` during preview and export.
It reads up to 8 MiB, keeps the first 50,000 distinct times, and interpolates moves up to 250 ms apart. Across
longer gaps the camera stays in place until the next sample. Adjusting Size or Position or dragging the camera
sets a fixed placement. Turn on **Original** under Camera to restore the recording's movement. **Starts at**
shifts the recorded video and its movement together. A replacement camera video uses the fixed placement.

Studio saves edits under `%LOCALAPPDATA%\Winshot\VideoProjects`. Exports go beside the recording as
`name edited.mp4` unless the user picks a place. Studio leaves the recording and the session files unchanged.

## Keys

Space play, arrows step a frame, Shift+arrows or J a second, K pause, L play, Home and End, I and O trim, Z zoom,
C cut, T text, Delete, Escape, Ctrl+Z, Ctrl+Y or Ctrl+Shift+Z, Ctrl+S save, Ctrl+Shift+S save as, Ctrl+E export.

## Tests

`cargo test -p winshot-studio` makes its own videos with FFmpeg and drives the editor in a windowless egui context.
Two tests are ignored by default: `the_speaker_keeps_time` opens the sound output, and `snapshots` writes pictures
of the editor to the folder in `WINSHOT_STUDIO_SNAPSHOTS`.
