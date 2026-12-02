using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Interop;

namespace Winshot;

public enum ImageContextTransform { RotateLeft = 0, RotateRight = 1, FlipHorizontal = 2, FlipVertical = 3 }

public static class ImageContextMenu
{
    public static NativeMenuItem Item(string title, string? symbolName, Action? action, string? keyEquivalent = null) =>
        new(title, action, symbolName) { Shortcut = keyEquivalent };

    public static void AddTransformItems(List<NativeMenuItem> menu, Action<ImageContextTransform> action)
    {
        menu.Add(Item(L("Rotate Left"), "rotate.left", () => action(ImageContextTransform.RotateLeft)));
        menu.Add(Item(L("Rotate Right"), "rotate.right", () => action(ImageContextTransform.RotateRight)));
        menu.Add(Item(L("Flip Horizontal"), "flip.horizontal", () => action(ImageContextTransform.FlipHorizontal)));
        menu.Add(Item(L("Flip Vertical"), "flip.vertical", () => action(ImageContextTransform.FlipVertical)));
    }

    public static BitmapSource MacshotTransformed(this BitmapSource image, ImageContextTransform transform)
    {
        Transform matrix = transform switch
        {
            ImageContextTransform.RotateLeft => new RotateTransform(-90),
            ImageContextTransform.RotateRight => new RotateTransform(90),
            ImageContextTransform.FlipHorizontal => new ScaleTransform(-1, 1),
            ImageContextTransform.FlipVertical => new ScaleTransform(1, -1),
            _ => throw new ArgumentOutOfRangeException(nameof(transform))
        };
        var output = new TransformedBitmap(image, matrix);
        output.Freeze();
        return output;
    }

    public static NativeMenuItem OpenWithItem(Action action) => Item(L("Open With"), "arrow.up.right.square", action);
    public static NativeMenuItem ShareItem(Action action) => Item(L("Share"), "square.and.arrow.up", action);
}

public enum ThumbnailClickAction { Dismiss, OpenEditor, Copy, Nothing }
public enum ThumbnailEditBehavior { Dismiss, Keep, ReturnAfterClose }
public enum FloatingThumbnailCorner { BottomRight, BottomLeft, TopRight, TopLeft }

public static class ThumbnailClickActionExtensions
{
    public const string UserDefaultsKey = "thumbnailClickAction";
    public static ThumbnailClickAction Parse(string? value) => value switch
    {
        "openEditor" => ThumbnailClickAction.OpenEditor, "copy" => ThumbnailClickAction.Copy,
        "nothing" => ThumbnailClickAction.Nothing, _ => ThumbnailClickAction.Dismiss
    };
    extension(ThumbnailClickAction)
    {
        public static ThumbnailClickAction Current => Parse(Defaults.String(UserDefaultsKey));
    }
}

public static class ThumbnailEditBehaviorExtensions
{
    public const string UserDefaultsKey = "thumbnailEditBehavior";
    public static ThumbnailEditBehavior Parse(string? value) => value switch
    {
        "keep" => ThumbnailEditBehavior.Keep, "returnAfterClose" => ThumbnailEditBehavior.ReturnAfterClose,
        _ => ThumbnailEditBehavior.Dismiss
    };
    extension(ThumbnailEditBehavior)
    {
        public static ThumbnailEditBehavior Current => Parse(Defaults.String(UserDefaultsKey));
    }
}

public static class FloatingThumbnailCornerExtensions
{
    extension(FloatingThumbnailCorner)
    {
        public static FloatingThumbnailCorner Current => Defaults.String("thumbnailCorner") switch
        {
            "bottomLeft" => FloatingThumbnailCorner.BottomLeft, "topRight" => FloatingThumbnailCorner.TopRight,
            "topLeft" => FloatingThumbnailCorner.TopLeft, _ => FloatingThumbnailCorner.BottomRight
        };
    }

    extension(FloatingThumbnailCorner corner)
    {
        public bool IsLeft => corner is FloatingThumbnailCorner.BottomLeft or FloatingThumbnailCorner.TopLeft;
        public bool IsTop => corner is FloatingThumbnailCorner.TopLeft or FloatingThumbnailCorner.TopRight;
    }
}

