namespace Winshot;

public class GradientPickerView : FrameworkElement
{
    private const int Cols = 6;
    private const double SwatchSize = 28;
    private const double Pad = 8;
    private const double Gap = 4;
    private readonly IReadOnlyList<BeautifyStyle> styles;
    private readonly BitmapSource? customImage;
    private readonly Brush[] swatches;
    private int selectedIndex;

    public GradientPickerView(int selectedIndex) : this(selectedIndex, BeautifyRenderer.Styles, CustomBackgroundThumbnail()) { }

    internal GradientPickerView(int selectedIndex, IReadOnlyList<BeautifyStyle> styles, BitmapSource? customImage)
    {
        this.selectedIndex = selectedIndex;
        this.styles = styles;
        this.customImage = customImage;
        swatches = styles.Select(style => MakeBrush(style, SwatchSize)).ToArray();
        Cursor = Cursors.Arrow;
        MacControls.ObserveColors(this, InvalidateVisual);
    }

    public int SelectedIndex { get => selectedIndex; set { selectedIndex = value; InvalidateVisual(); } }
    public Action<int>? OnSelect { get; set; }
    public Action? OnCustomImage { get; set; }

    public Size PreferredSize
    {
        get
        {
            int rows = (styles.Count + (customImage != null ? 1 : 0) + Cols) / Cols;
            return new Size(Pad * 2 + Cols * SwatchSize + (Cols - 1) * Gap,
                Pad * 2 + rows * SwatchSize + Math.Max(0, rows - 1) * Gap);
        }
    }

    protected override Size MeasureOverride(Size availableSize) => PreferredSize;

    private static Rect RectForIndex(int i) => new(Pad + i % Cols * (SwatchSize + Gap),
        Pad + i / Cols * (SwatchSize + Gap), SwatchSize, SwatchSize);

    protected override void OnRender(DrawingContext dc)
    {
        dc.DrawRectangle(Brushes.Transparent, null, new Rect(RenderSize));
        int i = 0;
        for (; i < swatches.Length; i++)
            DrawSwatch(dc, RectForIndex(i), swatches[i], selectedIndex == i);

        if (customImage != null)
            DrawSwatch(dc, RectForIndex(i++), new ImageBrush(customImage), selectedIndex == -1);

        var plus = RectForIndex(i);
        var icon = ToolbarLayout.IconColor;
        DrawSwatch(dc, plus, MacControls.Brush(icon.WithAlpha(0.15)), false);
        SymbolIcons.Draw(dc, "photo.badge.plus", new Rect(plus.X + 7, plus.Y + 7, 14, 14), MacControls.Brush(icon.WithAlpha(0.7)));
    }

    private static void DrawSwatch(DrawingContext dc, Rect rect, Brush fill, bool isSelected)
    {
        dc.DrawRoundedRectangle(fill, null, rect, 6, 6);
        if (!isSelected) return;
        rect.Inflate(2, 2);
        dc.DrawRoundedRectangle(null, MacControls.Pen(ToolbarLayout.AccentColor, 2), rect, 7, 7);
    }

    protected override void OnMouseLeftButtonDown(System.Windows.Input.MouseButtonEventArgs e)
    {
        var point = e.GetPosition(this);
        int plus = styles.Count + (customImage != null ? 1 : 0);
        for (int index = 0; index <= plus; index++)
        {
            var rect = RectForIndex(index);
            rect.Inflate(2, 2);
            if (!rect.Contains(point)) continue;
            e.Handled = true;
            if (index == plus) OnCustomImage?.Invoke();
            else
            {
                SelectedIndex = index == styles.Count ? -1 : index;
                OnSelect?.Invoke(SelectedIndex);
            }
            return;
        }
    }

    internal static Brush StyleBrush(int index, double size)
    {
        if (index == -1 && CustomBackgroundThumbnail() is { } image)
        {
            var brush = new ImageBrush(image);
            brush.Freeze();
            return brush;
        }

        var styles = BeautifyRenderer.Styles;
        if (styles.Count == 0) return MacControls.Brush(ToolbarLayout.IconColor.WithAlpha(0.15));
        return MakeBrush(styles[Math.Clamp(index, 0, styles.Count - 1)], size);
    }

    private static Brush MakeBrush(BeautifyStyle style, double size)
    {
        if (style.MeshDef is { } mesh && BeautifyRenderer.RenderMeshSwatch(mesh, size) is { } image)
        {
            var brush = new ImageBrush(image);
            brush.Freeze();
            return brush;
        }

        double radians = (style.Angle - 90) * Math.PI / 180;
        var delta = new Vector(Math.Cos(radians), -Math.Sin(radians));
        delta *= (Math.Abs(delta.X) + Math.Abs(delta.Y)) / 2;
        var center = new Point(0.5, 0.5);
        var gradient = new LinearGradientBrush { StartPoint = center - delta, EndPoint = center + delta };
        foreach (var (color, offset) in style.Stops) gradient.GradientStops.Add(new GradientStop(color, offset));
        gradient.Freeze();
        return gradient;
    }

    private static BitmapSource? CustomBackgroundThumbnail()
    {
        if (Defaults.Data("beautifyCustomBgImageData") is not { Length: > 0 } data) return null;
        try
        {
            using var stream = new MemoryStream(data);
            var image = new BitmapImage();
            image.BeginInit();
            image.CacheOption = BitmapCacheOption.OnLoad;
            image.DecodePixelWidth = 64;
            image.StreamSource = stream;
            image.EndInit();
            image.Freeze();
            return image;
        }
        catch (Exception ex) when (ex is ArgumentException or IOException or NotSupportedException or InvalidOperationException)
        {
            return null;
        }
    }
}
