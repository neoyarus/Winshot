namespace Winshot;

public sealed class ArrowToolHandler : ModelDragToolHandler
{
    public override AnnotationTool Tool => AnnotationTool.Arrow;

    public override Annotation Start(Point point, AnnotationCanvas canvas)
    {
        var annotation = base.Start(point, canvas);
        annotation.LineStyle = canvas.CurrentLineStyle;
        annotation.ArrowStyle = canvas.CurrentArrowStyle;
        annotation.ArrowReversed = canvas.ArrowReversed;
        return annotation;
    }
}
