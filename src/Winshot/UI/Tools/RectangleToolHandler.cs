namespace Winshot;

public sealed class RectangleToolHandler : ModelDragToolHandler
{
    public override AnnotationTool Tool => AnnotationTool.Rectangle;
    protected override bool SnapToSquare => true;

    public override Annotation Start(Point point, AnnotationCanvas canvas)
    {
        var annotation = base.Start(point, canvas);
        annotation.RectCornerRadius = canvas.CurrentRectCornerRadius;
        annotation.RectFillStyle = canvas.CurrentRectFillStyle;
        annotation.LineStyle = canvas.CurrentLineStyle;
        return annotation;
    }
}
