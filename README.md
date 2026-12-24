# Winshot for Windows

<p align="center"><img src="assets/winshot-icon.svg" width="106" alt="Winshot"></p>

**This branch contains the Rust edition of Winshot.** Capture a region, annotate it in place, and press Ctrl+C to copy the result. Use the same tools in a separate editor, reopen a capture from history, or record a screen and edit it in Studio. Winshot is based on [macshot](https://github.com/sw33tLie/macshot) by sw33tLie.

[Build and run](#build-and-run) · [Keyboard shortcuts](#keyboard-shortcuts) · [Privacy](PRIVACY.md) · [Security](SECURITY.md) · [Development](docs/development/PORTING.md)

![Rust capture overlay with arrows and numbered markers on Winshot Settings](assets/preview-rust.png)

## Build and run

Use 64-bit Windows 10 version 2004 or later, or Windows 11. Install the Rust MSVC toolchain, Visual Studio C++ Build Tools with the Windows SDK, and Git. The workspace uses Rust 2024. The reference build uses Rust 1.98.1 on `x86_64-pc-windows-msvc`.

```powershell
git switch rustshot
cargo build --locked --release -p winshot
.\target\release\Winshot.exe --settings
```

Winshot lives in the notification area. Launching it again opens Settings. Quit a running copy of the previous Windows edition before trying this one. Both use the same single-instance message window, settings and capture history. A second launch can forward its arguments to the already running copy.

For a complete build with Studio, model files and the native inference libraries, install Inno Setup 6 and use an FFmpeg distribution with `ffmpeg.exe`, `ffprobe.exe` and its license.

```powershell
$env:WINSHOT_FFMPEG_DIR = 'C:\ffmpeg\bin'
powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1
```

The script runs the tests, builds the app and update helper, fetches the five models and runtime libraries, and writes a per-user installer and a runnable `publish` directory under `dist\rust-<version>`. Keep the packaged files together. The build does not install, sign or publish anything. See [packaging and releases](docs/development/RELEASING.md) for the available switches. The Rust installer, update manifests and release tags are distinct from the earlier Windows releases.

## Keyboard shortcuts

| Default | Action |
|---|---|
| Ctrl+Shift+X, Print Screen or Win+Shift+S | Select an area or window |
| Ctrl+Shift+F | Select the screen under the pointer |
| Ctrl+Shift+S | Quick capture using your save and copy preference |
| Ctrl+Shift+T | Select text, a QR code or a barcode |
| Ctrl+Shift+R | Set up a recording or stop the active recording |
| Ctrl+Shift+H | Show history |

Change global bindings under **Settings → Shortcuts**. Before selecting, Tab cycles window, element and free selection. F selects the full display and R recalls the previous region. Use the resolution menu for a fixed size or aspect ratio. While dragging, Alt bypasses edge snapping. After selection, hold Space to move, press S to adjust to nearby edges, or press E to open the editor. Escape cancels.

Once you have a selection, the default tool keys are as follows.

| Keys | Tools or actions |
|---|---|
| V, P, A, L | Select and move, pencil, arrow, line |
| R, O, M | Rectangle, ellipse, marker |
| T, N, G | Text, numbered marker, stamp |
| B, H, I | Censor, highlight, color picker |
| F, U | Pin, upload |
| Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y | Undo, redo |
| Ctrl+C, Ctrl+S | Copy, save |

### Capture and edit

- Drag across displays for one image, or start a scrolling capture to stitch a long page. Recordings use one display.
- Draw arrows, lines, freehand strokes, shapes and numbered markers. Add formatted text, stamps, highlights, a magnifier or measurements. Select an annotation to change it or undo it.
- Crop, flip, zoom, paste another image or add another capture in the editor. Adjust color, add a frame and shadow, or remove the background.
- Find text with Windows OCR and scan QR codes locally. Installed Windows language packs determine OCR coverage. Translation sends the requested text to Google Translate.
- Save PNG, JPEG or WebP. HEIC and AVIF depend on installed Windows encoders. Winshot falls back to PNG if a codec is unavailable.
- Pin a capture above other windows, use the floating preview, share through Windows, or choose an upload to ImgBB, Google Drive or S3-compatible storage.

**Check redactions before sharing.** Automatic detection can miss details. Editable `.winshot` files and history can contain the original pixels beneath a censor. Share a flattened export when the recipient should see only the edited result.

### Recording and Studio

Select a region, choose MP4 or GIF, then click **Record**. The setup bar controls frame rate, delay, microphone, system audio, click effects, shortcut labels, webcam placement and what happens on stop. Right-click the microphone or camera to pick a device. Drag the camera bubble to move it and use the handle or Alt+wheel to resize it. Audio is disabled for GIF. Use the tray icon or recording controls to stop.

Studio supports cuts, speed changes, freezes, zooms, titles, blur, camera placement, cursor effects, captions and MP4 or GIF export. It follows recorded camera movements and Windows pointer changes. An editable GIF session keeps an MP4 source until export. Keep the source, pointer data and any separate camera track together. [Studio compatibility notes](crates/studio/README.md#older-wpf-recordings) explain how older Windows recordings are imported.

### Windows integration

The Rust app uses Win32, Windows Graphics Capture, Media Foundation, DirectWrite and an egui interface rendered through Direct3D 12 or a software fallback. The original icons and 40 language tables are embedded.

To use shortcuts, recording effects and scrolling capture over administrator windows, turn on **Settings → General → Run as administrator**. The option appears for accounts that can approve elevation for themselves while Winshot runs with normal permissions. Windows asks once to install a separate helper. Winshot itself keeps its normal permissions. Secure desktops such as the UAC prompt remain outside capture.

The helper requires a [signed Rust release](docs/development/RELEASING.md#optional-administrator-helper). Winshot verifies the installed files before requesting consent. The Rust edition has its own opt-in, separate from older Winshot installations. If the helper disconnects, ordinary shortcuts return automatically. Use **Retry** to reconnect. Turning the option off stops the helper. Uninstalling Winshot offers to remove its scheduled task.

The app accepts local image, video and `.winshot` paths and the commands `--capture`, `--fullscreen`, `--history`, `--record`, `--stop-recording` and `--settings`. The installer offers `winshot://` link handling. File associations and the Rust login entry are managed separately from the previous edition.

## Verify a build

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
powershell -ExecutionPolicy Bypass -File scripts\test-ui.ps1
```

The UI check renders synthetic captures, a framed image, the editor at two sizes, recording setup and Settings. It also exercises repeated native-window sessions away from the desktop. It uses temporary settings and history and bypasses tray registration, real capture and uploads. After packaging, run `scripts\test-package.ps1` to check the installer, files and packaged executable. See the [development guide](docs/development/PORTING.md) for media prerequisites and device-specific checks.

## License

[GPL version 3](LICENSE) · [Attribution and modifications](NOTICE.md) · [Third-party components](THIRD-PARTY-NOTICES.md)
