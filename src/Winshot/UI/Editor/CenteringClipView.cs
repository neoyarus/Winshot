using System.Windows.Controls;
using System.Windows.Controls.Primitives;

namespace Winshot;

/// <summary>A scroll viewport that centers the document in the space left by the editor toolbars.</summary>
public class CenteringClipView : ScrollViewer
{
    private const double RightInset = 50;
    private const double BottomInset = 84;
    public const double MinMagnification = 0.1;
    public const double MaxMagnification = 8;
    private readonly ScaleTransform scaleTransform = new(1, 1);
    private readonly Border center;
    private Point? panStart;
    private Point panOffsets;
    private bool isPanning;
    public EditorView DocumentView { get; }
    public double Magnification => scaleTransform.ScaleX;
    public event Action<double>? MagnificationChanged;

    public CenteringClipView(EditorView documentView)
    {
        DocumentView = documentView;
        DocumentView.ClipView = this;
        var margin = OverlayView.EditorDocumentMargin;
        DocumentView.RenderTransform = new TranslateTransform(margin, margin);
        var document = new Grid
        {
            LayoutTransform = scaleTransform, ClipToBounds = true,
            HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center
        };
        document.Children.Add(DocumentView);
        center = new Border
        {
            Child = document,
            Padding = new Thickness(0, 0, RightInset, BottomInset),
            Background = Brushes.Transparent
        };
        Content = center;
        Background = ColorExtensions.White(.15, 1).ToBrush();
        HorizontalScrollBarVisibility = ScrollBarVisibility.Auto;
        VerticalScrollBarVisibility = ScrollBarVisibility.Auto;
        // NSScrollView overlay scrollers instead of the Windows classic scroll bars.
        Resources.MergedDictionaries.Add(MacControls.CreateResources());
        Style = (Style)FindResource("MacOverlayScrollViewer");
        CanContentScroll = false;
        DocumentView.IsManipulationEnabled = false;
        IsManipulationEnabled = true;
        Focusable = false;
        ScrollChanged += (_, _) => UpdateCentering();
        SizeChanged += (_, _) => UpdateCentering();
        LostMouseCapture += (_, _) => { panStart = null; isPanning = false; };
    }

    private ScrollContentPresenter? Presenter =>
        Template?.FindName("PART_ScrollContentPresenter", this) as ScrollContentPresenter;

    private void UpdateCentering()
    {
        if (ViewportWidth <= 0 || ViewportHeight <= 0) return;
        center.MinWidth = ViewportWidth;
        center.MinHeight = ViewportHeight;
    }

    public void FitCanvas(bool initial = false)
    {
        UpdateLayout();
        double width = Math.Max(0, ViewportWidth - RightInset);
        double height = Math.Max(0, ViewportHeight - BottomInset);
        if (width == 0 || height == 0 || DocumentView.Width <= 0 || DocumentView.Height <= 0) return;
        if (initial && DocumentView.ScreenshotImage is { } image && image.Width <= width && image.Height <= height)
        {
            SetMagnification(1);
            if (ScrollableWidth > 0) ScrollToHorizontalOffset(EditorView.EditorDocumentMargin / 2);
            if (ScrollableHeight > 0) ScrollToVerticalOffset(EditorView.EditorDocumentMargin / 2);
            return;
        }
        var fit = Math.Min(width / DocumentView.Width, height / DocumentView.Height);
        SetMagnification(initial ? Math.Min(1, fit) : fit);
    }

    public void ZoomAtDocumentPoint(double factor, Point canvasPoint)
    {
        var viewport = (UIElement?)Presenter ?? this;
        SetMagnification(Magnification * factor, DocumentView.TranslatePoint(canvasPoint, viewport));
    }

    public void SetMagnification(double magnification, Point? cursorInViewport = null)
    {
        if (!double.IsFinite(magnification)) return;
        var target = Math.Clamp(magnification, MinMagnification, MaxMagnification);
        if (Math.Abs(target - Magnification) < .00001) return;
        var viewport = (UIElement?)Presenter ?? this;
        var anchor = cursorInViewport ?? new Point(
            Math.Max(0, ViewportWidth - RightInset) / 2, Math.Max(0, ViewportHeight - BottomInset) / 2);
        var documentPoint = viewport.TranslatePoint(anchor, DocumentView);
        scaleTransform.ScaleX = target;
        scaleTransform.ScaleY = target;
        RenderOptions.SetBitmapScalingMode(DocumentView, target > 1 ? BitmapScalingMode.NearestNeighbor : BitmapScalingMode.HighQuality);
        UpdateLayout();
        var mapped = DocumentView.TranslatePoint(documentPoint, viewport);
        ScrollToHorizontalOffset(HorizontalOffset + mapped.X - anchor.X);
        ScrollToVerticalOffset(VerticalOffset + mapped.Y - anchor.Y);
        MagnificationChanged?.Invoke(target);
    }

    protected override void OnPreviewMouseWheel(MouseWheelEventArgs e)
    {
        if (Keyboard.Modifiers.HasFlag(ModifierKeys.Control))
        {
            var viewport = (UIElement?)Presenter ?? this;
            SetMagnification(Magnification * Math.Pow(1.25, e.Delta / 120.0), e.GetPosition(viewport));
            e.Handled = true;
        }
        else if (Keyboard.Modifiers.HasFlag(ModifierKeys.Shift))
        {
            ScrollToHorizontalOffset(HorizontalOffset - e.Delta / 3.0);
            e.Handled = true;
        }
        else
        {
            ScrollToVerticalOffset(VerticalOffset - e.Delta / 3.0);
            e.Handled = true;
        }
    }

    protected override void OnPreviewMouseDown(MouseButtonEventArgs e)
    {
        base.OnPreviewMouseDown(e);
        if (e.ChangedButton != MouseButton.Middle &&
            (e.ChangedButton != MouseButton.Left || !Keyboard.IsKeyDown(Key.Space))) return;
        if (!CaptureMouse()) return;
        panStart = e.GetPosition(this);
        panOffsets = new Point(HorizontalOffset, VerticalOffset);
        isPanning = true;
        e.Handled = true;
    }

    protected override void OnPreviewMouseMove(MouseEventArgs e)
    {
        base.OnPreviewMouseMove(e);
        if (!isPanning || panStart is not { } origin) return;
        var delta = e.GetPosition(this) - origin;
        ScrollToHorizontalOffset(panOffsets.X - delta.X);
        ScrollToVerticalOffset(panOffsets.Y - delta.Y);
        e.Handled = true;
    }

    protected override void OnPreviewMouseUp(MouseButtonEventArgs e)
    {
        base.OnPreviewMouseUp(e);
        if (!isPanning) return;
        ReleaseMouseCapture();
        e.Handled = true;
    }

    protected override void OnManipulationStarting(ManipulationStartingEventArgs e)
    {
        base.OnManipulationStarting(e);
        e.ManipulationContainer = (UIElement?)Presenter ?? this;
        e.Mode = ManipulationModes.Translate | ManipulationModes.Scale;
    }

    protected override void OnManipulationDelta(ManipulationDeltaEventArgs e)
    {
        if (e.Manipulators.Count() > 1)
        {
            double factor = Math.Sqrt(e.DeltaManipulation.Scale.X * e.DeltaManipulation.Scale.Y);
            SetMagnification(Magnification * factor, e.ManipulationOrigin);
            e.Handled = true;
            return;
        }
        ScrollToHorizontalOffset(HorizontalOffset - e.DeltaManipulation.Translation.X);
        ScrollToVerticalOffset(VerticalOffset - e.DeltaManipulation.Translation.Y);
        e.Handled = true;
    }
}
