using System.Globalization;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Data;

namespace Winshot;

public sealed partial class SettingsWindowController
{
    private static ResourceDictionary SettingsStyles => _styles ??= new ResourceDictionary
    {
        Source = new Uri("/Winshot;component/UI/Windows/SettingsWindowController.Styles.xaml", UriKind.Relative),
    };
    [ThreadStatic] private static ResourceDictionary? _styles;

    private static Brush Gray(int value) => Paint(Color.FromRgb((byte)value, (byte)value, (byte)value));

    private static Brush Paint(Color value)
    {
        var brush = new SolidColorBrush(value);
        brush.Freeze();
        return brush;
    }

    private TextBlock Text(string text, double size = 13, Brush? foreground = null, bool mono = false) => new()
    {
        Text = text,
        FontFamily = mono ? UIFonts.Monospaced : UIFonts.System,
        FontSize = size,
        Foreground = foreground ?? Foreground,
        VerticalAlignment = VerticalAlignment.Center,
    };

    private TextBlock Note(string text, double size = 10, bool tertiary = false)
    {
        var note = Text(text, size, tertiary ? Tertiary : Secondary);
        note.TextWrapping = TextWrapping.Wrap;
        return note;
    }

    private static void Put(Panel panel, FrameworkElement child, double bottom = 0)
    {
        if (bottom != 0)
        {
            var m = child.Margin;
            child.Margin = new Thickness(m.Left, m.Top, m.Right, m.Bottom + bottom);
        }
        panel.Children.Add(child);
    }

    private void Heading(Panel panel, string text, double bottom = 10)
    {
        var label = Text(text.ToUpper(), 10, Secondary);
        label.FontWeight = FontWeights.SemiBold;
        Put(panel, label, bottom);
    }

    private (ScrollViewer Scroll, StackPanel Stack) Pane(double top = 16)
    {
        var stack = new StackPanel { Margin = new Thickness(20, top, 20, 16) };
        var scroll = new ScrollViewer
        {
            Content = stack,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            Focusable = false,
        };
        scroll.Resources.MergedDictionaries.Add(SettingsStyles);
        scroll.Resources["SettingsScrollThumb"] = Paint((_dark ? Colors.White : Colors.Black).WithAlpha(.32));
        return (scroll, stack);
    }

    private UIElement Label(string label, double width)
    {
        var text = Text(label);
        text.Width = width;
        text.TextAlignment = TextAlignment.Right;
        text.TextWrapping = TextWrapping.Wrap;
        return text;
    }

    private Grid Row(string label, params UIElement[] controls) => RowWithLabelWidth(label, LabelColumnWidth, controls);

