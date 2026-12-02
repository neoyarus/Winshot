using System.Globalization;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;

namespace Winshot;

/// <summary>HUD controls shared by the options row, popovers and other Winshot surfaces.</summary>
public static class MacControls
{
    private static readonly ResourceDictionary Styles = new()
    {
        Source = new Uri("/Winshot;component/UI/Toolbar/MacControlStyles.xaml", UriKind.Relative)
    };

    [ThreadStatic] private static Dictionary<Color, SolidColorBrush>? brushes;
    [ThreadStatic] private static Dictionary<(Color Color, double Width), Pen>? pens;

    public static ResourceDictionary CreateResources()
    {
        var resources = new ResourceDictionary();
        resources.MergedDictionaries.Add(Styles);
        UpdateResources(resources);
        return resources;
    }

    public static Slider Slider(double value, double min, double max, Action<double>? changed = null, double width = double.NaN)
    {
        var slider = Configure(new Slider { Minimum = min, Maximum = max, Value = value, Width = width }, "MacSlider");
        if (changed != null) slider.ValueChanged += (_, e) => changed(e.NewValue);
        return slider;
    }

    public static Grid Segmented(IReadOnlyList<object> items, int selected, Action<int>? changed = null,
        IReadOnlyList<double>? widths = null, bool momentary = false)
    {
        var grid = new Grid { Height = 22, Cursor = Cursors.Arrow };
        Theme(grid);
        var chrome = new Border { CornerRadius = new CornerRadius(5), IsHitTestVisible = false };
        chrome.SetResourceReference(Border.BackgroundProperty, "MacSurface");
        grid.Children.Add(chrome);

        var buttons = new ToggleButton[items.Count];
        for (int i = 0; i < items.Count; i++)
        {
            int index = i;
            var button = new ToggleButton
            {
                Style = (Style)Styles["MacSegment"],
                FontFamily = UIFonts.System,
                Content = items[i],
                IsChecked = !momentary && i == selected
            };
            switch (items[i])
            {
                case string label:
                    AutomationProperties.SetName(button, label);
                    break;
                case FrameworkElement glyph:
                    AutomationProperties.SetName(button, AutomationProperties.GetName(glyph));
                    break;
            }
            Grid.SetColumn(button, i);
            grid.ColumnDefinitions.Add(new ColumnDefinition
            {
                Width = widths != null ? new GridLength(widths[i]) : GridLength.Auto
            });
            button.Click += (_, _) =>
            {
                if (momentary) button.IsChecked = false;
                else
                    for (int j = 0; j < buttons.Length; j++) buttons[j].IsChecked = j == index;
                changed?.Invoke(index);
            };
            buttons[i] = button;
            grid.Children.Add(button);
        }
        Grid.SetColumnSpan(chrome, Math.Max(1, items.Count));
        return grid;
    }

    public static CheckBox Checkbox(string title, bool isOn, Action<bool>? changed = null, bool useSwitch = false)
    {
        var box = Configure(new CheckBox { Content = title, IsChecked = isOn }, useSwitch ? "MacSwitch" : "MacCheckbox");
        if (changed != null) box.Click += (_, _) => changed(box.IsChecked == true);
        // Round ends at any switch size (a fixed radius larger than half the height draws an ellipse),
        // and the capsule knob keeps its share of the track.
        if (useSwitch)
            box.SizeChanged += (_, e) =>
            {
                if (box.Template?.FindName("Track", box) is not Border track) return;
                double height = e.NewSize.Height;
                track.CornerRadius = new CornerRadius(height / 2);
                if (box.Template.FindName("Knob", box) is Border knob)
                {
                    knob.Width = Math.Round(e.NewSize.Width * 0.6);
                    knob.CornerRadius = new CornerRadius(Math.Max(0, height - track.Padding.Top - track.Padding.Bottom) / 2);
                }
            };
        return box;
    }

