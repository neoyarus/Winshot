using System.Windows.Controls;

namespace Winshot;

public class EffectsPickerView : Canvas
{
    private const int Cols = 4;
    private const double Pad = 10;
    private const double SwatchSize = 52;
    private const double SwatchGap = 6;
    private const double SwatchTop = Pad + 18;
    private const double LabelWidth = 72;
    private const double SliderWidth = 150;
    private const double SliderRowHeight = 24;
    private readonly ImageEffectPreset[] presets = Enum.GetValues<ImageEffectPreset>();
    private readonly BitmapSource?[] images;
    private readonly Slider[] sliders;
    private ImageEffectsConfig config;
    private bool updatingSliders;

    public EffectsPickerView(ImageEffectsConfig config) : this(config, ImageEffects.PresetSwatch) { }

    internal EffectsPickerView(ImageEffectsConfig config, Func<ImageEffectPreset, double, BitmapSource?> swatch)
    {
        this.config = config;
        if (config.Preset == ImageEffectPreset.Vivid) ResetAdjustments();
        images = presets.Select(preset => swatch(preset, SwatchSize)).ToArray();
        Cursor = Cursors.Arrow;
        Width = 250;
        Height = SwatchTop + GridHeight + 10 + 1 + 10 + 14 + 4 + 100 + 8 + 22 + Pad;
        AddHeading(L("Presets"), Pad);
        AddHeading(L("Adjustments"), SwatchTop + GridHeight + 21);
        double y = SwatchTop + GridHeight + 41;
        sliders =
        [
            AddSlider(L("Brightness"), y, -0.5, 0.5, this.config.Brightness, value => this.config with { Brightness = value }),
            AddSlider(L("Contrast"), y + SliderRowHeight, 0.5, 2, this.config.Contrast, value => this.config with { Contrast = value }),
            AddSlider(L("Saturation"), y + 2 * SliderRowHeight, 0, 2, this.config.Saturation, value => this.config with { Saturation = value }),
            AddSlider(L("Sharpness"), y + 3 * SliderRowHeight, 0, 2, this.config.Sharpness, value => this.config with { Sharpness = value })
        ];
        var reset = MacControls.Button(L("Reset"), _ => Reset());
        reset.FontSize = 10;
        MacControls.Place(this, reset, Width - Pad - 60, Height - Pad - 22, 60, 22);
        MacControls.ObserveColors(this, InvalidateVisual);
    }

    public Action<ImageEffectsConfig>? OnConfigChanged { get; set; }
    public Size PreferredSize => new(Width, Height);
    private double GridHeight
    {
        get
        {
            int rows = (presets.Length + Cols - 1) / Cols;
            return rows * SwatchSize + Math.Max(0, rows - 1) * SwatchGap;
        }
    }

    private void AddHeading(string heading, double y)
    {
        var label = MacControls.Label(heading, 10, weight: 600);
        MacControls.Place(this, label, Pad, y, Width - 2 * Pad, 14);
    }

    private Slider AddSlider(string name, double y, double min, double max, double value, Func<float, ImageEffectsConfig> update)
    {
        MacControls.Place(this, MacControls.Label(name, 10, 0.85, 500), Pad, y + 5, LabelWidth, 16);
        var slider = MacControls.Slider(value, min, max, changed =>
        {
            if (updatingSliders) return;
            config = update((float)changed) with { Preset = ImageEffectPreset.None };
            ConfigChanged();
        }, SliderWidth);
        System.Windows.Automation.AutomationProperties.SetName(slider, name);
        MacControls.Place(this, slider, Pad + LabelWidth, y + 2, SliderWidth, 20);
        return slider;
    }

    private static Rect SwatchRect(int index) =>
        new(Pad + index % Cols * (SwatchSize + SwatchGap), SwatchTop + index / Cols * (SwatchSize + SwatchGap), SwatchSize, SwatchSize);

    protected override void OnRender(DrawingContext dc)
    {
        dc.DrawRectangle(Brushes.Transparent, null, new Rect(RenderSize));
        dc.DrawRectangle(MacControls.Brush(ToolbarLayout.IconColor.WithAlpha(0.12)), null,
            new Rect(Pad, SwatchTop + GridHeight + 10, Width - 2 * Pad, 1));

        for (int i = 0; i < presets.Length; i++)
        {
            var rect = SwatchRect(i);
            dc.PushClip(new RectangleGeometry(rect, 6, 6));
            if (images[i] is { } image)
                dc.DrawImage(image, rect);
            dc.Pop();

            var label = new Rect(rect.X, rect.Bottom - 15, rect.Width, 12);
            var shadow = label;
            shadow.Offset(0.5, 0.5);
            var title = L(presets[i].ToString());
            MacControls.DrawText(dc, title, shadow, 8, Colors.Black.WithAlpha(0.6), 600, TextAlignment.Center, visual: this);
            MacControls.DrawText(dc, title, label, 8, Colors.White, 600, TextAlignment.Center, visual: this);
            if (presets[i] != config.Preset) continue;
            rect.Inflate(2, 2);
            dc.DrawRoundedRectangle(null, MacControls.Pen(ToolbarLayout.AccentColor, 2), rect, 7, 7);
        }
    }

    protected override void OnMouseLeftButtonDown(System.Windows.Input.MouseButtonEventArgs e)
    {
        var point = e.GetPosition(this);
        for (int i = 0; i < presets.Length; i++)
        {
            var rect = SwatchRect(i);
            rect.Inflate(2, 2);
            if (!rect.Contains(point)) continue;
            e.Handled = true;
            config = config with { Preset = presets[i] };
            if (config.Preset is ImageEffectPreset.None or ImageEffectPreset.Vivid)
            {
                ResetAdjustments();
                UpdateSliders();
            }
            ConfigChanged();
            return;
        }
    }

    private void ResetAdjustments() => config = new ImageEffectsConfig(config.Preset);

    private void Reset()
    {
        config = new ImageEffectsConfig();
        UpdateSliders();
        ConfigChanged();
    }

    private void UpdateSliders()
    {
        updatingSliders = true;
        try
        {
            sliders[0].Value = config.Brightness;
            sliders[1].Value = config.Contrast;
            sliders[2].Value = config.Saturation;
            sliders[3].Value = config.Sharpness;
        }
        finally { updatingSliders = false; }
    }

    private void ConfigChanged()
    {
        InvalidateVisual();
        OnConfigChanged?.Invoke(config);
    }
}