public record struct ThumbnailEditingState
{
    public enum OpenResult { DismissPreview, KeepPreview, SuspendPreview }
    public enum CloseResult { Ignored, StillEditing, FinishedEditing, ReturnToStack }
    public int OpenEditorCount { get; private set; }
    public bool IsSuspended { get; private set; }
    public bool IsEditing => OpenEditorCount > 0;
    public bool ReturnsOnNextEditorClose => IsSuspended && OpenEditorCount == 1;

    public OpenResult EditorWillOpen(ThumbnailEditBehavior behavior)
    {
        if (behavior == ThumbnailEditBehavior.Dismiss) return OpenResult.DismissPreview;
        OpenEditorCount++;
        if (behavior != ThumbnailEditBehavior.ReturnAfterClose || IsSuspended) return OpenResult.KeepPreview;
        IsSuspended = true;
        return OpenResult.SuspendPreview;
    }

    public CloseResult EditorDidClose()
    {
        if (OpenEditorCount == 0) return CloseResult.Ignored;
        if (--OpenEditorCount > 0) return CloseResult.StillEditing;
        if (!IsSuspended) return CloseResult.FinishedEditing;
        IsSuspended = false;
        return CloseResult.ReturnToStack;
    }
}

public sealed class FloatingThumbnailStackPlan
{
    public int? UpdateIndex { get; }
    public List<int> DismissIndices { get; }

    public FloatingThumbnailStackPlan(int? updateIndex, List<int> dismissIndices) =>
        (UpdateIndex, DismissIndices) = (updateIndex, dismissIndices);

    public FloatingThumbnailStackPlan(IReadOnlyList<string?> existingEntryIDs, string? newEntryID, bool stacking)
    {
        for (int i = 0; newEntryID != null && i < existingEntryIDs.Count; i++)
        {
            if (existingEntryIDs[i] != newEntryID) continue;
            UpdateIndex = i;
            break;
        }
        DismissIndices = stacking ? [] : Enumerable.Range(0, existingEntryIDs.Count).Where(i => i != UpdateIndex).ToList();
    }
}

public class FloatingThumbnailController
{
    private Window? window;
    private ThumbnailView? thumbnailView;
    private FloatingThumbnailCorner corner;
    private ScreenInfo? screen;
    private Rect targetFrame = Rect.Empty;
    private DispatcherTimer? dismissTimer;
    private DispatcherTimer? swipeEndTimer;
    private CancellationTokenSource? animation;
    private ThumbnailEditingState editing;
    private Rect? gestureFrame;
    private bool slidingOut;
    private bool exporting;
    private Point? pressPoint;
    private double dismissOffset;
    private bool menuOpen;

    public FloatingThumbnailController(BitmapSource image) => Image = image;
    public BitmapSource Image { get; private set; }
    public string? HistoryEntryID { get; set; }
    public CaptureAnnotationData? AnnotationData { get; set; }
    public bool IsEditing => editing.IsEditing;
    public bool IsSuspended => editing.IsSuspended;
    public bool CanUpdateInPlace => window != null && !slidingOut && gestureFrame == null;
    public bool ReturnsToStackOnNextEditorClose => editing.ReturnsOnNextEditorClose;
    public Rect WindowFrame => targetFrame;
    public IntPtr? WindowNumber => window?.Handle;
    public Action? OnDismiss { get; set; }
    public Action? OnSuspended { get; set; }
    public Action? OnCopy { get; set; }
    public Action? OnSave { get; set; }
    public Action? OnSaveAs { get; set; }
    public Action? OnPin { get; set; }
    public Action? OnEdit { get; set; }
    public Action? OnUpload { get; set; }
    public Action? OnDelete { get; set; }
    public Action? OnCloseAll { get; set; }
    public Action? OnSaveAll { get; set; }
    public Action<BitmapSource>? OnTransform { get; set; }
    public Action? OnOCR { get; set; }

    private double RestingAlpha => IsEditing ? .5 : 1;
    private double DismissDirection => corner.IsLeft ? -1 : 1;

    public static Size CurrentThumbnailSize()
    {
        double scale = Defaults.Has("thumbnailScale") ? Defaults.Double("thumbnailScale") : 1;
        scale = double.IsFinite(scale) ? Math.Clamp(scale, .55, 2) : 1;
        return new Size(Math.Round(240 * scale), Math.Round(160 * scale));
    }

