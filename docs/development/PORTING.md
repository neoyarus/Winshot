# Developing Winshot in Rust

The workspace targets 64-bit Windows. It uses a native tray, Win32 windows, egui, Direct3D 12 and a CPU renderer. The executable embeds the icon, application manifest, Phosphor glyphs and all 40 language tables under `src/Winshot`. The previous Windows implementation remains in the Git history before the Rust rewrite.

## Building and checking a change

Use the MSVC Rust toolchain and the Windows SDK. Rust 1.98.1 was used for the initial port. Build from the repository root.

```powershell
cargo build --locked -p winshot
cargo test --locked -p winshot-canvas
cargo test --locked -p winshot -- capture::
cargo run --locked --release -p winshot -- --settings
```

Use an FFmpeg build with ffprobe and H.264 support for Studio. Set `WINSHOT_FFMPEG_DIR` to its bin directory for tests. For models and the corresponding ONNX Runtime, use the staging command in the [release guide](RELEASING.md). A release binary resolves those libraries beside the executable and the five models under `Resources\Models`. A bare Cargo build can still capture, annotate, use Windows OCR, save and reopen projects.

## Workspace map

| Crate in `crates/` | Responsibility |
|---|---|
| `app` | Entry point, tray, global shortcuts, native windows, overlay, history, pins, Settings, clipboard and sharing |
| [`elevated`](../../crates/elevated/README.md) | Opt-in administrator helper, task lifecycle, signed installation checks and local protocol |
| `canvas` | Annotation model, undo, hit testing, editable layers, measurements, text and compositing |
| `imaging` | Color adjustments, presentation frames, boundary snapping and scroll stitching |
| `resources` | Translation tables, language selection and vector icons |
| `storage` | Image formats, filenames, editable projects and history revisions |
| `vision` | Windows OCR, QR and barcode scanning, detection models, redaction suggestions and translation |
| `recording` | Windows Graphics Capture, audio and webcam input, Media Foundation encoding and pointer data |
| `studio` | Video editing, playback, captions, source metadata, timeline and export |
| `upload` | Upload providers, authorization, local secret storage and cancellation |
| `update` | Version checks, signed manifests, staging, update applier and release-only signing tool |

## Window lifecycle

The main thread initializes OLE. The tray thread claims the single-instance mutex, registers shortcuts, and sends commands through the host's channel. When every window is closed the host waits for messages without retaining a rendering device. An incoming command starts another on-demand winit session.

Each window owns an egui context. The GPU renderer maps managed texture IDs into separate ranges for those contexts. Reset canvas view resources when moving a document to another window. Keep its undo stack, calibration and edited pixels. Timed views should request their next repaint explicitly. The host can stay idle between input, asynchronous completions and repaint deadlines.

Set `WINSHOT_SOFTWARE=1` before starting the app to use the software renderer. The headless test and Windows session zero use that renderer automatically. Release DirectWrite and Direct2D thread resources before OLE shutdown.

## Coordinates and pixels

Desktop and capture rectangles use physical pixels and can have negative origins. The capture overlay freezes the virtual desktop once. Convert global coordinates to its local image before cropping, and map both edges to egui points for drawing. An editable canvas keeps its own pixels-per-point scale. Zoom changes the view, never the exported pixel dimensions.

A recording is confined to one monitor. Its MP4 dimensions are even. The setup camera's free center uses the original bottom-left convention on disk and top-left coordinates while rendering. Video time excludes pauses. Keep shortcut labels separate from text input.

## Files and recovery

- Settings are sparse JSON under `%APPDATA%\Winshot`. Preserve unfamiliar fields. Portable exports omit secrets and device-specific paths.
- An editable `.winshot` project can contain an uncensored source image, annotations, effect parameters and a flattened preview. Use the rendered composite for normal output. If the editable data is damaged, open the flattened image as a new document so an ordinary save cannot replace the original.
- History writes, deletes and retention run through a bounded queue. Keep them in submission order. If there is no intact rendered result for an edited image, fail a quick copy or upload instead of disclosing the source.
- Studio edits stay under `%LOCALAPPDATA%\Winshot\VideoProjects`. The MP4, `.winshot.json` pointer data and separate camera file belong together. See the [Studio guide](../../crates/studio/README.md) for older recordings.

## Offline UI regression

```powershell
powershell -ExecutionPolicy Bypass -File scripts\test-ui.ps1
powershell -ExecutionPolicy Bypass -File scripts\test-ui.ps1 -Binary dist\rust-1.0.0\publish\Winshot.exe
```

The script creates a new results directory under `target`. It renders test windows into PNGs, draws arrows and numbered markers over a synthetic capture of Settings, checks selected pixel bounds, round-trips an editable project and verifies redaction and history. Two native sessions create and close offscreen windows. Use `-OffscreenOnly` to omit native window creation. A failing check returns a nonzero exit code. Read `result.json` and `stderr.log` in that directory.

The ordinary tests use synthetic frames, test servers and temporary data. The following command verifies a local package without installing it. It checks every file against the inventory, checks the installer hash if present, and runs the isolated UI test.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\test-package.ps1 -BuildDir dist\rust-1.0.0 -Native
```

The optional `-Native` switch verifies copies of the packaged app and administrator helper with a test key and exercises the local Windows pipe. It uses a simulated input handler without installing a task or requesting elevation. It also builds the vision and Studio test programs, runs them beside copies of the packaged models, runtime libraries and FFmpeg, and leaves results under `target`. Use a Windows installation with English OCR and face analysis. The speaker test remains disabled.

## Interactive checks

On a test Windows desktop, check shortcuts while other applications are focused, capture across mixed-DPI displays, and switch between annotation and moving the selection. Verify that a detached editor and a pin retain their contents. Exercise automatic scrolling in both directions. Record a short clip with consent to use the chosen microphone and camera, pause and resume, and compare the preview with the final file. Check device removal, codec failures, and clipboard and share targets. Use test accounts for network workflows.

An offscreen test cannot establish live device behavior, cross-process focus or GPU driver compatibility. Use the [administrator helper checks](../../crates/elevated/README.md#interactive-verification) on a signed release to cover UAC, automatic reconnection and interaction with administrator windows. Protected Windows desktops remain outside capture.
