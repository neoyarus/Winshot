using System.ComponentModel;
using System.Windows.Controls;
using Microsoft.Win32;

namespace Winshot;

public class DetachedEditorWindowController : OverlayViewDelegate
{
    public sealed class Hooks(Action<BitmapSource, CaptureAnnotationData?, string?>? onSaved = null, Action? onClose = null)
    {
        public Action<BitmapSource, CaptureAnnotationData?, string?>? OnSaved { get; } = onSaved;
        public Action? OnClose { get; } = onClose;
    }
    private static readonly List<DetachedEditorWindowController> activeControllers = [];
    public static IReadOnlyList<DetachedEditorWindowController> ActiveControllers => activeControllers;

    private readonly EditorView view;
    private readonly EditorTopBarView topBar;
    private readonly CenteringClipView clip;
    private Window? window;
    private AddCaptureOverlayHandler? addCaptureHandler;
    private string? historyEntryID;
    private string? projectURL;
    private readonly string defaultWindowTitle = $"{L("macshot Editor")} · {DateTime.Now:HH:mm:ss}";
    private Guid lastSavedUndoState;
    private EditorView.EditSnapshot lastSavedEditState;
    private ulong contentRevision;
    private ulong newestHistorySaveRevision;
    private bool screenshotNeverOutput;
    private bool closingAfterSave;
    private bool closeAfterProjectQueue;
    private bool allowClose;
    private Hooks hooks;
    private HistorySave? pendingDragSave;
    private readonly List<ProjectWrite> pendingProjectWrites = [];
    private bool isWritingProject;
    private string? requestedProjectURL;
    private string? writingProjectURL;

    public static DetachedEditorWindowController Open(BitmapSource image, AnnotationTool? tool = null, Color? color = null,
        double? strokeWidth = null, List<Annotation>? annotations = null, string? historyEntryID = null, bool fromCapture = false,
        bool disableBeautify = false, CaptureEditState? editState = null, string? projectURL = null, Hooks? hooks = null)
    {
        if (projectURL != null && FindProject(projectURL) is { } existing)
        {
            existing.window?.MakeKeyAndOrderFront();
            return existing;
        }
        var controller = new DetachedEditorWindowController(image, tool, color, strokeWidth, annotations,
            historyEntryID, fromCapture, disableBeautify, editState, projectURL, hooks ?? new());
        activeControllers.Add(controller);
        controller.Show(image);
        return controller;
    }

    public static bool FocusEditor(string projectURL)
    {
        if (FindProject(projectURL)?.window is not { } win) return false;
        win.MakeKeyAndOrderFront();
        return true;
    }

    private static DetachedEditorWindowController? FindProject(string path)
    {
        string target = ProjectPath(path);
        return activeControllers.FirstOrDefault(controller => WindowUsesPath(controller, target));
    }

    private static bool WindowUsesPath(DetachedEditorWindowController controller, string target) =>
        (controller.projectURL != null && string.Equals(ProjectPath(controller.projectURL), target, StringComparison.OrdinalIgnoreCase)) ||
        (controller.writingProjectURL != null && string.Equals(ProjectPath(controller.writingProjectURL), target, StringComparison.OrdinalIgnoreCase)) ||
        controller.pendingProjectWrites.Any(pending => string.Equals(ProjectPath(pending.Path), target, StringComparison.OrdinalIgnoreCase));

    private static string ProjectPath(string path)
    {
        string fullPath = Path.GetFullPath(path);
        try { return File.ResolveLinkTarget(fullPath, true)?.FullName ?? fullPath; }
        catch (IOException) { return fullPath; }
    }