    public static Point StackOrigin(ScreenInfo screen, FloatingThumbnailCorner corner, int index = 0)
    {
        const double padding = 16, gap = 8;
        Rect work = screen.LocalWorkArea;
        var size = CurrentThumbnailSize();
        double x = corner.IsLeft ? work.Left + padding : work.Right - padding - size.Width;
        double step = padding + index * (size.Height + gap);
        double y = corner.IsTop ? work.Top + step : work.Bottom - step - size.Height;
        return screen.LocalToGlobalPixel(new Point(x, y));
    }

    public void Show(Point origin, FloatingThumbnailCorner corner)
    {
        if (EditorWindowChrome.PreferredScreen(origin) is { } display) Show(origin, corner, display);
    }

    public void Show(Point origin, FloatingThumbnailCorner corner, ScreenInfo screen)
    {
        if (window != null) return;
        this.corner = corner;
        this.screen = screen;
        var size = CurrentThumbnailSize();
        var width = size.Width * screen.Scale;
        var height = size.Height * screen.Scale;
        var work = EditorWindowChrome.PixelRect(screen.PixelWorkArea);
        var inset = 16 * screen.Scale;
        targetFrame = new Rect(Math.Clamp(origin.X, work.Left + inset, Math.Max(work.Left + inset, work.Right - width - inset)),
            Math.Clamp(origin.Y, work.Top + inset, Math.Max(work.Top + inset, work.Bottom - height - inset)), width, height);

        thumbnailView = new ThumbnailView(this, size, Defaults.Bool("thumbnailLetterbox"));
        var view = thumbnailView;
        window = EditorWindowChrome.Panel(view);
        view.MouseEnter += (_, _) => { view.Hovered = true; PauseAutoDismiss(); };
        view.MouseLeave += (_, _) => { view.Hovered = false; ScheduleAutoDismiss(); };
        view.MouseLeftButtonDown += BeginMouseGesture;
        view.MouseMove += MoveMouseGesture;
        view.MouseLeftButtonUp += EndMouseGesture;
        view.LostMouseCapture += (_, _) =>
        {
            if (pressPoint == null) return;
            pressPoint = null;
            if (gestureFrame != null) EndDismissDrag(0, false);
        };
        view.MouseRightButtonUp += (_, _) => ShowContextMenu();
        view.IsManipulationEnabled = true;
        view.ManipulationStarting += (_, e) => e.Mode = ManipulationModes.TranslateX | ManipulationModes.TranslateY;
        view.ManipulationDelta += (_, e) =>
        {
            var delta = e.DeltaManipulation.Translation;
            if (gestureFrame == null && Math.Abs(delta.X) <= Math.Abs(delta.Y) * .35) return;
            HorizontalSwipe(delta.X * screen.Scale);
            e.Handled = true;
        };
        if (HwndSource.FromHwnd(window.Handle) is { } source) source.AddHook(HorizontalWheelHook);
        SlideBackIn(origin: targetFrame.TopLeft);
        ScheduleAutoDismiss();
    }

    private nint HorizontalWheelHook(nint hwnd, int message, nint wParam, nint lParam, ref bool handled)
    {
        const int horizontalMouseWheel = 0x020E;
        if (message == horizontalMouseWheel)
        {
            HorizontalSwipe((short)((long)wParam >> 16) * (screen?.Scale ?? 1) / 6);
            handled = true;
        }
        return 0;
    }

    private void HorizontalSwipe(double delta)
    {
        if (window == null || slidingOut || exporting || thumbnailView?.OverAction == true && gestureFrame == null) return;
        double directional = delta * DismissDirection;
        if (gestureFrame == null && directional <= 0) return;
        BeginDismissDrag();
        dismissOffset = Math.Max(0, dismissOffset + directional);
        UpdateDismissDrag(dismissOffset);
        swipeEndTimer?.Stop();
        swipeEndTimer = MainThread.AsyncAfter(.12, () => EndDismissDrag(dismissOffset, true));
    }

    private void BeginMouseGesture(object sender, MouseButtonEventArgs e)
    {
        if (e.Handled || thumbnailView == null || !thumbnailView.CaptureMouse()) return;
        pressPoint = ScreenInfo.CursorGlobalPixel;
        dismissOffset = 0;
        PauseAutoDismiss();
    }

