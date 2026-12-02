namespace Winshot;

public sealed partial class AppController
{
    private ScrollCaptureController? _scrollCaptureController;
    private ScrollCapturePreviewPanel? _scrollCapturePreviewPanel;
    private OverlayWindowController? _scrollCaptureOverlayController;
    private int _scrollCaptureMaxHeight;

    /// <param name="rect">Selection in global physical pixels.</param>
    public void OverlayDidRequestScrollCapture(OverlayWindowController controller, Rect rect, ScreenInfo screen)
    {
        if (_scrollCaptureController is not null || !IsUsableSelection(rect)) return;
        SaveLastSelection(rect, screen);
        _scrollCaptureOverlayController = controller;
        var session = _scrollCaptureController = new ScrollCaptureController(rect, screen)
        {
            ExcludedWindowIDs = _overlayControllers.Select(window => window.WindowNumber).ToList(),
        };
        _scrollCaptureMaxHeight = Defaults.Integer("scrollMaxHeight", 30000);
        controller.SetScrollCaptureState(isActive: true, maxHeight: _scrollCaptureMaxHeight);

        _scrollCapturePreviewPanel = ScrollCapturePreviewPanel.Create(rect, screen, controller.OverlayWindow);
        _scrollCapturePreviewPanel?.OrderFrontRegardless();

        void UpdateProgress() =>
            controller.UpdateScrollCaptureProgress(session.StripCount, session.StitchedPixelSize, _scrollCaptureMaxHeight, session.AutoScrollActive);

        session.OnStripAdded = _ => OnMain(() =>
        {
            if (ReferenceEquals(session, _scrollCaptureController)) UpdateProgress();
        });
        session.OnPreviewUpdated = image => OnMain(() =>
        {
            if (ReferenceEquals(session, _scrollCaptureController)) _scrollCapturePreviewPanel?.UpdatePreview(image);
        });
        session.OnAutoScrollStarted = () => OnMain(() =>
        {
            if (ReferenceEquals(session, _scrollCaptureController)) UpdateProgress();
        });
        session.OnSessionDone = image => OnMain(() =>
        {
            if (ReferenceEquals(session, _scrollCaptureController)) HandleScrollCaptureCompleted(image, session.CopyRequested);
        });
        session.OnSessionCancelled = () => OnMain(() =>
        {
            if (ReferenceEquals(session, _scrollCaptureController)) OverlayDidRequestCancelScrollCapture(controller);
        });
        _ = StartScrollSession(session);
    }

    private async Task StartScrollSession(ScrollCaptureController session)
    {
        try { await session.StartSession(); }
        catch (Exception ex)
        {
            if (!ReferenceEquals(session, _scrollCaptureController)) return;
            if (_scrollCaptureOverlayController is { } controller) OverlayDidRequestCancelScrollCapture(controller);
            ShowFailureToast(ex.Message);
        }
    }

    public void OverlayDidRequestStopScrollCapture(OverlayWindowController controller) => _scrollCaptureController?.StopSession();

    public void OverlayDidRequestCopyScrollCapture(OverlayWindowController controller) => _scrollCaptureController?.CopySession();

    public void OverlayDidRequestCancelScrollCapture(OverlayWindowController controller)
    {
        var session = ClearScrollCapture();
        session?.CancelSession();
        DismissOverlays();
    }

    public void OverlayDidRequestToggleAutoScroll(OverlayWindowController controller)
    {
        if (_scrollCaptureController is not { } session) return;
        session.ToggleAutoScroll();
        controller.UpdateScrollCaptureProgress(session.StripCount, session.StitchedPixelSize, _scrollCaptureMaxHeight, session.IsActive && session.AutoScrollActive);
    }

    private ScrollCaptureController? ClearScrollCapture()
    {
        var session = _scrollCaptureController;
        _scrollCaptureController = null;
        if (session is not null)
        {
            session.OnStripAdded = null;
            session.OnPreviewUpdated = null;
            session.OnAutoScrollStarted = null;
            session.OnSessionDone = null;
            session.OnSessionCancelled = null;
        }
        _scrollCapturePreviewPanel?.Close();
        _scrollCapturePreviewPanel = null;
        _scrollCaptureOverlayController?.SetScrollCaptureState(isActive: false);
        _scrollCaptureOverlayController = null;
        return session;
    }

    private void HandleScrollCaptureCompleted(BitmapSource? image, bool copyRequested)
    {
        ClearScrollCapture();
        DismissOverlays();
        if (image is null)
        {
            ShowFailureToast(L("Capture failed"));
            return;
        }

        var id = ScreenshotHistory.Shared.Add(image);
        var (copyImage, save, copyPath) = QuickCaptureMode.Current.ScrollCaptureDelivery(copyRequested);
        if (copyImage) ImageEncoder.CopyToClipboard(image);
        if (save) ImageSaveService.SaveToConfiguredFolder(image, panelLevel: FloatingPanelLevel, copyPathToClipboard: copyPath);
        PlayCopySound();
        ShowFloatingThumbnail(image);
        if (Defaults.Bool("quickCaptureOpenEditor"))
            DetachedEditorWindowController.Open(image, historyEntryID: id, disableBeautify: true);
    }
}
