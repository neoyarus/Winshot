namespace Winshot;

/// <summary>
/// <c>Winshot.exe --selftest &lt;outDir&gt; readme</c>: renders the README's preview images from the real overlay and
/// Studio views. <c>scripts/make-readme-images.ps1</c> first puts browser screenshots in outDir. Each capture page
/// present becomes <c>preview-&lt;name&gt;.png</c>: Google's homepage (<c>google.png</c>, 2200 × 1240), Wikipedia's
/// "Print Screen" article (<c>wikipedia.png</c>, 2200 × 1400) and a joke blue screen (<c>bluescreen.png</c>,
/// 2260 × 1440). Winshot's website (<c>site.png</c>, 2400 × 1520) becomes <c>preview-studio.png</c>.
/// </summary>
public static class ReadmeImages
{
    private static readonly Size CanvasSize = new(1130, 720);
    private static readonly Rect Selection = new(95, 45, 850, 545);
    private static readonly Rect Window = new(135, 85, 770, 465);
    private static readonly Color Red = Rgb(0xf0524d), Green = Rgb(0x30d158), Yellow = Rgb(0xffd60a), LoupeGray = Rgb(0xd0d0d0);

    [SelfTestCheck("readme.images")]
    public static string Render(string outDir)
    {
        var site = Path.Combine(outDir, "site.png");
        if (!File.Exists(site))
            return "skipped: no browser screenshots (run scripts/make-readme-images.ps1)";
        List<string> rendered = [];
        (string Name, Func<BitmapSource, BitmapSource> Screen, Func<BitmapSource, Rect, List<Annotation>> Annotate)[] scenes =
        [
            ("google", page => InWindow(page, new Rect(330, 100, 1760, 1063)), GoogleAnnotations),
            ("wikipedia", page => InWindow(page, new Rect(0, 0, 2200, 1329)), WikipediaAnnotations),
            ("bluescreen", FullScreen, BlueScreenAnnotations),
        ];
        foreach (var (name, screen, annotate) in scenes)
        {
            var page = Path.Combine(outDir, name + ".png");
            if (!File.Exists(page)) continue;
            RenderCapture(screen(BitmapUtil.Load(page)), annotate, Path.Combine(outDir, $"preview-{name}.png"));
            rendered.Add($"preview-{name}.png");
        }
        VideoEditorWindowController.RenderReadmeStudio(BitmapUtil.Load(site), Path.Combine(outDir, "preview-studio.png"));
        rendered.Add("preview-studio.png");
        return string.Join(", ", rendered);
    }

    private static Color Rgb(uint hex) => Color.FromRgb((byte)(hex >> 16), (byte)(hex >> 8), (byte)hex);

    internal static void DrawWallpaper(DrawingContext dc, Rect bounds)
    {
        dc.DrawRectangle(new LinearGradientBrush
        {
            StartPoint = new Point(0, 0), EndPoint = new Point(1, .25),
            GradientStops = new GradientStopCollection
            {
                new(Rgb(0x4f7cff), 0), new(Rgb(0xf6b33f), .38), new(Rgb(0xf2846b), .62), new(Rgb(0xe760a6), .82), new(Rgb(0x9d4ef0), 1)
            }
        }, null, bounds);
        void Glow(uint hex, double x, double y, double radius)
        {
            var brush = new RadialGradientBrush(Rgb(hex), Rgb(hex).WithAlpha(0))
            {
                Center = new Point(x, y), GradientOrigin = new Point(x, y), RadiusX = radius, RadiusY = radius * bounds.Width / bounds.Height
            };
            dc.DrawRectangle(brush, null, bounds);
        }
        Glow(0x5be37a, .05, 1, .45);
        Glow(0xf3dd57, .5, 1.05, .35);
        Glow(0x4fd6d6, 0, .45, .3);
        Glow(0xa94df5, 1, 1, .35);
    }

    /// <summary>Draws a window showing <paramref name="crop"/> of a browser screenshot.</summary>
    internal static void DrawSiteWindow(DrawingContext dc, BitmapSource site, Rect window, Rect crop, double radius)
    {
        for (int i = 18; i >= 0; i -= 3)
            dc.DrawRoundedRectangle(Colors.Black.WithAlpha(.035).ToBrush(), null, window.InsetBy(-i, -i + 6), radius + i, radius + i);
        var clip = new RectangleGeometry(window, radius, radius);
        dc.PushClip(clip);
        dc.DrawImage(new CroppedBitmap(site, new Int32Rect((int)crop.X, (int)crop.Y, (int)crop.Width, (int)crop.Height)), window);
        dc.Pop();
        dc.DrawGeometry(null, new Pen(Colors.White.WithAlpha(.14).ToBrush(), 1), clip);
    }