    private async void MoveMouseGesture(object sender, MouseEventArgs e)
    {
        if (pressPoint is not { } origin || window == null || thumbnailView is not { } view || e.LeftButton != MouseButtonState.Pressed) return;
        var delta = ScreenInfo.CursorGlobalPixel - origin;
        double dpi = screen?.Scale ?? 1;
        double edgeward = delta.X * DismissDirection;
        if (gestureFrame != null || edgeward > 6 * dpi && Math.Abs(delta.X) >= Math.Max(6 * dpi, Math.Abs(delta.Y) * .35))
        {
            BeginDismissDrag();
            dismissOffset = Math.Max(0, edgeward);
            UpdateDismissDrag(dismissOffset);
            return;
        }
        if (delta.Length <= 8 * dpi) return;

        pressPoint = null;
        exporting = true;
        view.ReleaseMouseCapture();
        var image = Image;
        string? path = await EditorDragHandleView.WriteDragFile(image, png: false);
        if (window == null) return;
        if (path != null && Mouse.LeftButton == MouseButtonState.Pressed)
        {
            EditorWindowChrome.DragFile(view, path, image);
            Dismiss();
        }
        else
        {
            exporting = false;
            ScheduleAutoDismiss();
        }
    }

    private void EndMouseGesture(object sender, MouseButtonEventArgs e)
    {
        if (pressPoint == null || thumbnailView is not { } view) return;
        pressPoint = null;
        view.ReleaseMouseCapture();
        if (gestureFrame != null) EndDismissDrag(dismissOffset, false);
        else if (view.IsMouseOver) HandleBodyClick();
        ScheduleAutoDismiss();
    }

    private void HandleBodyClick()
    {
        switch (ThumbnailClickAction.Current)
        {
            case ThumbnailClickAction.Dismiss: Dismiss(); break;
            case ThumbnailClickAction.OpenEditor: OpenEditor(); break;
            case ThumbnailClickAction.Copy: Complete(OnCopy); break;
        }
    }

    private void PauseAutoDismiss()
    {
        dismissTimer?.Stop();
        dismissTimer = null;
    }

    private void ScheduleAutoDismiss()
    {
        PauseAutoDismiss();
        if (window == null || IsEditing || slidingOut || exporting || menuOpen || gestureFrame != null || thumbnailView?.Hovered == true) return;
        int seconds = Defaults.Has("thumbnailAutoDismissSeconds") ? Defaults.Integer("thumbnailAutoDismissSeconds") :
            Defaults.Has("thumbnailAutoDismiss") ? Defaults.Integer("thumbnailAutoDismiss") : 5;
        if (seconds > 0) dismissTimer = MainThread.AsyncAfter(seconds, () => AnimateOut(.4));
    }

    public void RestartAutoDismiss() => ScheduleAutoDismiss();

    public void OpenEditor()
    {
        switch (editing.EditorWillOpen(ThumbnailEditBehavior.Current))
        {
            case ThumbnailEditingState.OpenResult.DismissPreview:
                InvokeEditor();
                Dismiss();
                return;
            case ThumbnailEditingState.OpenResult.SuspendPreview:
                HideWindow();
                if (thumbnailView != null) thumbnailView.Hovered = false;
                OnSuspended?.Invoke();
                break;
        }
        if (thumbnailView != null) thumbnailView.Dimmed = true;
        if (window != null) window.Opacity = RestingAlpha;
        PauseAutoDismiss();
        InvokeEditor();

        void InvokeEditor()
        {
            if (OnEdit != null)
            {
                OnEdit();
                return;
            }
            var data = AnnotationData;
            DetachedEditorWindowController.Open(data?.RawImage ?? Image, annotations: data?.Annotations,
                historyEntryID: HistoryEntryID, disableBeautify: data == null, editState: data?.EditState,
                hooks: new DetachedEditorWindowController.Hooks(
                    (newImage, newData, id) => { HistoryEntryID = id; UpdateImage(newImage, newData); },
                    () => EditorDidClose(null)));
        }
    }