    private DetachedEditorWindowController(BitmapSource image, AnnotationTool? tool, Color? color, double? strokeWidth,
        List<Annotation>? annotations, string? historyEntryID, bool fromCapture, bool disableBeautify,
        CaptureEditState? editState, string? projectURL, Hooks hooks)
    {
        this.projectURL = projectURL;
        this.historyEntryID = historyEntryID;
        this.hooks = hooks;
        screenshotNeverOutput = fromCapture && historyEntryID == null;
        (var container, view, topBar, clip) = BuildContent(image);
        view.OverlayDelegate = this;
        if (tool.HasValue) view.CurrentTool = tool.Value;
        if (color.HasValue) view.CurrentColor = color.Value;
        if (strokeWidth.HasValue) view.CurrentStrokeWidth = strokeWidth.Value;
        if (disableBeautify) view.BeautifyEnabled = false;
        view.ApplySelection(new Rect(BitmapUtil.PointSize(image)));
        if (annotations is { Count: > 0 }) view.SetAnnotations(annotations);
        if (editState != null) view.RestoreEditState(editState);
        else view.RefreshEffectsPreview();
        view.EnsureCustomBeautifyBackgroundLoaded();

        topBar.OnDone = CommitToHistory;
        topBar.OnSaveProject = () => SaveMacshotProject();
        topBar.DragHandle.ImageProvider = BeginDragOut;
        topBar.DragHandle.OnDragEnded = FinishDragOut;
        topBar.DragHandle.CopyAction = OverlayViewDidConfirm;
        view.OnContentChanged = () =>
        {
            contentRevision++;
            RefreshDoneButtonVisibility();
        };
        lastSavedUndoState = view.UndoStateIdentity;
        lastSavedEditState = view.SnapshotEditState();
        window = new Window
        {
            Content = container, ResizeMode = ResizeMode.CanResize, UseLayoutRounding = true
        };
        topBar.CaptionButtons.Attach(window, topBar, container);
        window.SourceInitialized += (_, _) => window.SetDarkTitleBar(!ToolbarLayout.UsesLightPalette);
        window.Closing += WindowShouldClose;
        window.Closed += WindowWillClose;
        window.PreviewKeyDown += HandleShortcut;
        var colorObserver = AppNotifications.Observe(ToolbarNotifications.ToolbarColorsDidChange,
            _ => window?.SetDarkTitleBar(!ToolbarLayout.UsesLightPalette));
        window.Closed += (_, _) => colorObserver.Dispose();
        RefreshDoneButtonVisibility();
    }

    internal static (Grid Container, EditorView View, EditorTopBarView Bar, CenteringClipView Clip) BuildContent(BitmapSource image)
    {
        var view = new EditorView { ScreenshotImage = image };
        view.LayoutEditorDocument(BitmapUtil.PointSize(image));
        var clip = new CenteringClipView(view) { Margin = new Thickness(0, EditorTopBarView.BarHeight, 0, 0) };
        var bar = new EditorTopBarView { OverlayView = view, ClipView = clip, VerticalAlignment = VerticalAlignment.Top };
        bar.UpdateSizeLabel(image.PixelWidth, image.PixelHeight);
        clip.MagnificationChanged += bar.UpdateZoom;
        var container = new Grid();
        container.Children.Add(clip);
        container.Children.Add(bar);
        view.ChromeParentView = container;
        return (container, view, bar, clip);
    }

    private void Show(BitmapSource image)
    {
        var win = window!;
        var screen = EditorWindowChrome.PreferredScreen();
        var work = screen == null ? new Rect(0, 0, 1440, 900) : EditorWindowChrome.PixelRect(screen.PixelWorkArea);
        double dpi = screen?.Scale ?? 1;
        var pointSize = BitmapUtil.PointSize(image);
        win.MinWidth = Math.Min(800, work.Width * .9 / dpi);
        win.MinHeight = Math.Min(400, work.Height * .9 / dpi);
        var width = Math.Min(work.Width * .9, Math.Max(800, pointSize.Width + 106) * dpi);
        var height = Math.Min(work.Height * .9, Math.Max(400, pointSize.Height + 156) * dpi);
        win.SetPixelBounds(EditorWindowChrome.PixelFrame(EditorWindowChrome.Center(new Size(width, height), work)));
        win.MakeKeyAndOrderFront();
        win.UpdateLayout();
        clip.FitCanvas(initial: true);
        view.Focus();
    }