    private Grid RowWithLabelWidth(string label, double labelWidth, params UIElement[] controls)
    {
        var row = new Grid { HorizontalAlignment = HorizontalAlignment.Left };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(labelWidth) });
        row.Children.Add(Label(label, labelWidth));
        for (int i = 0; i < controls.Length; i++)
        {
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            var control = (FrameworkElement)controls[i];
            control.VerticalAlignment = VerticalAlignment.Center;
            control.Margin = new Thickness(8, control.Margin.Top, control.Margin.Right, control.Margin.Bottom);
            Grid.SetColumn(control, i + 1);
            row.Children.Add(control);
            if (i == 0 && control is Control)
                AutomationProperties.SetName(control, label.Trim().TrimEnd(':'));
        }
        return row;
    }

    private static FrameworkElement Indented(FrameworkElement child)
    {
        var m = child.Margin;
        child.Margin = new Thickness(m.Left + Indent, m.Top, m.Right, m.Bottom);
        if (child is CheckBox { Content: TextBlock label })
            label.MaxWidth -= Indent;
        return child;
    }

    private static StackPanel Across(double gap, params FrameworkElement[] children)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal };
        foreach (var child in children)
        {
            if (row.Children.Count != 0)
            {
                var m = child.Margin;
                child.Margin = new Thickness(m.Left + gap, m.Top, m.Right, m.Bottom);
            }
            child.VerticalAlignment = VerticalAlignment.Center;
            row.Children.Add(child);
        }
        return row;
    }

    private Border Box(UIElement content, double padding, double stroke = 1) => new()
    {
        Background = Background,
        BorderBrush = Separator,
        BorderThickness = new Thickness(stroke),
        CornerRadius = new CornerRadius(6),
        Padding = new Thickness(padding),
        Child = content,
    };

    private T SettingsPalette<T>(T control) where T : Control
    {
        var ink = _dark ? Colors.White : Colors.Black;
        var accent = _dark ? Color.FromRgb(10, 132, 255) : Color.FromRgb(0, 122, 255);
        // These controls share toolbar templates. The Settings window follows
        // system appearance independently of the user's toolbar appearance.
        ResourceDictionary colors = new()
        {
            ["MacBackground"] = Background,
            ["MacLabel"] = Foreground,
            ["MacSecondary"] = Secondary,
            ["MacMuted"] = Tertiary,
            ["MacSurface"] = Paint(ink.WithAlpha(_dark ? 0.12 : 0.055)),
            ["MacTrack"] = Paint(ink.WithAlpha(0.23)),
            ["MacHover"] = Paint(ink.WithAlpha(0.16)),
            ["MacAccent"] = Paint(accent),
            ["MacSelection"] = Paint(accent.WithAlpha(0.30)),
            ["MacPressed"] = Paint(accent.WithAlpha(0.60)),
        };
        control.Resources = colors;
        control.FontFamily = UIFonts.System;
        control.Foreground = Foreground;
        control.FontWeight = FontWeights.Normal;
        return control;
    }

    private Button Button(object content, Action<Button> pressed, bool bordered = true)
    {
        var button = SettingsPalette(MacControls.Button(content, pressed, bordered));
        button.HorizontalAlignment = HorizontalAlignment.Left;
        button.FontSize = 13;
        return button;
    }

    private SymbolIcon Icon(string symbol, double size, Brush? brush = null) => new()
    {
        Symbol = symbol, SymbolSize = size, Width = size, Height = size, Foreground = brush ?? Secondary,
    };

    private Button IconButton(string symbol, string title, Action<Button> pressed, double width = 20,
        double height = 20, bool bordered = false)
    {
        var button = Button(Icon(symbol, 13), pressed, bordered);
        button.ToolTip = title;
        button.Padding = new Thickness(0);
        button.Width = width;
        button.Height = height;
        AutomationProperties.SetName(button, title);
        return button;
    }

    private CheckBox Checkbox(string title, bool value, Action<bool> changed)
    {
        var box = SettingsPalette(MacControls.Checkbox(title, value, changed));
        box.Content = new TextBlock { Text = title, TextWrapping = TextWrapping.Wrap, MaxWidth = ContentWidth - 82 };
        AutomationProperties.SetName(box, title);
        box.HorizontalAlignment = HorizontalAlignment.Left;
        box.VerticalAlignment = VerticalAlignment.Center;
        box.FontSize = 13;
        box.MinHeight = 17;
        return box;
    }

    private CheckBox Toggle(string title, string key, bool fallback = false, Action<bool>? changed = null) =>
        Checkbox(title, Defaults.Bool(key, fallback), value =>
        {
            Defaults.Set(key, value);
            changed?.Invoke(value);
        });

    private void AddToggle(Panel stack, string title, string key, bool fallback = false, double spacing = 6) =>
        Put(stack, Indented(Toggle(title, key, fallback)), spacing);

    private ComboBox Popup(IReadOnlyList<string> labels, int index, Action<int>? changed = null)
    {
        var combo = SettingsPalette(MacControls.PopUpButton(labels, Math.Clamp(index, 0, labels.Count - 1), changed));
        combo.FontSize = 13;
        var item = new FrameworkElementFactory(typeof(TextBlock));
        item.SetBinding(TextBlock.TextProperty, new Binding());
        item.SetValue(TextBlock.TextTrimmingProperty, TextTrimming.CharacterEllipsis);
        item.SetValue(TextBlock.FontWeightProperty, FontWeights.Normal);
        combo.ItemTemplate = new DataTemplate { VisualTree = item };
        combo.HorizontalAlignment = HorizontalAlignment.Left;
        combo.MaxWidth = ContentWidth - 40 - Indent - 18;
        return combo;
    }

    private ComboBox StringPopup(string key, (string Value, string Label)[] items, Action<string>? changed = null)
    {
        int selected = Array.FindIndex(items, item => item.Value == Defaults.String(key));
        return Popup(items.Select(i => i.Label).ToArray(), Math.Max(0, selected), index =>
        {
            var value = items[index].Value;
            if (changed == null) Defaults.Set(key, value);
            else changed(value);
        });
    }

    private TextBox Field(string value, double width = double.NaN, bool readOnly = false,
        bool mono = false, string? placeholder = null)
    {
        var field = SettingsPalette(MacControls.TextField(value, placeholder, width));
        field.IsReadOnly = readOnly;
        field.Focusable = !readOnly;
        field.IsTabStop = !readOnly;
        field.FontSize = mono ? 11 : 13;
        if (mono) field.FontFamily = UIFonts.Monospaced;
        return field;
    }

    private static void CommitOnEnterOrBlur(TextBox field, Action commit)
    {
        field.LostKeyboardFocus += (_, _) => commit();
        field.KeyDown += (_, e) =>
        {
            if (e.Key != Key.Enter) return;
            e.Handled = true;
            commit();
        };
    }

    private Slider Slider(double value, double min, double max, double width, Action<double> changed)
    {
        return SettingsPalette(MacControls.Slider(double.IsFinite(value) ? Math.Clamp(value, min, max) : min,
            min, max, changed, width));
    }

    private (TextBox Field, FrameworkElement Buttons) Stepper(int value, int min, int max, int step, double width,
        Action<int> changed, bool mono = false, bool wraps = true)
    {
        var field = Field(Math.Clamp(value, min, max).ToString(), width, readOnly: true, mono: mono);
        field.TextAlignment = TextAlignment.Center;
        var buttons = new StackPanel();
        var current = Math.Clamp(value, min, max);
        void Add(int direction, string symbol, string name)
        {
            var button = new RepeatButton
            {
                Content = Icon(symbol, 8), Height = 10, Width = 17, Padding = new Thickness(0),
                Style = MacControls.Button(null).Style,
                Delay = 500, Interval = 100, ClickMode = ClickMode.Press,
            };
            SettingsPalette(button);
            AutomationProperties.SetName(button, name);
            button.Click += (_, _) =>
            {
                int next = current + direction * step;
                if (next > max) next = wraps ? min : max;
                if (next < min) next = wraps ? max : min;
                if (next == current) return;
                field.Text = (current = next).ToString();
                changed(current);
            };
            buttons.Children.Add(button);
        }
        Add(1, "chevron.up", L("Increase"));
        Add(-1, "chevron.down", L("Decrease"));
        return (field, buttons);
    }

    private static string TruncateMiddle(string text, double maxWidth, FrameworkElement view,
        FontFamily font, double size, Brush ink)
    {
        var typeface = new Typeface(font, FontStyles.Normal, FontWeights.Normal, FontStretches.Normal);
        double dpi = VisualTreeHelper.GetDpi(view).PixelsPerDip;
        bool Fits(string candidate) => new FormattedText(candidate, CultureInfo.CurrentUICulture,
            FlowDirection.LeftToRight, typeface, size, ink, dpi).WidthIncludingTrailingWhitespace <= maxWidth;

        if (Fits(text)) return text;
        int[] elements = StringInfo.ParseCombiningCharacters(text);
        int lower = 0;
        int upper = elements.Length - 1;
        string result = "…";
        while (lower < upper)
        {
            int count = (lower + upper + 1) / 2;
            int suffixLength = count / 2;
            int suffixStart = suffixLength == 0 ? text.Length : elements[^suffixLength];
            var candidate = string.Concat(text.AsSpan(0, elements[(count + 1) / 2]), "…", text.AsSpan(suffixStart));
            if (Fits(candidate))
            {
                result = candidate;
                lower = count;
            }
            else upper = count - 1;
        }
        return result;
    }

    private (string Value, string Label)[] CornerChoices() =>
    [
        ("bottomRight", L("Bottom Right")), ("bottomLeft", L("Bottom Left")),
        ("topRight", L("Top Right")), ("topLeft", L("Top Left")),
    ];
}
