# Winshot porting guide (read fully before writing code)

Winshot is a **native Windows port of macshot** (`reference/macshot`, Swift/AppKit, GPL-3.0).
Stack: **C# 14 / .NET 10 / WPF**, x64, resident tray app. No Electron, no web views.

## 0. Product rules (non-negotiable)

1. **Everything the user sees and touches must match macshot** as closely as possible: layout, sizes,
   spacing, colors, corner radii, icons, wording, ordering of controls, menus, tooltips, keyboard and
   mouse behaviour, animations and timings. Read the Swift source for exact numbers and copy them.
2. **Never add UI** that macshot does not have: no new buttons, labels, text, text areas, pills,
   badges, banners, hints, onboarding, "coming soon" notes or debug UI. The only exceptions are the
   deliberate differences the maintainer decided on, listed in README.md → "Differences from macshot"
   (for example, several shortcuts per action). Don't add new ones on your own; propose them first.
3. **Only change text when the OS makes it unavoidable.** All strings go through `L("English key")`
   with the *exact macshot key*; `PlatformText` already rewrites macshot→Winshot, Finder→File Explorer,
   ⌘⇧⌥⌃ glyphs→Ctrl/Shift/Alt/Win, "menu bar"→"system tray", Retina→high-DPI, System Settings→Windows
   Settings. Do not hand-edit those words yourself; just call `L(...)`.
4. **macOS-only features with no Windows meaning are dropped silently**, not replaced with
   explanations: Screen Recording / Accessibility / Input Monitoring permission onboarding, Liquid
   Glass theme, Dock icon, Sparkle internals, "Move to Applications", Apple Translation provider,
   SF Symbol name entry. Hide the control, keep everything around it unchanged.