    private void HandleShortcut(object sender, KeyEventArgs e)
    {
        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        var modifiers = Keyboard.Modifiers;
        if (key == Key.S && modifiers == (ModifierKeys.Control | ModifierKeys.Shift | ModifierKeys.Alt))
            SaveMacshotProjectAs();
        else if (key == Key.S && modifiers == (ModifierKeys.Control | ModifierKeys.Shift))
            SaveMacshotProject();
        else if (key == Key.Q && modifiers == ModifierKeys.Control)
            window?.Close();
        else if (modifiers == ModifierKeys.Control && key is Key.D1 or Key.NumPad1)
            clip.FitCanvas();
        else if (modifiers == ModifierKeys.Control && key is Key.D0 or Key.NumPad0)
            clip.SetMagnification(1);
        else if ((modifiers == ModifierKeys.Control && key is Key.Add or Key.OemPlus) ||
            (modifiers == (ModifierKeys.Control | ModifierKeys.Shift) && key == Key.OemPlus))
            clip.SetMagnification(clip.Magnification * 1.25);
        else if (modifiers == ModifierKeys.Control && key is Key.Subtract or Key.OemMinus)
            clip.SetMagnification(clip.Magnification / 1.25);
        else return;
        e.Handled = true;
    }

    private void RefreshDoneButtonVisibility()
    {
        var dirty = IsDirty();
        if (dirty) topBar.ShowDoneButton();
        else topBar.HideDoneButton();
        if (window != null)
            window.Title = projectURL == null ? defaultWindowTitle :
                Path.GetFileNameWithoutExtension(projectURL) + (dirty ? " •" : "");
    }

    private bool IsDirty() =>
        screenshotNeverOutput || view.UndoStateIdentity != lastSavedUndoState || !Equals(view.SnapshotEditState(), lastSavedEditState);

    public void SaveMacshotProject(object? sender = null) => SaveProject(choosingLocation: projectURL == null && requestedProjectURL == null);
    public void SaveMacshotProjectAs(object? sender = null) => SaveProject(choosingLocation: true);

    private void SaveProject(bool choosingLocation, Action<bool>? completion = null)
    {
        if (window is not { } owner || CaptureHistorySave() is not { } save || view.CaptureSelectedRegionRaw() is not { } raw)
        {
            completion?.Invoke(false);
            return;
        }
        MacshotProjectFile.Snapshot snapshot;
        try
        {
            snapshot = new MacshotProjectFile.Snapshot(raw, save.Image,
                view.Annotations.Where(annotation => annotation.IsMovable).Select(annotation => annotation.Clone()).ToList(), save.EditState);
        }
        catch (Exception ex)
        {
            AppController.Shared.ShowFailureToast(LF("Could not save the project: %@", ex.Message));
            completion?.Invoke(false);
            return;
        }
        var target = requestedProjectURL ?? projectURL;
        if (choosingLocation || target == null)
        {
            string extension = MacshotProjectFile.FileExtension;
            var dialog = new SaveFileDialog
            {
                DefaultExt = $".{extension}", Filter = $"{L("Save Project")}|*.{extension}", AddExtension = true,
                InitialDirectory = projectURL == null ? SaveDirectoryAccess.DirectoryHint() : Path.GetDirectoryName(projectURL),
                FileName = projectURL == null ? FilenameFormatter.DefaultImageFilename(fileExtension: extension) : Path.GetFileName(projectURL)
            };
            if (dialog.ShowDialog(owner) != true)
            {
                completion?.Invoke(false);
                return;
            }
            target = dialog.FileName;
        }
        if (FindProject(target) is { } other && other != this)
        {
            other.window?.MakeKeyAndOrderFront();
            completion?.Invoke(false);
            return;
        }

        requestedProjectURL = target;
        var request = new ProjectWrite(snapshot, save, target, completion == null ? [] : [completion]);
        if (!isWritingProject)
        {
            StartProjectWrite(request);
            return;
        }
        if (pendingProjectWrites.LastOrDefault() is { } queued &&
            string.Equals(ProjectPath(queued.Path), ProjectPath(target), StringComparison.OrdinalIgnoreCase))
        {
            request.Completions.InsertRange(0, queued.Completions);
            pendingProjectWrites[^1] = request;
        }
        else pendingProjectWrites.Add(request);
    }

