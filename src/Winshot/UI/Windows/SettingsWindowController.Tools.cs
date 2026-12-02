using System.Windows.Automation;
using System.Windows.Controls;

namespace Winshot;

public sealed partial class SettingsWindowController
{
    private FrameworkElement MakeToolsTabView()
    {
        var (scroll, stack) = Pane(top: 12);
        Put(stack, Toggle(L("Hide the bottom toolbar"), "hideBottomToolbar"), 4);
        Put(stack, Note(L("Pick tools with their keyboard shortcuts instead."), 11), 20);

        var tools = new (AnnotationTool Tool, string Title)[]
        {
            (AnnotationTool.Select, L("Select & Move")), (AnnotationTool.Pencil, L("Pencil")),
            (AnnotationTool.Line, L("Line")), (AnnotationTool.Arrow, L("Arrow")),
            (AnnotationTool.Rectangle, L("Rectangle")), (AnnotationTool.Ellipse, L("Ellipse")),
            (AnnotationTool.Marker, L("Marker")), (AnnotationTool.Text, L("Text")),
            (AnnotationTool.Number, L("Number / Counter")), (AnnotationTool.Pixelate, L("Censor")),
            (AnnotationTool.Highlight, L("Highlight (Spotlight)")), (AnnotationTool.Loupe, L("Magnify (Loupe)")),
            (AnnotationTool.Stamp, L("Stamp / Emoji")), (AnnotationTool.ColorSampler, L("Color Picker")),
            (AnnotationTool.Measure, L("Measure")),
        };
        var enabledToolsKey = "enabledTools";
        var defaultTools = tools.Select(t => (int)t.Tool).ToArray();
        Heading(stack, L("Annotation Tools"), 4);
        Put(stack, Note(L("Hidden tools are removed from the bottom toolbar."), 11), 10);
        Put(stack, ToggleGrid(tools.Select(t => ((int)t.Tool, t.Title)), enabledToolsKey, defaultTools), 20);

        Heading(stack, L("Bottom Toolbar Actions"), 4);
        Put(stack, Note(L("Hidden actions are removed from the bottom toolbar."), 11), 10);
        Put(stack, ActionGrid(ToolbarCustomActions.BottomSettingsActions), 20);

        Heading(stack, L("Right Toolbar Actions"), 4);
        Put(stack, Note(L("Hidden actions are removed from the right toolbar."), 11), 10);
        Put(stack, ActionGrid(ToolbarCustomActions.RightSettingsActions), 20);

        Heading(stack, L("Default Colors"), 4);
        Put(stack, Note(L("The preset swatches in the color picker."), 11), 10);
        AddDefaultColors(stack);
        return scroll;
    }

    private Border ActionGrid(IEnumerable<ToolbarCustomAction> actions) => ToggleGrid(
        actions.Select(a => ((int)a, a.SettingsLabel)), ToolbarActionPreferences.EnabledDefaultsKey,
        ToolbarActionPreferences.DefaultEnabledRawValues);

