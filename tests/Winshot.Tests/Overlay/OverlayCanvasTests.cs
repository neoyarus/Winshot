namespace Winshot.Tests;

[Collection("Overlay")]
public class OverlayCanvasTests
{
    [Fact]
    public void CoordinatesRoundTripAndKeepTheZoomAnchorFixed() => OverlayTestScope.Run(() =>
    {
        var (view, _) = OverlayTestScope.Create();
        view.ApplySelection(new Rect(20, 40, 295, 210));
        Assert.Equal(view.Bounds, view.CaptureDrawRect);
        var anchor = new Point(100, 70);
        var point = new Point(190, 90);
        Assert.Equal(point, view.CanvasToView(point));

        view.ZoomAt(3, anchor);
        var zoomed = view.CanvasToView(point);
        Assert.Equal(anchor, view.ViewToCanvas(anchor));
        Assert.Equal(point, view.ViewToCanvas(zoomed));
        Assert.Equal((point - anchor) * 3, zoomed - anchor);
        view.ResetZoom();
        Assert.Equal(point, view.CanvasToView(point));
    });

    [Fact]
    public void RawCaptureCropsNativePixelsEvenWhenDisplayIsZoomed() => OverlayTestScope.Run(() =>
    {
        var (view, _) = OverlayTestScope.Create(scale: 1.5);
        view.ApplySelection(new Rect(208.2, 5.3333333, 60, 40));
        view.ZoomAt(2, new Point(220, 20));

        var image = Assert.IsAssignableFrom<BitmapSource>(view.CaptureSelectedRegionRaw());
        Assert.Equal(90, image.PixelWidth);
        Assert.Equal(60, image.PixelHeight);
        Assert.Equal(144, image.DpiX, 4);
        Assert.Equal(Colors.Lime, BitmapUtil.PixelAt(image, 44, 30));
        Assert.True(image.IsFrozen);
    });

    [Fact]
    public void CompositedImageUsesCaptureDrawRectAndIsCached() => OverlayTestScope.Run(() =>
    {
        var size = new Size(480, 340);
        var view = new InsetCapture();
        view.Measure(size);
        view.Arrange(new Rect(size));
        view.ScreenshotImage = OverlayTestScope.Quadrants(view.CaptureDrawRect.Size, 2);
        view.ApplySelection(view.CaptureDrawRect);

        var image = Assert.IsAssignableFrom<BitmapSource>(view.CompositedImage());
        Assert.Equal(240, image.PixelWidth);
        Assert.Equal(140, image.PixelHeight);
        Assert.Same(image, view.CompositedImage());
        Assert.Equal(Colors.Red, BitmapUtil.PixelAt(image, 10, 10));
        Assert.Equal(Colors.Yellow, BitmapUtil.PixelAt(image, 229, 129));
    });

    [Fact]
    public void DragConstraintsKeepTheFixedCorner() =>
        Assert.Equal(new Rect(40, 20, 40, 40),
            OverlayView.RectFromDrag(new Point(80, 60), new Point(20, 20), square: true));

    [Theory]
    [InlineData(10, 20, OverlayView.ResizeHandle.TopLeft)]
    [InlineData(110, 20, OverlayView.ResizeHandle.TopRight)]
    [InlineData(10, 90, OverlayView.ResizeHandle.BottomLeft)]
    [InlineData(110, 90, OverlayView.ResizeHandle.BottomRight)]
    [InlineData(60, 18, OverlayView.ResizeHandle.Top)]
    [InlineData(60, 92, OverlayView.ResizeHandle.Bottom)]
    [InlineData(7, 55, OverlayView.ResizeHandle.Left)]
    [InlineData(113, 55, OverlayView.ResizeHandle.Right)]
    [InlineData(60, 55, OverlayView.ResizeHandle.None)]
    public void HitTestMatchesTheRenderedHandles(double x, double y, OverlayView.ResizeHandle expected) =>
        Assert.Equal(expected, OverlayView.HitTestHandle(new Point(x, y), new Rect(10, 20, 100, 70)));

    [Fact]
    public void ResizingMaintainsTheOppositeEdgeAndMinimumSize()
    {
        var original = new Rect(10, 20, 100, 70);
        var shrunk = OverlayView.ResizeRect(original, OverlayView.ResizeHandle.Left, new Point(150, 55));
        Assert.Equal(110, shrunk.Right);
        Assert.Equal(10, shrunk.Width);
        var locked = OverlayView.ResizeRect(original, OverlayView.ResizeHandle.BottomRight, new Point(150, 109), aspect: 2);
        Assert.Equal(original.TopLeft, locked.TopLeft);
        Assert.Equal(2, locked.Width / locked.Height);
    }