    private sealed record ProjectWrite(MacshotProjectFile.Snapshot Snapshot, HistorySave Save, string Path, List<Action<bool>> Completions);

    private void StartProjectWrite(ProjectWrite request)
    {
        isWritingProject = true;
        writingProjectURL = request.Path;
        try { MacshotProjectFile.Write(request.Snapshot, request.Path, (_, error) => FinishProjectWrite(request, error)); }
        catch (Exception ex) { FinishProjectWrite(request, ex); }
    }

    private void FinishProjectWrite(ProjectWrite request, Exception? error)
    {
        bool success = error == null;
        if (success)
        {
            EditorNative.AddRecentDocument(request.Path);
            projectURL = request.Path;
            screenshotNeverOutput = false;
            lastSavedUndoState = request.Save.UndoState;
            lastSavedEditState = request.Save.EditSnapshot;
            RefreshDoneButtonVisibility();
            PlayCopySound();
            AutoSaveToHistoryIfNeeded(request.Save);
        }
        else if (error is not OperationCanceledException)
            AppController.Shared.ShowFailureToast(LF("Could not save the project: %@", error!.Message));
        bool clean = success && !IsDirty() && pendingProjectWrites.Count == 0;
        isWritingProject = false;
        writingProjectURL = null;
        if (pendingProjectWrites.Count == 0)
            requestedProjectURL = projectURL;
        else
        {
            var next = pendingProjectWrites[0];
            pendingProjectWrites.RemoveAt(0);
            StartProjectWrite(next);
        }
        foreach (var completion in request.Completions) completion(clean);
        if (!isWritingProject && closeAfterProjectQueue)
        {
            closeAfterProjectQueue = false;
            MainThread.Async(() => window?.Close());
        }
    }

    private void WindowShouldClose(object? sender, CancelEventArgs e)
    {
        if (allowClose) return;
        view.CommitTextFieldIfNeeded();
        if (!IsDirty() && !isWritingProject) return;
        e.Cancel = true;
        if (closingAfterSave) return;
        if (isWritingProject)
        {
            closeAfterProjectQueue = true;
            return;
        }

        var alert = new Alert
        {
            MessageText = L("Save changes?"),
            InformativeText = L("Your annotations will be lost if you close without saving.")
        };
        alert.AddButton(L("Save & Close"));
        alert.AddButton(L("Discard"));
        alert.AddButton(L("Cancel"));
        int result = alert.RunModal(window);
        if (result == 1)
        {
            historyEntryID = null;
            MainThread.Async(CloseWithoutPrompt);
        }
        else if (result == 0)
        {
            closingAfterSave = true;
            MainThread.Async(() =>
            {
                if (projectURL != null) SaveProject(false, FinishClose);
                else if (CaptureHistorySave() is { } save) SaveToHistory(save, FinishClose);
                else FinishClose(false);
            });
        }
    }

    private void FinishClose(bool success)
    {
        closingAfterSave = false;
        if (success && !IsDirty()) CloseWithoutPrompt();
    }

    private void CloseWithoutPrompt()
    {
        allowClose = true;
        window?.Close();
    }

    private void WindowWillClose(object? sender, EventArgs e)
    {
        view.OnContentChanged = null;
        view.OverlayDelegate = null;
        view.Reset();
        if (window != null) window.Content = null;
        window = null;
        activeControllers.Remove(this);
        if (activeControllers.Count == 0) AppController.Shared.ReturnFocusIfNeeded();
        var onClose = hooks.OnClose;
        hooks = new Hooks();
        onClose?.Invoke();
    }

    private sealed record HistorySave(BitmapSource Image, CaptureAnnotationData? AnnotationData,
        Guid UndoState, CaptureEditState EditState, EditorView.EditSnapshot EditSnapshot, ulong Revision);

