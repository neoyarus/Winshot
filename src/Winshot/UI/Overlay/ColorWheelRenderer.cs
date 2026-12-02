namespace Winshot;

public sealed class ColorWheelRenderer
{
    private const double Radius = 72;
    private const double SwatchRadius = 12;
    private const double BackdropRadius = Radius + SwatchRadius + 8;
    private const double AngleStep = Math.Tau / 16;
    private static readonly IReadOnlyList<Color> Swatches = Array.AsReadOnly(
        Enumerable.Range(0, 12).Select(i => ColorExtensions.HSBA(i / 12d, .85, 1))
            .Concat([System.Windows.Media.Colors.White, ColorExtensions.White(.7), ColorExtensions.White(.4), System.Windows.Media.Colors.Black]).ToArray());

    private BitmapSource? wheel;
    private (int Hovered, int Selected, double Scale) cachedState;

    public bool IsVisible { get; set; }
    public bool IsSticky { get; set; }
    public Point Center { get; set; }
    public int HoveredIndex { get; set; } = -1;
    public IReadOnlyList<Color> Colors => Swatches;
    public Color? HoveredColor => HoveredIndex >= 0 && HoveredIndex < Colors.Count ? Colors[HoveredIndex] : null;

    public void Show(Point point)
    {
        Center = point;
        HoveredIndex = -1;
        IsVisible = true;
    }

    public void Dismiss()
    {
        IsVisible = false;
        IsSticky = false;
        HoveredIndex = -1;
    }

    public void UpdateHover(Point point)
    {
        var delta = point - Center;
        if (delta.Length < Radius * .25)
        {
            HoveredIndex = -1;
            return;
        }
        double angle = Math.Atan2(-delta.Y, delta.X) + Math.PI / 2;
        HoveredIndex = (int)Math.Floor(((angle + Math.Tau) % Math.Tau + AngleStep / 2) / AngleStep) % Colors.Count;
    }

    public void Draw(DrawingContext dc, Color currentColor, double scale = 1)
    {
        if (!IsVisible)
            return;
        int selected = -1;
        for (int i = 0; i < Colors.Count; i++)
        {
            if (ColorsMatch(Colors[i], currentColor))
            {
                selected = i;
                break;
            }
        }
        var state = (HoveredIndex, selected, scale);
        if (wheel is null || cachedState != state)
        {
            wheel = BitmapUtil.Render(new Size(BackdropRadius * 2, BackdropRadius * 2), scale,
                context => DrawWheel(context, state.HoveredIndex, selected));
            cachedState = state;
        }

        dc.DrawImage(wheel, new Rect(Center.X - BackdropRadius, Center.Y - BackdropRadius, BackdropRadius * 2, BackdropRadius * 2));
    }

    private static void DrawWheel(DrawingContext dc, int hovered, int selected)
    {
        var center = new Point(BackdropRadius, BackdropRadius);
        var white = System.Windows.Media.Colors.White;
        var black = System.Windows.Media.Colors.Black;
        dc.DrawEllipse(black.WithAlpha(.35).ToBrush(), null, center, BackdropRadius, BackdropRadius);
        for (int i = 0; i < Swatches.Count; i++)
        {
            double angle = -Math.PI / 2 + i * AngleStep;
            var p = center + new Vector(Math.Cos(angle) * Radius, -Math.Sin(angle) * Radius);
            bool active = i == hovered;
            double radius = SwatchRadius + (active ? 3 : 0);
            var color = Swatches[i];
            if (active)
                dc.DrawEllipse(black.WithAlpha(.4).ToBrush(), null, p, radius + 2, radius + 2);
            dc.DrawEllipse(color.ToBrush(), null, p, radius, radius);
            dc.DrawEllipse(null, new Pen(white.WithAlpha(active ? 1 : .5).ToBrush(), active ? 2.5 : 1), p, radius - .5, radius - .5);

            if (i == selected && !active)
            {
                const double size = 8;
                var mark = new StreamGeometry();
                using (var path = mark.Open())
                {
                    path.BeginFigure(p + new Vector(-size * .35, -size * .05), false, false);
                    path.LineTo(p + new Vector(-size * .05, size * .3), true, false);
                    path.LineTo(p + new Vector(size * .4, -size * .3), true, false);
                }
                double brightness = .299 * color.RedComponent + .587 * color.GreenComponent + .114 * color.BlueComponent;
                var pen = new Pen((brightness > .6 ? black : white).ToBrush(), 2)
                {
                    StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round, LineJoin = PenLineJoin.Round
                };
                dc.DrawGeometry(null, pen, mark);
            }
        }
    }

    private static bool ColorsMatch(Color a, Color b) => Math.Abs(a.RedComponent - b.RedComponent) < .02
        && Math.Abs(a.GreenComponent - b.GreenComponent) < .02 && Math.Abs(a.BlueComponent - b.BlueComponent) < .02
        && Math.Abs(a.AlphaComponent - b.AlphaComponent) < .02;
}