    [Fact]
    public void UndoAndRedoRestoreOneGroupAndItsSavedIdentity() => OverlayTestScope.Run(() =>
    {
        var (view, _) = OverlayTestScope.Create();
        var original = MakeAnnotation();
        var group = Guid.NewGuid();
        var a = MakeAnnotation(); a.GroupID = group;
        var b = MakeAnnotation(); b.GroupID = group;
        view.CommitAnnotation(original);
        var initial = view.UndoStateIdentity;
        view.CommitAnnotation(a);
        view.CommitAnnotation(b);
        var saved = view.UndoStateIdentity;

        view.Undo();
        Assert.Same(original, Assert.Single(view.Annotations));
        Assert.Equal(initial, view.UndoStateIdentity);
        view.Redo();
        Assert.Equal(new[] { original, a, b }, view.Annotations);
        Assert.Equal(saved, view.UndoStateIdentity);

        view.Undo();
        view.CommitAnnotation(MakeAnnotation());
        view.CommitAnnotation(MakeAnnotation());
        Assert.NotEqual(saved, view.UndoStateIdentity);
        Assert.Empty(view.RedoStack);
    });

    [Fact]
    public void UndoOfDeletedAnnotationClampsAStaleIndex() => OverlayTestScope.Run(() =>
    {
        var (view, _) = OverlayTestScope.Create();
        var item = MakeAnnotation();
        view.UndoStack.Add(new UndoEntry.Deleted(item, 40));
        view.Undo();
        Assert.Same(item, Assert.Single(view.Annotations));
        view.Redo();
        Assert.Empty(view.Annotations);
    });

    [Fact]
    public void PropertyUndoRestoresStyleAndRedoRestoresTheNewStyle() => OverlayTestScope.Run(() =>
    {
        var (view, _) = OverlayTestScope.Create();
        var item = MakeAnnotation();
        view.CommitAnnotation(item);
        view.PushPropertyChangeUndo(item, item.Clone());
        item.Color = Colors.Blue;
        var final = view.UndoStateIdentity;

        view.Undo();
        Assert.Equal(Colors.Red, item.Color);
        view.Redo();
        Assert.Equal(Colors.Blue, item.Color);
        Assert.Equal(final, view.UndoStateIdentity);
    });

    [Fact]
    public void UndoKeepsNumberCountInSync() => OverlayTestScope.Run(() =>
    {
        var (view, _) = OverlayTestScope.Create();
        var number = new Annotation(AnnotationTool.Number, new Point(20, 20), new Point(20, 20), Colors.Red, 3) { Number = 5 };
        view.CommitAnnotation(number);
        Assert.Equal(1, view.NumberCounter);
        Assert.Equal(6, view.NextNumberValue);
        view.Undo();
        Assert.Equal(0, view.NumberCounter);
        Assert.Equal(view.NumberStartAt, view.NextNumberValue);
        view.Redo();
        Assert.Equal(1, view.NumberCounter);
    });

    [Fact]
    public void UndoAndRedoRestoreImageAndSelectionGeometry() => OverlayTestScope.Run(() =>
    {
        var view = new EditingCapture();
        var size = new Size(400, 300);
        view.Measure(size);
        view.Arrange(new Rect(size));
        var before = OverlayTestScope.Quadrants(new Size(230, 140), 1);
        var after = OverlayTestScope.Quadrants(new Size(115, 70), 1);
        view.ApplySelection(new Rect(0, 0, 230, 140));
        view.ScreenshotImage = before;
        view.ScreenshotImage = after;
        view.ApplySelection(new Rect(0, 0, 115, 70));
        view.UndoStack.Add(new UndoEntry.ImageTransform(before, null, []));

        view.Undo();
        Assert.Same(before, view.ScreenshotImage);
        Assert.Equal(new Rect(0, 0, 230, 140), view.SelectionRect);
        view.Redo();
        Assert.Same(after, view.ScreenshotImage);
        Assert.Equal(new Rect(0, 0, 115, 70), view.SelectionRect);
    });

    private static Annotation MakeAnnotation() =>
        new(AnnotationTool.Rectangle, new Point(20, 20), new Point(70, 60), Colors.Red, 3);

    private sealed class InsetCapture : OverlayView
    {
        public override Rect CaptureDrawRect => new(30, 40, 120, 70);
    }

    private sealed class EditingCapture : OverlayView
    {
        public override bool IsEditorMode => true;
    }
}
