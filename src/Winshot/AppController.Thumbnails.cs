using Microsoft.Win32;

namespace Winshot;

public sealed partial class AppController : PinWindowControllerDelegate
{
    private const int FloatingPanelLevel = 3;
    private readonly List<FloatingThumbnailController> _thumbnailControllers = [];
    private readonly List<PinWindowController> _pinControllers = [];

    public void ShowFloatingThumbnail(BitmapSource image, CaptureAnnotationData? annotationData = null, string? historyEntryID = null)
    {
        if (!Defaults.Bool("showFloatingThumbnail", true)) return;

        var plan = new FloatingThumbnailStackPlan(
            _thumbnailControllers.Select(thumb => thumb.CanUpdateInPlace ? thumb.HistoryEntryID : null).ToList(),
            historyEntryID, Defaults.Bool("thumbnailStacking", true));
        var existing = plan.UpdateIndex is { } index ? _thumbnailControllers[index] : null;
        DismissThumbnails(plan.DismissIndices.Select(index => _thumbnailControllers[index]).ToArray());
        if (existing is not null)
        {
            existing.UpdateImage(image, annotationData);
            existing.RestartAutoDismiss();
            return;
        }

        var screen = PreferredThumbnailScreen();
        if (screen is null) return;
        var corner = ThumbnailCorner();
        var size = FloatingThumbnailController.CurrentThumbnailSize();
        var position = NextThumbnailOrigin(size, screen, corner);
        var controller = new FloatingThumbnailController(image)
        {
            HistoryEntryID = historyEntryID,
            AnnotationData = annotationData,
        };
        controller.OnDismiss = () =>
        {
            if (_thumbnailControllers.Remove(controller)) ReflowThumbnails();
        };
        controller.OnSuspended = ReflowThumbnails;
        controller.OnCopy = () => ImageEncoder.CopyToClipboard(controller.Image);
        controller.OnSave = () => ImageSaveService.Save(controller.Image, panelLevel: FloatingPanelLevel, completion: PlaySoundIfSaved);
        controller.OnSaveAs = () => ImageSaveService.ShowSavePanel(controller.Image, panelLevel: FloatingPanelLevel, completion: PlaySoundIfSaved);
        controller.OnPin = () =>
        {
            AddToHistory(controller.Image, controller.AnnotationData);
            ShowPin(controller.Image);
        };
        controller.OnEdit = () =>
        {
            var id = controller.HistoryEntryID;
            var data = controller.AnnotationData;
            if (data is null && id is not null && FindHistoryEntry(id) is { } entry &&
                ScreenshotHistory.Shared.LoadEditableCapture(entry) is { } editable)
                data = new CaptureAnnotationData(editable.RawImage, editable.Annotations, editable.EditState);

            OpenCaptureInEditor(controller.Image, data, id, disableBeautify: true, hooks: new(
                onSaved: (savedImage, savedData, savedId) =>
                {
                    if (savedId is not null) controller.HistoryEntryID = savedId;
                    controller.UpdateImage(savedImage, savedData);
                },
                onClose: () => ThumbnailEditorDidClose(controller)));
        };
#if !OFFLINE
        controller.OnUpload = () =>
        {
            AddToHistory(controller.Image, controller.AnnotationData);
            UploadImage(controller.Image);
        };
#endif
        controller.OnTransform = transformed =>
        {
            if (controller.HistoryEntryID is { } id)
                ScreenshotHistory.Shared.UpdateEntry(id, transformed, rawImage: null, annotations: null);
        };
        controller.OnOCR = () => RunOCR(controller.Image);
        controller.OnDelete = () =>
        {
            if (controller.HistoryEntryID is { } id) ScreenshotHistory.Shared.RemoveEntry(id);
        };
        controller.OnCloseAll = () => DismissThumbnails(_thumbnailControllers.Where(thumb => !thumb.IsSuspended).ToArray());
        controller.OnSaveAll = SaveAllThumbnailsToFolder;
        _thumbnailControllers.Add(controller);
        controller.Show(position, corner);
        if (_captureCancellation is not null) controller.HideWindow();
    }