    private Border ToggleGrid(IEnumerable<(int Value, string Title)> items, string key, int[] allValues)
    {
        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        var enabled = ReadEnabledValues(key, allValues);
        int i = 0;
        foreach (var (value, title) in items)
        {
            if (i % 2 == 0) grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto, MinHeight = 28 });
            var box = Checkbox(title, enabled.Contains(value), on =>
            {
                var values = ReadEnabledValues(key, allValues);
                if (on && !values.Contains(value)) values.Add(value);
                if (!on) values.RemoveAll(v => v == value);
                // Use JSON numeric nodes, the same representation Defaults loads from disk.
                Defaults.SetNode(key, JsonNode.Parse(JsonSerializer.Serialize(values)));
            });
            ((TextBlock)box.Content).MaxWidth = (ContentWidth - 40 - 18 - 12) / 2 - 23;
            box.Margin = new Thickness(0, 0, 6, 0);
            Grid.SetRow(box, i / 2);
            Grid.SetColumn(box, i % 2);
            grid.Children.Add(box);
            i++;
        }
        return Box(grid, 8);
    }

    private static List<int> ReadEnabledValues(string key, int[] allValues) =>
        Defaults.IntArray(key) ?? allValues.ToList();

    private void AddDefaultColors(Panel stack)
    {
        var rows = new StackPanel();
        Button add = null!;
        add = Button(L("Add Color"), _ =>
        {
            var colors = PresetColorPalette.Colors.ToList();
            if (colors.Count >= PresetColorPalette.MaxCount) return;
            colors.Add(colors.Count == 0 ? MacColors.SystemRed : colors[^1]);
            PresetColorPalette.Save(colors);
            Rebuild();
        });
        var reset = Button(L("Reset to default"), _ =>
        {
            PresetColorPalette.Reset();
            Rebuild();
        }, bordered: false);
        reset.FontSize = 11;
        void Rebuild()
        {
            DismissInfo();
            rows.Children.Clear();
            var colors = PresetColorPalette.Colors;
            add.IsEnabled = colors.Count < PresetColorPalette.MaxCount;
            if (colors.Count == 0)
            {
                Put(rows, Note(L("No default colors."), 11));
                return;
            }
            for (int start = 0; start < colors.Count; start += 6)
            {
                List<FrameworkElement> cells = [];
                for (int i = start; i < Math.Min(start + 6, colors.Count); i++)
                {
                    int index = i;
                    var well = ColorWell(L("Color"), () => PresetColorPalette.Colors[index], color =>
                    {
                        var current = PresetColorPalette.Colors.ToList();
                        if (index >= current.Count) return;
                        current[index] = color;
                        PresetColorPalette.Save(current);
                    }, opaque: true);
                    var remove = IconButton("minus.circle.fill", L("Delete"), _ =>
                    {
                        var current = PresetColorPalette.Colors.ToList();
                        if (index >= current.Count) return;
                        current.RemoveAt(index);
                        PresetColorPalette.Save(current);
                        Rebuild();
                    }, 16, 16);
                    cells.Add(Across(0, well, remove));
                }
                Put(rows, Across(12, cells.ToArray()), start + 6 < colors.Count ? 10 : 0);
            }
        }

        Rebuild();
        Put(stack, rows, 10);
        Put(stack, Across(8, add, reset));
    }

    private Button ColorWell(string name, Func<Color> read, Action<Color> changed, bool opaque)
    {
        var swatch = new Border
        {
            Width = 34, Height = 22, CornerRadius = new CornerRadius(2),
            BorderBrush = Separator, BorderThickness = new Thickness(1),
        };
        var well = Button(swatch, button => ShowColorPanel(button, read(), opaque, value =>
        {
            SetWellColor(button, value);
            changed(value);
        }));
        well.Width = 44;
        well.Height = 32;
        well.Padding = new Thickness(0);
        AutomationProperties.SetName(well, name);
        SetWellColor(well, read());
        return well;
    }

    private static void SetWellColor(Button well, Color color) => ((Border)well.Content).Background = Paint(color);

    // AppKit opens its standard RGB color panel from a well. This local panel
    // keeps the same editable channels, including alpha for toolbar colors.
    private void ShowColorPanel(FrameworkElement source, Color color, bool opaque, Action<Color> changed)
    {
        var stack = new StackPanel();
        var field = Field(opaque ? $"#{color.R:X2}{color.G:X2}{color.B:X2}" : color.ToHexARGB(), 90, mono: true);
        var channelValues = new double[] { color.R, color.G, color.B, color.A };
        var names = new[] { L("Red"), L("Green"), L("Blue"), L("Opacity") };
        var sliders = new Slider[opaque ? 3 : 4];
        bool syncing = false;

        string Format(Color value) => opaque ? $"#{value.R:X2}{value.G:X2}{value.B:X2}" : value.ToHexARGB();

        for (int i = 0; i < sliders.Length; i++)
        {
            int channel = i;
            sliders[i] = Slider(channelValues[i], 0, 255, 120, value =>
            {
                if (syncing) return;
                channelValues[channel] = value;
                var picked = Color.FromArgb((byte)channelValues[3], (byte)channelValues[0],
                    (byte)channelValues[1], (byte)channelValues[2]);
                field.Text = Format(picked);
                color = picked;
                changed(color);
            });
            sliders[i].TickFrequency = 1;
            sliders[i].IsSnapToTickEnabled = true;
            Put(stack, RowWithLabelWidth(names[i], 56, sliders[i]), 4);
        }

        CommitOnEnterOrBlur(field, () =>
        {
            if (!ColorExtensions.TryParseHex(field.Text, out var value))
            {
                field.Text = Format(color);
                return;
            }
            if (opaque) value.A = 255;
            color = value;
            syncing = true;
            channelValues = [value.R, value.G, value.B, value.A];
            for (int i = 0; i < sliders.Length; i++) sliders[i].Value = channelValues[i];
            field.Text = Format(value);
            syncing = false;
            changed(value);
        });
        Put(stack, RowWithLabelWidth(L("Hex"), 56, field));
        OpenInfoPopup(source, Box(stack, 14));
    }
}
