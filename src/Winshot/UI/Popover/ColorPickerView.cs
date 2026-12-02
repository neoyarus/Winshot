using System.Globalization;
using System.Windows.Automation;
using System.Windows.Controls;

namespace Winshot;

public class ColorPickerView : Canvas
{
    private const int Cols = 6;
    private const int SlotCount = 7;
    private const double SwatchSize = 24;
    private const double Pad = 6;
    private const double SlotSize = 20;
    private const double SlotGap = 6;
    private const double OpacityHeight = 12;
    private const double GradientHeight = 140;
    private const double BrightnessHeight = 16;
    private const double HexHeight = 22;
    private const double PickerWidth = Cols * (SwatchSize + Pad) + Pad;
    private readonly TextBox hexField;
    private readonly Color[] customColors = new Color[SlotCount];
    private IReadOnlyList<Color> presetColors;
    private int selectedColorSlot;
    private double hue;
    private double saturation = 1;
    private double brightness = 1;
    private GradientDrag drag;
    private BitmapSource? cachedGradientImage;
    private double cachedBrightness = -1;

    private enum GradientDrag { None, Opacity, HueAndSaturation, Brightness }

    public ColorPickerView()
    {
        presetColors = PresetColorPalette.Colors;
        Focusable = true;
        Cursor = Cursors.Arrow;
        RenderOptions.SetBitmapScalingMode(this, BitmapScalingMode.HighQuality);

        hexField = MacControls.TextField(placeholder: "#RRGGBB");
        hexField.FontSize = 11;
        hexField.FontWeight = FontWeights.Medium;
        hexField.FontFamily = UIFonts.Monospaced;
        hexField.Background = Brushes.Transparent;
        hexField.BorderThickness = new Thickness(0);
        hexField.Foreground = MacControls.Brush(Colors.White.WithAlpha(0.9));
        hexField.Padding = new Thickness(0);
        hexField.IsUndoEnabled = false;
        AutomationProperties.SetName(hexField, L("Color"));
        hexField.GotKeyboardFocus += (_, _) => hexField.SelectAll();
        hexField.PreviewMouseLeftButtonDown += (_, e) =>
        {
            hexField.Focus();
            hexField.SelectAll();
            e.Handled = true;
        };
        hexField.LostKeyboardFocus += (_, _) => CommitHexField();
        hexField.Unloaded += (_, _) => CommitHexField(revertingInvalid: false);
        hexField.KeyDown += (_, e) =>
        {
            switch (e.Key)
            {
                case Key.Enter:
                    CommitHexField();
                    e.Handled = true;
                    break;
                case Key.Escape:
                    SyncHexField(force: true);
                    Focus();
                    e.Handled = true;
                    break;
            }
        };
        Children.Add(hexField);
        SetColor(MacColors.SystemRed, 1);
        Resize();
        MacControls.ObserveColors(this, InvalidateVisual);
    }

    public Action<Color>? OnColorChanged { get; set; }
    public Action<double>? OnOpacityChanged { get; set; }
    public Color SelectedColor { get; private set; }
    public double OpacityValue { get; private set; } = 1;
    public Action<int>? OnCustomSlotSelected { get; set; }
    public Action<List<Color>>? OnCustomColorsChanged { get; set; }

    /// <summary>Transparent colors represent empty custom slots.</summary>
    public IReadOnlyList<Color> CustomColors
    {
        get => Array.AsReadOnly(customColors);
        set
        {
            for (int i = 0; i < SlotCount; i++)
                customColors[i] = i < value.Count ? value[i] : Colors.Transparent;
            InvalidateVisual();
        }
    }

    public int SelectedColorSlot
    {
        get => selectedColorSlot;
        set { selectedColorSlot = Math.Clamp(value, 0, SlotCount - 1); InvalidateVisual(); }
    }

    public IReadOnlyList<Color> PresetColors
    {
        get => presetColors;
        set { presetColors = value; Resize(); }
    }