    /// <summary>The captured screen: a browser window showing <paramref name="crop"/> (page pixels) on the wallpaper.</summary>
    private static BitmapSource InWindow(BitmapSource page, Rect crop) => BitmapUtil.Render(CanvasSize, 2, dc =>
    {
        DrawWallpaper(dc, new Rect(CanvasSize));
        DrawSiteWindow(dc, page, Window, crop, 12);
    });

    /// <summary>The captured screen: the page fills the whole screen.</summary>
    private static BitmapSource FullScreen(BitmapSource page) =>
        BitmapUtil.Render(CanvasSize, 2, dc => dc.DrawImage(page, new Rect(CanvasSize)));

    private static void RenderCapture(BitmapSource screenshot, Func<BitmapSource, Rect, List<Annotation>> annotate, string path)
    {
        var previousStore = Defaults.FilePath;
        var testStore = Path.Combine(Path.GetTempPath(), $"winshot-readme-{Guid.NewGuid():N}.json");
        Defaults.UseStore(testStore);
        try
        {
            var canvas = new Rect(CanvasSize);
            var overlay = new OverlayView { Width = CanvasSize.Width, Height = CanvasSize.Height };
            overlay.Measure(CanvasSize);
            overlay.Arrange(canvas);
            overlay.ScreenshotImage = screenshot;
            overlay.ApplySelection(Selection);
            overlay.CurrentColor = Red;
            overlay.CurrentTool = AnnotationTool.Stamp;
            overlay.SetAnnotations(annotate(screenshot, canvas));
            overlay.UpdateLayout();

            var bitmap = new RenderTargetBitmap((int)CanvasSize.Width * 2, (int)CanvasSize.Height * 2, 192, 192, PixelFormats.Pbgra32);
            bitmap.Render(overlay);
            SelfTest.SavePng(bitmap, path);
        }
        finally
        {
            Defaults.Flush();
            Defaults.UseStore(previousStore);
            File.Delete(testStore);
        }
    }

    // Annotation builders. Positions are in points on the 1130 × 720 screen.
    private static Annotation Make(AnnotationTool tool, Point a, Point b, Color color, double stroke = 4) => new(tool, a, b, color, stroke);

    private static Annotation Arrow(params Point[] points)
    {
        var arrow = Make(AnnotationTool.Arrow, points[0], points[^1], Red, 7);
        arrow.ArrowStyle = ArrowStyle.Thick;
        arrow.AnchorPoints = [.. points];
        return arrow;
    }

    private static Annotation Censor(AnnotationTool tool, Point from, Point to, BitmapSource screenshot, Rect canvas)
    {
        var censor = Make(tool, from, to, Colors.Black);
        if (tool == AnnotationTool.Blur) censor.CensorMode = CensorMode.Blur;
        censor.SourceImage = screenshot;
        censor.SourceImageBounds = canvas;
        censor.BakePixelate();
        return censor;
    }

    private static Annotation Number(int n, uint color, Point center, Point tip)
    {
        var number = Make(AnnotationTool.Number, center, tip, Rgb(color), 6);
        number.Number = n;
        return number;
    }

    private static Annotation Loupe(Rect circle, Rect source, BitmapSource screenshot, Rect canvas)
    {
        var loupe = Make(AnnotationTool.Loupe, circle.TopLeft, circle.BottomRight, LoupeGray, 4);
        loupe.SourceImage = screenshot;
        loupe.SourceImageBounds = canvas;
        loupe.LoupeSourceRect = source;
        loupe.LoupeOutlineEnabled = true;
        loupe.OutlineColor = LoupeGray;
        loupe.BakeLoupe();
        return loupe;
    }

    /// <summary>Handwritten text, its box sized to the text so no line is clipped.</summary>
    private static Annotation Handwriting(string value, Point at, double width, Color color)
    {
        var text = Make(AnnotationTool.Text, at, at, color);
        text.Rotation = -.09;
        text.FontSize = 25;
        text.AttributedText = new([new(value, FontFamily: "Segoe Print", FontSize: 25, Foreground: color)]);
        text.Text = text.AttributedText.Text;
        var height = OutlineTextRenderer.Format(text.AttributedText, width - 8, text.FontSize, color).Height + 8;
        text.EndPoint = at + new Vector(width, Math.Ceiling(height));
        text.TextDrawRect = new Rect(text.StartPoint, text.EndPoint);
        text.TextImage = OutlineTextRenderer.RenderImage(text.AttributedText, text.TextDrawRect.Size, 4, null, text.FontSize, color);
        return text;
    }

    private static Annotation Stamp(string emoji, Rect rect)
    {
        var stamp = Make(AnnotationTool.Stamp, rect.TopLeft, rect.BottomRight, Colors.Transparent);
        stamp.StampImage = StampEmojis.RenderEmoji(emoji);
        return stamp;
    }

