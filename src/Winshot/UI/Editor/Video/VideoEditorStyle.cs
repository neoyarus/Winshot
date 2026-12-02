using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;

namespace Winshot;

public static class VideoEditorStyle
{
    public static readonly Color Window = ColorExtensions.RGBA(.075, .075, .085);
    public static readonly Color Panel = ColorExtensions.RGBA(.105, .105, .118);
    public static readonly Color PanelRaised = ColorExtensions.RGBA(.135, .135, .15);
    public static readonly Color Stage = ColorExtensions.RGBA(.055, .055, .063);
    public static readonly Color Control = Colors.White.WithAlpha(.07);
    public static readonly Color ControlHover = Colors.White.WithAlpha(.11);
    public static readonly Color Separator = Colors.White.WithAlpha(.07);
    public static readonly Color TextPrimary = Colors.White.WithAlpha(.92);
    public static readonly Color TextSecondary = Colors.White.WithAlpha(.58);
    public static readonly Color TextTertiary = Colors.White.WithAlpha(.36);
    public static Color Accent => ToolbarLayout.AccentColor;
    public static readonly Color Zoom = ColorExtensions.RGBA(.49, .40, 1);
    public static readonly Color Cut = ColorExtensions.RGBA(.93, .30, .33);
    public static readonly Color Speed = ColorExtensions.RGBA(.10, .70, .62);
    public static readonly Color Freeze = ColorExtensions.RGBA(.30, .52, .98);
    public static readonly Color Text = ColorExtensions.RGBA(1, .72, .20);
    public static readonly Color Censor = ColorExtensions.RGBA(.96, .42, .30);
    public static readonly Color Caption = ColorExtensions.RGBA(.55, .62, .72);

    public static TextBlock Label(string text, double size = 12, double weight = 400, Color? color = null, bool mono = false) =>
        new()
        {
            Text = text, FontFamily = mono ? UIFonts.Monospaced : UIFonts.System, FontSize = size,
            FontWeight = FontWeight.FromOpenTypeWeight((int)weight), Foreground = (color ?? TextPrimary).ToBrush(),
            TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center
        };

    internal static FormattedText DrawText(Visual view, string text, double size, Color color, double weight = 400, bool mono = false) =>
        UIFonts.Text(text, size, color, weight, mono, VisualTreeHelper.GetDpi(view).PixelsPerDip);

    internal static Rect Inset(Rect rect, double x, double y) =>
        new(rect.X + x, rect.Y + y, Math.Max(0, rect.Width - x * 2), Math.Max(0, rect.Height - y * 2));

    internal static Pen Stroke(Color color, double width = 1)
    {
        var pen = new Pen(color.ToBrush(), width);
        pen.Freeze();
        return pen;
    }

    internal static Color ColorOf(VideoRGBA color) => ColorExtensions.RGBA(color.R, color.G, color.B, color.A);
    internal static VideoRGBA Rgba(Color color) => new(color.R / 255.0, color.G / 255.0, color.B / 255.0, color.A / 255.0);

    internal static StackPanel Stack(Orientation orientation, double spacing, params UIElement[] children)
    {
        var stack = new StackPanel { Orientation = orientation };
        for (int i = 0; i < children.Length; i++)
        {
            if (i > 0 && children[i] is FrameworkElement element)
                element.Margin = orientation == Orientation.Horizontal ? new Thickness(spacing, 0, 0, 0) : new Thickness(0, spacing, 0, 0);
            stack.Children.Add(children[i]);
        }
        return stack;
    }

    internal static ControlTemplate EmptyButtonTemplate { get; } = new(typeof(Button))
    {
        VisualTree = new FrameworkElementFactory(typeof(Border))
    };

    internal static void SetAction(Button button, string label, Action? action, string? tooltip = null)
    {
        AutomationProperties.SetName(button, label);
        button.ToolTip = tooltip;
        if (action is not null) button.Click += (_, _) => action();
    }

    internal static SymbolIcon Icon(string symbol, double size, Color color) =>
        new() { Symbol = symbol, Width = size, Height = size, SymbolSize = size, Foreground = color.ToBrush(), VerticalAlignment = VerticalAlignment.Center };

