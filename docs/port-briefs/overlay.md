# Area: overlay — the capture overlay (macshot's core interaction surface)

Branch: `port/overlay`. Stubs file: `src/Winshot/_Stubs/overlay.Stubs.cs`.
This is the largest and most important area (~13k lines of Swift). Work methodically through the whole file in order; commit after each MARK section compiles.

## Swift sources → C# targets (paths relative to `reference/macshot/macshot/`)
- `UI/Overlay/OverlayView.swift` (11k lines) → `src/Winshot/UI/Overlay/OverlayView.cs` plus partial files per MARK region, e.g. `OverlayView.Drawing.cs`, `OverlayView.Mouse.cs`, `OverlayView.Keyboard.cs`, `OverlayView.Selection.cs`, `OverlayView.Toolbar.cs`, `OverlayView.Annotations.cs`, `OverlayView.UndoRedo.cs`, `OverlayView.Output.cs`, `OverlayView.Zoom.cs`, `OverlayView.ToolOptions.cs`, …
- `UI/Overlay/OverlayView+Popovers.swift` → `OverlayView.Popovers.cs`
- `UI/Overlay/OverlayView+WindowSnapping.swift` → `OverlayView.WindowSnapping.cs`
- `UI/Overlay/OverlayWindowController.swift` → `OverlayWindowController.cs` (incl. `OverlayWindow`, `CaptureAnnotationData`, the delegate interfaces)
- Tests: port `macshotTests/OverlayAutoSelectionTests.swift` and the overlay parts of `OverlayCanvasTests.swift` into `tests/Winshot.Tests/Overlay/` where they are headless-testable.

## Decisions already made
- `OverlayView` is a WPF `Panel`/`Canvas` subclass: `OnRender` draws what `draw(_:)` draws; real child elements are the toolbar strips (`ToolbarStripView`), tool options row (`ToolOptionsRowView`), resolution box, text editor, etc., positioned like macshot positions its subviews. Pipeline order exactly as macshot: screenshot → dim mask outside selection → selection + 8 handles + size label → annotations (cached composite when not actively drawing) → toolbars → zoom label (fades) → HUDs.
- **Speed**: render layers separately (`DrawingVisual` children): background screenshot (never re-rendered while the overlay is up), committed-annotation layer (re-rendered only when annotations change), live layer (the annotation being drawn/dragged, snap guides), chrome layer (dim + selection + handles + hover/snap highlight). No per-mousemove allocations of brushes/pens/geometries for static things; freeze and reuse. Mouse move → only the affected layers invalidate.
- `OverlayWindow`: borderless (`WindowStyle=None`, `ResizeMode=NoResize`, `AllowsTransparency=false` — it is opaque because it shows the frozen screenshot), `Topmost`, `ShowInTaskbar=false`, tool window, covering exactly one monitor via `SetPixelBounds(screen.PixelBounds)`. One controller per monitor, **pooled and pre-created** (macshot `rebuildOverlayPool` / `pooledController(for:)` / prewarm) so showing it after a hotkey is instant: setting a new screenshot + `Show()` must not rebuild the visual tree.
- Window snapping: candidates from `WindowList.Snapshot()` taken before the overlay appears (global pixels → convert to this monitor's local DIPs), z-order respected, same Tab / F behaviour, same highlight drawing. Element mode: UI Automation `AutomationElement.FromPoint` (run off the UI thread with a timeout; cache per hover point), honour `browserElementSnapEnabled`. Skip the macOS Accessibility permission prompts entirely (Windows needs none) — don't show permission UI.
- Boundary snap (selection edges snap to strong color edges, Alt to bypass instead of Option) uses `BoundarySnapIndex` (model area) — stub its API from the Swift signature.
- Zoom (scroll wheel + Ctrl+wheel/precision touchpad pinch → WPF `ManipulationDelta` or `MouseWheel`), pan while zoomed, clickable zoom label with editable percentage, Ctrl+0 reset — same limits (min 1.0× in overlay, 0.1×–8× in editor mode via override points).
- Keyboard: map macOS shortcuts with Cmd→Ctrl, Option→Alt (Enter confirm, Ctrl+C copy, Ctrl+S save, Ctrl+Z / Ctrl+Shift+Z undo/redo, Ctrl+0, Esc, Delete/Backspace, Tab snap mode, F full screen, Shift constrain, Space reposition, arrow-key nudge, single-key tool shortcuts via `ToolShortcutManager` + `KeyboardShortcutMatcher` (settings area — stub), configurable undo/redo via `EditorCommandShortcutManager` (stub)). Right-click on a line/arrow adds an anchor; right-click quick color wheel (ColorWheelRenderer) as in macshot.
- Popovers & right-click menus: use `PopoverHelper` (toolbar area — stub with the Swift API shape) and `NativeMenu` for NSMenu context menus (owner = overlay window handle).
- Cursor management is imperative like macshot (`UpdateCursorForPoint` on mouse move); crosshair/resize/move cursors via WPF `Cursors`, custom cursors (e.g. color sampler, marker preview) via `SymbolIcons.Render` → `Cursor` from a .cur stream.
- Output paths (`compositedImage()` etc.) render at `captureDrawRect` size in **pixels** (`ScreenInfo.Scale`), not DIPs, with annotations, effects and beautify (BeautifyRenderer from services — stub). Respect every CRITICAL coordinate rule in reference `CLAUDE.md` (captureDrawRect vs bounds, viewToCanvas/canvasToView, editor mode override points).
- Recording mode, scroll capture HUD hooks, OCR/translate/auto-redact actions, upload, pin, detach-to-editor: call through `OverlayViewDelegate` / `OverlayWindowControllerDelegate` exactly as Swift does (app/other areas implement them).
- Undo/redo: same `UndoEntry` cases and grouping rules.

## Deliverable checks
- Build 0 errors, tests pass.
- `[SelfTestCheck("overlay.render")]`: build an `OverlayView` offscreen with a synthetic screenshot, a selection, toolbars (using stubs is fine) and a few annotations; render to `overlay.png`. Also verify headless hit-testing / selection state machine in xUnit.
