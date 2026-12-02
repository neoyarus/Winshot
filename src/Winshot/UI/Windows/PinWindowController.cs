using System.Windows.Controls;
using System.Windows.Automation;

namespace Winshot;

public enum PinPlacement { ScreenCenter = 0, CaptureLocation = 1 }

public static class PinPlacementExtensions
{
    public const string UserDefaultsKey = "pinPlacement";

    extension(PinPlacement)
    {
        public static PinPlacement Current
        {
            get => Defaults.Integer(UserDefaultsKey) == 1 ? PinPlacement.CaptureLocation : PinPlacement.ScreenCenter;
            set => Defaults.Set(UserDefaultsKey, (int)value);
        }
    }

    extension(PinPlacement placement)
    {
        public string Title => placement == PinPlacement.CaptureLocation ? L("Original capture position") : L("Center of screen");
    }
}

/// <summary>Physical desktop rectangle and the content's top-left offset within the pinned image, in DIPs.</summary>
public readonly record struct PinSource(Rect Rect, Point? ContentOrigin = null);

public interface PinWindowControllerDelegate
{
    void PinWindowDidClose(PinWindowController controller);
}

public class PinWindowController
{
    private const double MinScale = .1, MaxScale = 5, MaxScreenFraction = .8;
    private readonly BitmapSource image;
    private readonly Size initialWindowSize;
    private readonly Window window;
    private readonly Grid pinView;
    private readonly Button zoomLabel;
    private double scale = 1;
    private bool closed;
    private Point? dragOrigin;
    private Rect dragFrame;
    private const double ShadowInset = 12;

    public PinWindowControllerDelegate? Delegate { get; set; }
    public double Opacity
    {
        get => window.Opacity;
        set => window.Opacity = Math.Clamp(value, 0, 1);
    }