    public void EditorDidClose(Point? returnTo)
    {
        var result = editing.EditorDidClose();
        if (result is ThumbnailEditingState.CloseResult.Ignored or ThumbnailEditingState.CloseResult.StillEditing) return;
        if (thumbnailView != null) thumbnailView.Dimmed = false;
        if (window != null) window.Opacity = RestingAlpha;
        if (result == ThumbnailEditingState.CloseResult.ReturnToStack && !targetFrame.IsEmpty)
            SlideBackIn(returnTo ?? targetFrame.TopLeft);
        ScheduleAutoDismiss();
    }

    private void SlideBackIn(Point origin)
    {
        if (window is not { } win) return;
        SetTargetOrigin(origin);
        win.Opacity = RestingAlpha;
        win.SetPixelBounds(EditorWindowChrome.PixelFrame(Offscreen(targetFrame)));
        win.OrderFrontRegardless();
        Animate(targetFrame, .3, -3, RestingAlpha);
    }

    public void MoveTo(Point origin)
    {
        if (window == null || slidingOut || gestureFrame != null || targetFrame.Location == origin) return;
        SetTargetOrigin(origin);
        if (!IsSuspended && window.IsVisible) Animate(targetFrame, .25, 0, RestingAlpha);
    }

    private void SetTargetOrigin(Point origin)
    {
        if (screen is { } previous && EditorWindowChrome.PreferredScreen(origin) is { } next &&
            next.HMonitor != previous.HMonitor)
        {
            double ratio = next.Scale / previous.Scale;
            screen = next;
            targetFrame.Size = new Size(targetFrame.Width * ratio, targetFrame.Height * ratio);
        }
        targetFrame.Location = origin;
    }

    public void HideWindow()
    {
        animation?.Cancel();
        PauseAutoDismiss();
        window?.Hide();
    }

    public void ShowWindow()
    {
        if (IsSuspended || window is not { } win || slidingOut) return;
        win.SetPixelBounds(EditorWindowChrome.PixelFrame(targetFrame));
        win.OrderFrontRegardless();
        ScheduleAutoDismiss();
    }

    public void UpdateImage(BitmapSource newImage, CaptureAnnotationData? annotationData = null)
    {
        Image = newImage;
        AnnotationData = annotationData;
        thumbnailView?.RefreshImage();
    }

    private Rect Offscreen(Rect frame)
    {
        var work = screen?.PixelWorkArea ?? ScreenInfo.UnderCursor.PixelWorkArea;
        double offset = 10 * (screen?.Scale ?? 1);
        frame.X = corner.IsLeft ? work.X - frame.Width - offset : work.X + work.Width + offset;
        return frame;
    }

    private void Animate(Rect target, double duration, double curve, double opacity, Action? complete = null)
    {
        if (window == null) return;
        animation?.Cancel();
        animation?.Dispose();
        animation = new CancellationTokenSource();
        EditorWindowChrome.AnimateWindow(window, target, duration, curve, opacity, animation.Token, complete);
    }

    private void BeginDismissDrag()
    {
        if (window == null || gestureFrame != null) return;
        animation?.Cancel();
        PauseAutoDismiss();
        gestureFrame = EditorWindowChrome.PixelRect(window.PixelBounds);
    }

    private double Threshold
    {
        get
        {
            double dpi = screen?.Scale ?? 1;
            return Math.Clamp(targetFrame.Width * .05, 8 * dpi, 16 * dpi);
        }
    }

    private void UpdateDismissDrag(double offset)
    {
        if (window == null || gestureFrame is not { } start) return;
        start.X += Math.Max(0, offset) * DismissDirection;
        window.SetPixelBounds(EditorWindowChrome.PixelFrame(start));
        window.Opacity = RestingAlpha * (1 - Math.Min(1, offset / (Threshold * 1.4)) * .45);
    }

    private void EndDismissDrag(double offset, bool swipe)
    {
        swipeEndTimer?.Stop();
        swipeEndTimer = null;
        gestureFrame = null;
        dismissOffset = 0;
        if (offset >= Threshold) AnimateOut(swipe ? .22 : .4);
        else Animate(targetFrame, .18, -3, RestingAlpha, ScheduleAutoDismiss);
    }

    private void AnimateOut(double duration)
    {
        if (window == null || slidingOut) return;
        if (!window.IsVisible) { Dismiss(); return; }
        slidingOut = true;
        Animate(Offscreen(targetFrame), duration, 3, 0, Dismiss);
    }