    /// <summary>
    /// Google's homepage, like macshot's preview. The logo is at (353, 144)-(589, 223), the search box at
    /// (171, 248)-(773, 292) with AI Mode at (682, 256)-(765, 286), the buttons at (348, 319)-(595, 349) and Google's
    /// AI tools line, which google-homepage.js moves up to (330, 404)-(614, 418), with "do more with AI tools" at
    /// (429, 404)-(543, 418).
    /// </summary>
    private static List<Annotation> GoogleAnnotations(BitmapSource screenshot, Rect canvas) =>
    [
        Arrow(new(166, 110), new(242, 104), new(186, 228), new(342, 180)),
        Censor(AnnotationTool.Pixelate, new(349, 140), new(414, 210), screenshot, canvas),
        Censor(AnnotationTool.Blur, new(424, 398), new(548, 424), screenshot, canvas),
        Make(AnnotationTool.Ellipse, new(165, 252), new(219, 288), Red, 3),
        Make(AnnotationTool.Measure, new(546, 147), new(546, 205), Red, 2),
        Make(AnnotationTool.Measure, new(300, 248), new(300, 292), Green, 2),
        Make(AnnotationTool.Measure, new(471, 312), new(595, 312), Green, 2),
        Number(1, 0x5ed14f, new(800, 128), new(600, 196)),
        Number(2, 0x3b8cf6, new(212, 382), new(342, 334)),
        Number(3, 0xf0943d, new(790, 474), new(620, 412)),
        Loupe(new Rect(645, 193, 156, 156), new Rect(684, 232, 78, 78), screenshot, canvas),
        Handwriting("some\n text :)", new(262, 432), 150, Red),
        Stamp("🚀", new Rect(580, 334, 44, 44)),
        Stamp("🐛", new Rect(845, 490, 46, 46)),
    ];

    /// <summary>
    /// Wikipedia's "Print Screen" article in night mode. The title is at (180, 135)-(290, 154), the wordmark at
    /// (180, 95)-(264, 120), the hatnote's "Screen printing" link at (290, 218)-(366, 233), the lead's bold
    /// "Print Screen" at (152, 243)-(218, 255) and "PrtSc" at (314, 243)-(344, 254), the lead paragraph down to 320,
    /// the keyboard picture at (639, 249)-(885, 326) with its circled Print Screen key at (803, 266), the Ctrl and
    /// PrtSc keys in the text at (452, 404)-(474, 418) and (596, 404)-(626, 418), and ⎙ at (237, 446).
    /// </summary>
    private static List<Annotation> WikipediaAnnotations(BitmapSource screenshot, Rect canvas)
    {
        var marker = Make(AnnotationTool.Marker, new(159, 249), new(212, 249), MacColors.SystemYellow, 2.4);
        marker.Points = [new(159, 249), new(185, 249.5), new(212, 249)];
        return
        [
            // A zigzag through anchor points spaced well apart, so its corners read as deliberate.
            Arrow(new(572, 100), new(440, 96), new(548, 176), new(298, 146)),
            Censor(AnnotationTool.Pixelate, new(177, 90), new(215, 123), screenshot, canvas),
            Censor(AnnotationTool.Blur, new(287, 214), new(370, 237), screenshot, canvas),
            marker,
            Make(AnnotationTool.Ellipse, new(306, 236), new(352, 262), Red, 3),
            Make(AnnotationTool.Measure, new(632, 249), new(632, 326), Green, 2),
            Number(1, 0x5ed14f, new(540, 482), new(463, 420)),
            Number(2, 0x3b8cf6, new(700, 482), new(611, 420)),
            Number(3, 0xf0943d, new(400, 484), new(246, 448)),
            Loupe(new Rect(748, 211, 110, 110), new Rect(775.5, 238.5, 55, 55), screenshot, canvas),
            Handwriting("just add\n text :)", new(598, 100), 150, Red),
            Stamp("👉", new Rect(546, 320, 34, 34)),
            Stamp("👈", new Rect(580, 320, 34, 34)),
            Stamp("👀", new Rect(846, 460, 40, 40)),
        ];
    }

