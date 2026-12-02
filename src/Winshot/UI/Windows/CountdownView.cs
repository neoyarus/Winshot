namespace Winshot;

public class CountdownView : FrameworkElement
{
    private int remaining;
    public int Remaining
    {
        get => remaining;
        set { remaining = value; InvalidateVisual(); }
    }

    protected override void OnRender(DrawingContext context)
    {
        var bounds = new Rect(RenderSize);
        if (bounds.Width <= 26 || bounds.Height <= 26) return;
        var center = new Point(bounds.Width / 2, bounds.Height / 2);
        context.DrawEllipse(Colors.Black.WithAlpha(.7).ToBrush(), null, center, center.X - 10, center.Y - 10);
        context.DrawEllipse(null, new Pen(Colors.White.WithAlpha(.6).ToBrush(), 3), center, center.X - 13, center.Y - 13);
        EditorWindowChrome.DrawCentered(context, Remaining.ToString(), bounds, 52, Colors.White, 700, mono: true);
    }
}

