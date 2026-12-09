# Winshot

<p align="center">
  <img src="assets/winshot-icon.svg" alt="Winshot logo" width="200"/>
</p>

<p align="center">
  <b>The feature-rich open-source screenshot tool for Windows.</b><br>
  <br>
  19+ annotation tools, screen recording with a full video editor, OCR + translation,<br>
  auto-redact PII, scroll capture, beautify — all native, all free.<br>
  <br>
  A Windows port of <a href="https://github.com/sw33tLie/macshot">macshot</a> by sw33tLie.
</p>

<p align="center">
  <a href="https://github.com/neoyarus/Winshot/releases/latest">Download</a> · <a href="https://github.com/neoyarus/Winshot/releases">Release notes</a> · <a href="https://github.com/neoyarus/Winshot/blob/main/PRIVACY.md">Privacy</a> · <a href="https://github.com/neoyarus/Winshot/blob/main/SECURITY.md">Security</a>
</p>

<p align="center">
  <img src="assets/preview.png" alt="Winshot capture overlay with an arrow, numbered markers, pixelate, blur, a highlighter, a measurement, a magnifier, text and emoji stamps over Wikipedia's Print Screen article" width="700"/><br>
  <sub>Captured page: <a href="https://en.wikipedia.org/wiki/Print_Screen">Print Screen</a> on Wikipedia, <a href="https://creativecommons.org/licenses/by-sa/4.0/">CC BY-SA 4.0</a></sub>
</p>

<p align="center">
  <img src="assets/preview-studio.png" alt="Winshot Studio video editor — background, pointer, zoom, keystrokes, camera and captions, with a timeline for zooms, cuts and titles" width="700"/>
</p>

---

### Why Winshot?

- **Capture & annotate in one flow** — select a region, draw arrows/text/shapes/blur, copy to clipboard. One hotkey, zero friction.
- **Screen recording with built-in editor** — record any area or full screen as MP4/GIF with system audio + microphone. Frame, zoom, cut and caption your take in Studio and export without leaving the app.
- **Scroll capture** — select a region and scroll. Winshot stitches it into one seamless tall (or wide) image automatically.
- **Upload anywhere** — one-click upload to Google Drive, imgbb, or any S3-compatible service (Cloudflare R2, AWS S3, MinIO, etc.). Link copied to clipboard instantly.
- **Lightweight & native** — lives in your system tray. Built with C# and WPF, not a web browser in disguise.
- **40 languages** — English, 中文, 日本語, 한국어, Deutsch, Français, Español, Italiano, Português, العربية, हिन्दी, and 29 more. Auto-detects your system language.

---

## Install