    /// <summary>
    /// The joke blue screen (scripts/readme-bluescreen.html), drawn full screen: ":(" at (200, 138)-(257, 249), the
    /// message at (198, 266)-(888, 329) with "restart." at (590, 266)-(686, 296), "20%" at (198, 355)-(242, 387),
    /// the QR code at (198, 427)-(300, 529), the stopcode URL at (675, 427)-(887, 448) and the stop code at
    /// (318, 480)-(558, 499).
    /// </summary>
    private static List<Annotation> BlueScreenAnnotations(BitmapSource screenshot, Rect canvas) =>
    [
        Arrow(new(108, 66), new(178, 60), new(122, 160), new(190, 196)),
        Censor(AnnotationTool.Pixelate, new(195, 352), new(246, 390), screenshot, canvas),
        Censor(AnnotationTool.Blur, new(671, 424), new(891, 451), screenshot, canvas),
        Make(AnnotationTool.Ellipse, new(582, 262), new(694, 300), Yellow, 3),
        Make(AnnotationTool.Measure, new(266, 140), new(266, 248), Green, 2),
        Number(1, 0x5ed14f, new(470, 165), new(276, 232)),
        Number(2, 0xf0943d, new(560, 372), new(350, 371)),
        Number(3, 0xff375f, new(690, 560), new(562, 492)),
        Loupe(new Rect(186, 416, 126, 126), new Rect(217.5, 447.5, 63, 63), screenshot, canvas),
        Handwriting("wasn't us :)", new(640, 72), 220, Yellow),
        Stamp("💀", new Rect(300, 128, 44, 44)),
        Stamp("🐛", new Rect(870, 530, 46, 46)),
    ];
}

public sealed partial class VideoEditorWindowController
{
    internal static void RenderReadmeStudio(BitmapSource site, string path)
    {
        const double width = 1680, height = 1080, duration = 16.43, scale = 1.25;
        var pixels = new Size(1556, 942);
        var folder = Directory.CreateTempSubdirectory("winshot-readme-studio-");
        var input = Path.Combine(folder.FullName, "Recording 2026-11-01 at 21-37-52.mp4");
        File.WriteAllBytes(input, [0]);
        using var source = VideoSourceSnapshot.Prepare(input, workspaceRoot: folder.FullName);
        var prepared = new PreparedVideoSource(source.Retain(), pixels, duration, 31_400_000, null, 1);
        var look = new VideoLook();
        look.Frame.Enabled = true;
        look.Frame.Background.GradientID = VideoGradientCatalog.IdForStyleIndex(8);
        look.Camera.FollowsRecording = true;
        var project = new VideoProject(duration, look);
        project.Zooms.Add(new VideoZoomSegment(10.77, 14.28, 1.8, new Point(.4, .5)));
        project.Cuts.Add(new VideoCutSegment(2.87, 3.87));
        project.Texts.Add(new VideoTextSegment(5.6, 8.6) { Text = L("Title") });

        var controller = new VideoEditorWindowController
        {
            EditorDocument = new VideoEditorDocument(prepared, project, null, input, null)
        };
        try
        {
            var root = controller.BuildInterface(StudioFixtureGradients);
            // Site pixels shown in the recording; the recording's aspect is 1556:942.
            var crop = new Rect(0, 0, 2400, 2400 * 942 / 1556.0);
            var frame = BitmapUtil.Render(pixels, 1, dc =>
            {
                var bounds = new Rect(pixels);
                dc.DrawRectangle(new LinearGradientBrush
                {
                    StartPoint = new Point(.07, .08), EndPoint = new Point(.93, .84),
                    GradientStops = new GradientStopCollection
                    {
                        new(StudioFixtureColor(0xff9d23), 0), new(StudioFixtureColor(0xecd44a), .31),
                        new(StudioFixtureColor(0x26d8e4), .59), new(StudioFixtureColor(0x7967d9), 1)
                    }
                }, null, bounds);
                var inner = VideoEditorStyle.Inset(bounds, 66, 66);
                var innerCrop = new Rect(crop.X, crop.Y, crop.Width, crop.Width * inner.Height / inner.Width);
                ReadmeImages.DrawSiteWindow(dc, site, inner, innerCrop, 14);
            });
            var thumbnail = BitmapUtil.Render(new Size(246, 149), 1, dc =>
                dc.DrawImage(new CroppedBitmap(site, new Int32Rect((int)crop.X, (int)crop.Y, (int)crop.Width, (int)crop.Height)),
                    new Rect(0, 0, 246, 149)));
            controller.Stage.SetFrame(frame);
            controller.TimelineView.SetThumbnails(Enumerable.Range(0, 24).Select(i => (i * duration / 23, thumbnail)));
            controller.TimelineView.SetWaveform(Enumerable.Range(0, 2400)
                .Select(i => .1f + .4f * (float)Math.Pow(Math.Abs(Math.Sin(i * .047) * Math.Sin(i * .313)), 3)).ToArray());
            controller.TimeChanged(1.96);
            controller.Inspector.Show(VideoInspectorView.Section.Background);

            root.Measure(new Size(width, height));
            root.Arrange(new Rect(0, 0, width, height));
            root.UpdateLayout();
            var image = new RenderTargetBitmap((int)(width * scale), (int)(height * scale), 96 * scale, 96 * scale, PixelFormats.Pbgra32);
            image.Render(root);
            SelfTest.SavePng(image, path);
        }
        finally
        {
            controller.TearDown();
            source.Dispose();
            File.Delete(input);
            if (!folder.EnumerateFileSystemInfos().Any()) folder.Delete();
        }
    }
}