    private int PresetRows => (presetColors.Count + Cols - 1) / Cols;
    private double PresetSectionHeight => PresetRows == 0 ? 0 : Pad + PresetRows * (SwatchSize + Pad);
    private double SlotsY => PresetSectionHeight + Pad;
    private Rect OpacityRect => new(Pad, SlotsY + SlotSize + Pad, PickerWidth - 2 * Pad, OpacityHeight);
    private Rect GradientRect => new(Pad, OpacityRect.Bottom + Pad, PickerWidth - 2 * Pad, GradientHeight);
    private Rect BrightnessRect => new(Pad, GradientRect.Bottom + Pad, PickerWidth - 2 * Pad, BrightnessHeight);
    private Rect HexRect => new(Pad, BrightnessRect.Bottom + Pad, PickerWidth - 2 * Pad, HexHeight);
    private Rect HexBubble => new(HexRect.Left + 24, HexRect.Top, HexRect.Width - 24, HexHeight);
    public Size PreferredSize => new(PickerWidth, HexRect.Bottom + Pad);

    private void Resize()
    {
        Width = PickerWidth;
        Height = PreferredSize.Height;
        var bubble = HexBubble;
        SetLeft(hexField, bubble.Left + Pad);
        SetTop(hexField, bubble.Top + 3);
        hexField.Width = bubble.Width - 2 * Pad;
        hexField.Height = 16;
        InvalidateVisual();
        PopoverHelper.Resize(this, PreferredSize);
    }

    public void SetColor(Color color, double opacity)
    {
        OpacityValue = double.IsFinite(opacity) ? Math.Clamp(opacity, 0, 1) : 1;
        SelectColor(color, notify: false);
    }

    /// <summary>Accepts a color sampled by the overlay's eyedropper.</summary>
    public void ApplySampledColor(Color color) => SelectColor(color, notify: true);

    private Rect PresetRect(int index) => new(Pad + index % Cols * (SwatchSize + Pad),
        Pad + index / Cols * (SwatchSize + Pad), SwatchSize, SwatchSize);

    private Rect SlotRect(int index)
    {
        double total = SlotCount * SlotSize + (SlotCount - 1) * SlotGap;
        return new Rect((PickerWidth - total) / 2 + index * (SlotSize + SlotGap), SlotsY, SlotSize, SlotSize);
    }

    protected override void OnRender(DrawingContext dc)
    {
        var icon = ToolbarLayout.IconColor;
        dc.DrawRectangle(Brushes.Transparent, null, new Rect(RenderSize));
        for (int i = 0; i < presetColors.Count; i++)
        {
            var box = PresetRect(i);
            var color = presetColors[i];
            dc.DrawRoundedRectangle(MacControls.Brush(color), null, box, 4, 4);
            if (ColorsMatch(color, SelectedColor))
            {
                box.Inflate(1, 1);
                dc.DrawRoundedRectangle(null, MacControls.Pen(icon, 2), box, 5, 5);
            }
        }

        for (int i = 0; i < SlotCount; i++)
        {
            var box = SlotRect(i);
            var center = new Point(box.Left + SlotSize / 2, box.Top + SlotSize / 2);
            bool selected = selectedColorSlot == i;
            var color = customColors[i];
            if (color.A != 0)
            {
                dc.DrawEllipse(MacControls.Brush(color), null, center, 10, 10);
                if (selected) dc.DrawEllipse(null, MacControls.Pen(icon, 2.5), center, 12, 12);
            }
            else
            {
                var pen = selected ? MacControls.Pen(icon.WithAlpha(0.5), 2) : EmptySlotPen(icon);
                dc.DrawEllipse(null, pen, center, 9, 9);
            }
        }

        DrawOpacity(dc, icon);
        DrawGradient(dc);
        DrawBrightness(dc, icon);

        var row = HexRect;
        dc.DrawRoundedRectangle(MacControls.Brush(ColorExtensions.White(0.2, 0.8)), null, HexBubble, 4, 4);
        dc.DrawEllipse(MacControls.Brush(SelectedColor.WithAlpha(OpacityValue)), MacControls.Pen(icon.WithAlpha(0.3), 1),
            new Point(row.Left + 12, row.Top + row.Height / 2), 6, 6);
    }