    internal static Point ThumbnailOrigin(Rect workArea, Size size, bool top, bool left, double scale, Rect? previous = null)
    {
        double width = size.Width * scale;
        double height = size.Height * scale;
        double padding = 16 * scale;
        double gap = 8 * scale;
        double x = left ? workArea.Left + padding : workArea.Right - width - padding;
        double y = previous is { } frame
            ? top ? frame.Bottom + gap : frame.Top - height - gap
            : top ? workArea.Top + padding : workArea.Bottom - height - padding;
        return new Point(x, y);
    }

    private static ScreenInfo? PreferredThumbnailScreen()
    {
        var pointer = ScreenInfo.CursorGlobalPixel;
        var screens = ScreenInfo.All;
        return screens.FirstOrDefault(screen => screen.ContainsGlobalPixel(pointer)) ?? screens.FirstOrDefault();
    }

    private static FloatingThumbnailCorner ThumbnailCorner() =>
        Enum.TryParse<FloatingThumbnailCorner>(Defaults.String("thumbnailCorner"), true, out var corner)
            && Enum.IsDefined(corner) ? corner : FloatingThumbnailCorner.BottomRight;

    private static Rect ThumbnailWorkArea(ScreenInfo screen)
    {
        var bounds = screen.PixelWorkArea;
        return new Rect(bounds.X, bounds.Y, bounds.Width, bounds.Height);
    }

    private static Point ThumbnailOrigin(Rect workArea, Size size, FloatingThumbnailCorner corner, double scale, Rect? previous) =>
        ThumbnailOrigin(workArea, size,
            corner is FloatingThumbnailCorner.TopLeft or FloatingThumbnailCorner.TopRight,
            corner is FloatingThumbnailCorner.TopLeft or FloatingThumbnailCorner.BottomLeft,
            scale, previous);

    private Point NextThumbnailOrigin(Size size, ScreenInfo screen, FloatingThumbnailCorner corner) =>
        ThumbnailOrigin(ThumbnailWorkArea(screen), size, corner, screen.Scale,
            _thumbnailControllers.LastOrDefault(thumb => !thumb.IsSuspended)?.WindowFrame);

    private void DismissThumbnails(IReadOnlyList<FloatingThumbnailController> thumbnails)
    {
        if (thumbnails.Count == 0) return;
        foreach (var thumb in thumbnails) _thumbnailControllers.Remove(thumb);
        foreach (var thumb in thumbnails) thumb.Dismiss();
        ReflowThumbnails();
    }

    private void ReflowThumbnails()
    {
        var screen = PreferredThumbnailScreen();
        if (screen is null) return;
        var workArea = ThumbnailWorkArea(screen);
        var corner = ThumbnailCorner();
        Rect? previous = null;
        foreach (var thumb in _thumbnailControllers.Where(thumb => !thumb.IsSuspended))
        {
            var dipSize = ThumbnailDipSize(thumb.WindowFrame);
            var origin = ThumbnailOrigin(workArea, dipSize, corner, screen.Scale, previous);
            thumb.MoveTo(origin);
            previous = new Rect(origin, new Size(dipSize.Width * screen.Scale, dipSize.Height * screen.Scale));
        }
    }

    private static Size ThumbnailDipSize(Rect frame)
    {
        if (frame.IsEmpty || frame.Width <= 0 || frame.Height <= 0)
            return FloatingThumbnailController.CurrentThumbnailSize();
        var display = ScreenInfo.FromGlobalPixel(new Point(frame.MidX, frame.MidY));
        return new Size(frame.Width / display.Scale, frame.Height / display.Scale);
    }