    internal static void UseDarkControlPalette(FrameworkElement element)
    {
        void Apply()
        {
            var resources = element.Resources;
            resources["MacBackground"] = Panel.ToBrush();
            resources["MacLabel"] = TextPrimary.ToBrush();
            resources["MacSecondary"] = TextSecondary.ToBrush();
            resources["MacMuted"] = TextSecondary.ToBrush();
            resources["MacSurface"] = Colors.White.WithAlpha(.09).ToBrush();
            resources["MacTrack"] = Colors.White.WithAlpha(.15).ToBrush();
            resources["MacHover"] = ControlHover.ToBrush();
            resources["MacAccent"] = Accent.ToBrush();
            resources["MacSelection"] = Accent.WithAlpha(.3).ToBrush();
            resources["MacPressed"] = Accent.WithAlpha(.6).ToBrush();
        }
        Apply();
        element.Loaded += (_, _) => Apply();
    }

    internal static ComboBox PopUpButton(IReadOnlyList<string> items, int selected)
    {
        var box = MacControls.PopUpButton(items, selected);
        UseDarkControlPalette(box);
        return box;
    }

    internal static void ShowMenu(FrameworkElement anchor, IList<NativeMenuItem> items, Point? point = null)
    {
        if (WindowFrom(anchor) is { } window)
            NativeMenu.Show(items, anchor.PointToScreen(point ?? new Point(0, anchor.ActualHeight + 4)), window.Handle);
    }

    private static Window? WindowFrom(DependencyObject visual) => System.Windows.Window.GetWindow(visual);
}

public class VideoIconButton : Button
{
    private string symbol;
    private bool active;
    public double IconSize { get; }
    public double CornerRadius { get; set; } = 7;
    public Color Tint { get; set; } = VideoEditorStyle.TextPrimary;

    public string Symbol
    {
        get => symbol;
        set { if (symbol != value) { symbol = value; InvalidateVisual(); } }
    }

    public bool IsActive
    {
        get => active;
        set { if (active != value) { active = value; InvalidateVisual(); } }
    }

    public VideoIconButton(string symbol, double size, string tooltip, Action? action = null)
    {
        this.symbol = symbol;
        IconSize = size;
        Width = 30;
        Height = 28;
        Template = VideoEditorStyle.EmptyButtonTemplate;
        VideoEditorStyle.SetAction(this, tooltip, action, tooltip);
        IsEnabledChanged += (_, _) => InvalidateVisual();
    }

    protected override void OnMouseEnter(MouseEventArgs e) { base.OnMouseEnter(e); InvalidateVisual(); }
    protected override void OnMouseLeave(MouseEventArgs e) { base.OnMouseLeave(e); InvalidateVisual(); }

    protected override void OnRender(DrawingContext drawing)
    {
        var bounds = new Rect(RenderSize);
        var color = !IsEnabled ? VideoEditorStyle.TextTertiary : IsActive ? VideoEditorStyle.Accent : Tint;
        var fill = IsActive ? VideoEditorStyle.Accent.WithAlpha(.22) :
            IsMouseOver && IsEnabled ? VideoEditorStyle.ControlHover : Colors.Transparent;
        drawing.DrawRoundedRectangle(fill.ToBrush(), null, bounds, CornerRadius, CornerRadius);
        SymbolIcons.Draw(drawing, Symbol, new Rect((bounds.Width - IconSize) / 2, (bounds.Height - IconSize) / 2, IconSize, IconSize), color.ToBrush());
    }
}

public class VideoPillButton : Button
{
    private string title;
    private Color fill = VideoEditorStyle.Control;
    private Color textColor = VideoEditorStyle.TextPrimary;
    private readonly string? symbol;
    private readonly bool chevron;

    public string Title
    {
        get => title;
        set
        {
            if (title == value) return;
            title = value;
            AutomationProperties.SetName(this, value);
            InvalidateMeasure();
            InvalidateVisual();
        }
    }
    public Color Fill { get => fill; set { fill = value; InvalidateVisual(); } }
    public Color TextColor { get => textColor; set { textColor = value; InvalidateVisual(); } }

    public VideoPillButton(string title, string? symbol = null, Action? action = null, bool chevron = false)
    {
        this.title = title;
        this.symbol = symbol;
        this.chevron = chevron;
        Height = 28;
        Template = VideoEditorStyle.EmptyButtonTemplate;
        VideoEditorStyle.SetAction(this, title, action);
        IsEnabledChanged += (_, _) => InvalidateVisual();
    }

    public VideoPillButton Primary()
    {
        Fill = VideoEditorStyle.Accent;
        TextColor = Colors.White;
        return this;
    }