    private HistorySave? CaptureHistorySave()
    {
        view.CommitTextFieldIfNeeded();
        if (view.CaptureSelectedRegion() is not { } image) return null;
        var snapshot = view.SnapshotEditState();
        var editState = view.PersistentEditState(snapshot);
        var annotations = view.Annotations.Where(annotation => annotation.IsMovable).Select(annotation => annotation.Clone()).ToList();
        CaptureAnnotationData? data = null;
        if ((annotations.Count > 0 || editState.HasEditableState) && view.CaptureSelectedRegionRaw() is { } raw)
            data = new CaptureAnnotationData(raw, annotations, editState.HasEditableState ? editState : null);
        var undoState = view.UndoStateIdentity;
        var revision = contentRevision;
        if (view.EffectsActive) image = ImageEffects.Apply(image, view.EffectsConfig);
        if (view.BeautifyEnabled) image = BeautifyRenderer.Render(image, view.BeautifyConfig);
        return new HistorySave(image, data, undoState, editState, snapshot, revision);
    }

    private void SaveToHistory(HistorySave save, Action<bool>? completion = null)
    {
        if (save.Revision < newestHistorySaveRevision)
        {
            completion?.Invoke(false);
            return;
        }
        newestHistorySaveRevision = save.Revision;
        var history = ScreenshotHistory.Shared;
        var data = save.AnnotationData;
        if (history.MaxEntries <= 0)
        {
            historyEntryID = null;
            ImageSaveService.Save(save.Image, sheetWindow: window, completion: Finished);
        }
        else if (historyEntryID is { } id && history.ContainsEntry(id))
            history.UpdateEntry(id, save.Image, data?.RawImage, data?.Annotations, data?.EditState, Finished);
        else
            historyEntryID = history.Add(save.Image, data?.RawImage, data?.Annotations, data?.EditState,
                success => MainThread.Async(() => Finished(success)));

        void Finished(bool success)
        {
            if (success && save.Revision == newestHistorySaveRevision)
            {
                screenshotNeverOutput = false;
                if (projectURL == null)
                {
                    lastSavedUndoState = save.UndoState;
                    lastSavedEditState = save.EditSnapshot;
                }
                RefreshDoneButtonVisibility();
                if (historyEntryID is { } entryID)
                    AppController.Shared.RefreshThumbnail(entryID, save.Image, data);
                hooks.OnSaved?.Invoke(save.Image, data, historyEntryID);
            }
            completion?.Invoke(success && view.UndoStateIdentity == save.UndoState &&
                view.SnapshotEditState() == save.EditSnapshot);
        }
    }

    private void CommitToHistory()
    {
        if (projectURL != null)
        {
            SaveProject(false, FinishClose);
            return;
        }
        if (CaptureHistorySave() is not { } save) return;
        SaveToHistory(save, success =>
        {
            if (!success || IsDirty()) return;
            CloseWithoutPrompt();
            if (historyEntryID is { } entryID)
                AppController.Shared.ShowFloatingThumbnail(save.Image, save.AnnotationData, entryID);
        });
    }

    private BitmapSource? BeginDragOut()
    {
        pendingDragSave = CaptureHistorySave();
        return pendingDragSave?.Image;
    }

    private void FinishDragOut(bool accepted)
    {
        var save = pendingDragSave;
        pendingDragSave = null;
        if (accepted && save != null) AutoSaveToHistoryIfNeeded(save);
    }

    private void AutoSaveToHistoryIfNeeded(HistorySave save)
    {
        screenshotNeverOutput = false;
        if (ScreenshotHistory.Shared.MaxEntries > 0) SaveToHistory(save);
        else
        {
            if (projectURL == null && save.Revision == contentRevision)
            {
                lastSavedUndoState = save.UndoState;
                lastSavedEditState = save.EditSnapshot;
            }
            RefreshDoneButtonVisibility();
            hooks.OnSaved?.Invoke(save.Image, save.AnnotationData, null);
        }
    }

    public void OverlayViewDidCancel() => window?.Close();

    public void OverlayViewDidConfirm()
    {
        if (CaptureHistorySave() is not { } save) return;
        ImageEncoder.CopyToClipboard(save.Image);
        PlayCopySound();
        AutoSaveToHistoryIfNeeded(save);
        if (Defaults.Bool("closeEditorAfterCopy")) CloseWithoutPrompt();
        AppController.Shared.ShowFloatingThumbnail(save.Image, save.AnnotationData, historyEntryID);
    }

