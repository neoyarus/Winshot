using System.Text;
using System.Text.Json;
using System.Windows;
using System.Windows.Media;
using Vortice.MediaFoundation;

namespace Winshot.Tests.Studio;

public class StudioModelTests
{
    [Fact]
    public void OldProjectsSalvageGoodSegmentsAndDefaultDamagedFields()
    {
        var project = VideoProject.Decode("""
            {
              "sourceDuration": 9, "trimStart": 8.99, "trimEnd": 9,
              "crop": [[0.91, 0.74], [0.09, 0.26]],
              "look": {
                "frame": {"enabled": true, "padding": 80, "background": {"gradientID": "mesh-4"}},
                "cursor": {"appearance": "unknown", "size": 0, "show": false},
                "camera": {"size": 0.32}
              },
              "zooms": [false, {"startTime": 2, "endTime": 10, "center": ["broken", 0.2]}, null],
              "texts": [{"startTime": 1, "endTime": 2, "fontSize": "NaN", "text": "Text"}],
              "cuts": [{"startTime": 4, "endTime": 4}, {"startTime": 6, "endTime": 7}],
              "freezes": [{"atTime": 4, "holdDuration": -1}, {"atTime": 9}],
              "unknown": {"value": true}
            }
            """u8)!;
        Assert.Equal(0, project.TrimStart);
        Assert.Equal(9, project.TrimEnd);
        Assert.Equal(new Point(0.91, 0.74), project.Crop.TopLeft);
        Assert.Equal(0.09, project.Crop.Width, 9);
        Assert.Equal(0.26, project.Crop.Height, 9);
        Assert.Equal(0.35, project.Look.Frame.Padding);
        Assert.Equal("mesh-4", project.Look.Frame.Background.GradientID);
        Assert.Equal(VideoCursorAppearance.System, project.Look.Cursor.Appearance);
        Assert.Equal(0.5, project.Look.Cursor.Size);
        Assert.False(project.Look.Cursor.Show);
        Assert.False(project.Look.Camera.FollowsRecording);
        var zoom = Assert.Single(project.Zooms);
        Assert.Equal(9, zoom.EndTime);
        Assert.Equal(new Point(0.5, 0.5), zoom.Center);
        var text = Assert.Single(project.Texts);
        Assert.Equal(48, text.FontSize);
        Assert.Equal("System", text.FontFamily);
        Assert.False(text.Bold);
        Assert.Equal(VideoTextSegment.BackgroundStyle.None, text.BgStyle);
        Assert.Single(project.Cuts);
        Assert.Equal(0.1, Assert.Single(project.Freezes).HoldDuration);
        Assert.Null(VideoProject.Decode("""{"sourceDuration": -1}"""u8));
        Assert.Null(VideoProject.Decode("""[]"""u8));
    }

    [Fact]
    public void ProjectRoundTripKeepsEverySegmentAndSnapshotIsIndependent()
    {
        var project = new VideoProject(10, VideoLook.RecordingDefault)
        {
            TrimStart = 0.25, TrimEnd = 9.75, Muted = true, Crop = new Rect(0.2, 0.1, 0.6, 0.8)
        };
        project.Look.Cursor.ClickColor = new VideoRGBA(0.3, 0.4, 0.5, 0.65);
        project.Look.Frame.Background.GradientID = "mesh-5";
        project.Look.Camera.FollowsRecording = true;
        project.Zooms.Add(new(1, 3, center: new Point(0.3, 0.6), followsCursor: true, isAutomatic: true));
        project.Texts.Add(new(2, 5, text: "hello", outlineEnabled: true, fontFamily: "Consolas"));
        project.Censors.Add(new(3, 4, style: VideoCensorStyle.Pixelate, fadeIn: 0.1));
        project.Cuts.Add(new(5, 6));
        project.Speeds.Add(new(6, 7, 2));
        project.Freezes.Add(new(8, 0.5));
        project.Captions.Add(new(8, 9, "caption"));
        byte[] data = project.Encoded();
        var copy = project.Copy()!;
        Assert.Equal(data, copy.Encoded());
        using var json = JsonDocument.Parse(data);
        Assert.Equal(JsonValueKind.Array, json.RootElement.GetProperty("crop")[0].ValueKind);
        Assert.Equal("mesh-5", json.RootElement.GetProperty("look").GetProperty("frame").GetProperty("background")
            .GetProperty("gradientID").GetString());
        project.Texts[0].Text = "changed";
        project.Zooms[0].EndTime = 7;
        project.Look.Frame.Background.GradientID = "linear-1";
        Assert.Equal("hello", copy.Texts[0].Text);
        Assert.Equal(3, copy.Zooms[0].EndTime);
        Assert.Equal("mesh-5", copy.Look.Frame.Background.GradientID);
        Assert.False(new VideoProject(9, new VideoLook()).HasEdits);
    }

