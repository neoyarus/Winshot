using System.Reflection;
using System.Text;
using System.Text.Json;

namespace Winshot.Tests;

public sealed class AnnotationPersistenceTests
{
    private static readonly string[] Persisted =
    [
        "Tool", "StartPoint", "EndPoint", "Color", "StrokeWidth", "Text", "AttributedText", "FontSize", "IsBold",
        "IsItalic", "IsUnderline", "IsStrikethrough", "TextDrawRect", "TextBgColor", "TextOutlineColor", "TextGlyphStrokeColor",
        "TextAlignment", "FontFamilyName", "TextImage", "Number", "NumberFormat", "Points", "Pressures", "ControlPoint",
        "AnchorPoints", "Rotation", "IsRounded", "RectCornerRadius", "LineStyle", "ArrowStyle", "ArrowReversed", "RectFillStyle",
        "OutlineColor", "StampImage", "IsCaptureStamp", "BakedBlurNSImage", "LoupeMagnification", "LoupeSourceRect",
        "LoupeOutlineEnabled", "MeasureInPoints", "MeasureCalibration", "CensorMode", "GroupID", "RandomSeed", "DimOpacity"
    ];
    private static readonly string[] Transient = ["SourceImage", "SourceImageBounds", "OutlineGlowImage", "OutlineGlowRect"];

    [Fact]
    public void StoredPropertyCensusAndRoundTrip() => ModelTestApartment.Run(() =>
    {
        var fields = typeof(Annotation).GetFields(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic)
            .ToDictionary(field => field.Name.StartsWith('<') ? field.Name[1..field.Name.IndexOf('>')] : field.Name);
        Assert.Equal(Persisted.Concat(Transient).Order(), fields.Keys.Order());

        var original = Populated();
        var baseline = new Annotation(AnnotationTool.Line, default, default, Colors.Black, 0) { RandomSeed = 1 };
        foreach (string name in fields.Keys)
            Assert.NotEqual(fields[name].GetValue(baseline), fields[name].GetValue(original));

        var clone = original.Clone();
        var encoded = Assert.IsType<byte[]>(AnnotationSerializer.Encode([original]));
        using var json = JsonDocument.Parse(encoded);
        var entry = json.RootElement[0];
        Assert.True(entry.TryGetProperty("attributedTextRTF", out _));
        Assert.True(entry.TryGetProperty("textImagePNG", out _));
        Assert.True(entry.TryGetProperty("groupID", out _));
        Assert.False(entry.TryGetProperty("OutlineGlowImage", out _));

        var restored = Assert.Single(AnnotationSerializer.Decode(encoded, requireAll: true)!);
        var resaved = Assert.Single(AnnotationSerializer.Decode(AnnotationSerializer.Encode([restored])!, true)!);

        foreach (string name in Persisted)
        {
            object? expected = fields[name].GetValue(original);
            EqualValue(name, expected, fields[name].GetValue(clone));
            EqualValue(name, expected, fields[name].GetValue(restored));
            EqualValue(name, fields[name].GetValue(restored), fields[name].GetValue(resaved));
        }
        foreach (string name in Transient)
        {
            EqualValue(name, fields[name].GetValue(baseline), fields[name].GetValue(clone));
            EqualValue(name, fields[name].GetValue(baseline), fields[name].GetValue(restored));
        }

        clone.Move(100, -20);
        clone.Pressures![0] = 1;
        clone.AttributedText!.Runs.Clear();
        Assert.Equal(new Point(12.5, 34.25), original.StartPoint);
        Assert.Equal(.2, original.Pressures![0]);
        Assert.Equal(2, original.AttributedText!.Runs.Count);
    });

    [Fact]
    public void LoupeRebakesFromTheNewCanvas()
    {
        var loupe = new Annotation(AnnotationTool.Loupe, new Point(80, 40), new Point(130, 90), Colors.Red, 3)
        {
            BakedBlurNSImage = Pixel(Colors.Cyan),
            LoupeSourceRect = new Rect(20, 25, 25, 25)
        };
        var bytes = AnnotationSerializer.Encode([loupe])!;
        var result = Assert.Single(AnnotationSerializer.Decode(bytes, true)!);
        Assert.Equal(loupe.LoupeSourceRect, result.LoupeSourceRect);
        Assert.Null(result.BakedBlurNSImage);
        Assert.NotNull(loupe.Clone().BakedBlurNSImage);
    }

    [Fact]
    public async Task RichTextCanBeRoundTrippedOffTheUiThread()
    {
        var annotation = new Annotation(AnnotationTool.Text, new Point(10, 15), new Point(145, 55), Colors.Blue, 3)
        {
            Text = "Text from an export worker",
            TextDrawRect = new Rect(10, 15, 135, 40),
            FontSize = 20,
            AttributedText = new([new("Text from an export worker", Bold: true)])
        };
        var restored = await Task.Run(() =>
        {
            var encoded = Assert.IsType<byte[]>(AnnotationSerializer.Encode([annotation]));
            return Assert.Single(AnnotationSerializer.Decode(encoded, requireAll: true)!);
        });
        Assert.Equal(annotation.Text, restored.AttributedText?.Text);
        Assert.True(Assert.Single(restored.AttributedText!.Runs).Bold);
    }

