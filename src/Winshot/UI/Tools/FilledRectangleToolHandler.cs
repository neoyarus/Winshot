namespace Winshot;

public sealed class FilledRectangleToolHandler : ModelDragToolHandler
{
    public override AnnotationTool Tool => AnnotationTool.FilledRectangle;
    protected override bool SnapToSquare => true;
}
