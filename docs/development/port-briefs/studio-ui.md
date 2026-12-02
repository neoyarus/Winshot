# Area: studio-ui — the Studio video editor window

Branch: `port/studio-ui`. Stubs file: `src/Winshot/_Stubs/studio-ui.Stubs.cs`.

## Swift sources → C# targets (paths relative to `reference/macshot/macshot/`)
- `UI/Editor/VideoEditorWindowController.swift`, `VideoEditorWindowController+Export.swift` → `src/Winshot/UI/Editor/VideoEditorWindowController.cs`, `VideoEditorWindowController.Export.cs`
- `UI/Editor/Video/`: VideoEditorChrome, VideoEditorDocument, VideoEditorStyle, VideoInspectorView, VideoStageView, VideoTimelineView → `src/Winshot/UI/Editor/Video/`
- Tests → `tests/Winshot.Tests/StudioUI/`: undo snapshot / gesture grouping logic of `VideoEditorDocument` and any timeline hit-testing logic that is pure.

## Decisions already made
- Target look: `reference/macshot/assets/preview-studio.png` and `reference/macshot/website/assets/video-editor-mac-studio.png` — dark window with left icon rail + inspector (Background / Pointer / Zoom / Keystrokes / Camera / Captions panes), stage with "Auto"/"Crop" controls, top bar with undo/redo, title + size subtitle, Copy and Export buttons, and the bottom timeline (Add menu, Auto Zoom, time display, transport buttons, volume, zoom −/Fit/+, ruler, thumbnail strip, zoom/cut/text tracks with colored segment pills exactly as drawn there). Match every number in `VideoEditorStyle.swift`.
- Window: standard resizable Windows window with dark title bar (`SetDarkTitleBar(true)`); macOS traffic lights are the OS window buttons on Windows (that is the unavoidable OS difference) — everything else inside the window matches macshot. Keyboard shortcuts with Cmd→Ctrl.
- `VideoEditorDocument`: single source of truth (one `VideoProject`), views observe it; undo = stack of encoded project snapshots with `BeginGesture()/EndGesture()` grouping; autosave rules.
- Controls inside the inspector use the macOS-styled controls from the toolbar area (`MacControls` factory + `MacControlStyles.xaml`: toggles, sliders with value labels, segmented controls, pop-up buttons) — stub `MacControls` with the API described in the [toolbar brief](toolbar.md) if it isn't there yet. Popovers via `PopoverHelper` (toolbar area, stub), menus via `NativeMenu`.
- Timeline: custom-drawn WPF elements (`OnRender`) for ruler, thumbnail strip (thumbnails generated asynchronously from the engine), segment tracks with drag/resize/split, playhead scrubbing, zoom/fit, snapping — same interactions and hit targets as Swift.
- Stage (`VideoStageView`): shows the engine's rendered preview frame (studio-engine owns rendering and playback — stub `VideoRenderPlanner`, `VideoEditorPlayback`, `VideoEditorExporter`, `VideoProject` etc. per their Swift APIs) plus interactive overlays drawn by the UI (zoom frame drag, text editing on double-click, crop handles, camera bubble drag).
- Export flow (`+Export`): Copy / Export menu, quality options, size estimates, Save As (`SaveFileDialog`), Show in File Explorer, upload (intelligence area — stub), progress UI (`MediaExportProgressController` — editor area, stub).
- Opening: from recordings (after a take, "Open in editor") and "Open Video..." in the tray menu — expose a static entry `VideoEditorWindowController.Open(string videoPath)` (and whatever Swift exposes) for the app area.

## Deliverable checks
- Build 0 errors; tests pass.
- `[SelfTestCheck("studio.ui")]`: render the full editor window with a stubbed preview frame and sample project (several segments on each track) to PNG, in each inspector pane; compare against the macshot Studio screenshot and iterate until it matches closely.