    public void Dismiss()
    {
        PauseAutoDismiss();
        swipeEndTimer?.Stop();
        animation?.Cancel();
        animation?.Dispose();
        animation = null;
        var old = window;
        window = null;
        thumbnailView = null;
        old?.Close();
        var onDismiss = OnDismiss;
        OnDismiss = null;
        onDismiss?.Invoke();
    }

    private void Complete(Action? action)
    {
        action?.Invoke();
        Dismiss();
    }

    private void ShowContextMenu()
    {
        if (window is not { } win) return;
        menuOpen = true;
        PauseAutoDismiss();
        var items = new List<NativeMenuItem>
        {
            ImageContextMenu.Item(L("Copy"), "doc.on.doc", () => Complete(OnCopy), "Ctrl+C"),
            ImageContextMenu.Item(L("Save"), "square.and.arrow.down", () => Complete(OnSave)),
            ImageContextMenu.Item(L("Save As..."), "square.and.arrow.down.on.square", () => Complete(OnSaveAs)),
            NativeMenuItem.Separator(),
            ImageContextMenu.Item(L("Open in Editor"), "pencil", OpenEditor, "Ctrl+E"),
            ImageContextMenu.Item(L("Pin to Screen"), "pin.fill", () => Complete(OnPin))
        };
#if !OFFLINE
        items.Add(ImageContextMenu.Item(L("Upload"), "icloud.and.arrow.up", () => Complete(OnUpload)));
#endif
        items.Add(ImageContextMenu.Item(L("Quick Look"), "eye", () => EditorWindowChrome.QuickLook(Image), "Space"));
        items.Add(ImageContextMenu.Item(L("Run OCR & QR"), "text.viewfinder", OnOCR));
        items.Add(NativeMenuItem.Separator());
        ImageContextMenu.AddTransformItems(items, transform =>
        {
            var transformed = Image.MacshotTransformed(transform);
            UpdateImage(transformed);
            OnTransform?.Invoke(transformed);
        });
        items.Add(NativeMenuItem.Separator());
        items.Add(ImageContextMenu.OpenWithItem(() => WithFile((file, hwnd) => { EditorNative.OpenWith(hwnd, file); return Task.CompletedTask; })));
        items.Add(ImageContextMenu.ShareItem(() => WithFile(ShareService.Share)));
        items.Add(NativeMenuItem.Separator());
        items.Add(ImageContextMenu.Item(L("Delete"), "trash", () => Complete(OnDelete), "Delete"));
        items.Add(NativeMenuItem.Separator());
        items.Add(ImageContextMenu.Item(L("Close All"), "xmark.circle", OnCloseAll));
        items.Add(ImageContextMenu.Item(L("Save All to Folder…"), "folder", OnSaveAll));
        try { NativeMenu.Show(items, ScreenInfo.CursorGlobalPixel, win.Handle); }
        finally { menuOpen = false; ScheduleAutoDismiss(); }
    }

    private async void WithFile(Func<string, IntPtr, Task> action)
    {
        var file = await EditorDragHandleView.WriteDragFile(Image, png: false);
        if (file == null || window is not { } win) return;
        try { await action(file, win.Handle); }
        catch (Exception ex) { Log.Error("Thumbnail file action failed", ex); }
    }

    internal static FrameworkElement RenderView(BitmapSource image, bool hovered) =>
        new ThumbnailView(new FloatingThumbnailController(image), new Size(240, 160), letterbox: false) { Hovered = hovered };

    private sealed class ThumbnailView : Grid
    {
        private readonly FloatingThumbnailController controller;
        private readonly Size size;
        private readonly ThumbnailPicture picture;
        private readonly Grid controls;
        private readonly List<Button> buttons = [];
        private bool hovered;