    [Fact]
    public void OlderAndPartialRecordsAreSalvagedInOrder()
    {
        var data = Bytes("""
            [
              {"tool":1,"strokeWidth":"n/a","arrowStyle":999,"future":{"field":true}},
              {"startX":99},
              "bad",
              {"tool":999},
              {"tool":18,"dimOpacity":9}
            ]
            """);
        var restored = AnnotationSerializer.Decode(data)!;
        Assert.Equal([AnnotationTool.Line, AnnotationTool.Highlight], restored.Select(a => a.Tool));
        Assert.Equal(3, restored[0].StrokeWidth);
        Assert.Equal(ArrowStyle.Single, restored[0].ArrowStyle);
        Assert.Equal(1, restored[1].DimOpacity);
        Assert.NotEqual(0u, restored[0].RandomSeed);
        Assert.Null(AnnotationSerializer.Decode(data, requireAll: true));
        Assert.Null(AnnotationSerializer.Decode(Bytes("[]")));
        Assert.Empty(AnnotationSerializer.Decode(Bytes("[]"), requireAll: true)!);
        Assert.Null(AnnotationSerializer.Decode(Bytes("[broken]")));
        Assert.Null(AnnotationSerializer.Decode(Bytes("{}")));
    }

    [Fact]
    public void InvalidEmbeddedCensorReturnsControlToFlattenedFallback()
    {
        foreach (string payload in new[] { "false", "\"invalid base64\"", "\"AAAA\"" })
        {
            var input = Bytes($"[{{\"tool\":9,\"bakedBlurPNG\":{payload}}},{{\"tool\":1}}]");
            Assert.Equal(AnnotationTool.Line, Assert.Single(AnnotationSerializer.Decode(input)!).Tool);
            Assert.Null(AnnotationSerializer.Decode(input, requireAll: true));
        }
    }

    [Fact]
    public void NumericClampsAndMalformedPointsPreservePressureCorrespondence()
    {
        var annotation = Assert.Single(AnnotationSerializer.Decode(Bytes("""
            [{"tool":0,"fontSize":"NaN","strokeWidth":"Infinity","rotation":"NaN","dimOpacity":-1,
              "points":[[0,0],[42],[10,10],null,[15,19]],"pressures":[0.2,0.8,0.9],
              "anchorPoints":[[1,2,3],[3,4]],"colorRGBA":[9,-1,0,5],"textDrawRect":[0,0,-4,7],
              "loupeMagnification":"NaN","controlPointXY":[3]}]
            """))!);
        Assert.Equal(new[] { new Point(0, 0), new Point(10, 10), new Point(15, 19) }, annotation.Points);
        Assert.Equal(new[] { .2, .9, 1 }, annotation.Pressures);
        Assert.Equal(new Point(3, 4), Assert.Single(annotation.AnchorPoints!));
        Assert.Equal(Colors.Red, annotation.Color);
        Assert.Equal(3, annotation.StrokeWidth);
        Assert.Equal(20, annotation.FontSize);
        Assert.Equal(0, annotation.Rotation);
        Assert.Equal(.55, annotation.DimOpacity);
        Assert.Equal(2, annotation.LoupeMagnification);
        Assert.Null(annotation.ControlPoint);
        Assert.Equal(default, annotation.TextDrawRect);
        Assert.Null(AnnotationSerializer.Decode(Bytes("""[{"tool":1,"startX":9999999999}]""")));
    }

    [Fact]
    public void EmbeddedPngKeepsLogicalSizeAndChecksThePixelBudget() => ModelTestApartment.Run(() =>
    {
        var image = BitmapUtil.Empty(32, 24, 192);
        var data = BitmapUtil.EncodePng(image);
        var restored = Assert.IsAssignableFrom<BitmapSource>(SavedCaptureValidation.Image(data));
        Assert.Equal(32, restored.PixelWidth);
        Assert.InRange(restored.Width, 15.99, 16.01);
        Assert.True(restored.IsFrozen);
        Assert.Null(SavedCaptureValidation.Image(data, 100));
        Assert.Null(SavedCaptureValidation.Image(data[..^5]));
    });

