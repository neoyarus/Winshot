# winshot-studio

The Studio video editor for recordings: preview, timeline, inspector and export, drawn into any egui `Ui`.

## API

```rust
let mut studio = winshot_studio::Studio::open(path)?;   // prepares a stable copy and probes it
studio.show(ui);                                        // every frame, fills the available space
if let Some(action) = studio.take_action() { /* handle copy, upload, reveal or share */ }
studio.is_busy();    // an export or a transcription is running
studio.is_dirty();   // edited since it was opened or last exported
```

- `open` copies and probes the input. The Winshot host runs `prepare_with_progress` on a worker and
  attaches the result with `from_prepared`. Returning false from the callback cancels the copy.
- `show` starts the background work on its first call and asks for repaints itself.
- `show_window` adds the integrated Windows caption controls. Send its Close request through the same
  project-save and cancellation checks as a native close, and forward Menu to the Windows system menu.
- `configure` reads Studio defaults and the recording destination from the app. Merge the changed keys
  from `take_preferences` back into the user's current settings. Use `set_command_keys` for editor undo and redo.
- `draw_textures` lets the preview stay on the graphics card when the window is drawn with Direct3D 11.
  Without it, or when it fails, pictures arrive as ordinary egui textures.
- `take_export` reports finished saves. `take_action` delivers clipboard and upload files individually.
  Hold the `StudioFile` until the upload finishes, or call `keep_for_clipboard` after a successful copy.
- Dropping a `Studio` cancels an export, ends its child processes and saves the project. Its threads can hold the
  video open for a moment longer.
- Edits autosave after 1.2 seconds. Call `save_project` when closing so write errors can be reported.
  `needs_save` tracks unsaved edits and `is_dirty` tracks changes since opening or the last successful export.

The parent owns the window: size (980×640 or more works best), title bar, and closing. Studio uses the context's
proportional and monospace fonts and does not change any global style. Dialogs run on their own thread, without a
parent window.

## Needs

`ffmpeg` and `ffprobe`, looked for in `WINSHOT_FFMPEG_DIR`, then beside the app, in an `ffmpeg` folder beside the
app, and on the `PATH`. MP4 export uses libx264, or the Media Foundation software encoder when FFmpeg was built
without it. Hardware encoders are avoided on purpose, because a faulty driver would take the export down.

Windows decodes ordinary 8-bit 4:2:0 videos on the graphics card, for the preview and for exports. FFmpeg decodes
everything else and takes over at the same frame when Windows fails. Both give the same frames and colors.

Captions use the speech recognizer built into Windows and need a speech language to be installed.
Recognition works on local 50-second chunks. Edited MP4 exports preserve separate audio tracks.
The export panel shows a size estimate for Medium and Low when H.264 source bitrate and cadence permit it.

## Recording files

Studio opens ordinary videos directly. For a recording called `name.mp4`, it also looks for two optional files.

- `name.winshot.json` contains pointer samples (`ms`, `x`, `y`, `click`) and keystrokes (`ms`, `label`).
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

Studio first checks its private `VideoProjects` directory. If there is no matching saved project, it can
open `name.project.json` from a validated WPF recording session. On the first edit it saves a private
project and copies any session-owned background it needs. Original session metadata stays in place.

## Saving and copying

Winshot saves into the configured recording directory as `name.mp4` or `name.gif`, numbering collisions
from 2. It offers Save As when the folder is unavailable. Standalone widgets without application settings
retain the `name edited.mp4` fallback. Copy and Upload reuse a current saved export or render a temporary
file. These commands do not mark the project as exported.

Only a confirmed Save As can replace an existing file. Saving over the original keeps an unedited copy
in `Editor Sources\<UUID>\<filename>` beside the recording. If the file changed while it was open or
while the export ran, choose another name. A separate camera track cannot be overwritten by an export.

## Keys

Space play, arrows step a frame, Shift+arrows or J a second, K pause, L play, Home and End, I and O trim, Z zoom,
C cut, T text, Delete, Escape, Ctrl+Z, Ctrl+Y or Ctrl+Shift+Z, Ctrl+C copy, Ctrl+S save, Ctrl+Shift+S save as,
Ctrl+E export, plus and minus zoom the timeline. Double-click a selected title to edit on the preview.
Enter commits, Shift+Enter adds a line and Escape cancels.

## Tests

`cargo test -p winshot-studio` makes its own videos with FFmpeg and drives the editor in a windowless egui context.
Two tests are ignored by default: `the_speaker_keeps_time` opens the sound output, and `snapshots` writes pictures
of the editor to the folder in `WINSHOT_STUDIO_SNAPSHOTS`.
