namespace Winshot.Tests;

public sealed class VideoTimelineHitTests
{
    [Theory]
    [InlineData(16, 103, false, VideoTimelineView.Edge.Start)]
    [InlineData(26, 103, false, VideoTimelineView.Edge.Start)]
    [InlineData(32, 103, false, VideoTimelineView.Edge.Body)]
    [InlineData(124, 103, false, VideoTimelineView.Edge.End)]
    [InlineData(20, 103, true, VideoTimelineView.Edge.Body)]
    [InlineData(15, 103, false, null)]
    [InlineData(42, 99, false, null)]
    public void HitTargetsMatchTheVisibleItemAndResizeTolerance(double x, double y, bool pointItem, VideoTimelineView.Edge? expected)
    {
        var chip = new Rect(20, 100, 100, 26);
        Assert.Equal(expected, VideoTimelineView.HitEdge(chip, pointItem, new Point(x, y)));
    }

    [Fact]
    public void SnapUsesNearestBoundaryInsideSevenDips()
    {
        Assert.Equal(1.08, VideoTimelineView.Snap(1.10, 100, [1, 1.16, 1.08]));
        Assert.Equal(1.09, VideoTimelineView.Snap(1.09, 100, [1]));
    }

    [Fact]
    public void ExclusiveRangesStopAtNeighborsDuringResizeAndRejectOverlappingMoves()
    {
        (double Start, double End)[] neighbors = [(1, 3), (8, 10)];
        Assert.Equal((3d, 7d), VideoTimelineView.Resolve(2, 7, VideoTimelineView.Edge.Start, neighbors, (4, 7)));
        Assert.Equal((4d, 8d), VideoTimelineView.Resolve(4, 9, VideoTimelineView.Edge.End, neighbors, (4, 7)));
        Assert.Equal((4d, 7d), VideoTimelineView.Resolve(7, 10, VideoTimelineView.Edge.Body, neighbors, (4, 7)));
    }
}