    private Pen? emptySlotPen;
    private Color emptySlotPenColor;
    private Pen EmptySlotPen(Color icon)
    {
        if (emptySlotPen != null && emptySlotPenColor == icon) return emptySlotPen;
        emptySlotPen = new Pen(MacControls.Brush(icon.WithAlpha(0.2)), 1) { DashStyle = new DashStyle([3, 3], 0) };
        emptySlotPen.Freeze();
        emptySlotPenColor = icon;
        return emptySlotPen;
    }

    private void DrawOpacity(DrawingContext dc, Color icon)
    {
        var rect = OpacityRect;
        dc.PushClip(new RectangleGeometry(rect, 4, 4));
        double cell = rect.Height / 2;
        var dark = MacControls.Brush(ColorExtensions.White(0.5));
        var light = MacControls.Brush(ColorExtensions.White(0.7));
        for (int x = 0; x < Math.Ceiling(rect.Width / cell); x++)
        {
            dc.DrawRectangle(x % 2 == 0 ? light : dark, null, new Rect(rect.Left + x * cell, rect.Top, cell, cell));
            dc.DrawRectangle(x % 2 == 0 ? dark : light, null, new Rect(rect.Left + x * cell, rect.Top + cell, cell, cell));
        }

        dc.DrawRectangle(GradientBrush(SelectedColor.WithAlpha(0), SelectedColor.WithAlpha(1)), null, rect);
        dc.Pop();
        dc.DrawRoundedRectangle(null, MacControls.Pen(icon.WithAlpha(0.3), 0.5), rect, 4, 4);
        DrawThumb(dc, rect, OpacityValue, icon);
        rect.Width -= 2;
        MacControls.DrawText(dc, $"{(int)(OpacityValue * 100)}%", rect, 8, icon.WithAlpha(0.8), 500,
            TextAlignment.Right, mono: true, visual: this);
    }

    private static LinearGradientBrush GradientBrush(Color start, Color end)
    {
        var brush = new LinearGradientBrush(start, end, new Point(0, 0), new Point(1, 0));
        brush.Freeze();
        return brush;
    }

    private void DrawGradient(DrawingContext dc)
    {
        var rect = GradientRect;
        if (cachedGradientImage == null || cachedBrightness != brightness)
        {
            int width = (int)rect.Width / 2, height = (int)rect.Height / 2;
            var pixels = new byte[width * height * 4];
            for (int y = 0; y < height; y++)
            for (int x = 0; x < width; x++)
            {
                int offset = (y * width + x) * 4;
                var color = ColorExtensions.HSBA((double)x / width, (double)(height - 1 - y) / height, brightness);
                pixels[offset] = color.B;
                pixels[offset + 1] = color.G;
                pixels[offset + 2] = color.R;
                pixels[offset + 3] = 255;
            }

            cachedGradientImage = BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgra32, null, pixels, width * 4);
            cachedGradientImage.Freeze();
            cachedBrightness = brightness;
        }

