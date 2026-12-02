namespace Winshot;

public sealed class PixelateToolHandler : ModelDragToolHandler
{
    public override AnnotationTool Tool => AnnotationTool.Pixelate;
    protected override bool SnapToSquare => true;

    public override Annotation Start(Point point, AnnotationCanvas canvas)
    {
        var annotation = base.Start(point, canvas);
        var mode = (CensorMode)Defaults.Integer("censorMode");
        annotation.CensorMode = Enum.IsDefined(mode) ? mode : CensorMode.Pixelate;
        if (annotation.CensorMode != CensorMode.Solid)
        {
            annotation.SourceImage = canvas.ScreenshotImage;
            annotation.SourceImageBounds = canvas.CaptureDrawRect;
        }
        return annotation;
    }

    protected override void Commit(Annotation annotation, AnnotationCanvas canvas)
    {
        if (!Defaults.Bool("censorTextOnly"))
        {
            base.Commit(annotation, canvas);
            return;
        }

        AnnotationToolHandlerExtensions.CancelDrag(canvas);
        if (canvas.ScreenshotImage is not { } screenshot)
            return;

        var weakCanvas = new WeakReference<AnnotationCanvas>(canvas);
        AutoRedactor.RedactAllText(screenshot, annotation.BoundingRect, canvas.CaptureDrawRect, Tool, canvas.CurrentColor,
            annotation.SourceImage, annotation.SourceImageBounds, annotations => MainThread.Async(() =>
            {
                if (annotations.Count == 0 || !weakCanvas.TryGetTarget(out var target) ||
                    !ReferenceEquals(target.ScreenshotImage, screenshot))
                    return;
                target.UndoStack.AddRange(annotations.Select(a => new UndoEntry.Added(a)));
                target.RedoStack.Clear();
                target.Annotations = [.. target.Annotations, .. annotations];
                target.SetNeedsDisplay();
            }));
    }
}
