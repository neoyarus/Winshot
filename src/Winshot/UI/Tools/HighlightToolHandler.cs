namespace Winshot;

public sealed class HighlightToolHandler : ModelDragToolHandler
{
    public const string DimOpacityKey = "highlightDimOpacity";
    public const string DashedBorderKey = "highlightBorderDashed";

    public override AnnotationTool Tool => AnnotationTool.Highlight;
    public override Cursor Cursor => Cursors.Cross;
    protected override bool SnapToSquare => true;

    public override Annotation Start(Point point, AnnotationCanvas canvas) =>
        new(Tool, point, point, Colors.Black, canvas.CurrentStrokeWidth)
        {
            DimOpacity = Math.Clamp(Defaults.Double(DimOpacityKey, .55), 0, 1),
            LineStyle = Defaults.Bool(DashedBorderKey, true) ? LineStyle.Dashed : LineStyle.Solid
        };

    protected override void Commit(Annotation annotation, AnnotationCanvas canvas) =>
        AnnotationToolHandlerExtensions.Commit(annotation, canvas, appendToCache: false);
}
