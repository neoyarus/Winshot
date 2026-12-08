using System.Windows.Input;

namespace Winshot.Tests;

/// <summary>The pencil and marker cursor previews hide during a stroke and come back where it ended (as in macshot),
/// not where it began.</summary>
[Collection("Overlay")]
public class OverlayToolPreviewTests
{
    [Theory]
    [InlineData(AnnotationTool.Marker)]
    [InlineData(AnnotationTool.Pencil)]
    public void AfterAStrokeThePreviewIsWhereTheStrokeEnded(AnnotationTool tool) => OverlayTestScope.Run(() =>
    {
        var (view, _) = OverlayTestScope.Create();
        view.ApplySelection(new Rect(0, 0, 400, 300));
        view.CurrentTool = tool;
        view.SmartMarkerEnabled = false;
        var start = new Point(100, 100);
        view.UpdateToolPreview(view.CanvasToView(start));
        Assert.Equal(start, view.ToolPreviewPoint);

        view.StartAnnotation(start, ModifierKeys.None, clicks: 1);
        foreach (double x in new[] { 140.0, 180, 220 })
            view.UpdateAnnotation(new Point(x, 120), shift: false);
        Assert.Null(view.ToolPreviewPoint);
        view.FinishAnnotation();

        var stroke = Assert.Single(view.Annotations);
        var preview = Assert.NotNull(view.ToolPreviewPoint);
        Assert.Equal(stroke.Points![^1], preview);
        Assert.True((preview - new Point(220, 120)).Length < 2, $"The preview is at {preview}");
    });
}
