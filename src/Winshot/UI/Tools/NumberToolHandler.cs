namespace Winshot;

public sealed class NumberToolHandler : AnnotationToolHandler
{
    public AnnotationTool Tool => AnnotationTool.Number;

    public Annotation Start(Point point, AnnotationCanvas canvas) =>
        new(Tool, point, point, canvas.OpacityAppliedColor(Tool), canvas.CurrentNumberSize)
        {
            Number = canvas.NextNumberValue,
            NumberFormat = canvas.CurrentNumberFormat
        };

    public void Update(Point point, bool shiftHeld, AnnotationCanvas canvas)
    {
        if (canvas.ActiveAnnotation is not { } annotation)
            return;
        if (shiftHeld)
            AnnotationToolHandlerExtensions.ClearGuides(canvas);
        else
            point = canvas.SnapPoint(point, annotation);
        annotation.EndPoint = point;
    }

    public void Finish(AnnotationCanvas canvas)
    {
        if (canvas.ActiveAnnotation is { } annotation)
            AnnotationToolHandlerExtensions.Commit(annotation, canvas);
    }
}
