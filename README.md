# Winshot

Native Windows screenshot & screen recording tool — a Windows port of
[macshot](https://github.com/sw33tLie/macshot) by sw33tLie, keeping its UI, UX and feature set:
capture & annotate, OCR & QR, translate, auto-redact, background removal, beautify, scroll capture,
pins, floating thumbnails, history, uploads (imgbb / Google Drive / S3), screen & GIF recording and the
Studio video editor.

Built with C# / .NET 10 / WPF. Lives in the system tray; no Electron.

## Install

Run `Winshot-Setup-<version>.exe` (per-user install, no administrator rights). It registers the
`winshot://` URL scheme and `.winshot` editable projects. Uninstalling keeps your settings, history
and recordings (`%APPDATA%\Winshot`, `%LOCALAPPDATA%\Winshot`), like macshot keeps its Library data.

## Shortcuts

macshot's ⌘ shortcuts map to Ctrl on Windows (⌘⇧X → Ctrl+Shift+X, ⌘C → Ctrl+C, …), ⌥ → Alt.
Each action can have up to four global shortcuts (Settings → Shortcuts: click one to change it, + to add another),
and PrtScn can be one of them. Capture Area defaults to Ctrl+Shift+X, PrtScn and Win+Shift+S, and Winshot launches at
login by default (unlike macshot), so it replaces Snipping Tool's keys as soon as it's installed. Combinations Windows or another app already uses (Win+Shift+S, PrtScn,
a graphics driver's Ctrl+Shift+S) are taken over while Winshot runs, with a low-level keyboard hook like PowerToys uses.

## Windows differences (unavoidable ones only)

- Menu bar icon → system tray icon; Finder → File Explorer; Retina → high-DPI wording.
- macOS-only items are absent: permission onboarding, Liquid Glass, Dock behaviour, Apple's on-device
  translation (Google Translate is used), SF Symbol names for the tray icon (presets remain).
- Icons: SF Symbols may not be used outside Apple platforms, so the closest Phosphor glyphs (MIT) are used.
- OCR uses Windows OCR (install a language's OCR pack in Windows Settings to recognise that language);
  QR via ZXing; background removal via a bundled ISNet model and Auto-Redact's people via a bundled YOLOX-S
  model (ONNX Runtime), since Windows has no built-in subject or person detection.
- HEIC / AVIF saving needs Microsoft's HEIF / AV1 codec extensions; without them Winshot saves PNG.
- Recording uses Windows.Graphics.Capture + Media Foundation. Hardware H.264 encoders that are known to
  crash (AMD Adrenalin 32.0.32029.2010's `amdh264enc64.dll`), or that ever crashed Winshot, are bypassed in
  favour of the Windows software encoder (see `src/Winshot/Capture/HardwareEncoderPolicy.cs`,
  `tools/EncoderProbe`).

## Build

```
%USERPROFILE%\.dotnet\dotnet.exe build Winshot.sln -c Release
%USERPROFILE%\.dotnet\dotnet.exe test tests/Winshot.Tests/Winshot.Tests.csproj
powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1 -Version 1.0.0
```

The installer script runs the tests, fetches the AI models (`scripts/fetch-models.ps1`; set `WINSHOT_PYTHON`
to a Python with `onnx` + `onnxconverter-common` to store them as FP16), publishes a self-contained ReadyToRun
build and packages it with Inno Setup 6. Releases also publish component updates, so installed copies download only
the parts that changed ([releasing](docs/development/RELEASING.md)).

Run headless checks with `Winshot.exe --selftest <outDir> [filter]`. The desktop-session helpers
`scripts/ui.ps1` and `scripts/run-interactive.ps1` use `--devtest`, which requires
`-p:WinshotDevTools=true` in Release builds. See the [porting guide](docs/development/PORTING.md).

## License

Winshot is licensed under [GPL-3.0](LICENSE). See the [macshot attribution and modification notice](NOTICE.md)
and the [third-party notices and licenses](THIRD-PARTY-NOTICES.md).
