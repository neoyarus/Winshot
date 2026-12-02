# Area: editor — editor window, pins, floating thumbnails, history panel, toasts

Branch: `port/editor`. Stubs file: `src/Winshot/_Stubs/editor.Stubs.cs`.

## Swift sources → C# targets (paths relative to `reference/macshot/macshot/`)
- `UI/Editor/DetachedEditorWindowController.swift`, `EditorTopBarView.swift`, `EditorView.swift`, `EditorDragHandleView.swift`, `CenteringClipView.swift` → `src/Winshot/UI/Editor/`
- `UI/Windows/PinWindowController.swift`, `FloatingThumbnailController.swift`, `HistoryOverlayController.swift`, `UploadToastController.swift`, `MediaExportProgressController.swift`, `CountdownView.swift` → `src/Winshot/UI/Windows/`
- Tests: port testable parts of `macshotTests/AnnotationPersistenceTests` that concern editor saves only if they don't belong to model; otherwise focus on self-test renders.

## Decisions already made
- `EditorView` subclasses `OverlayView` (overlay area — stub `OverlayView` with only the members/override points you use, copying the Swift signatures) and uses the override points described in reference `CLAUDE.md` ("Editor mode", "CRITICAL — Overlay vs Editor coordinate rules", "DetachedEditorWindowController"). Zoom/pan/centering = WPF `ScrollViewer` + a centering container (CenteringClipView equivalent) with `LayoutTransform` scale; 0.1×–8×; document margin rule (`editorDocumentMargin`).
- Editor window: standard titled, resizable Windows window (dark title bar via `SetDarkTitleBar` when the chrome is dark) containing the macshot top bar (crop, flip H/V, zoom dropdown with presets/fit/in/out, pixel dimensions, drag handle that drags the edited image out as a file — WPF `DragDrop.DoDragDrop` with a temp PNG file — click to copy), toolbars from the toolbar area placed in the container (`chromeParentView` rule), Save Project / Save Project As (Ctrl+Shift+S / Ctrl+Alt+Shift+S), dirty-state title, Done/Save & Close behaviour, Add Capture, paste image (Ctrl+V) as a layer. Static `ActiveControllers` list. On close call `AppController.Shared.ReturnFocusIfNeeded()` (app area — stub).
- `PinWindowController`: borderless always-on-top floating window (`WindowStyle=None`, `Topmost`, tool window, never steals focus on show — `OrderFrontRegardless`), drag to move, scroll/pinch to zoom, opacity, rounded shadowed look, context menu (`NativeMenu`) and every action macshot offers, pin placement setting (`pinPlacement`: screen center vs original capture position — global pixels).
- `FloatingThumbnailController` (1.4k lines): bottom-corner thumbnail stack with slide-in animation, hover reveals Copy/Save/Pin/Edit/Upload/close buttons, drag-out as file, auto-dismiss timer (`thumbnailAutoDismissSeconds`), stacking (`thumbnailStacking`), corner setting, click action setting, swipe/drag to dismiss. Use the work area of the target monitor (taskbar-aware). Non-activating, excluded from capture.
- `HistoryOverlayController` (1.2k lines): drop-down history panel (Ctrl+Shift+H) with the same grid, hover actions, drag-and-drop out, right-click actions (`NativeMenu`), "Quick Look" → opens a large preview window (the label is already adapted to "Preview" by PlatformText — keep using `L("Quick Look")`), reopen in editor with live annotations (`loadEditableCapture` from services — stub).
- `UploadToastController`: progress/success/failure toast with the same layout; link copied message.
- `MediaExportProgressController`, `CountdownView`: same visuals.
- All floating panels: tool windows, topmost where macshot uses floating levels, `ExcludeFromCapture()` where macshot sets `sharingType = .none`, never activate unless macshot does.
- Popovers/toolbars come from the toolbar area (stub what you need), history storage from services (stub), uploads from intelligence (stub).

## Deliverable checks
- Build 0 errors.
- `[SelfTestCheck("editor.render")]`: render the editor window content (top bar + canvas + toolbars with stubs), a pin window, a thumbnail in normal and hover state, the history panel with sample entries, the upload toast states and the countdown to PNGs; compare with macshot code/screenshots.