    private void ThumbnailEditorDidClose(FloatingThumbnailController controller)
    {
        if (!_thumbnailControllers.Contains(controller)) return;
        if (!controller.ReturnsToStackOnNextEditorClose || PreferredThumbnailScreen() is not { } screen)
        {
            controller.EditorDidClose(null);
            return;
        }

        _thumbnailControllers.Remove(controller);
        ReflowThumbnails();
        var origin = NextThumbnailOrigin(ThumbnailDipSize(controller.WindowFrame), screen, ThumbnailCorner());
        _thumbnailControllers.Add(controller);
        controller.EditorDidClose(origin);
    }

    public void RefreshThumbnail(string entryID, BitmapSource image, CaptureAnnotationData? annotationData = null)
    {
        foreach (var thumb in _thumbnailControllers.Where(thumb => thumb.HistoryEntryID == entryID))
            thumb.UpdateImage(image, annotationData);
    }

    private void SaveAllThumbnailsToFolder()
    {
        var thumbnails = _thumbnailControllers.Where(thumb => !thumb.IsSuspended).ToArray();
        if (thumbnails.Length == 0) return;
        var images = thumbnails.Select(thumb => thumb.Image).ToArray();
        var panel = new OpenFolderDialog
        {
            Title = thumbnails.Length == 1
                ? LF("Choose a folder to save %d screenshot", thumbnails.Length)
                : LF("Choose a folder to save %d screenshots", thumbnails.Length),
        };
        if (panel.ShowDialog() != true) return;

        var template = Defaults.String(FilenameFormatter.UserDefaultsKey) ?? FilenameFormatter.DefaultTemplate;
        if (!template.Contains("{index}", StringComparison.Ordinal)) template += "-{index}";
        var date = DateTimeOffset.Now;
        var saved = new List<int>();
        Exception? failure = null;
        var folder = panel.FolderName;
        MediaExportCoordinator.Shared.Start(Path.GetFileName(folder), L("Saving..."),
            (cancellation, progress) => Task.Run(() =>
            {
                var format = ImageEncoder.CurrentFormat;
                for (int i = 0; i < images.Length; i++)
                {
                    cancellation.Check();
                    try
                    {
                        var encoded = new ImageEncoder.PreparedImage(images[i], format);
                        var data = encoded.Encode() ?? throw new InvalidDataException(L("Save failed"));
                        var name = FilenameFormatter.Format(template, index: i + 1, date: date);
                        AtomicFile.WriteAllBytes(Path.Combine(folder, $"{name}.{encoded.Format.FileExtension}"), data);
                        saved.Add(i);
                    }
                    catch (Exception ex) { failure ??= ex; }
                    progress((i + 1d) / images.Length);
                }
            }),
            error =>
            {
                failure ??= error is OperationCanceledException ? null : error;
                if (failure is not null) ShowFailureToast($"{L("Save failed")}: {failure.Message}");
                if (saved.Count == 0) return;
                PlayCopySound();
                DismissThumbnails(saved
                    .Where(index => !thumbnails[index].IsSuspended && ReferenceEquals(thumbnails[index].Image, images[index]))
                    .Select(index => thumbnails[index]).ToArray());
            });
    }

    public void ShowPin(BitmapSource image, PinSource? source = null)
    {
        var pin = new PinWindowController(image, source) { Delegate = this };
        _pinControllers.Add(pin);
        pin.Show();
    }

    public void PinWindowDidClose(PinWindowController controller) => _pinControllers.Remove(controller);

    private static void OpenCaptureInEditor(BitmapSource image, CaptureAnnotationData? data, string? id, bool disableBeautify,
        DetachedEditorWindowController.Hooks? hooks = null)
    {
        if (data is null)
            DetachedEditorWindowController.Open(image, historyEntryID: id, disableBeautify: disableBeautify, hooks: hooks);
        else
            DetachedEditorWindowController.Open(data.RawImage, annotations: data.Annotations, historyEntryID: id, editState: data.EditState, hooks: hooks);
    }

    private static void PlaySoundIfSaved(bool success)
    {
        if (success) PlayCopySound();
    }

    private static void PlayCopySound()
    {
        if (Defaults.Bool("playCopySound", true)) CaptureSound.Shared.Play();
    }
}