    public static ComboBox PopUpButton(IReadOnlyList<string> items, int selected, Action<int>? changed = null)
    {
        var box = Configure(new ComboBox { ItemsSource = items, SelectedIndex = selected }, "MacPopUpButton");
        if (changed != null)
            box.SelectionChanged += (_, _) => { if (box.SelectedIndex >= 0) changed(box.SelectedIndex); };
        box.DropDownOpened += (_, _) =>
        {
            if (box.Template.FindName("PART_Popup", box) is Popup { Child: { } child })
                PopoverHelper.PrepareWindow(child);
        };
        return box;
    }

    public static TextBox TextField(string text = "", string? placeholder = null, double width = double.NaN) =>
        Configure(new TextBox { Text = text, Tag = placeholder, Width = width }, "MacTextField");

    internal static Style OverlayScrollStyle => (Style)Styles["MacScrollViewer"];

    public static Button Button(object? content, Action<Button>? clicked = null, bool bordered = true)
    {
        var button = Configure(new Button { Content = content, Height = 22 }, "MacButton");
        if (!bordered) button.Background = Brushes.Transparent;
        if (clicked != null) button.Click += (_, _) => clicked(button);
        return button;
    }

    internal static ToggleButton Toggle(object content, bool selected, Action<bool> changed)
    {
        var button = Configure(new ToggleButton { Content = content, IsChecked = selected, Height = 22 }, "MacSegment");
        button.Click += (_, _) => changed(button.IsChecked == true);
        return button;
    }

    internal static RepeatButton Repeat(string title, Action change)
    {
        var button = Configure(new RepeatButton { Content = title, Delay = 300, Interval = 50, Height = 22 }, "MacButton");
        button.Click += (_, _) => change();
        return button;
    }

    internal static void Theme(FrameworkElement element)
    {
        var resources = element.Resources;
        UpdateResources(resources);
        ObserveColors(element, () => UpdateResources(resources));
    }

    private static T Configure<T>(T control, string style) where T : Control
    {
        Theme(control);
        control.Style = (Style)Styles[style];
        control.FontFamily = UIFonts.System;
        return control;
    }

    private static void UpdateResources(ResourceDictionary resources)
    {
        var icon = ToolbarLayout.IconColor;
        var accent = ToolbarLayout.AccentColor;
        resources["MacBackground"] = Brush(ToolbarLayout.BgColor);
        resources["MacLabel"] = Brush(ToolbarLayout.LabelColor);
        resources["MacSecondary"] = Brush(ToolbarLayout.SecondaryLabelColor);
        resources["MacMuted"] = Brush(icon.WithAlpha(0.7));
        resources["MacSurface"] = Brush(icon.WithAlpha(0.12));
        resources["MacTrack"] = Brush(icon.WithAlpha(0.23));
        resources["MacHover"] = Brush(icon.WithAlpha(0.18));
        resources["MacAccent"] = Brush(accent);
        resources["MacSelection"] = Brush(accent.WithAlpha(0.3));
        resources["MacPressed"] = Brush(accent.WithAlpha(0.6));
    }

    internal static void ObserveColors(FrameworkElement element, Action repaint)
    {
        IDisposable? observation = null;
        element.Loaded += (_, _) =>
        {
            observation ??= AppNotifications.Observe(ToolbarNotifications.ToolbarColorsDidChange, _ =>
            {
                if (element.Dispatcher.CheckAccess()) repaint();
                else element.Dispatcher.BeginInvoke(repaint);
            });
            repaint();
        };
        element.Unloaded += (_, _) =>
        {
            observation?.Dispose();
            observation = null;
        };
    }

    internal static SolidColorBrush Brush(Color color)
    {
        var cache = brushes ??= [];
        if (cache.TryGetValue(color, out var brush)) return brush;
        brush = new SolidColorBrush(color);
        brush.Freeze();
        if (cache.Count >= 256) cache.Clear();
        return cache[color] = brush;
    }

