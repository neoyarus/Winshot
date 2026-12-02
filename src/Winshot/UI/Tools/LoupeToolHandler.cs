namespace Winshot;

public sealed class LoupeToolHandler : AnnotationToolHandler
{
    private Point anchorPoint;
    private bool didDrag;

    public AnnotationTool Tool => AnnotationTool.Loupe;

    public Annotation Start(Point point, AnnotationCanvas canvas)
    {
        anchorPoint = point;
        didDrag = false;
        double size = canvas.CurrentLoupeSize;
        var corner = new Vector(size / 2, size / 2);
        var annotation = new Annotation(Tool, point - corner, point + corner, canvas.CurrentColor, size)
        {
            LoupeMagnification = canvas.CurrentLoupeMagnification,
            OutlineColor = canvas.CurrentLoupeOutlineColor,
            LoupeOutlineEnabled = canvas.CurrentLoupeOutlineEnabled,
            SourceImage = canvas.ScreenshotImage,
            SourceImageBounds = canvas.CaptureDrawRect
        };
        annotation.BakeLoupe();
        return annotation;
    }

    public void Update(Point point, bool shiftHeld, AnnotationCanvas canvas)
    {
        if (canvas.ActiveAnnotation is not { } annotation)
            return;
        double size = canvas.CurrentLoupeSize;
        bool dragging = (point - anchorPoint).Length > 6;
        if (!dragging && !didDrag)
            return;

        // The image under the lens only changes when the gesture switches
        // between rooted and unrooted sampling, or when the lens size changes.
        bool reBake = didDrag != dragging || annotation.LoupeLensSquareRect.Width != size;
        didDrag = dragging;
        var corner = new Vector(size / 2, size / 2);
        Point center = dragging ? point : anchorPoint;
        annotation.StartPoint = center - corner;
        annotation.EndPoint = center + corner;
        if (dragging)
        {
            double sourceSize = size / Math.Max(1.1, canvas.CurrentLoupeMagnification);
            annotation.LoupeSourceRect = new Rect(anchorPoint - new Vector(sourceSize / 2, sourceSize / 2), new Size(sourceSize, sourceSize));
        }
        else
            annotation.LoupeSourceRect = null;

        if (reBake)
        {
            annotation.BakedBlurNSImage = null;
            annotation.BakeLoupe();
        }
    }

    public void Finish(AnnotationCanvas canvas)
    {
        if (canvas.ActiveAnnotation is not { } annotation)
            return;
        annotation.BakeLoupe();
        AnnotationToolHandlerExtensions.Commit(annotation, canvas);
    }
}
