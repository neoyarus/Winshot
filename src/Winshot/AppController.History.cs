namespace Winshot;

public sealed partial class AppController
{
    private HistoryOverlayController? _historyOverlayController;

    public void ShowHistoryOverlay()
    {
        if (_historyOverlayController is { } existing)
        {
            _historyOverlayController = null;
            existing.Dismiss();
            return;
        }

        var controller = new HistoryOverlayController();
        controller.OnDismiss = () =>
        {
            if (ReferenceEquals(controller, _historyOverlayController))
                _historyOverlayController = null;
        };
        _historyOverlayController = controller;
        controller.Show();
    }

    private List<NativeMenuItem> BuildHistoryMenu()
    {
        var entries = ScreenshotHistory.Shared.Entries;
        if (entries.Count == 0)
            return [new NativeMenuItem(L("No recent captures")) { IsEnabled = false }];

        var items = new List<NativeMenuItem>();
        foreach (var entry in entries)
        {
            var title = $"{entry.PixelWidth} × {entry.PixelHeight}  ·  {entry.TimeAgoString}";
            items.Add(new NativeMenuItem(title, () => CopyHistoryEntry(entry.Id))
            {
                Image = ScreenshotHistory.Shared.LoadThumbnail(entry),
                Tag = entry.Id,
            });
        }

        items.Add(NativeMenuItem.Separator());
        items.Add(new NativeMenuItem(L("Clear History"), ConfirmClearHistory));
        return items;
    }

    private static HistoryEntry? FindHistoryEntry(string id) =>
        ScreenshotHistory.Shared.Entries.FirstOrDefault(entry => entry.Id == id);

    private void CopyHistoryEntry(string id)
    {
        if (FindHistoryEntry(id) is not { } entry || ScreenshotHistory.Shared.LoadImage(entry) is not { } image) return;
        ImageEncoder.CopyToClipboard(image);
        ShowFloatingThumbnail(image, historyEntryID: id);
        PlayCopySound();
    }

    private static void OpenHistoryEntryInEditor(string id)
    {
        if (FindHistoryEntry(id) is not { } entry) return;
        if (entry.HasAnnotations && ScreenshotHistory.Shared.LoadEditableCapture(entry) is { } editable)
            DetachedEditorWindowController.Open(editable.RawImage, annotations: editable.Annotations, historyEntryID: id, editState: editable.EditState);
        else if (ScreenshotHistory.Shared.LoadImage(entry) is { } image)
            DetachedEditorWindowController.Open(image, historyEntryID: id, disableBeautify: true);
    }

    private static void ClearHistorySilently() => ScreenshotHistory.Shared.Clear();

    public void ConfirmClearHistory()
    {
        var alert = new Alert
        {
            MessageText = L("Clear History?"),
            InformativeText = L("This will permanently delete all screenshots from history."),
        };
        alert.AddButton(L("Clear All"));
        alert.AddButton(L("Cancel"));
        if (alert.RunModal() == 0) ClearHistorySilently();
    }
}
