using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace Winshot.Tests.Studio;

public sealed class VideoSceneRendererTests
{
    [Fact]
    public void RoundedRecordingAndSolidCensorProbeTopLeftPixels()
    {
        var project = new VideoProject(5, VideoLook.RecordingDefault);
        project.Look.Frame.Padding = 0.2;
        project.Look.Frame.CornerRadius = 64;
        project.Look.Frame.Shadow = 0;
        project.Look.Frame.Background.Kind = VideoBackgroundKind.Color;
        project.Look.Frame.Background.Color = new VideoRGBA(0.8, 0.2, 0.2);
        var layout = VideoSceneGeometry.Layout(new Size(160, 100), project.Crop, project.Look.Frame)!;
        var scene = Scene(project, layout);
        using var renderer = new VideoSceneRenderer(scene);
        var source = Solid(160, 100, Colors.Lime);
        var censor = new VideoCensorSnapshot(new VideoCensorSegment(0, 1, new Rect(0.1, 0.1, 0.45, 0.4), VideoCensorStyle.Solid));
        var result = renderer.Render(source, 1, [censor], []);
        Assert.Equal(Color.FromRgb(204, 51, 51), Pixel(result, 4, 4));
        var video = layout.VideoRect;
        Assert.True(Pixel(result, (int)video.Left, (int)video.Top).R > 80);
        Assert.Equal(Colors.Black, Pixel(result, (int)video.Left + 30, (int)video.Top + 30));
        Assert.Equal(Colors.Lime, Pixel(result, (int)video.Right - 20, (int)video.Bottom - 20));
        Assert.Equal(Colors.Lime, Pixel(renderer.Render(source, 1.01, [censor], []),
            (int)video.Left + 30, (int)video.Top + 30));
    }

    [Fact]
    public void MotionBlurDoesNotDimTheBackgroundOrCreateBlackEdges()
    {
        var project = new VideoProject(5, new VideoLook());
        project.Look.Zoom.MotionBlur = 1;
        project.Zooms.Add(new(0, 4, 2.5, new Point(0.1, 0.2), 1, 1));
        var layout = VideoSceneGeometry.Layout(new Size(320, 180), project.Crop, project.Look.Frame)!;
        using var renderer = new VideoSceneRenderer(Scene(project, layout));
        var source = Solid(320, 180, Color.FromRgb(210, 150, 90));
        var frame = renderer.Render(source, 0.5, [], []);
        foreach (var (x, y) in new[] { (0, 0), (319, 179), (140, 80) })
        {
            Color pixel = Pixel(frame, x, y);
            Assert.InRange(pixel.R, 207, 213);
            Assert.InRange(pixel.G, 146, 154);
            Assert.InRange(pixel.B, 86, 94);
        }
    }

    [Fact]
    public void CursorHotspotAndKeystrokesRenderWithEditableOverlayFlags()
    {
        var project = new VideoProject(5, new VideoLook());
        project.Look.Cursor.Smoothing = 0;
        project.Look.Cursor.Appearance = VideoCursorAppearance.Dot;
        project.Look.Cursor.ClickEffect = VideoClickEffect.None;
        project.Look.Keystrokes.Position = VideoOverlayPosition.TopRight;
        project.Look.Keystrokes.Size = 2;
        var layout = VideoSceneGeometry.Layout(new Size(640, 360), project.Crop, project.Look.Frame)!;
        var header = new CursorTelemetry.Header(new Size(320, 180), new Size(640, 360), 30, true, true);
        var recording = new CursorRecording(header, [
            new CursorTelemetry.Event.Start(15),
            new CursorTelemetry.Event.Move(15, 0.25f, 0.25f),
            new CursorTelemetry.Event.Key(15, true, 3, KeystrokeTimeline.ControlMask, "Q")
        ]);
        using var withOverlays = new VideoSceneRenderer(Scene(project, layout, recording));
        using var without = new VideoSceneRenderer(Scene(project, layout));
        var baseColor = Color.FromRgb(110, 155, 220);
        var content = Solid(640, 360, baseColor);
        var frame = withOverlays.Render(content, 0.25, [], []);
        Assert.True(Pixel(frame, 160, 90).R < 50);
        Assert.NotEqual(baseColor, Pixel(frame, 600, 34));
        Assert.Equal(baseColor, Pixel(without.Render(content, 0.25, [], []), 160, 90));
    }

    private static VideoSceneSnapshot Scene(VideoProject project, VideoSceneLayout layout, CursorRecording? recording = null) =>
        VideoSceneBuilder.Snapshot(project, layout, recording, recording is null ? null : CursorMotion.BuildTrack(recording, 0),
            VideoSceneBuilder.MakeAssets(recording), new VideoSceneArtCache(), null, recording is not null, recording is not null,
            false, null);

    private static BitmapSource Solid(int width, int height, Color color)
    {
        byte[] pixels = new byte[width * height * 4];
        for (int i = 0; i < pixels.Length; i += 4)
        {
            pixels[i] = color.B;
            pixels[i + 1] = color.G;
            pixels[i + 2] = color.R;
            pixels[i + 3] = 255;
        }
        var bitmap = BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgr32, null, pixels, width * 4);
        bitmap.Freeze();
        return bitmap;
    }

    private static Color Pixel(BitmapSource bitmap, int x, int y)
    {
        byte[] bytes = new byte[4];
        bitmap.CopyPixels(new Int32Rect(x, y, 1, 1), bytes, 4, 0);
        return Color.FromRgb(bytes[2], bytes[1], bytes[0]);
    }
}