Download `Winshot-Setup-<version>.exe` from [Releases](https://github.com/neoyarus/Winshot/releases/latest) and run it. It installs for your user account only, so no administrator rights are needed. Winshot updates itself; turn on **Check for beta updates** in Settings to get pre-releases.

Uninstalling keeps your settings, history and recordings (`%APPDATA%\Winshot`, `%LOCALAPPDATA%\Winshot`).

---

## Quick Start

1. Launch Winshot — it appears in your system tray and starts with Windows from then on
2. Press `Ctrl+Shift+X` (or `PrtScn`, or `Win+Shift+S`) to capture
3. Drag to select, annotate with the toolbar, press `Ctrl+C` to copy
4. Press `Esc` to cancel

---

<details>
<summary><b>All Features</b></summary>

### Capture
- **Instant capture** — global hotkey freezes your screen, select any region
- **Window snap** — hover over a window and click to capture it exactly; `Tab` toggles snap, `F` for full screen
- **Resolution & aspect presets** — set an exact pixel size or lock an aspect ratio (1:1, 4:3, 16:9, 9:16, …) before or after selecting; editable width/height fields
- **Boundary snap** — selection edges snap to strong color edges (UI lines, window borders) while dragging or resizing; hold `Alt` to bypass
- **Scroll capture** — auto-detects vertical or horizontal scrolling, stitches the frames, live preview panel beside the capture region
- **Capture delay** — 3/5/10/30 second countdown before capture, set from the tray menu. Escape to cancel.
- **Multi-monitor** — captures all screens simultaneously; drag a selection across screens for a stitched image
- **Quick save** — `Ctrl+Shift+S` to select and save/copy instantly without annotation. Enter key also saves/copies based on preference.
- **Quick OCR** — `Ctrl+Shift+T` to select and extract text instantly
- **Move mode (optional)** — turn on **Settings → General → Start captures in move mode** and dragging inside a new selection repositions it until you pick an annotation tool; Space and the Move Selection button move the area at any time

### Annotation Tools
- **Arrow** — 5 styles: single, thick/banner, double, open, tail; flip direction toggle; right-click to add anchor points for complex curves
- **Shapes** — rectangle and ellipse with 3 fill modes (stroke, stroke+fill, fill), corner radius slider
- **Text** — rich formatting (bold/italic/underline/strikethrough), resizable text box, left/center/right alignment, background fill & outline colors, click to re-edit
- **Pencil & Marker** — freeform drawing with optional smoothing; smart marker mode snaps to text lines via OCR
- **Numbered markers** — auto-incrementing (1/I/A/a formats), with optional pointer cone
- **Stamp / Emoji** — 21 quick emojis, 100+ in categorized picker, or load any image
- **Censor (Pixelate / Blur / Solid / Erase)** — unified redaction tool with 4 modes: pixelate, Gaussian blur, solid color fill, or smart erase that samples surrounding colors for invisible content removal. Auto-redact PII (emails, phones, credit cards, SSNs, API keys), auto-detect faces and people, or draw in "Text Only" mode to censor just the text in a region
- **Measure** — pixel ruler with px/pt toggle; hold `1` or `2` for auto-measure
- **Loupe** — 2x magnifier
- **Highlight (spotlight)** — drag a region to keep it bright while dimming the rest; adjustable dim strength and solid/dashed border
- **Color sampler** — eyedropper to pick any color; right-click to copy hex; auto-saves to custom palette slots
- **Space to reposition** — hold Space while drawing to move the shape without changing its size
- **Rotation** — rotate shapes via handle, Shift for 90° snaps
- **Click-to-select** — click any annotation to select it, then edit properties (stroke, style, fill), drag to move, resize via handles, rotate, or delete — all without switching tools

### Screen Recording
- **MP4 (H.264)** up to 120fps or **GIF** (5/10/15fps)
- **System audio capture** — toggle on/off, excludes Winshot's own sounds
- **Microphone recording** — record voice narration alongside screen capture
- **Mouse click highlights** — visual ripple on clicks during recording
- **Selection border** — visible capture region outline during recording
- **Tray stop button** — stop recording from the tray icon (appears even if the icon is hidden)
- **Quick settings popover** — change format, FPS, and post-recording action on the fly without opening Settings
- **Studio video editor** — background frame, smoothed pointer, auto and manual zooms, keystrokes, webcam bubble and captions; a timeline for cuts, speed changes, freezes, titles and blur; export as MP4 or GIF, copy, upload, or show in File Explorer

### Output & Upload
- **Formats** — PNG, JPEG, HEIC, WebP, AVIF with quality slider (HEIC and AVIF need Microsoft's HEIF / AV1 extensions; without them Winshot saves PNG)
- **Google Drive** — sign in once, uploads to a private folder (defaults to "winshot", configurable in Settings)
- **imgbb** — anonymous image hosting with shareable links
- **S3-compatible** — upload to Cloudflare R2, AWS S3, MinIO, DigitalOcean Spaces, Backblaze B2, etc.
- **High-DPI downscale** — optional 1x export for smaller files
- **sRGB color profile** — optional embedding for cross-display consistency

### Editor Window
- Standalone resizable window with full annotation tools, beautify preview
- **Add Capture** — capture additional screen regions and compose them into a single image, drag to reposition
- **Paste image** — `Ctrl+V` drops a clipboard image into the canvas as a draggable layer
- **Editable projects** — save a capture with live annotations as a `.winshot` file and reopen it later
- Crop (with rule-of-thirds grid), flip H/V, zoom 0.1x–8x
- Top bar with pixel dimensions, zoom dropdown (presets, fit canvas, zoom in/out)

### Beautify
- Window frame with shadow and gradient background
- 30 gradient styles including 7 mesh gradients, adjustable padding/corner radius/shadow

### Image Effects (Adjust)
- Non-destructive adjustments: Brightness, Contrast, Saturation, Sharpness
- 8 presets: Noir, Mono, Sepia, Chrome, Fade, Instant, Vivid
- Works independently or combined with Beautify
- Live preview in the overlay

### Other
- **OCR & QR** — extract text with Windows OCR (install a language's OCR pack in Windows Settings to recognise it), auto-copy to clipboard, translate to 30+ languages, Google AI Search; also reads QR codes with open/copy/scan actions
- **Invert colors** — one-click color inversion, apply twice to revert
- **Background removal** — on-device, with a bundled ISNet model
- **Pin to screen** — floating always-on-top window
- **Floating thumbnail** — auto-dismiss preview with Copy/Save/Pin/Edit/Upload
- **Screenshot history with editable annotations** — tray submenu + drop-down history panel (`Ctrl+Shift+H`). Re-open any capture in the editor with live annotations preserved — edit, then press Done to save back. Drag-and-drop and right-click actions
- **QR & barcode detection** — inline Open/Copy actions
- **Snap alignment guides** — annotations snap to midlines and edges
- **Custom tray icon** — use the default or a built-in preset
- **Auto-updates** — signed updates that download only the parts of Winshot that changed

</details>

<details>
<summary><b>Keyboard Shortcuts</b></summary>

**Global hotkeys** (configurable in Settings → Shortcuts; each action can have up to four)

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+X`, `PrtScn`, `Win+Shift+S` | Capture Area |
| `Ctrl+Shift+F` | Capture Full Screen |
| `Ctrl+Shift+S` | Quick Capture (instant save) |
| `Ctrl+Shift+T` | Capture OCR (instant text extraction) |
| `Ctrl+Shift+R` | Record Area |
| `Ctrl+Shift+H` | Show History Panel |

Shortcuts Windows or another app already uses (`PrtScn`, `Win+Shift+S`, a graphics driver's `Ctrl+Shift+S`) are taken over while Winshot runs.

**General** (during capture)

| Shortcut | Action |
|---|---|
| `Enter` | Confirm (save or copy based on preference) |
| `Ctrl+C` | Copy to clipboard |
| `Ctrl+S` | Save to file |
| `Ctrl+Z` / `Ctrl+Shift+Z` or `Ctrl+Y` | Undo / Redo |
| `Ctrl+0` | Reset zoom to 1x |
| `Esc` | Cancel / close popover |
| `Delete` | Remove selected annotation |
| `Tab` | Toggle window snap mode |
| `F` | Capture full screen (snap mode) |
| `Shift` (while drawing) | Constrain to straight lines / perfect shapes |
| `Space` (while drawing) | Reposition shape without changing size |
| `Right-click` on line/arrow | Add anchor point for multi-point curves |

**Tool shortcuts** (active after selecting a region — customizable in Settings → Shortcuts)

| Key | Tool |
|---|---|
| `V` | Select & Edit |
| `A` | Arrow |
| `L` | Line |
| `P` | Pencil |
| `M` | Marker |
| `R` | Rectangle |
| `O` | Ellipse |
| `T` | Text |
| `N` | Number |
| `B` | Censor (Pixelate/Blur) |
| `H` | Highlight (spotlight) |
| `I` | Color Sampler |
| `G` | Stamp / Emoji |
| `S` | Adjust Selection |
| `E` | Open in Editor |
| `F` | Pin |
| `U` | Upload |

</details>

---

## Differences from macshot

Winshot keeps macshot's UI, UX and feature set. Every difference is deliberate and listed here.

**Required by Windows**

- Menu bar icon → system tray icon; Finder → File Explorer; ⌘ → `Ctrl`, ⌥ → `Alt`; Retina → high-DPI wording.
- macOS-only items are absent: permission onboarding, Liquid Glass, Dock behaviour, Apple's on-device translation (Google Translate is used), SF Symbol names for the tray icon (presets remain).
- Icons: SF Symbols may not be used outside Apple platforms, so the closest Phosphor glyphs (MIT) are used.
- OCR uses Windows OCR; QR via ZXing; background removal via a bundled ISNet model and Auto-Redact's faces and people via bundled RetinaFace, YuNet and YOLOX-S models (ONNX Runtime, on the GPU through DirectML where that is faster than the CPU), since Windows has no built-in subject or person detection and its face detector misses small and turned faces. People also include the head and shoulders of any face found outside them. Auto-Redact's text also uses a bundled PP-OCRv5 text detector to find what Windows OCR misses (short words, light text on colour, the first letters of words), keeping only what Windows OCR confirms as text so icons are left alone.
- Recording uses Windows.Graphics.Capture + Media Foundation. Hardware H.264 encoders that are known to crash (AMD Adrenalin 32.0.32029.2010's `amdh264enc64.dll`), or that ever crashed Winshot, are bypassed in favour of the Windows software encoder.
- Settings credits the original ("Based on macshot by sw33tLie") where macshot says "Made by sw33tLie".
- While an app running as administrator is in front (Task Manager, an admin terminal), Windows doesn't tell Winshot about PrtScn or about shortcuts it took over from Windows or another app. There, only shortcuts no other app uses work, unless Run as administrator is on (below). Task Manager with "Always on top" on stays above every other app's windows, Winshot's capture overlay included; turn that off to select over it.

**Chosen for Windows users**

- Shortcuts: each action can have up to four global shortcuts (Settings → Shortcuts adds +, × and reset controls), and Capture Area also defaults to PrtScn and Win+Shift+S, the keys Windows users already press for screenshots. Shortcuts that Windows or another app already uses are taken over while Winshot runs.
- Winshot launches at login by default, so its capture shortcuts work after every sign-in.
- Auto-Redact and Remove Background show macshot's OCR activity indicator while they run: without a fast GPU, the bundled models can take a second or more, where Apple's are near-instant.
- Settings → General → Run as administrator (administrator accounts only): a small helper, installed with one UAC prompt, makes shortcuts, the keystroke and click overlays, Studio's click effects and scroll capture work while an app running as administrator is in front. Winshot itself keeps running with normal rights.

---

## Build from source

```
%USERPROFILE%\.dotnet\dotnet.exe build Winshot.sln -c Release
%USERPROFILE%\.dotnet\dotnet.exe test tests/Winshot.Tests/Winshot.Tests.csproj
powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1 -Version 1.0.0
```

The installer script runs the tests, fetches the AI models (`scripts/fetch-models.ps1`; set `WINSHOT_PYTHON`
to a Python with `onnx` + `onnxconverter-common` to store them as FP16), publishes a self-contained ReadyToRun
build and packages it with Inno Setup 6. Releases also publish component updates, so installed copies download only
the parts that changed ([releasing](docs/development/RELEASING.md)).

Run headless checks with `Winshot.exe --selftest <outDir> [filter]`; `scripts/make-readme-images.ps1` regenerates
the images above. The desktop-session helpers `scripts/ui.ps1` and `scripts/run-interactive.ps1` use `--devtest`, which
requires `-p:WinshotDevTools=true` in Release builds. See the [porting guide](docs/development/PORTING.md).

---

## Requirements

Windows 10 version 2004 or later, or Windows 11 (x64).

## License

[GPLv3](LICENSE). See the [macshot attribution and modification notice](NOTICE.md) and the
[third-party notices and licenses](THIRD-PARTY-NOTICES.md).