        public ThumbnailView(FloatingThumbnailController controller, Size size, bool letterbox)
        {
            this.controller = controller;
            this.size = size;
            var bounds = new Rect(size);
            Clip = new RectangleGeometry(bounds, 12, 12);
            Background = ColorExtensions.White(.12, 1).ToBrush();
            picture = new ThumbnailPicture(controller.Image, letterbox);
            RenderOptions.SetBitmapScalingMode(picture, BitmapScalingMode.HighQuality);
            Children.Add(picture);
            controls = new Grid { Background = Colors.Black.WithAlpha(.45).ToBrush(), Visibility = Visibility.Collapsed };
            Children.Add(controls);

            double margin = Scaled(10, 5);
            double diameter = Scaled(28, 18);
            AddCorner("xmark", L("Close"), controller.Dismiss, HorizontalAlignment.Left, VerticalAlignment.Top);
            AddCorner("pin.fill", L("Pin to Screen"), () => controller.Complete(controller.OnPin), HorizontalAlignment.Right, VerticalAlignment.Top);
            AddCorner("pencil", L("Open in Editor"), controller.OpenEditor, HorizontalAlignment.Left, VerticalAlignment.Bottom);
#if !OFFLINE
            AddCorner("icloud.and.arrow.up", L("Upload"), () => controller.Complete(controller.OnUpload), HorizontalAlignment.Right, VerticalAlignment.Bottom);
#endif

            var actions = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            var font = Scaled(13, 9);
            double longest = Math.Max(UIFonts.Text(L("Copy"), font, Colors.Black, 500).Width, UIFonts.Text(L("Save"), font, Colors.Black, 500).Width);
            var width = Math.Min(size.Width - margin * 2, Math.Max(Scaled(110, 64), Math.Ceiling(longest + Scaled(32, 18))));
            var height = Scaled(32, 18);
            actions.Children.Add(MakeAction(L("Copy"), () => controller.Complete(controller.OnCopy), width, height, font));
            var save = MakeAction(L("Save"), () => controller.Complete(controller.OnSave), width, height, font);
            save.Margin = new Thickness(0, Scaled(8, 4), 0, 0);
            actions.Children.Add(save);
            controls.Children.Add(actions);

            void AddCorner(string symbol, string title, Action action, HorizontalAlignment x, VerticalAlignment y)
            {
                var button = EditorWindowChrome.Button(EditorWindowChrome.Icon(symbol, Scaled(13, 9), Colors.White),
                    action, diameter, diameter, diameter / 2, Colors.White.WithAlpha(.18).ToBrush(),
                    Colors.White.WithAlpha(.35).ToBrush(), Colors.White.WithAlpha(.5).ToBrush());
                button.HorizontalAlignment = x;
                button.VerticalAlignment = y;
                button.Margin = new Thickness(margin);
                AutomationProperties.SetName(button, title);
                buttons.Add(button);
                controls.Children.Add(button);
            }
        }

        private Button MakeAction(string label, Action action, double width, double height, double font)
        {
            var button = EditorWindowChrome.Button(EditorWindowChrome.Label(label, font, ColorExtensions.White(.1, 1), 500),
                action, width, height, height / 2, Colors.White.WithAlpha(.85).ToBrush(), Colors.White.WithAlpha(.95).ToBrush());
            buttons.Add(button);
            return button;
        }

        private double Scaled(double value, double minimum) =>
            Math.Max(minimum, Math.Round(value * Math.Clamp(Math.Min(size.Width / 240, size.Height / 160), .55, 2)));

        public bool Hovered
        {
            get => hovered;
            set { hovered = value; controls.Visibility = value ? Visibility.Visible : Visibility.Collapsed; }
        }

        public bool OverAction => buttons.Any(button => button.IsMouseOver);
        public bool Dimmed
        {
            set { picture.Dimmed = value; RefreshImage(); }
        }

        public void RefreshImage()
        {
            picture.SetImage(controller.Image);
        }
    }

    private sealed class ThumbnailPicture(BitmapSource image, bool letterbox) : FrameworkElement
    {
        private BitmapSource displayed = image;
        public bool Dimmed { get; set; }

        public void SetImage(BitmapSource bitmap)
        {
            displayed = Dimmed ? new FormatConvertedBitmap(bitmap, PixelFormats.Gray8, null, 0) : bitmap;
            InvalidateVisual();
        }

        protected override void OnRender(DrawingContext context)
        {
            var bounds = new Rect(RenderSize);
            var rect = EditorWindowChrome.Fit(BitmapUtil.PointSize(displayed), bounds, fill: !letterbox);
            if (!rect.IsEmpty) context.DrawImage(displayed, rect);
            if (bounds.Width < 1 || bounds.Height < 1) return;
            bounds.Inflate(-.5, -.5);
            context.DrawRoundedRectangle(null, new Pen(Colors.White.WithAlpha(.4).ToBrush(), 1.5), bounds, 12, 12);
        }
    }
}
