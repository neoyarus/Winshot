using System.Text;
using System.Windows;

namespace Winshot.Tests.Studio;

public class CameraPlacementTrackTests
{
    [Fact]
    public void CoordinatesNormalizeFromTopLeftAndSamplesSalvageDeduplicateAndInterpolate()
    {
        var sample = CameraPlacementTrack.Sample.Normalized(new Rect(350, 160, 100, 100),
            new Rect(100, 100, 600, 400), 0)!.Value;
        Assert.Equal(new CameraPlacementTrack.Sample(0, 0.5, 0.275, 0.25), sample);
        var track = CameraPlacementTrack.Decode(Encoding.UTF8.GetBytes("""
            [{"t":1,"x":0.25,"y":0.4,"s":0.12}, 7, {"t":1,"x":-3,"y":0.5,"s":0.2},
             {"t":1.2,"x":1.5,"y":0.7,"s":0.4}, {"t":3,"x":0.2,"y":0.9,"s":0.5}, {"t":-1}]
            """))!;
        Assert.Equal(3, track.Samples.Count);
        Assert.Equal(0, track.SampleAt(0)!.Value.CenterX);
        Assert.Equal(0.5, track.SampleAt(1.1)!.Value.CenterX, 8);
        Assert.Equal(0.3, track.SampleAt(1.1)!.Value.Size, 8);
        Assert.Equal(track.Samples[1], track.SampleAt(2));
        Assert.Equal(track.Samples[2], track.SampleAt(4));
        Assert.Equal(track.Samples, CameraPlacementTrack.Decode(track.Encoded())!.Samples);
    }

    [Fact]
    public void RecordedWebcamPlacementStaysCenteredWhileShrinkingUnderZoom()
    {
        var layout = VideoSceneGeometry.Layout(new Size(1600, 900), new Rect(0, 0, 1, 1), new())!;
        var track = new CameraPlacementTrack([new(0, 0.3, 0.4, 0.25)]);
        var style = new VideoCameraStyle { FollowsRecording = true };
        Rect first = VideoSceneRenderer.WebcamRect(style, track, layout, 1, 0);
        Rect zoomed = VideoSceneRenderer.WebcamRect(style, track, layout, 2, 0);
        Assert.Equal(0.65 * first.Width, zoomed.Width, 9);
        Assert.Equal(first.X + first.Width / 2, zoomed.X + zoomed.Width / 2, 9);
        Assert.Equal(first.Y + first.Height / 2, zoomed.Y + zoomed.Height / 2, 9);
        style.FollowsRecording = false;
        Assert.Equal(VideoSceneRenderer.WebcamRect(style, null, layout, 1, 0),
            VideoSceneRenderer.WebcamRect(style, track, layout, 1, 0));
    }

    [Fact]
    public void ConnectedCameraGlidesAcrossGapAndClampsFocusAcrossCanvas()
    {
        var layout = VideoSceneGeometry.Layout(new Size(1920, 1080), new Rect(0, 0, 1, 1), new())!;
        CameraPathBuilder.Zoom[] zooms = [new(1, 3, 2, new Point(0, 0), false, 0.5, 0.5),
            new(3.4, 6, 2.8, new Point(1, 1), false, 0.5, 0.5)];
        var disconnected = CameraPathBuilder.Build(zooms, layout, null, false);
        var connected = CameraPathBuilder.Build(zooms, layout, null, true);
        Assert.True(disconnected.State(3.2).IsIdentity);
        Assert.True(connected.State(3.2).Zoom > 2);
        Assert.Equal(2, connected.State(2).Zoom, 5);
        for (double time = 0; time < 7; time += 0.015)
        {
            var visible = connected.State(time).VisibleRect;
            Assert.InRange(visible.Left, -1e-7, 1);
            Assert.InRange(visible.Top, -1e-7, 1);
            Assert.InRange(visible.Right, 0, 1.0000001);
            Assert.InRange(visible.Bottom, 0, 1.0000001);
        }
        Assert.Equal(CameraState.Identity, connected.State(7));
    }

    [Fact]
    public void AutoZoomClustersClicksAndRejectsOccupiedOrOffscreenActivity()
    {
        var header = new CursorTelemetry.Header(new Size(200, 100), new Size(400, 200), 30, true, true);
        var recording = new CursorRecording(header, [
            new CursorTelemetry.Event.Start(0),
            new CursorTelemetry.Event.ButtonEvent(1, CursorTelemetry.Button.Left, true, 0.15f, 0.25f),
            new CursorTelemetry.Event.ButtonEvent(2, CursorTelemetry.Button.Left, true, 0.7f, 0.25f),
            new CursorTelemetry.Event.ButtonEvent(8, CursorTelemetry.Button.Left, true, -1, 0.4f),
            new CursorTelemetry.Event.ButtonEvent(12, CursorTelemetry.Button.Left, true, 0.5f, 0.6f)
        ]);
        var spans = AutoZoomPlanner.Suggestions(recording, null, (0, 15), 3, [(11, 14)]);
        var span = Assert.Single(spans);
        Assert.Equal(0.3, span.Start, 8);
        Assert.Equal(3.5, span.End, 8);
        Assert.InRange(span.Level, 1.25, 1.5);
    }
}