    [Fact]
    public void EditStateDecodesIndependentlyAndBoundsSavedSettings()
    {
        var state = JsonSerializer.Deserialize<CaptureEditState>("""
            {"effectsContrast":999,"effectsBrightness":"bad","effectsPresetRaw":100,"beautifyEnabled":true,
             "beautifyPadding":1048576,"beautifyShadowRadius":-10,"beautifyCornerRadius":null,
             "measureCalibration":{"pointsPerUnit":2,"unit":"furlong"},"future":42}
            """)!;
        Assert.True(state.HasPostProcessing);
        Assert.Equal(2, state.EffectsContrast);
        Assert.Equal(0, state.EffectsBrightness);
        Assert.Equal(ImageEffectPreset.None, state.EffectsPreset);
        Assert.Equal(1024, state.BeautifyPadding);
        Assert.Equal(0, state.BeautifyShadowRadius);
        Assert.Equal(10, state.BeautifyCornerRadius);
        Assert.True(state.BeautifyBackgroundEnabled);
        Assert.Null(state.MeasureCalibration);
        state.CustomBeautifyBackgroundPNG = [10, 20, 30];
        Assert.Equal(state, JsonSerializer.Deserialize<CaptureEditState>(JsonSerializer.Serialize(state)));
        Assert.Equal(new CaptureEditState(), JsonSerializer.Deserialize<CaptureEditState>("{}"));
    }

    private static Annotation Populated()
    {
        var image = Pixel(Colors.AliceBlue);
        return new Annotation(AnnotationTool.Arrow, new Point(12.5, 34.25), new Point(150, 130), Colors.CornflowerBlue, 7)
        {
            Text = "Rich\ntext",
            AttributedText = new([new("Rich", "Segoe UI", 24.4, Bold: true, Underline: true, Foreground: Colors.Green.WithAlpha(.7)),
                new("\ntext", "Segoe UI", 32, Italic: true, Strikethrough: true, Foreground: Colors.Purple)], TextAlignment.Center),
            Number = 27, NumberFormat = NumberFormat.Alpha,
            Points = [new(10, 20), new(40, 25), new(60, 30)], Pressures = [.2, .5, .9],
            SourceImage = image, SourceImageBounds = new Rect(3, 5, 320, 240), BakedBlurNSImage = image,
            OutlineGlowImage = image, OutlineGlowRect = new Rect(30, 12, 70, 80),
            TextImage = image, TextDrawRect = new Rect(7, 5, 160, 45), FontSize = 32,
            IsBold = true, IsItalic = true, GroupID = Guid.Parse("0c864c56-2a7b-46a3-8fff-6c4193c1dbe3"),
            IsUnderline = true, IsStrikethrough = true, Rotation = -.35, DimOpacity = .72,
            ControlPoint = new Point(40, 60), AnchorPoints = [new(5, 10), new(22, 35), new(90, 80)],
            IsRounded = true, RectCornerRadius = 11, LineStyle = LineStyle.Dotted,
            ArrowStyle = ArrowStyle.Sketchy, ArrowReversed = true, RectFillStyle = RectFillStyle.StrokeAndFill,
            StampImage = image, IsCaptureStamp = true, MeasureInPoints = true,
            MeasureCalibration = new MeasureCalibration(2.5, MeasureUnit.Inches), CensorMode = CensorMode.Erase,
            TextBgColor = Colors.AliceBlue, TextOutlineColor = Colors.White, TextGlyphStrokeColor = Colors.Black,
            TextAlignment = TextAlignment.Center, FontFamilyName = "Segoe UI", OutlineColor = Colors.Crimson,
            RandomSeed = 44, LoupeMagnification = 2.8, LoupeSourceRect = new Rect(50, 58, 40, 45), LoupeOutlineEnabled = true
        };
    }

    private static BitmapSource Pixel(Color color) => BitmapUtil.FromBgraPixels([color.B, color.G, color.R, color.A], 1, 1);

    private static byte[] Bytes(string json) => Encoding.UTF8.GetBytes(json);

    private static void EqualValue(string name, object? expected, object? actual)
    {
        switch (expected)
        {
            case BitmapSource bitmap:
                var result = Assert.IsAssignableFrom<BitmapSource>(actual);
                Assert.Equal(bitmap.PixelWidth, result.PixelWidth);
                Assert.Equal(bitmap.PixelHeight, result.PixelHeight);
                Assert.Equal(BitmapUtil.GetBgraPixels(bitmap, out _), BitmapUtil.GetBgraPixels(result, out _));
                break;
            case List<Point> points:
                Assert.Equal<Point>(points, Assert.IsType<List<Point>>(actual));
                break;
            case List<double> values:
                Assert.Equal<double>(values, Assert.IsType<List<double>>(actual));
                break;
            case AttributedText richText:
                var text = Assert.IsType<AttributedText>(actual);
                Assert.Equal(richText.Alignment, text.Alignment);
                Assert.Equal(richText.Text, text.Text);
                Assert.Equal<AttributedTextRun>(richText.Runs, text.Runs);
                break;
            default:
                Assert.True(Equals(expected, actual), $"{name}: expected {expected}, got {actual}");
                break;
        }
    }
}

internal static class ModelTestApartment
{
    internal static void Run(Action test)
    {
        System.Runtime.ExceptionServices.ExceptionDispatchInfo? failure = null;
        var thread = new Thread(() =>
        {
            try { test(); }
            catch (Exception exception) { failure = System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(exception); }
        });
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        thread.Join();
        failure?.Throw();
    }
}
