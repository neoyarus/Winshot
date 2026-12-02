namespace Winshot.Tests;

public sealed class ModelRenderingTests
{
    [Fact]
    public void EffectPresetsAreDistinctAndLeaveAlphaAndDimensionsAlone() => ModelTestApartment.Run(() =>
    {
        var bitmap = BitmapUtil.FromBgraPixels(
            [110, 42, 70, 255, 240, 150, 30, 255, 18, 91, 210, 139, 210, 233, 251, 255,
             14, 31, 12, 255, 77, 84, 92, 255, 61, 63, 57, 255, 87, 164, 137, 255], 4, 2, 144);
        Assert.Same(bitmap, ImageEffects.Apply(bitmap, new ImageEffectsConfig()));

        var buffers = new HashSet<string>();
        var source = BitmapUtil.GetBgraPixels(bitmap, out _);
        foreach (var preset in Enum.GetValues<ImageEffectPreset>())
        {
            var image = ImageEffects.Apply(bitmap, new ImageEffectsConfig(preset));
            Assert.Equal(bitmap.PixelWidth, image.PixelWidth);
            Assert.Equal(bitmap.DpiX, image.DpiX);
            Assert.True(image.IsFrozen);
            var pixels = BitmapUtil.GetBgraPixels(image, out _);
            Assert.True(buffers.Add(Convert.ToHexString(pixels)), $"{preset} should look distinct");
            for (int i = 0; i < pixels.Length; i += 4)
            {
                Assert.Equal(source[i + 3], pixels[i + 3]);
                if (preset is ImageEffectPreset.Noir or ImageEffectPreset.Mono)
                {
                    Assert.Equal(pixels[i], pixels[i + 1]);
                    Assert.Equal(pixels[i], pixels[i + 2]);
                }
            }
        }

        var brighter = ImageEffects.Apply(bitmap, new ImageEffectsConfig(Brightness: .2f));
        var darker = ImageEffects.Apply(bitmap, new ImageEffectsConfig(Brightness: -.2f));
        Assert.True(BitmapUtil.PixelAt(brighter, 0, 0).R > BitmapUtil.PixelAt(darker, 0, 0).R);
        var sharp = ImageEffects.Apply(bitmap, new ImageEffectsConfig(Sharpness: .75f));
        Assert.NotEqual(source, BitmapUtil.GetBgraPixels(sharp, out _));
        var vivid = ImageEffects.Apply(bitmap, new ImageEffectsConfig(ImageEffectPreset.Vivid));
        var vividWithSliders = ImageEffects.Apply(bitmap, new ImageEffectsConfig(ImageEffectPreset.Vivid, .4f, 1.2f, 1.5f));
        Assert.Equal(BitmapUtil.GetBgraPixels(vivid, out _), BitmapUtil.GetBgraPixels(vividWithSliders, out _));
    });

    [Fact]
    public void EffectsPreviewPreservesLogicalSizeAtReducedResolution() => ModelTestApartment.Run(() =>
    {
        var source = BitmapUtil.Empty(3840, 2160, 192);
        var result = ImageEffects.ApplyPreview(source, new ImageEffectsConfig(ImageEffectPreset.Instant));
        Assert.Equal(1280, result.PixelWidth);
        Assert.Equal(720, result.PixelHeight);
        Assert.Equal(source.Width, result.Width, 8);
        Assert.Equal(source.Height, result.Height, 8);
        Assert.True(result.IsFrozen);
    });

    [Fact]
    public void BoundarySearchUsesTheCapturedOriginDpiAndSpan()
    {
        const int width = 40, height = 30;
        var pixels = new byte[width * height * 4];
        for (int y = 0; y < height; y++)
        {
            for (int x = 0; x < width; x++)
            {
                byte value = x >= 25 ? (byte)175 : (byte)50;
                if (y >= 18)
                    value += 50;
                if (y == 17 && x == 12)
                    value = 255;
                int i = (y * width + x) * 4;
                pixels[i] = pixels[i + 1] = pixels[i + 2] = value;
                pixels[i + 3] = 255;
            }
        }

        var image = BitmapUtil.FromBgraPixels(pixels, width, height, 192);
        var index = BoundarySnapIndex.Build(image, new Rect(5, 15, 20, 15))!;
        var vertical = Assert.IsType<BoundarySnapIndex.Hit>(index.NearestVertical(17, 17, 26, 3));
        Assert.Equal(25, vertical.PixelBoundary);
        Assert.Equal(17.5, vertical.ViewPosition);
        var horizontal = Assert.IsType<BoundarySnapIndex.Hit>(index.NearestHorizontal(24.5, 6, 23, 3));
        Assert.Equal(18, horizontal.PixelBoundary);
        Assert.Equal(24, horizontal.ViewPosition);
        Assert.Null(index.NearestVertical(11, 15, 29, 2));
        Assert.Null(BoundarySnapIndex.Build(image, default));
    }