    [Theory]
    [InlineData(0, 10, 2, 4, 8, 2)]
    [InlineData(1, 8, -2, 3, 5, 1)]
    [InlineData(0, 10, 4, 4, 10, 1)]
    [InlineData(0, 10, 0, 10, 0, 0)]
    [InlineData(10, 0, 0, 1, 0, 0)]
    public void CutsKeepTheComplement(double start, double end, double cutStart, double cutEnd, double duration, int count)
    {
        var kept = VideoCuts.KeptRanges(start, end, [new(cutStart, cutEnd), new(cutStart, cutEnd)]);
        Assert.Equal(count, kept.Count);
        Assert.Equal(duration, VideoCuts.TotalDuration(kept), 8);
        var map = VideoCuts.TimeMap(kept);
        Assert.All(map.Zip(map.Skip(1)), pair => Assert.Equal(pair.First.CompEnd, pair.Second.CompStart));
    }

    [Fact]
    public void TouchingCutsMergeAndLaterSpeedResumesEarlierSpeed()
    {
        var kept = VideoCuts.KeptRanges(0, 10, [new(8, 9), new(7, 8), new(8.1, 8.5)]);
        Assert.Equal(new (double, double)[] { (0, 7), (9, 10) }, kept);
        var pieces = VideoSpeeds.Pieces(kept, [new(1, 6, 2), new(2, 4, 0.5)],
            [new(0, 0.25), new(5, 1), new(8, 10), new(10, 5)]);
        Assert.Equal(new[] { 0d, 1, 2, 0.5, 2, 0, 2, 1, 1 }, pieces.Select(p => p.Factor));
        Assert.Equal(8, pieces.Sum(p => p.SourceDuration));
        Assert.Equal(9.75, VideoSpeeds.TotalCompositionDuration(pieces), 8);
        Assert.Empty(VideoSpeeds.Pieces([(2, 2)], []));
        Assert.Single(VideoSpeeds.Pieces([(2, 2.0001)], []));
    }

    [Fact]
    public void CutAndFreezeBoundariesAndInvalidTimesMapBothWays()
    {
        var map = new VideoTimelineMapping([new(0, 2, 0, 1), new(2, 3, 2, 0), new(3, 4, 2, 2), new(4, 5, 7, 1)]);
        Assert.Equal(2, map.SourceTime(2.5));
        Assert.Equal(3, map.SourceTime(3.5));
        Assert.Equal(7, map.SourceTime(4));
        Assert.Equal(8, map.SourceTime(50));
        Assert.Equal(0, map.SourceTime(double.NaN));
        Assert.Equal(2, map.CompositionTime(2));
        Assert.Equal(3.5, map.CompositionTime(3));
        Assert.Equal(4, map.CompositionTime(5));
        Assert.Equal(5, map.CompositionTime(99));
        Assert.Equal(2.5, new VideoTimelineMapping([]).SourceTime(2.5));
    }

    [Fact]
    public void SnapshotsKeepCensorEndpointsAndOriginalGeometry()
    {
        var censor = new VideoCensorSegment(2, 2.1, style: VideoCensorStyle.Solid);
        var snapshot = new VideoCensorSnapshot(censor);
        censor.Rect = new Rect(0, 0, 1, 1);
        censor.Style = VideoCensorStyle.Blur;
        censor.StartTime = 3;
        Assert.Equal(VideoCensorStyle.Solid, snapshot.Style);
        Assert.Equal(new Rect(0.35, 0.35, 0.3, 0.3), snapshot.Rect);
        Assert.Equal(1, snapshot.Opacity(2));
        Assert.Equal(1, snapshot.Opacity(2.1));
        Assert.Equal(0, snapshot.Opacity(2.10001));
        Assert.Equal(0, snapshot.Opacity(double.PositiveInfinity));
        Assert.Equal(0.499, VideoEffectTiming.EffectiveFade(3, 1), 9);
        Assert.Equal(0.5, VideoEffectTiming.Opacity(0.25, 0, 2, 0.5, 0), 9);
        Assert.Equal(0, VideoEffectTiming.Opacity(0, 0, double.NaN, 1, 1));
    }