    protected override Size MeasureOverride(Size constraint) =>
        new(VideoEditorStyle.DrawText(this, Title, 12.5, TextColor, 600).Width + 24 +
            (symbol is null ? 0 : 16) + (chevron ? 12 : 0), 28);

    protected override void OnMouseEnter(MouseEventArgs e) { base.OnMouseEnter(e); InvalidateVisual(); }
    protected override void OnMouseLeave(MouseEventArgs e) { base.OnMouseLeave(e); InvalidateVisual(); }

    protected override void OnRender(DrawingContext drawing)
    {
        var bounds = new Rect(RenderSize);
        var color = IsEnabled ? TextColor : VideoEditorStyle.TextTertiary;
        var label = VideoEditorStyle.DrawText(this, Title, 12.5, color, 600);
        var x = (bounds.Width - label.Width - (symbol is null ? 0 : 16) - (chevron ? 12 : 0)) / 2;
        drawing.DrawRoundedRectangle((IsEnabled ? Fill : Fill.WithAlpha(Fill.A / 255.0 * .4)).ToBrush(), null, bounds, 8, 8);
        if (IsMouseOver && IsEnabled) drawing.DrawRoundedRectangle(VideoEditorStyle.ControlHover.ToBrush(), null, bounds, 8, 8);
        if (symbol is not null)
        {
            SymbolIcons.Draw(drawing, symbol, new Rect(x, (bounds.Height - 12) / 2, 12, 12), color.ToBrush());
            x += 16;
        }
        drawing.DrawText(label, new Point(x, (bounds.Height - label.Height) / 2));
        if (chevron)
            SymbolIcons.Draw(drawing, "chevron.down", new Rect(x + label.Width + 5, (bounds.Height - 7) / 2, 7, 7), color.ToBrush());
    }
}

public sealed class InspectorSectionHeader : Border
{
    public InspectorSectionHeader(string title)
    {
        Height = 22;
        Child = VideoEditorStyle.Label(title.ToUpper(), 10.5, 600, VideoEditorStyle.TextSecondary);
    }
}

public sealed class InspectorCard : Border
{
    public InspectorCard(params UIElement[] rows)
    {
        CornerRadius = new CornerRadius(10);
        Background = Colors.White.WithAlpha(.045).ToBrush();
        BorderBrush = Colors.White.WithAlpha(.05).ToBrush();
        BorderThickness = new Thickness(1);
        Padding = new Thickness(11);
        Child = VideoEditorStyle.Stack(Orientation.Vertical, 10, rows);
    }
}

public sealed class InspectorSliderRow : DockPanel
{
    private readonly TextBlock valueLabel;
    private readonly Func<double, string> format;
    private bool refreshing;

    public Slider Slider { get; }
    public bool IsTracking { get; private set; }

    public InspectorSliderRow(string title, double min, double max, double value, Func<double, string> format,
        Action onBegin, Action<double> onChange, Action onEnd)
    {
        this.format = format;
        Height = 40;
        var header = new DockPanel { Height = 15 };
        valueLabel = VideoEditorStyle.Label(format(value), 11.5, 500, VideoEditorStyle.TextSecondary, mono: true);
        SetDock(valueLabel, Dock.Right);
        header.Children.Add(valueLabel);
        header.Children.Add(VideoEditorStyle.Label(title));
        SetDock(header, Dock.Top);
        Children.Add(header);
        Slider = MacControls.Slider(Math.Clamp(value, min, max), min, max);
        VideoEditorStyle.UseDarkControlPalette(Slider);
        Slider.Height = 18;
        Slider.VerticalAlignment = VerticalAlignment.Bottom;
        AutomationProperties.SetName(Slider, title);
        Slider.PreviewMouseLeftButtonDown += (_, _) =>
        {
            if (IsTracking) return;
            IsTracking = true;
            onBegin();
        };
        void EndTracking()
        {
            if (!IsTracking) return;
            IsTracking = false;
            onEnd();
        }
        Slider.PreviewMouseLeftButtonUp += (_, _) => EndTracking();
        Slider.LostMouseCapture += (_, _) => EndTracking();
        Slider.Unloaded += (_, _) => EndTracking();
        Slider.ValueChanged += (_, args) =>
        {
            valueLabel.Text = format(args.NewValue);
            if (!refreshing) onChange(args.NewValue);
        };
        Children.Add(Slider);
    }

    public void SetValue(double value)
    {
        refreshing = true;
        Slider.Value = Math.Clamp(value, Slider.Minimum, Slider.Maximum);
        valueLabel.Text = format(value);
        refreshing = false;
    }
}