    [Fact]
    public void OverlappingHighlightsPunchOneBrightHole() => ModelTestApartment.Run(() =>
    {
        var canvas = new Rect(0, 0, 48, 48);
        var image = BitmapUtil.Render(canvas.Size, 1, dc =>
        {
            dc.DrawRectangle(Brushes.White, null, canvas);
            Annotation.DrawHighlightDim(dc, [new Rect(5, 5, 20, 20), new Rect(15, 15, 20, 20)], canvas, .55);
        });
        Assert.Equal(Colors.White, BitmapUtil.PixelAt(image, 20, 20));
        Assert.Equal(Colors.White, BitmapUtil.PixelAt(image, 9, 9));
        Assert.InRange(BitmapUtil.PixelAt(image, 40, 40).R, (byte)112, (byte)117);
    });

    [Fact]
    public void CensorAndLoupeSampleTheCaptureDrawRectIncludingItsOrigin() => ModelTestApartment.Run(() =>
    {
        var source = BitmapUtil.Render(new Size(120, 60), 1, dc =>
        {
            dc.DrawRectangle(Brushes.Green, null, new Rect(0, 0, 60, 60));
            dc.DrawRectangle(Brushes.Blue, null, new Rect(60, 0, 60, 60));
        });
        var drawRect = new Rect(150, 200, 120, 60);
        foreach (var mode in new[] { CensorMode.Pixelate, CensorMode.Blur, CensorMode.Erase })
        {
            var censor = new Annotation(AnnotationTool.Pixelate, new Point(167, 211), new Point(197, 249), Colors.Red, 1)
            {
                CensorMode = mode, SourceImage = source, SourceImageBounds = drawRect
            };
            censor.BakePixelate();
            var result = Assert.IsAssignableFrom<BitmapSource>(censor.BakedBlurNSImage);
            Assert.Equal(Colors.Green, BitmapUtil.PixelAt(result, result.PixelWidth / 2, result.PixelHeight / 2));
        }

        var loupe = new Annotation(AnnotationTool.Loupe, new Point(220, 209), new Point(260, 249), Colors.White, 40)
        {
            LoupeSourceRect = new Rect(166, 220, 20, 20), SourceImage = source, SourceImageBounds = drawRect
        };
        loupe.BakeLoupe();
        var lens = Assert.IsAssignableFrom<BitmapSource>(loupe.BakedBlurNSImage);
        Assert.Equal(Colors.Green, BitmapUtil.PixelAt(lens, lens.PixelWidth / 2, lens.PixelHeight / 2));
    });

    [Fact]
    public void EmojiCatalogSearchUsesFontCoverageAndStampsRenderInColor() => ModelTestApartment.Run(() =>
    {
        var entries = EmojiCatalog.All;
        Assert.True(entries.Count > 250);
        Assert.Equal(entries.Count, entries.Select(entry => entry.Emoji).Distinct().Count());
        Assert.Contains(EmojiCatalog.Search("face smile"), entry => entry.Name.Contains("face"));
        Assert.Contains(EmojiCatalog.Search("🎯"), entry => entry.Emoji == "🎯");
        Assert.All(StampEmojis.Common,
            emoji => Assert.Contains(StampEmojis.Categories.SelectMany(category => category.Emojis), item => item == emoji));
        var stamp = StampEmojis.RenderEmoji("🎯", 48);
        Assert.Equal(96, stamp.PixelWidth);
        var pixels = BitmapUtil.GetBgraPixels(stamp, out _);
        Assert.Contains(Enumerable.Range(0, pixels.Length / 4), i =>
            pixels[i * 4 + 3] > 64 && pixels[i * 4] != pixels[i * 4 + 2]);
    });

    [Fact]
    public void ColorWheelUsesAppKitVisualOrderInTheYDownCanvas() => ModelTestApartment.Run(() =>
    {
        var wheel = new ColorWheelRenderer();
        var center = new Point(100, 100);
        wheel.Show(center);
        wheel.UpdateHover(center);
        Assert.Null(wheel.HoveredColor);
        wheel.UpdateHover(new Point(100, 200));
        Assert.Equal(wheel.Colors[0], wheel.HoveredColor);
        wheel.UpdateHover(new Point(200, 100));
        Assert.Equal(wheel.Colors[4], wheel.HoveredColor);
        wheel.Dismiss();
        Assert.False(wheel.IsVisible);
        Assert.Null(wheel.HoveredColor);
    });
}