5. **Speed is a feature.** Capture-to-overlay must feel instant: reuse pre-created windows, keep
   images as frozen `BitmapSource`, never block the UI thread with encoding/IO, avoid per-mouse-move
   allocations (macshot's rule), cache rendered layers.

## 1. Build, run, test

```
dotnet = %USERPROFILE%\.dotnet\dotnet.exe   (SDK 10.0.404; not on PATH)
build:  "%USERPROFILE%\.dotnet\dotnet.exe" build Winshot.sln -c Debug
test:   "%USERPROFILE%\.dotnet\dotnet.exe" test tests/Winshot.Tests/Winshot.Tests.csproj
run:    src\Winshot\bin\Debug\net10.0-windows10.0.22621.0\win-x64\Winshot.exe
check:  Winshot.exe --selftest <outDir>    (headless checks + PNG renders, see Services/SelfTest.cs)
```
The build must finish with **0 errors** before you report back. Warnings are acceptable.
To see what scroll capture did on someone's PC, start Winshot with the environment variable
`WINSHOT_SCROLL_FRAMES` set to a folder: every session then saves its frames there (`scroll-<time>\NNN.png`)
with `steps.txt`, each frame's outcome and shift. Feed the frames to `ScrollStitcher` to replay a capture.
The agent shell may run in a non-interactive Windows session (no real desktop: screen capture
returns nothing). Verify UI by rendering elements offscreen to PNG (`RenderTargetBitmap`,
see `SelfTest`) and comparing with macshot screenshots in `reference/macshot/assets` and
`reference/macshot/website/assets`. Add headless checks for your area anywhere in your files as
`[SelfTestCheck("area.name")] public static string Name(string outDir) { ... }` (discovered by
reflection; run just yours with `Winshot.exe --selftest <outDir> <filter>`). Pure logic gets xUnit
tests in `tests/Winshot.Tests/<Area>/` (port the matching `reference/macshot/macshotTests` cases).

## 2. Layout and naming conventions

* One namespace for the whole app: `namespace Winshot;` (file-scoped). Mirrors the Swift module.
* Folder layout mirrors macshot: `Model/`, `Capture/`, `Services/`, `Upload/`, `UI/Overlay`,
  `UI/Editor`, `UI/Editor/Video`, `UI/Toolbar`, `UI/Tools`, `UI/Popover`, `UI/Windows`, plus
  `Platform/` (Win32 plumbing, foundation-owned).
* **One Swift file → one C# file with the same base name** (`OverlayView.swift` → `OverlayView.cs`).
  Swift extensions on our own types become `partial class` files (`OverlayView+Popovers.swift` →
  `OverlayView.Popovers.cs`).
* **Type names are identical to Swift.** Protocols keep their Swift name (no `I` prefix):
  `protocol OverlayViewDelegate` → `public interface OverlayViewDelegate`.
* **Members are PascalCase of the Swift name**: `var selectionRect` → `SelectionRect`,
  `func startAnnotation(at:)` → `StartAnnotation(Point at)`, `static let shared` → `Shared`.
  Enum cases PascalCase (`.filledRectangle` → `FilledRectangle`). Argument labels are dropped;
  if two Swift overloads collide after dropping labels, suffix the label (`Show(…)`, `ShowRelativeTo(…)`).
* Swift enums with associated values → abstract record + nested sealed records (see
  `ToolbarButtonAction`). Raw-value enums keep their raw values (they are persisted).
* Swift `struct` → C# `class` unless it is a small immutable value (then `record struct`). Be careful
  with value semantics: Swift structs copy on assignment; clone when the Swift code relied on it.
* Everything you port is `public` (simplifies cross-area wiring). Private Swift helpers stay `private`.
* Area-private helper classes you invent must be prefixed with your area name or be nested/private, so
  two areas never define the same new public type name.
* P/Invoke: put area-specific Win32 imports in your own `internal static class <Area>Native` (e.g.
  `RecordingNative`). Do not edit `Platform/Native.cs` (foundation) — duplicate imports across areas
  would collide.

## 3. Type mapping

| Swift / AppKit | C# / WPF |
|---|---|
| `CGFloat`, `Double`, `TimeInterval` | `double` |
| `Int` / `UInt32` / `Float` / `Bool` / `String` | `int` / `uint` / `float` / `bool` / `string` |
| `[T]`, `[K: V]`, `Set<T>` | `List<T>`, `Dictionary<K,V>`, `HashSet<T>` |
| `T?` | `T?` (nullable) |
| `NSPoint`/`CGPoint`, `NSSize`, `NSRect` | `System.Windows.Point`, `Size`, `Rect` (aliases `Point`, `Size`, `Rect`) |
| `NSColor` | `System.Windows.Media.Color` (`ColorExtensions.RGBA(r,g,b,a)`, `.WithAlpha(a)`, `.HSB`, `MacColors.SystemRed`) |
| `NSImage`, `CGImage` | `BitmapSource` (always `Freeze()`; DPI = 96 × scale, see `BitmapUtil`) |
| `NSBezierPath` / `CGPath` | `StreamGeometry` / `PathGeometry` (+ `Pen`) |
| `NSAttributedString` | `FormattedText` for drawing; a serializable run model for storage (Model area defines it) |
| `NSFont.systemFont(ofSize:weight:)` | `UIFonts.Typeface(weight)` + size (Segoe UI Variable); mono → `UIFonts.Monospaced` |
| `NSView` with `draw(_:)` | `FrameworkElement`/`Panel` subclass overriding `OnRender(DrawingContext)` |
| `NSWindow` / `NSPanel` | `Window` (`WindowStyle=None` for chrome-less panels) + `WindowExtensions` |
| `NSPopover` | `PopoverHelper` (Toolbar area) built on WPF `Popup` with macOS-style chrome + arrow |
| `NSMenu` (context / status menus) | `NativeMenu.Show(items, globalPixelPoint, ownerHwnd)` — real Win32 menus |
| `NSAlert` | `Alert` (native Task Dialog) |
| `NSSavePanel` / `NSOpenPanel` | `Microsoft.Win32.SaveFileDialog` / `OpenFileDialog` / `OpenFolderDialog` |
| `NSPasteboard` | `Clipboard` (on the UI thread; Services area owns image clipboard rules) |
| `UserDefaults.standard` | `Defaults` (same keys, same missing-value semantics) |
| `NotificationCenter.default` | `AppNotifications.Post/Observe` (string names = Swift names) |
| `DispatchQueue.main.async` / `asyncAfter` | `MainThread.Async(…)` / `MainThread.AsyncAfter(seconds, …)` |
| `DispatchQueue.global().async` | `Task.Run(…)` |
| `Timer.scheduledTimer` | `DispatcherTimer` |
| `URL` (file) | `string` path; web URLs → `Uri` or `string` |
| `Data` | `byte[]` / `Stream` |
| `UUID` / `Date` | `Guid` / `DateTime` (local) or `DateTimeOffset` when persisted |
| `Codable` | `System.Text.Json` with **lenient decoding** (see §6) |
| `NSWorkspace.open` / `activateFileViewerSelecting` | `Shell.Open` / `Shell.RevealInExplorer` |
| `os_log` / `#if DEBUG print` | `Log.Debug/Info/Warn/Error` |
| `L("…")`, `String(format: L("…"), …)` | `L("…")`, `LF("…", args)` (printf-compatible) |
| SF Symbols `NSImage(systemSymbolName:)` | `SymbolIcons.Image/Draw/Render("same.sf.name", …)`; `SymbolIcon` element |
| `NSScreen` | `ScreenInfo` |
| `backingScaleFactor` | `ScreenInfo.Scale` / `window.DpiScale` / `BitmapUtil.ScaleOf(bitmap)` |

## 4. Coordinates (the #1 source of porting bugs)

* AppKit views are **y-up** (origin bottom-left). WPF is **y-down** (origin top-left). Every vertical
  computation must be converted: AppKit `rect.maxY` (visual top) → WPF `rect.Top`; AppKit `minY`
  (visual bottom) → WPF `rect.Bottom`; "above the selection" means *smaller* y; "toolbar below the
  selection" means `selection.Bottom + gap`. Angles from `atan2(dy, dx)` flip sign; arrowheads,
  rotation handles and text baselines must be re-derived, not copied blindly. Test with renders.
* `GeometryExtensions` gives `MinX/MaxX/MidX/MinY(top)/MaxY(bottom)/MidY`, `InsetBy`, `OffsetBy`,
  `Integral`, `UnionWith`, `Intersects`… Never construct `Rect` with negative sizes (WPF throws):
  use `GeometryExtensions.RectFromPoints` / `SafeRect`.
* Units: macshot "points" = WPF **DIPs**. Pixels = DIPs × `ScreenInfo.Scale`.
* Monitor-crossing values (last selection, recording rect, window frames) are stored in **global
  physical pixels** (`ScreenInfo.PixelBounds` space). Per-monitor overlay views use local DIPs with
  origin at that monitor's top-left. Convert with `ScreenInfo.LocalToGlobalPixel/GlobalPixelToLocal`.
* Position windows on a specific monitor with `window.SetPixelBounds(Int32Rect)` (per-monitor-v2 safe),
  not `Left/Top`.

## 5. Foundation API (already in the repo — use, don't re-implement)

* `Defaults` — `Bool/Integer/Double/String/StringArray/IntArray/Data/Color/Json/Decode<T>`,
  `Has(key)`, `Set(key, value)`, `SetJson`, `Remove`, `Changed` event. File: `%APPDATA%\Winshot\settings.json`.
* `L/LF`, `LanguageManager.Shared` (40 macshot languages), `PlatformText` (`ShortcutDisplay`, `AppName`).
* `AppNotifications`, `MainThread`, `Log`, `AppPaths` (`DataDirectory` = Application Support,
  `HistoryDirectory`, `RecordingsDirectory`, `VideoProjectsDirectory`, `TempDirectory`), `AppInfo`,
  `Shell`, `AtomicFile`, `JsonOptions.Lenient`.
* `ScreenInfo` (monitors, cursor position, conversions), `ScreenGrabber` (BitBlt capture of monitors /
  global-pixel rects / single windows via PrintWindow, cursor compositing), `WindowList` (z-ordered
  visible windows with DWM frames, titles, app names; foreground title/app), `CapturedScreen`.
* `WindowExtensions`: `SetPixelBounds`, `PixelBounds`, `MakeToolWindow` (no taskbar/Alt-Tab),
  `MakeNonActivating`, `SetClickThrough`, `ExcludeFromCapture` (hide HUDs from screenshots and
  recordings), `SetTopmostLevel`, `OrderFrontRegardless`, `MakeKeyAndOrderFront`, `SetCornerPreference`,
  `SetDarkTitleBar`, `DpiScale`, `Screen`. `ForegroundHelper.ForceForeground/Activate`.
  `SystemAppearance.IsDarkMode/IsSystemDark/AccentColor`.
* `NativeMenu` + `NativeMenuItem` (title, action, checked, enabled, shortcut text, SF symbol image,
  submenus, lazy submenus). `TrayIcon`, `MessageWindow`, `GlobalHotkeys` (RegisterHotKey).
* `SymbolIcons` (SF Symbol name → Phosphor glyph; `"ph:<name>"` for direct Phosphor names;
  `SymbolIcons.Alias(sf, ph)` to add one), `SymbolIcon` element, `UIFonts`, `BitmapUtil`, `Alert`.
* `ToolbarDefinitions.cs` (already ported): `ToolbarButtonAction`, `ToolbarButton`,
  `ToolbarCustomAction(s)`, `ToolbarActionPreferences`, `HUDAppearance(+Extensions)`,
  `HUDSystemAppearanceObserver`, `ToolbarLayout` (colors: `BgColor`, `IconColor`, `AccentColor`,
  `LightBgColor`…, `UsesLightPalette`, `AppearanceIsLight`, `LabelColor`, `SecondaryLabelColor`,
  `BottomButtons(...)`, `RightButtons(...)`).
* `AnnotationEnums.cs` (already ported): `AnnotationTool` (raw values!), `LineStyle` (+`Apply(Pen)`,
  `ApplyFitted`), `RectFillStyle`, `NumberFormat` (+`Format`), `CensorMode`, `ArrowStyle`.
* `SaveDirectoryAccess`, `SaveActionPreference(.Current)`, `QuickCaptureMode(.Current)`.
* `AppController` (AppDelegate port, tray menu already built) + `CaptureMenuItemID`, `HotkeySlotName`.

## 6. Persistence rules (from macshot CLAUDE.md, still binding)

* Same `Defaults` keys as macshot's UserDefaults keys. Colors are stored as `#AARRGGBB` strings.
* Persisted models decode **leniently**: missing fields get defaults, unknown fields are ignored, one
  corrupt array element must not discard the file (custom `JsonConverter` or manual `JsonNode` parsing).
  Add optional fields; never rename persisted field names.
* Writes are atomic (`AtomicFile`). History writes are transactions (see macshot CLAUDE.md).
* Never lose a user's capture silently: surface failures (failure toast / `Alert`).

## 7. Platform decisions (macOS API → Windows API)

| macOS | Windows (decided) |
|---|---|
| ScreenCaptureKit screenshot | `ScreenGrabber` (GDI BitBlt of the DWM-composed desktop) |
| ScreenCaptureKit recording | **Windows.Graphics.Capture** (`GraphicsCaptureItem` for a monitor via `IGraphicsCaptureItemInterop.CreateForMonitor`, free-threaded frame pool, `IsBorderRequired=false` after `GraphicsCaptureAccess.RequestAccessAsync(Borderless)` where available, `IsCursorCaptureEnabled` per setting), D3D11 via **Vortice.Direct3D11** |
| AVAssetWriter H.264/AAC | **Media Foundation Sink Writer** via **Vortice.MediaFoundation** (hardware H.264 encoder with DXGI device manager; AAC audio) |
| system audio capture | WASAPI loopback (**NAudio.Wasapi**); exclude Winshot's own sounds with process-loopback exclusion (`ActivateAudioInterfaceAsync` + `PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE`) when available |
| microphone | WASAPI capture (NAudio.Wasapi), device list from MMDeviceEnumerator |
| webcam | `Windows.Media.Capture.MediaCapture` + `MediaFrameReader` (or MF SourceReader) |
| AVFoundation decode / composition | MF Source Reader (Vortice.MediaFoundation) → D3D11/BGRA frames; per-frame scene rendering with **Direct2D** (Vortice.Direct2D1) |
| Core Image filters | CPU pixel ops on BGRA spans (parallel/SIMD) or Direct2D effects; WPF `BlurEffect` only for on-screen previews |
| Vision OCR | `Windows.Media.Ocr.OcrEngine` (user profile languages; pick engine per requested language when installed) |
| Vision barcodes | **ZXing.Net** (QR + common 1D/2D) |
| Vision face/person detection | ONNX Runtime (on the CPU, or a GPU through DirectML where `InferenceDevices` timed it faster; models are unloaded after 60 s unused, since on a GPU they hold up to 3 GB of video memory) running models shipped with the app: RetinaFace (MobileNetV2) for faces, with YuNet proposing faces too small for it (`FaceDetection`; `Windows.Media.FaceAnalysis.FaceDetector`, which misses small and turned faces, only when the model is absent) and YOLOX-S, "person" class only, for people (`PersonDetector`, which adds the head and shoulders of faces it missed) |
| Vision text rectangles (Auto-Redact) | Windows OCR plus PaddleOCR's PP-OCRv5 mobile text detector (`TextDetection`): the detector proposes regions, Windows OCR confirms them on the whole image or on a crop, and ink gaps keep icons beside labels out (`TextFinder`) |
| Vision foreground mask (remove background) | ONNX Runtime (CPU or DirectML GPU, as above) running an ISNet/U²-Net style salient-object model shipped with the app |
| Speech → captions | `System.Speech.Recognition` (`SetInputToWaveFile`, dictation grammar), on-device |
| Carbon global hotkeys | `GlobalHotkeys` (RegisterHotKey); `LowLevelHotkeys` (WH_KEYBOARD_LL) for PrtScn and chords Windows or another app holds; over administrator windows, `ElevatedHelper` + `Winshot-Elevated.exe` (Run as administrator, see RELEASING.md) |
| CGEvent taps (clicks/keystrokes) | low-level hooks `WH_MOUSE_LL` / `WH_KEYBOARD_LL` (no permission needed) |
| CGWindowList | `WindowList` |
| AX elements (element snap) | UI Automation (`System.Windows.Automation` / UIAutomationClient COM) |
| CGEvent scroll injection | `SendInput` mouse wheel |
| NSSharingServicePicker | Windows Share UI (`DataTransferManager` via `IDataTransferManagerInterop.ShowShareUIForWindow`) |
| SMAppService login item | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value |
| macshot:// URL scheme | `winshot://` (installer registers it; arguments arrive in `AppController.HandleExternalCommand`) |
| `.macshot` project files | `.winshot` (single-file container, lenient decoding, same logical fields as `MacshotProjectArchive`) |
| Sparkle | GitHub Releases check; Sparkle's update window (`UpdateAlertController`: release notes from the release's Markdown, Skip This Version, Remind Me Later, Install Update); signed component updates (`UpdateComponents`, `Winshot-Apply.exe`), the signed installer before 1.0.6 or as fallback |
| NSSound / capture sound | bundled short WAV played via `System.Media.SoundPlayer` / `MediaPlayer`, never blocking |
| Keychain (upload secrets) | DPAPI (`ProtectedData`, CurrentUser) stored in `Defaults` as base64 |

