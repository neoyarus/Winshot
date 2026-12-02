namespace Winshot;

public sealed class EllipseToolHandler : ModelDragToolHandler
{
    public override AnnotationTool Tool => AnnotationTool.Ellipse;
    protected override bool SnapToSquare => true;

    public override Annotation Start(Point point, AnnotationCanvas canvas)
    {
        var annotation = base.Start(point, canvas);
        annotation.RectFillStyle = canvas.CurrentRectFillStyle;
        annotation.LineStyle = canvas.CurrentLineStyle;
        return annotation;
    }
}
