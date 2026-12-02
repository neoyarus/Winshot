using System.Windows.Controls;

namespace Winshot;

internal static class ToolbarSelfTest
{
    [SelfTestCheck("toolbar.render")]
    public static string Render(string outDir)
    {
        var output = Path.Combine(outDir, "toolbar");
        Directory.CreateDirectory(output);
        var previousStore = Defaults.FilePath;
        var store = Path.Combine(output, $"settings-{Guid.NewGuid():N}.json");
        int count;
        try
        {
            Defaults.UseStore(store);
            count = RenderAppearance(output, HUDAppearance.Dark) + RenderAppearance(output, HUDAppearance.Light);
        }
        finally
        {
            Defaults.Flush();
            Defaults.UseStore(previousStore);
            File.Delete(store);
        }
        return $"{count} PNGs in {output}";
    }

    private static int RenderAppearance(string output, HUDAppearance appearance)
    {
        var dir = Path.Combine(output, appearance.RawValue());
        Directory.CreateDirectory(dir);
        Defaults.Set(HUDAppearanceExtensions.DefaultsKey, appearance.RawValue());
        int count = 0;
        void Write(string name, FrameworkElement element, Size size)
        {
            RenderElement(element, size, Path.Combine(dir, name + ".png"));
            count++;
        }
        void Popup(string name, FrameworkElement element, Size size, PopoverHelper.Edge edge = PopoverHelper.Edge.Bottom)
        {
            Write(name, PopoverHelper.Preview(element, size, edge), new Size(size.Width + 40, size.Height + 40));
        }

        var bottom = new ToolbarStripView(ToolbarStripView.Orientation.Horizontal);
        bottom.SetButtons(ToolbarLayout.BottomButtons(AnnotationTool.Stamp, MacColors.SystemRed));
        var first = bottom.ButtonViews[0];
        bottom.SetButtons(ToolbarLayout.BottomButtons(AnnotationTool.Stamp, MacColors.SystemRed));
        Ensure(bottom.ButtonViews[0] == first && bottom.ButtonViews.Count(view => view.IsOn) == 1, "toolbar reuse or selection");
        Write("bottom", bottom, bottom.PreferredSize);

        foreach (bool recording in new[] { false, true })
        {
            var right = new ToolbarStripView(ToolbarStripView.Orientation.Vertical);
            Defaults.Set("recordMicAudio", true);
            right.SetButtons(ToolbarLayout.RightButtons(isRecording: recording));
            if (recording) right.ButtonViews.Single(button => button.Action == ToolbarButtonAction.MicAudio).MicLevel = 0.4f;
            Write(recording ? "recording" : "right", right, right.PreferredSize);
        }

        var canvas = new OverlayView();
        var row = new ToolOptionsRowView { OverlayView = canvas };
        foreach (var tool in new[]
        {
            AnnotationTool.Pencil, AnnotationTool.Line, AnnotationTool.Arrow, AnnotationTool.Rectangle,
            AnnotationTool.Ellipse, AnnotationTool.Marker, AnnotationTool.Text, AnnotationTool.Number,
            AnnotationTool.Pixelate, AnnotationTool.Measure, AnnotationTool.Stamp, AnnotationTool.Highlight, AnnotationTool.Loupe
        })
        {
            row.Rebuild(tool);
            Write($"options-{tool.ToString().ToLowerInvariant()}", row, row.PreferredSize);
        }

        var color = new ColorPickerView
        {
            PresetColors =
            [
                MacColors.SystemRed, MacColors.SystemOrange, MacColors.SystemYellow, MacColors.SystemGreen, MacColors.SystemBlue,
                MacColors.SystemPurple, MacColors.SystemPink, Colors.White,
                ColorExtensions.White(2d / 3), ColorExtensions.White(0.5), ColorExtensions.White(1d / 3), Colors.Black
            ],
            CustomColors = [MacColors.SystemRed, MacColors.SystemBlue]
        };
        color.SetColor(MacColors.SystemRed, 0.85);
        Ensure(color.PreferredSize == new Size(186, 312), "color picker size");
        int selectedSlot = -1;
        color.OnCustomSlotSelected = i => selectedSlot = i;
        color.SelectedColorSlot = 3;
        color.SaveToSelectedSlot(MacColors.SystemPurple.WithAlpha(0.5));
        Ensure(color.CustomColors[3] == MacColors.SystemPurple && selectedSlot == -1, "custom slot save");
        Popup("color", color, color.PreferredSize, PopoverHelper.Edge.Top);

        var emoji = new EmojiPickerView(
        [
            ("😀", new[] { "😀", "😂", "🤣", "😍", "🤔", "😎", "🤯", "😱", "😤", "🥳", "🤡", "💩", "👻", "🤖", "👽", "😈",
                "🙈", "🙉", "🙊", "💪", "👏", "🙌", "🤝", "🫡" }),
            ("👆", new[] { "👆", "👇" }),
            ("✅", new[] { "✅", "❌" }),
            ("🔥", new[] { "🔥", "⭐" }),
            ("🚩", new[] { "🚩", "🏁" })
        ], text => text.Trim() == "fire" ? ["🔥"] : ["😀", "🔥"]);
        emoji.ApplySearch("fire");
        Ensure(emoji.ShownEmoji.SequenceEqual(["🔥"]) && emoji.PreferredSize.Height == 144, "emoji search rows");
        emoji.ApplySearch("");
        Ensure(emoji.ShownEmoji.Count == 24, "emoji category restored");
        Popup("emoji", emoji, emoji.PreferredSize, PopoverHelper.Edge.Top);

        var gradient = BeautifyRenderer.Styles.Count != 0 ? new GradientPickerView(0) : new GradientPickerView(0,
        [
            Gradient("#8C19F2", "#E666E6", "#D959B3"),
            Gradient("#FF4066", "#FFA64C", "#FFD940"),
            Gradient("#0D2699", "#33E6F2", "#0D2E8C"),
            Gradient("#FF99B3", "#FFD9B3", "#B380FA"),
            Gradient("#19D966", "#99E64D", "#FF7319"),
            Gradient("#FF4066", "#FFA64C", "#1919A6")
        ], null);
        Popup("gradient", gradient, gradient.PreferredSize);

        var list = new ListPickerView
        {
            Items = [new(L("Save"), true), new(L("Copy"), false), new(L("Upload"), false, IsEnabled: false, Subtitle: L("Unavailable"))]
        };
        Popup("list", list, list.PreferredSize, PopoverHelper.Edge.Left);

        var font = new FontPickerView("System");
        Popup("font", font, font.PreferredSize, PopoverHelper.Edge.Top);

        var scale = new MeasureScalePopoverView(180, 2, null);
        Popup("measure-scale", scale, scale.PreferredSize);
        var existing = new MeasureScalePopoverView(null, 2, new MeasureCalibration(2, MeasureUnit.Millimeters));
        Popup("measure-scale-existing", existing, existing.PreferredSize);

        var effects = new EffectsPickerView(new ImageEffectsConfig(),
            (preset, size) => ImageEffects.PresetSwatch(preset, size) ?? EffectSample(size));
        var notifications = new List<ImageEffectsConfig>();
        effects.OnConfigChanged = notifications.Add;
        var sliders = effects.Children.OfType<Slider>().ToArray();
        sliders[0].Value = 0.25;
        var reset = effects.Children.OfType<Button>().Single();
        reset.RaiseEvent(new RoutedEventArgs(System.Windows.Controls.Primitives.ButtonBase.ClickEvent, reset));
        Ensure(notifications.Count == 2 && notifications[0].Brightness == 0.25f &&
            notifications[1] == new ImageEffectsConfig(), "effects publish one snapshot at a time");
        Popup("effects", effects, effects.PreferredSize);

        var sizes = new ResolutionPresetsView
        {
            RatioRows = ResolutionPresetCatalog.Ratios.Select(preset => new ResolutionPresetsView.Row(preset.Label,
                preset is ResolutionPreset.Ratio { Value: > 1.77 and < 1.78 }, () => { })).ToList(),
            ResolutionRows = ResolutionPresetCatalog.Resolutions.Select(preset => new ResolutionPresetsView.Row(preset.Label, false, () => { })).ToList(),
            KeepRatioOn = true,
            ShowsAutoAdjustButton = true
        };
        sizes.Build();
        Popup("resolution-presets", sizes, sizes.PreferredSize);

        var box = new ResolutionBoxView();
        box.SetDimensions(863, 574);
        Write("resolution-box", box, box.PreferredSize);
        return count;
    }