## 8. Rendering guidance (WPF)

* Custom-drawn chrome (overlay, toolbars, HUDs, popovers) uses `OnRender`/`DrawingContext`. Use
  `DrawingVisual` layers for things that change at different rates (static annotations vs. the one being
  dragged vs. selection chrome) so a mouse move never re-renders everything.
* Freeze brushes, pens, geometries you reuse. Set `RenderOptions.BitmapScalingMode` explicitly
  (NearestNeighbor for zoomed pixels/loupe, HighQuality otherwise). Use `SnapsToDevicePixels` for hairlines.
* HUD/toolbars that must not appear in captured pixels call `ExcludeFromCapture()`.
* Fonts: `UIFonts.System` (SF Pro → Segoe UI Variable), same point sizes and weights as macshot.
* Native look for system things: Win32 menus (`NativeMenu`), Task Dialog (`Alert`), Windows file dialogs,
  WPF tooltips. Everything macshot custom-draws stays custom-drawn to match macshot.

## 9. Working in parallel (area agents)

* You own only the files listed for your area. Do not edit other areas' files or the foundation files
  listed in §5 — if you truly need a foundation change, describe it in your report instead.
* When your code needs a type/member owned by **another area that is being ported in parallel**, write a
  minimal placeholder in `src/Winshot/_Stubs/<YourArea>.Stubs.cs`, named and shaped **exactly** as the
  Swift API translated by these rules, with bodies that `throw new NotImplementedException()` or return a
  harmless default, each marked `// STUB(<owner area>)`. Stubs are deleted at integration, so never put
  real logic there. Keep stubs minimal (only members you call).
* You may add NuGet `PackageReference`s to `src/Winshot/Winshot.csproj`; list them in your report.
* Commit early and often on your branch (`port/<area>`); the final commit must build with 0 errors.
* Final report: files created; public entry points other areas/integration must call; stubs you created;
  packages added; macshot features you could not reproduce and why; how you verified.