    public void OverlayViewDidRequestSave()
    {
        if (SaveActionPreference.Current == SaveActionPreference.SaveToFolder) OverlayViewDidRequestFileSave();
        else OverlayViewDidRequestSaveAs();
    }

    public void OverlayViewDidRequestSaveAs() => SaveImage(chooseLocation: true);
    public void OverlayViewDidRequestFileSave() => SaveImage(chooseLocation: false);

    private void SaveImage(bool chooseLocation)
    {
        if (CaptureHistorySave() is not { } save) return;
        void Completed(bool success)
        {
            if (!success) return;
            PlayCopySound();
            AutoSaveToHistoryIfNeeded(save);
        }

        if (chooseLocation) ImageSaveService.ShowSavePanel(save.Image, sheetWindow: window, completion: Completed);
        else ImageSaveService.SaveToConfiguredFolder(save.Image, sheetWindow: window, completion: Completed);
    }

    public void OverlayViewDidRequestPin()
    {
        if (CaptureHistorySave() is not { } save) return;
        PlayCopySound();
        AppController.Shared.ShowPin(save.Image);
        AutoSaveToHistoryIfNeeded(save);
    }

    public void OverlayViewDidRequestOCR()
    {
        if (view.CaptureSelectedRegion() is { } image) AppController.Shared.RunOCR(image);
    }

    public void OverlayViewDidRequestQuickSave()
    {
        if (CaptureHistorySave() is not { } save) return;
        var mode = QuickCaptureMode.Current;
        if (mode is QuickCaptureMode.CopyImage or QuickCaptureMode.SaveAndCopyImage)
            ImageEncoder.CopyToClipboard(save.Image);
        if (mode is QuickCaptureMode.SaveToFile or QuickCaptureMode.SaveAndCopyImage or QuickCaptureMode.SaveAndCopyPath)
        {
            bool? copyPath = mode == QuickCaptureMode.SaveAndCopyPath ? true : mode == QuickCaptureMode.SaveAndCopyImage ? false : null;
            ImageSaveService.SaveToConfiguredFolder(save.Image, sheetWindow: window, copyPathToClipboard: copyPath);
        }
        PlayCopySound();
        AutoSaveToHistoryIfNeeded(save);
        AppController.Shared.ShowFloatingThumbnail(save.Image, save.AnnotationData, historyEntryID);
    }

    public void OverlayViewDidRequestUpload()
    {
#if !OFFLINE
        if (CaptureHistorySave() is not { } save) return;
        PlayCopySound();
        AppController.Shared.UploadImage(save.Image);
        AutoSaveToHistoryIfNeeded(save);
#endif
    }

    public async void OverlayViewDidRequestShare(FrameworkElement? anchorView)
    {
        if (CaptureHistorySave() is not { } save) return;
        string? path = await EditorDragHandleView.WriteDragFile(save.Image, png: false);
        if (path == null || window is not { } owner) return;
        try
        {
            await ShareService.Share(path, owner.Handle);
            AutoSaveToHistoryIfNeeded(save);
        }
        catch (Exception ex) { Log.Error("Could not share editor image", ex); }
    }

    public async void OverlayViewDidRequestRemoveBackground()
    {
        if (view.CaptureSelectedRegion() is not { } image) return;
        var work = view.BeginWork();
        try
        {
            var output = await BackgroundRemover.RemoveBackgroundAsync(image);
            view.EndWork(work);
            if (output == null) return;
            ImageEncoder.CopyToClipboard(output);
            PlayCopySound();
            AppController.Shared.ShowFloatingThumbnail(output);
        }
        catch (Exception ex) { Log.Error("Editor background removal failed", ex); }
        finally { view.EndWork(work); }
    }

