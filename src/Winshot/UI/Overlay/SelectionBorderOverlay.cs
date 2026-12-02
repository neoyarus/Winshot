namespace Winshot;

public sealed class SelectionBorderOverlay : Window
{
    private readonly ScreenInfo _screen;
    private readonly BorderView _view = new();

    public SelectionBorderOverlay(ScreenInfo screen)
    {
        _screen = screen;
        Content = _view;
        RecordingOverlayWindow.Configure(this, true, true);
        this.SetPixelBounds(screen.PixelBounds);
    }

    public void SetSelectionRect(Rect screenRect)
    {
        _view.Selection = _screen.GlobalPixelToLocal(screenRect);
        _view.InvalidateVisual();
    }

    internal static FrameworkElement Snapshot(Rect rect) => new BorderView { Selection = rect };

    private sealed class BorderView : FrameworkElement
    {
        public Rect Selection;
        protected override void OnRender(DrawingContext dc)
        {
            if (Selection.IsEmpty || Selection.Width <= 0 || Selection.Height <= 0) return;
            const double width = 1.5;
            var rectangle = Selection;
            rectangle.Inflate(width, width);
            dc.DrawRectangle(null, RecordingOverlayWindow.Pen(ToolbarLayout.AccentColor.WithAlpha(.8), width), rectangle);
        }
    }
}