        dc.PushClip(new RectangleGeometry(rect, 4, 4));
        dc.DrawImage(cachedGradientImage, rect);
        dc.Pop();
        var center = new Point(rect.Left + hue * rect.Width, rect.Top + (1 - saturation) * rect.Height);
        dc.DrawEllipse(null, MacControls.Pen(Colors.Black.WithAlpha(0.6), 1), center, 5, 5);
        dc.DrawEllipse(null, MacControls.Pen(Colors.White, 1.5), center, 4, 4);
    }

    private void DrawBrightness(DrawingContext dc, Color icon)
    {
        var rect = BrightnessRect;
        dc.DrawRoundedRectangle(GradientBrush(Colors.Black, ColorExtensions.HSBA(hue, saturation, 1)), null, rect, 4, 4);
        DrawThumb(dc, rect, brightness, icon);
    }

    private static void DrawThumb(DrawingContext dc, Rect rect, double fraction, Color icon)
    {
        var thumb = new Rect(rect.Left + fraction * rect.Width - 4, rect.Top - 2, 8, rect.Height + 4);
        dc.DrawRoundedRectangle(MacControls.Brush(icon), MacControls.Pen(Colors.Black.WithAlpha(0.3), 1), thumb, 3, 3);
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        var point = e.GetPosition(this);
        e.Handled = true;
        if (HexRect.Contains(point))
        {
            hexField.Focus();
            hexField.SelectAll();
            return;
        }

        Focus();
        for (int i = 0; i < presetColors.Count; i++)
            if (PresetRect(i).Contains(point))
            {
                SelectColor(presetColors[i], notify: true);
                return;
            }

        for (int i = 0; i < SlotCount; i++)
            if (SlotRect(i).Contains(point))
            {
                SelectedColorSlot = i;
                var saved = customColors[i];
                if (saved.A != 0) SelectColor(saved, notify: true);
                OnCustomSlotSelected?.Invoke(i);
                return;
            }

        drag = OpacityRect.Contains(point) ? GradientDrag.Opacity :
            GradientRect.Contains(point) ? GradientDrag.HueAndSaturation :
            BrightnessRect.Contains(point) ? GradientDrag.Brightness : GradientDrag.None;
        if (drag == GradientDrag.None) return;
        CaptureMouse();
        UpdateDrag(point);
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        if (drag == GradientDrag.None || !IsMouseCaptured) return;
        UpdateDrag(e.GetPosition(this));
        e.Handled = true;
    }

    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
    {
        if (drag == GradientDrag.None) return;
        drag = GradientDrag.None;
        ReleaseMouseCapture();
        e.Handled = true;
    }

    protected override void OnLostMouseCapture(MouseEventArgs e) => drag = GradientDrag.None;

    private void UpdateDrag(Point point)
    {
        static double Fraction(Point point, Rect rect) => Math.Clamp((point.X - rect.Left) / rect.Width, 0, 1);
        switch (drag)
        {
            case GradientDrag.Opacity:
                OpacityValue = Math.Max(0.05, Fraction(point, OpacityRect));
                OnOpacityChanged?.Invoke(OpacityValue);
                InvalidateVisual();
                return;
            case GradientDrag.HueAndSaturation:
                hue = Fraction(point, GradientRect);
                saturation = Math.Clamp(1 - (point.Y - GradientRect.Top) / GradientHeight, 0, 1);
                break;
            case GradientDrag.Brightness:
                brightness = Fraction(point, BrightnessRect);
                break;
            default:
                return;
        }
        SelectedColor = ColorExtensions.HSBA(hue, saturation, brightness);
        OnColorChanged?.Invoke(SelectedColor);
        SyncHexField();
        InvalidateVisual();
    }

    private static bool ColorsMatch(Color a, Color b) =>
        Math.Abs(a.R - b.R) <= 2 && Math.Abs(a.G - b.G) <= 2 && Math.Abs(a.B - b.B) <= 2;

    private void SelectColor(Color color, bool notify)
    {
        SelectedColor = color;
        (hue, saturation, brightness, _) = color.HSB;
        if (notify) OnColorChanged?.Invoke(color);
        SyncHexField();
        InvalidateVisual();
    }

    private static string Code(Color color) => $"#{color.R:X2}{color.G:X2}{color.B:X2}";

    private void SyncHexField(bool force = false)
    {
        if (force || !hexField.IsKeyboardFocused) hexField.Text = Code(SelectedColor);
    }

    public void CommitHexField(bool revertingInvalid = true)
    {
        if (ColorCode.Color(hexField.Text) is not { } color)
        {
            if (revertingInvalid) SyncHexField(force: true);
            return;
        }
        if (Code(SelectedColor) != Code(color)) SelectColor(color, notify: true);
        SyncHexField(force: true);
    }

    public void SaveToSelectedSlot(Color color)
    {
        customColors[SelectedColorSlot] = color.WithAlpha(1);
        InvalidateVisual();
        OnCustomColorsChanged?.Invoke(customColors.ToList());
    }
}

public static class ColorCode
{
    public static Color? Color(string text)
    {
        var value = text.AsSpan().Trim();
        if (value.StartsWith("#")) value = value[1..];
        if (value.Length != 6 || !uint.TryParse(value, NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out uint rgb))
            return null;
        return System.Windows.Media.Color.FromRgb((byte)(rgb >> 16), (byte)(rgb >> 8), (byte)rgb);
    }
}
