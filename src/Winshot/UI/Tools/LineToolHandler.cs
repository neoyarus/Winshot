namespace Winshot;

public sealed class LineToolHandler : ModelDragToolHandler
{
    public override AnnotationTool Tool => AnnotationTool.Line;

    public override Annotation Start(Point point, AnnotationCanvas canvas)
    {
        var annotation = base.Start(point, canvas);
        annotation.LineStyle = canvas.CurrentLineStyle;
        return annotation;
    }
}