    public async void OverlayViewDidRequestAddCapture()
    {
        if (window is not { } owner || addCaptureHandler != null) return;
        addCaptureHandler = new AddCaptureOverlayHandler(ReturnToEditor);
        owner.Hide();
        try
        {
            // Let DWM remove the editor before grabbing the displays.
            await Dispatcher.Yield(DispatcherPriority.ApplicationIdle);
            var captures = await Task.Run(() => ScreenGrabber.CaptureAllScreens());
            if (captures.Count == 0) ReturnToEditor(null);
            else addCaptureHandler.Show(captures);
        }
        catch (Exception ex)
        {
            Log.Error("Add Capture failed", ex);
            addCaptureHandler?.Cancel();
        }

        void ReturnToEditor(BitmapSource? image)
        {
            addCaptureHandler = null;
            if (image != null) view.AddCaptureImage(image);
            window?.MakeKeyAndOrderFront();
            view.Focus();
        }
    }

    private static void PlayCopySound()
    {
        if (!Defaults.Has("playCopySound") || Defaults.Bool("playCopySound")) CaptureSound.Shared.Play();
    }

    private sealed class AddCaptureOverlayHandler(Action<BitmapSource?> finished) : OverlayWindowControllerDelegate
    {
        private readonly List<OverlayWindowController> overlays = [];
        private Rect globalSelection = Rect.Empty;
        private bool completed;

        public void Show(IReadOnlyList<CapturedScreen> captures)
        {
            foreach (var capture in captures)
            {
                var overlay = new OverlayWindowController(capture) { OverlayDelegate = this };
                overlays.Add(overlay);
                overlay.SetAutoConfirmMode();
                overlay.ShowOverlay();
            }
        }

        public void Cancel() => Finish(null);
        public void OverlayDidCancel(OverlayWindowController controller) => Cancel();

        public void OverlayDidConfirm(OverlayWindowController controller, BitmapSource? capturedImage, CaptureAnnotationData? annotationData) =>
            Finish(OverlayCrossScreenImage(controller) ?? capturedImage);

        public void OverlayDidRequestPin(OverlayWindowController controller, BitmapSource image, CaptureAnnotationData? annotationData, PinSource? source) =>
            Finish(image);

        public void OverlayDidBeginSelection(OverlayWindowController controller)
        {
            globalSelection = Rect.Empty;
            foreach (var other in overlays.Where(other => other != controller))
            {
                other.ClearSelection();
                other.SetRemoteSelection(Rect.Empty);
            }
        }

        public void OverlayDidChangeSelection(OverlayWindowController controller, Rect globalRect)
        {
            globalSelection = globalRect;
            foreach (var other in overlays.Where(other => other != controller))
            {
                var local = other.Screen.GlobalPixelToLocal(globalRect);
                var clipped = Rect.Intersect(local, other.Screen.LocalBounds);
                other.SetRemoteSelection(clipped, local);
            }
        }

        public BitmapSource? OverlayCrossScreenImage(OverlayWindowController controller)
        {
            if (globalSelection.IsEmpty || globalSelection.Width < 1 || globalSelection.Height < 1) return null;
            var matching = overlays.Where(other => other.ScreenshotImage != null &&
                EditorWindowChrome.PixelRect(other.Screen.PixelBounds).IntersectsWith(globalSelection)).ToList();
            if (matching.Count < 2) return null;
            var dpi = controller.Screen.Scale;
            return BitmapUtil.Render(new Size(globalSelection.Width / dpi, globalSelection.Height / dpi), dpi, drawing =>
            {
                foreach (var other in matching)
                {
                    var pixels = other.Screen.PixelBounds;
                    drawing.DrawImage(other.ScreenshotImage!, new Rect((pixels.X - globalSelection.X) / dpi,
                        (pixels.Y - globalSelection.Y) / dpi, pixels.Width / dpi, pixels.Height / dpi));
                }
            });
        }

        public void OverlayDidChangeSnapMode(OverlayWindowController controller)
        {
            foreach (var other in overlays.Where(other => other != controller)) other.RefreshSnapMode();
        }

        private void Finish(BitmapSource? image)
        {
            if (completed) return;
            completed = true;
            foreach (var overlay in overlays) overlay.TearDown();
            overlays.Clear();
            finished(image);
        }
    }
}