    [Fact]
    public void LayoutUsesTopLeftAndFitsCropAndPaddedAspect()
    {
        var look = new VideoFrameStyle { Enabled = true, Padding = 0.1, Aspect = VideoAspectRatio.Square };
        var layout = VideoSceneGeometry.Layout(new Size(1920, 1080), new Rect(0.2, 0.15, 0.6, 0.7), look)!;
        Assert.Equal(layout.CanvasSize.Width, layout.CanvasSize.Height);
        Assert.Equal(layout.CanvasSize.Width / 2, layout.VideoRect.Left + layout.VideoRect.Width / 2, 8);
        Assert.Equal(layout.CanvasSize.Height / 2, layout.VideoRect.Top + layout.VideoRect.Height / 2, 8);
        var original = new Point(0.44, 0.61);
        var restored = layout.ContentNormalized(layout.SceneNormalized(original));
        Assert.Equal(original.X, restored.X, 8);
        Assert.Equal(original.Y, restored.Y, 8);
        var atLargeSize = VideoSceneGeometry.Layout(new Size(8192, 4096), new Rect(0, 0, 1, 1), new(), 0.5)!;
        Assert.Equal(2048, atLargeSize.CanvasSize.Width);
        Assert.Null(VideoSceneGeometry.Layout(new Size(1, 1080), new Rect(0, 0, 1, 1), new()));
    }

    [Fact]
    public void UprightBoundsNormalizeRotationAndMirroringAndZoomSharesOverlayTransform()
    {
        var source = new Size(640, 480);
        var orientation = new Matrix(0, -1, -1, 0, 100, -250);
        var layout = VideoRenderGeometry.Layout(source, orientation)!.Value;
        Assert.Equal(new Size(480, 640), layout.UprightSize);
        Assert.Equal(new Rect(0, 0, 480, 640), Rect.Transform(new Rect(source), layout.LayerTransform));
        Assert.Null(VideoRenderGeometry.Layout(source, new Matrix(1, 0, 0, 0, 0, 0)));
        var segment = new VideoZoomSegment(0, 4, 2, new Point(0.9, 0.05));
        var focus = VideoZoomSegment.ClampedCenter(segment.Center, 2);
        var rect = new Rect(focus.X - 0.25, focus.Y - 0.25, 0.5, 0.5);
        var dst = VideoRenderGeometry.OverlayRect(rect, source, source, 2, segment.Translation(2, source));
        Assert.Equal(new Rect(source), dst);
    }

    [Fact]
    public void OutputRatesUseSourceComparableBudgetsAndExplicitCadence()
    {
        var source = new VideoExportEncodingPlan.Source(new Size(1920, 1080), 250000, VideoFormatGuids.H264, 30, 1d / 30);
        var plan = VideoExportEncodingPlan.Make(source, 1, VideoQuality.Medium, 3, 3)!.Value;
        Assert.Equal(200000, plan.VideoBitrate);
        Assert.True(plan.SupportsSizeEstimate);
        Assert.True(plan.EstimatedBytes(8 * 3600, 2, 128000) > plan.EstimatedBytes(8 * 3600, 1, 128000));
        var sparse = VideoExportEncodingPlan.Make(source with { NominalFPS = 2, FrameDuration = 1001d / 30000 },
            0.5, VideoQuality.Medium, 3, 3)!.Value;
        Assert.Equal(30, sparse.Fps);
        Assert.False(sparse.SupportsSizeEstimate);
        Assert.Null(sparse.EstimatedBytes(3, 0, 0));
        Assert.True(sparse.VideoBitrate > plan.VideoBitrate);
        Assert.Null(VideoExportEncodingPlan.Make(source, double.NaN, VideoQuality.Low, 2, 1));
        Assert.Equal(1001d / 30000, VideoExportEncodingPlan.RepresentativeDuration(
            [0.002, 1001d / 30000, 1001d / 30000, 1001d / 30000, 0.6, 0.6, 0.6], 10), 10);
    }
}