    private static BeautifyStyle Gradient(string from, string middle, string to) =>
        new([(ColorExtensions.FromHex(from), 0), (ColorExtensions.FromHex(middle), 0.5), (ColorExtensions.FromHex(to), 1)], 90);

    private static BitmapSource EffectSample(double size)
    {
        var visual = new DrawingVisual();
        using (var dc = visual.RenderOpen())
        {
            var gradient = new LinearGradientBrush
            {
                StartPoint = new Point(1, 1),
                EndPoint = new Point(0, 0),
                GradientStops =
                [
                    new(ColorExtensions.RGBA(0.2, 0.5, 0.9), 0),
                    new(ColorExtensions.RGBA(0.9, 0.6, 0.3), 0.5),
                    new(ColorExtensions.RGBA(0.3, 0.8, 0.5), 1)
                ]
            };
            dc.DrawRectangle(gradient, null, new Rect(0, 0, size, size));
            dc.DrawEllipse(MacControls.Brush(Colors.White.WithAlpha(0.8)), null,
                new Point(size * 0.325, size * 0.525), size * 0.175, size * 0.175);
            dc.DrawRectangle(MacControls.Brush(ColorExtensions.White(0.2, 0.6)), null,
                new Rect(size * 0.55, size * 0.3, size * 0.3, size * 0.5));
        }
        var bitmap = new RenderTargetBitmap((int)(2 * size), (int)(2 * size), 192, 192, PixelFormats.Pbgra32);
        bitmap.Render(visual);
        bitmap.Freeze();
        return bitmap;
    }

    private static void RenderElement(FrameworkElement element, Size size, string path)
    {
        element.Measure(size);
        element.Arrange(new Rect(size));
        element.UpdateLayout();

        var bitmap = new RenderTargetBitmap((int)Math.Ceiling(size.Width * 2),
            (int)Math.Ceiling(size.Height * 2), 192, 192, PixelFormats.Pbgra32);
        bitmap.Render(element);
        var pixels = new byte[bitmap.PixelWidth * bitmap.PixelHeight * 4];
        bitmap.CopyPixels(pixels, bitmap.PixelWidth * 4, 0);
        Ensure(pixels.Where((_, index) => (index & 3) == 3).Any(alpha => alpha > 200),
            $"nonempty render for {Path.GetFileName(path)}");
        SelfTest.SavePng(bitmap, path);
    }

    private static void Ensure(bool condition, string description)
    {
        if (!condition) throw new InvalidOperationException($"Toolbar self-test failed for {description}.");
    }
}