    internal static Pen Pen(Color color, double width)
    {
        var cache = pens ??= [];
        if (cache.TryGetValue((color, width), out var pen)) return pen;
        pen = new Pen(Brush(color), width);
        pen.Freeze();
        if (cache.Count >= 128) cache.Clear();
        return cache[(color, width)] = pen;
    }

    internal static StreamGeometry Polygon(params Point[] points)
    {
        var geometry = new StreamGeometry();
        using (var gc = geometry.Open())
        {
            gc.BeginFigure(points[0], isFilled: true, isClosed: true);
            gc.PolyLineTo(points[1..], isStroked: true, isSmoothJoin: false);
        }
        geometry.Freeze();
        return geometry;
    }

    internal static FormattedText Format(string text, Visual visual, double size, Color color, int weight = 400,
        bool mono = false, FontFamily? family = null)
    {
        var typeface = family == null ? UIFonts.Typeface(weight, mono: mono) :
            new Typeface(family, FontStyles.Normal, FontWeight.FromOpenTypeWeight(weight), FontStretches.Normal);
        return new FormattedText(text, CultureInfo.CurrentUICulture, FlowDirection.LeftToRight, typeface, size,
            Brush(color), VisualTreeHelper.GetDpi(visual).PixelsPerDip);
    }

    internal static void DrawText(DrawingContext dc, string text, Rect bounds, double size, Color color,
        int weight = 400, TextAlignment alignment = TextAlignment.Left, bool mono = false, FontFamily? family = null,
        Visual? visual = null)
    {
        var formatted = Format(text, visual ?? DefaultTextVisual, size, color, weight, mono, family);
        double x = alignment switch
        {
            TextAlignment.Center => bounds.Left + (bounds.Width - formatted.Width) / 2,
            TextAlignment.Right => bounds.Right - formatted.Width,
            _ => bounds.Left
        };
        dc.DrawText(formatted, new Point(x, bounds.Top + (bounds.Height - formatted.Height) / 2));
    }

    [ThreadStatic] private static DrawingVisual? defaultTextVisual;
    private static DrawingVisual DefaultTextVisual => defaultTextVisual ??= new DrawingVisual();

    internal static TextBlock Label(string text, double size = 11, double alpha = 1, int weight = 400, bool mono = false)
    {
        var label = new TextBlock
        {
            Text = text,
            FontSize = size,
            FontFamily = mono ? UIFonts.Monospaced : UIFonts.System,
            Foreground = Brush(ToolbarLayout.IconColor.WithAlpha(alpha)),
            FontWeight = FontWeight.FromOpenTypeWeight(weight),
            VerticalAlignment = VerticalAlignment.Center
        };
        ObserveColors(label, () => label.Foreground = Brush(ToolbarLayout.IconColor.WithAlpha(alpha)));
        return label;
    }

    internal static SymbolIcon Icon(string symbol, double size, Color? tint = null)
    {
        var icon = new SymbolIcon { Symbol = symbol, SymbolSize = size, Foreground = Brush(tint ?? ToolbarLayout.IconColor) };
        if (tint == null)
            ObserveColors(icon, () => icon.Foreground = Brush(ToolbarLayout.IconColor));
        return icon;
    }

    internal static void Place(Canvas canvas, FrameworkElement child, double x, double y, double width = double.NaN,
        double height = double.NaN)
    {
        if (!double.IsNaN(width)) child.Width = width;
        if (!double.IsNaN(height)) child.Height = height;
        Canvas.SetLeft(child, x);
        Canvas.SetTop(child, y);
        canvas.Children.Add(child);
    }

    internal static StackPanel IconLabel(string symbol, string title, double iconSize = 12)
    {
        var panel = new StackPanel { Orientation = Orientation.Horizontal };
        panel.Children.Add(Icon(symbol, iconSize));
        var label = Label(title);
        label.Margin = new Thickness(5, 0, 0, 0);
        panel.Children.Add(label);
        return panel;
    }
}