    public PinWindowController(BitmapSource image, PinSource? source = null)
    {
        this.image = image;
        var preferred = EditorWindowChrome.PreferredScreen();
        double displayScale = preferred?.Scale ?? 1;
        var placement = PinPlacement.Current;
        var screens = ScreenInfo.All.Select(screen => EditorWindowChrome.PixelRect(screen.PixelBounds)).ToList();
        var workArea = preferred == null ? new Rect(0, 0, 1440, 900) : EditorWindowChrome.PixelRect(preferred.PixelWorkArea);
        Rect? sourceFrame = null;
        if (placement == PinPlacement.CaptureLocation && source is { } location)
        {
            var imagePixels = new Size(image.PixelWidth, image.PixelHeight);
            var imageScale = BitmapUtil.ScaleOf(image);
            Point? offset = location.ContentOrigin is { } origin ? new Point(origin.X * imageScale, origin.Y * imageScale) : null;
            sourceFrame = CaptureLocationFrame(imagePixels, location with { ContentOrigin = offset }, screens);
        }
        var points = BitmapUtil.PointSize(image);
        var frame = sourceFrame ?? InitialFrame(new Size(points.Width * displayScale, points.Height * displayScale),
            null, PinPlacement.ScreenCenter, screens, workArea);
        initialWindowSize = frame.Size;
        pinView = BuildView(image, Close, OpenInEditor, ResetZoom, out zoomLabel);
        var host = new Border { Padding = new Thickness(ShadowInset), Child = pinView };
        window = EditorWindowChrome.Panel(host, exclude: false);
        double windowDpi = sourceFrame != null
            ? EditorWindowChrome.PreferredScreen(new Point(frame.X + frame.Width / 2, frame.Y + frame.Height / 2))?.Scale ?? displayScale
            : displayScale;
        window.SetPixelBounds(EditorWindowChrome.PixelFrame(AddShadowArea(frame, windowDpi)));
        window.Closed += (_, _) =>
        {
            closed = true;
            Delegate?.PinWindowDidClose(this);
        };
        pinView.MouseLeftButtonDown += OnDragDown;
        pinView.MouseMove += OnDragMove;
        pinView.MouseLeftButtonUp += (_, _) => pinView.ReleaseMouseCapture();
        pinView.LostMouseCapture += (_, _) => dragOrigin = null;
        pinView.MouseRightButtonUp += (_, e) =>
        {
            // A pin can become key on demand, while showing it always preserves focus.
            window.MakeNonActivating(false);
            window.MakeKeyAndOrderFront();
            var items = new List<NativeMenuItem>
            {
                new(L("Copy to Clipboard"), CopyImage) { Shortcut = "Ctrl+C" },
                new(L("Save As..."), SaveImage) { Shortcut = "Ctrl+S" },
                NativeMenuItem.Separator(),
                new(L("Close"), Close)
            };
            NativeMenu.Show(items, pinView.PointToScreen(e.GetPosition(pinView)), window.Handle);
            e.Handled = true;
        };
        window.PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Escape || (Keyboard.Modifiers == ModifierKeys.Control && e.Key == Key.Q)) Close();
            else if (Keyboard.Modifiers == ModifierKeys.Control && e.Key == Key.C) CopyImage();
            else if (Keyboard.Modifiers == ModifierKeys.Control && e.Key == Key.S) SaveImage();
            else return;
            e.Handled = true;
        };
        window.Deactivated += (_, _) => { if (!closed) window.MakeNonActivating(); };
        pinView.PreviewMouseWheel += (_, e) =>
        {
            if (Keyboard.Modifiers == ModifierKeys.Alt) Opacity = Math.Clamp(Opacity + e.Delta / 1200.0, .1, 1);
            else Zoom(1 + e.Delta * .03 / 12, pinView.PointToScreen(e.GetPosition(pinView)));
            e.Handled = true;
        };
        pinView.IsManipulationEnabled = true;
        pinView.ManipulationStarting += (_, e) => e.Mode = ManipulationModes.Scale;
        pinView.ManipulationDelta += (_, e) =>
        {
            Zoom(Math.Sqrt(e.DeltaManipulation.Scale.X * e.DeltaManipulation.Scale.Y), pinView.PointToScreen(e.ManipulationOrigin));
            e.Handled = true;
        };
    }

    public static Rect InitialFrame(Size imageSize, PinSource? source, PinPlacement placement,
        IReadOnlyList<Rect> screenFrames, Rect preferredVisibleFrame)
    {
        if (imageSize.IsEmpty || imageSize.Width <= 0 || imageSize.Height <= 0) imageSize = new Size(1, 1);
        if (placement == PinPlacement.CaptureLocation && source is { } location &&
            CaptureLocationFrame(imageSize, location, screenFrames) is { } captureFrame) return captureFrame;

        var fit = FitScale(imageSize, preferredVisibleFrame);
        return EditorWindowChrome.Center(new Size(imageSize.Width * fit, imageSize.Height * fit), preferredVisibleFrame);
    }

    private static double FitScale(Size size, Rect screen) =>
        Math.Min(1, Math.Min(screen.Width * MaxScreenFraction / size.Width, screen.Height * MaxScreenFraction / size.Height));

    private static Rect? CaptureLocationFrame(Size size, PinSource source, IReadOnlyList<Rect> screenFrames)
    {
        if (source.Rect.IsEmpty) return null;
        var overlaps = screenFrames.Select(screen => (Screen: screen, Overlap: Rect.Intersect(screen, source.Rect)))
            .Where(item => !item.Overlap.IsEmpty && item.Overlap.Width >= 1 && item.Overlap.Height >= 1).ToList();
        if (overlaps.Count == 0) return null;
        var screen = overlaps.MaxBy(item => item.Overlap.Width * item.Overlap.Height).Screen;
        double fit = overlaps.Count > 1 ? 1 : FitScale(size, screen);
        var rect = source.Rect;
        var contentMid = source.ContentOrigin is { } contentOrigin
            ? new Point(contentOrigin.X + rect.Width / 2, contentOrigin.Y + rect.Height / 2)
            : new Point(size.Width / 2, size.Height / 2);
        var result = new Rect(rect.Left + rect.Width / 2 - contentMid.X * fit,
            rect.Top + rect.Height / 2 - contentMid.Y * fit, size.Width * fit, size.Height * fit);
        if (overlaps.Count == 1)
        {
            result.X = Math.Clamp(result.X, screen.Left, screen.Right - result.Width);
            result.Y = Math.Clamp(result.Y, screen.Top, screen.Bottom - result.Height);
        }
        return result;
    }

    public void Show()
    {
        if (!closed) window.OrderFrontRegardless();
    }

    public void Close()
    {
        if (!closed) window.Close();
    }

    private void OpenInEditor()
    {
        DetachedEditorWindowController.Open(image);
        Close();
    }

    private void CopyImage() => ImageEncoder.CopyToClipboard(image);
    private void SaveImage() => ImageSaveService.ShowSavePanel(image, sheetWindow: window);

    private void OnDragDown(object sender, MouseButtonEventArgs e)
    {
        if (e.Handled || !pinView.CaptureMouse()) return;
        dragOrigin = ScreenInfo.CursorGlobalPixel;
        dragFrame = EditorWindowChrome.PixelRect(window.PixelBounds);
    }

    private void OnDragMove(object sender, MouseEventArgs e)
    {
        if (dragOrigin is not { } origin || e.LeftButton != MouseButtonState.Pressed) return;
        var delta = ScreenInfo.CursorGlobalPixel - origin;
        var frame = dragFrame;
        frame.Offset(delta);
        window.SetPixelBounds(EditorWindowChrome.PixelFrame(frame));
    }

    private void Zoom(double factor, Point pivot) => SetZoom(scale * factor, pivot);

    private void SetZoom(double target, Point pivot)
    {
        double newScale = Math.Clamp(target, MinScale, MaxScale);
        if (Math.Abs(scale - newScale) < .001) return;
        Rect current = ContentFrame();
        double fractionX = (pivot.X - current.Left) / current.Width;
        double fractionY = (pivot.Y - current.Top) / current.Height;
        Size size = new(initialWindowSize.Width * newScale, initialWindowSize.Height * newScale);
        Rect frame = new(pivot.X - fractionX * size.Width, pivot.Y - fractionY * size.Height, size.Width, size.Height);
        scale = newScale;
        double dpi = EditorWindowChrome.PreferredScreen(pivot)?.Scale ?? window.DpiScale;
        window.SetPixelBounds(EditorWindowChrome.PixelFrame(AddShadowArea(frame, dpi)));
        ((TextBlock)zoomLabel.Content).Text = $"{Math.Round(scale * 100)}%";
    }

    private static Rect AddShadowArea(Rect content, double dpi)
    {
        content.Inflate(ShadowInset * dpi, ShadowInset * dpi);
        return content;
    }

    private Rect ContentFrame()
    {
        var frame = EditorWindowChrome.PixelRect(window.PixelBounds);
        double inset = ShadowInset * window.DpiScale;
        frame.Inflate(-Math.Min(inset, (frame.Width - 1) / 2), -Math.Min(inset, (frame.Height - 1) / 2));
        return frame;
    }

    private void ResetZoom()
    {
        var frame = ContentFrame();
        SetZoom(1, new Point(frame.Left + frame.Width / 2, frame.Top + frame.Height / 2));
    }

    internal static Grid BuildView(BitmapSource image, Action close, Action edit, Action reset, out Button zoom,
        bool hovered = false)
    {
        var view = new Grid { Background = Brushes.Transparent };
        var picture = new PinImage(image) { Effect = EditorWindowChrome.Shadow() };
        view.Children.Add(picture);

        var controls = new StackPanel
        {
            Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right,
            VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 6, 6, 0),
            Visibility = hovered ? Visibility.Visible : Visibility.Collapsed
        };
        var background = Colors.Black.WithAlpha(.6).ToBrush();
        zoom = EditorWindowChrome.Button(EditorWindowChrome.Label("100%", 11, Colors.White, 500, mono: true),
            reset, height: 24, radius: 12, background: background, hover: Colors.Black.WithAlpha(.7).ToBrush());
        zoom.MinWidth = 42;
        zoom.Padding = new Thickness(7, 0, 7, 0);
        zoom.Margin = new Thickness(0, 0, 6, 0);
        controls.Children.Add(zoom);
        controls.Children.Add(OverlayButton("pencil", L("Open in Editor"), edit, 4));
        controls.Children.Add(OverlayButton("xmark", L("Close"), close, 0));
        view.Children.Add(controls);
        view.MouseEnter += (_, _) => controls.Visibility = Visibility.Visible;
        view.MouseLeave += (_, _) => controls.Visibility = Visibility.Collapsed;
        return view;

        Button OverlayButton(string symbol, string name, Action action, double gap)
        {
            var button = EditorWindowChrome.Button(EditorWindowChrome.Icon(symbol, 12, Colors.White), action, 24, 24, 12, background,
                Colors.Black.WithAlpha(.7).ToBrush());
            button.Margin = new Thickness(0, 0, gap, 0);
            AutomationProperties.SetName(button, name);
            return button;
        }
    }

    private sealed class PinImage(BitmapSource bitmap) : FrameworkElement
    {
        protected override void OnRender(DrawingContext context)
        {
            var bounds = new Rect(RenderSize);
            if (bounds.Width < 1 || bounds.Height < 1) return;
            context.PushClip(new RectangleGeometry(bounds, 6, 6));
            context.DrawImage(bitmap, bounds);
            bounds.Inflate(-.5, -.5);
            context.DrawRoundedRectangle(null, new Pen(Colors.White.WithAlpha(.3).ToBrush(), 1), bounds, 6, 6);
            context.Pop();
        }
    }
}