public sealed class InspectorSwitchRow : DockPanel
{
    public ToggleButton Toggle { get; }

    public InspectorSwitchRow(string title, string? subtitle, bool value, Action<bool> onToggle)
    {
        MinHeight = 20;
        Toggle = MacControls.Checkbox("", value, useSwitch: true);
        VideoEditorStyle.UseDarkControlPalette(Toggle);
        Toggle.Width = 36;
        Toggle.Height = 16;
        Toggle.Margin = new Thickness(8, 2, 0, 0);
        Toggle.VerticalAlignment = VerticalAlignment.Top;
        AutomationProperties.SetName(Toggle, title);
        Toggle.Click += (_, _) => onToggle(Toggle.IsChecked == true);
        SetDock(Toggle, Dock.Right);
        Children.Add(Toggle);
        var label = VideoEditorStyle.Label(title);
        if (subtitle is null) { Children.Add(label); return; }
        var detail = VideoEditorStyle.Label(subtitle, 11, color: VideoEditorStyle.TextTertiary);
        detail.TextWrapping = TextWrapping.Wrap;
        detail.MaxHeight = 44;
        Children.Add(VideoEditorStyle.Stack(Orientation.Vertical, 2, label, detail));
    }
}

public sealed class InspectorSegmentRow : StackPanel
{
    private readonly ToggleButton[] segments;

    public InspectorSegmentRow(string? title, IReadOnlyList<string> labels, int selected, Action<int> onSelect,
        IReadOnlyList<string>? symbols = null)
    {
        if (title is not null) Children.Add(VideoEditorStyle.Label(title));
        var items = labels.Select((label, index) =>
        {
            if (symbols is null) return (object)label;
            return VideoEditorStyle.Stack(Orientation.Horizontal, 4, VideoEditorStyle.Icon(symbols[index], 11, VideoEditorStyle.TextPrimary),
                VideoEditorStyle.Label(label));
        }).ToArray();
        var grid = MacControls.Segmented(items, selected, onSelect);
        VideoEditorStyle.UseDarkControlPalette(grid);
        grid.Height = 20;
        grid.Margin = new Thickness(0, title is null ? 0 : 6, 0, 0);
        foreach (var column in grid.ColumnDefinitions) column.Width = new GridLength(1, GridUnitType.Star);
        segments = grid.Children.OfType<ToggleButton>().ToArray();
        for (int i = 0; i < segments.Length; i++)
        {
            AutomationProperties.SetName(segments[i], labels[i]);
            segments[i].FontSize = 12;
            segments[i].Padding = new Thickness(4, 0, 4, 0);
        }
        Children.Add(grid);
        SetSelected(selected);
    }

    public void SetEnabled(int index, bool value) => segments[index].IsEnabled = value;

    public void SetSelected(int index)
    {
        for (int i = 0; i < segments.Length; i++)
            segments[i].IsChecked = index == i;
    }
}

public sealed class ColorSwatchButton : Button
{
    private Color color;
    private readonly Action<Color> onChange;

    public ColorSwatchButton(Color color, Action<Color> onChange)
    {
        this.color = color;
        this.onChange = onChange;
        Width = 30;
        Height = 20;
        Template = VideoEditorStyle.EmptyButtonTemplate;
        VideoEditorStyle.SetAction(this, L("Color"), Open);
    }

    public void SetColor(Color value)
    {
        color = value;
        InvalidateVisual();
    }

    protected override void OnRender(DrawingContext drawing)
    {
        var rect = VideoEditorStyle.Inset(new Rect(RenderSize), 1, 1);
        drawing.DrawRoundedRectangle(ColorExtensions.RGBA(.35, .35, .35).ToBrush(), null, rect, 5, 5);
        drawing.DrawRoundedRectangle(color.ToBrush(), VideoEditorStyle.Stroke(Colors.White.WithAlpha(.25)), rect, 5, 5);
    }

    private void Open()
    {
        var picker = new ColorPickerView();
        picker.SetColor(color.WithAlpha(1), color.A / 255.0);
        void Publish(Color value) { SetColor(value); onChange(value); }
        picker.OnColorChanged = value => Publish(value.WithAlpha(color.A / 255.0));
        picker.OnOpacityChanged = value => Publish(color.WithAlpha(value));
        picker.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        var size = picker.PreferredSize;
        PopoverHelper.Show(picker, size, new Rect(RenderSize), this, PopoverHelper.Edge.Right);
    }
}
