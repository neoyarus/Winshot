# Integration round 2 — overlay, recording, studio-ui

Same role and rules as the [first integration brief](integration-1.md) (read it, plus the [porting guide](../PORTING.md)). Round 1 produced branch
`integration` (commit `fc61a5c`): foundation + scroll + model + services + toolbar + intelligence + editor +
settings + app, with remaining placeholders consolidated in `src/Winshot/_Stubs/pending.Stubs.cs`.

## Steps
1. `git switch -c integration-2 integration` (the `integration` branch is checked out in another worktree).
2. `git merge --no-ff main` — main has foundation updates since round 1 (Defaults numeric fix, `LowLevelHotkeys`
   Win-chord takeover inside `GlobalHotkeys`, dark native menus via `SystemAppearance.AllowDarkMenus`,
   `Services/DevTests.cs` + `--devtest` in `App.xaml.cs`, `scripts/run-interactive.ps1`). Keep all of them.
3. Merge, in this order: `port/overlay`, `port/recording`, `port/studio-ui`. After each merge delete that area's
   own stub file and every placeholder in `pending.Stubs.cs` (and other leftover stub files) for types it really
   implements; fix compile errors with the owner's real API winning (same rules as round 1).
4. The only placeholders allowed to remain afterwards are for **studio-engine** (still being ported: VideoProject +
   segments, CursorTelemetry, CursorMotion, KeystrokeTimeline, CameraPlacementTrack, VideoScene*, VideoComposition*,
   VideoRenderPlanner, VideoEditorPlayback, VideoEditorExporter, VideoExportJob/EncodingPlan, MediaExportPump,
   PreparedVideoSource, VideoSourceSnapshot, VideoCaptionTranscriber, VideoExportSettings…). Keep them in
   `pending.Stubs.cs`, deduplicated, shaped like the Swift API. Recording's `CursorTelemetryRecorder` writes through
   the studio-engine `CursorTelemetry` API — keep that placeholder compatible with what recording calls.
5. Wiring to verify/complete (from the area reports):
   - App ↔ overlay: capture flow uses `OverlayWindowController` pooling (`RebuildOverlayPool`, `PooledController`),
     `SetWindowSnapshot` + `SetScreenshot`, `ShowOverlay`, `MakeKey`; AppController implements
     `OverlayWindowControllerDelegate` for confirm/cancel/pin/OCR/upload/record/scroll/detach/etc. Pointer display first,
     each overlay shown as its capture lands (reference `AppDelegate.performCapture`/`installAndShowOverlays`).
   - Editor uses the real `OverlayView` (EditorView subclass) and `ApplyCaptureEditState`; editable history/projects
     must restore annotations in the editor now that the real overlay exists.
   - Overlay ↔ toolbar: `ToolOptionsRowView` needs `InvalidateBeautifyPreview` on the overlay;
     `MeasureScalePopoverView.OnChangeUnit` → the overlay's `SetMeasureCalibration`.
   - Recording: app drives `RecordingEngine.StartRecording/PauseRecording/ResumeRecording/StopRecording`, HUD via
     `OnProgress`/`OnPauseChanged`, result via `OnCompletion`; `RecordingGIFConverter` for direct GIF takes; tray icon
     shows the stop glyph while recording and clicking it stops.
   - Studio UI: app opens videos / finished recordings with `VideoEditorWindowController.Open(path, deleteOnClose: …)`
     and `exportFormat: VideoExportFormat.Gif` for Record GIF.
6. Verify: build 0 errors, all tests pass, `--selftest` passes for every check that doesn't need studio-engine
   (report which ones do). Do not run `--devtest` or anything that injects input or shows windows on the desktop.
7. Commit on `integration-2` (don't push, don't touch `main`) and report as in round 1, including the remaining
   `pending.Stubs.cs` inventory.
