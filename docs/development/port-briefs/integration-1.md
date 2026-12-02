# Integration round 1 — merge the finished areas

You are the integrator for Winshot (native Windows port of macshot, C# / .NET 10 / WPF). Twelve area agents
ported macshot in parallel on branches `port/<area>`, each using temporary placeholder types for code owned by
other areas (`src/Winshot/_Stubs/<area>.Stubs.cs`). Your job is to merge the finished areas into one branch
that builds and passes all tests, replacing stubs with the real implementations.

Read the [porting guide](../PORTING.md) (rules, conventions, ownership) and [common brief](common.md) (area ownership map) first.
The Swift reference is at `C:\code\Winshot\reference\macshot\` when you need to check what an API should be.
Toolchain: `"%USERPROFILE%\.dotnet\dotnet.exe"`.

## Steps
1. `git switch -c integration` (from current `main`, which already contains the foundation and `port/scroll`).
2. Merge, in this order, with `git merge --no-ff`: `port/model`, `port/services`, `port/toolbar`, `port/intelligence`,
   `port/editor`, `port/settings`, `port/app`. Commit after each merge once it builds (or at least once conflicts are
   resolved — fix compile errors incrementally).
   - Conflicts in `Winshot.csproj`: keep the union of package references (highest version when duplicated).
   - Conflicts in foundation files (`Platform/*`, `Services/Defaults.cs`, `Services/Localization.cs`,
     `Services/PlatformText.cs`, `Services/AppSupport.cs`, `Services/SelfTest.cs`, `UI/Icons/*`,
     `UI/Toolbar/ToolbarDefinitions.cs`, `Model/AnnotationEnums.cs`, `Services/SaveDirectoryAccess.cs`,
     `App.xaml.cs`, `GlobalUsings.cs`): prefer `main`'s version, then re-apply any genuinely needed addition an area
     made (e.g. a new helper) in a minimal way. `main`'s `Defaults` already fixes in-memory numeric reads.
   - `AppController.cs` / `AppController.*.cs` belong to `port/app` (it replaced `AppController.Placeholders.cs`).
3. Stubs: after merging an area, delete placeholders for types that area really implements from every other stub
   file. When all seven are merged, the only placeholders left must be for the four areas still in progress —
   **overlay** (OverlayView, OverlayViewDelegate, UndoEntry, OverlayEditorState, OverlayWindowController,
   OverlayWindowControllerDelegate, CaptureAnnotationData, OverlayWindow), **recording** (RecordingEngine, GIF*,
   RecordingHUDPanel, Mouse/Keystroke/Webcam overlays, AudioMergeController, …), **studio-engine** (VideoProject,
   segments, CursorTelemetry, VideoRenderPlanner, VideoEditorPlayback/Exporter, …) and **studio-ui**
   (VideoEditorWindowController, VideoEditorDocument, …). Consolidate those remaining placeholders into one file,
   `src/Winshot/_Stubs/pending.Stubs.cs`: deduplicate the versions from different stub files into a single
   declaration per member whose shape follows the Swift API ([porting guide §2–3](../PORTING.md)), keeping `// STUB(<owner>)` markers.
   Delete every other `_Stubs/*.Stubs.cs` file.
4. Fix compile errors: **the owning area's real API wins** — adapt callers to it. Only change an owner's code when
   the caller's expectation is clearly the faithful Swift API and the owner deviated, or for a genuine bug; keep
   such changes minimal and list them. Never re-introduce a stub for something that now exists. Never delete
   features to make things compile.
5. Verify: `dotnet build Winshot.sln -c Debug` → 0 errors; `dotnet test tests/Winshot.Tests/Winshot.Tests.csproj`
   → all pass; `Winshot.exe --selftest <dir>` → report which checks pass (checks that depend on pending areas may be
   skipped/fail only because of stubs — say which). Look at the merged areas' render PNGs once to be sure nothing
   regressed visually.
6. Wiring the app area asked for (from the area reports): `ImageSaveService.OnFailure` → `AppController` failure
   toast; `LaunchCleanup.RunAll()`, `CaptureSound.Shared.WarmUp()`, `EffectsMigration.RunIfNeeded()` at startup;
   drain `MediaExportCoordinator` and `ScreenshotHistory` on quit; history/project loading through
   `AnnotationSerializer.Decode(..., requireAll: true)` / `LoadEditableCapture`; settings upload-credential fields via
   `IntelligenceUploadSecrets`; `HotkeyManager.Shared.RegisterAll` + `ApplyMenuShortcut` used by the tray menu;
   `ToolShortcutManager.ActionFor` / `EditorCommandShortcutManager.ActionFor` spelling for callers. Make sure these
   are actually connected after the merge.
7. Commit on `integration` (do not push, do not touch `main`).

## Report
Final commit SHA; per merged area: conflicts and how you resolved them; API mismatches fixed (caller vs owner);
owner code you changed and why; the exact contents summary of `pending.Stubs.cs` (types + members, grouped by
owner); test count and self-test results; anything that looks functionally wrong that you noticed but did not fix.
