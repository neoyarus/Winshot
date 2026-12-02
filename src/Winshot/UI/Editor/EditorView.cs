using System.Windows.Controls;

namespace Winshot;

public class EditorView : OverlayView
{
    internal CenteringClipView? ClipView { get; set; }
    private bool sizeLabelUpdatePending;
    public override bool IsEditorMode => true;
    public override bool IsInsideScrollView => true;
    public override Rect CaptureDrawRect => SelectionRect;
    public bool DrewFromCompositeCache { get; private set; }
    public override bool ShouldClipSelectionImage() => false;
    public override bool ShouldDrawSelectionBorder() => false;
    public override bool ShouldShowResolutionBox() => false;
    public override bool ShouldAllowSelectionResize() => false;
    public override bool ShouldAllowNewSelection() => false;
    public override bool ShouldAllowDetach() => false;

    public EditorView()
    {
        Focusable = true;
        RenderOptions.SetBitmapScalingMode(this, BitmapScalingMode.HighQuality);
    }

    public override void LayoutEditorDocument(Size imageSize)
    {
        base.LayoutEditorDocument(imageSize);
        if (sizeLabelUpdatePending) return;
        sizeLabelUpdatePending = true;
        Dispatcher.BeginInvoke(DispatcherPriority.Render, () =>
        {
            sizeLabelUpdatePending = false;
            if (ScreenshotImage is not { } image || ChromeParentView is not Panel parent) return;
            foreach (var child in parent.Children.OfType<EditorTopBarView>())
                child.UpdateSizeLabel(image.PixelWidth, image.PixelHeight);
        });
    }

    // The viewport shifts the whole visual, including the overlay's drawing and text layers.
    // Editor coordinates still start at the image (0, 0), like the AppKit document.
    protected override void OnRender(DrawingContext context)
    {
        double margin = EditorDocumentMargin;
        context.DrawRectangle(Brushes.Transparent, null, new Rect(-margin, -margin, ActualWidth, ActualHeight));
        base.OnRender(context);
    }

    public override void DrawEditorBackground(DrawingContext context)
    {
        DrewFromCompositeCache = false;
        if (BeautifyEnabled) return;
        var image = IsActivelyDrawing ? null : CachedCompositedImage;
        DrewFromCompositeCache = image != null;
        image ??= ScreenshotImage;
        if (image != null && !SelectionRect.IsEmpty) context.DrawImage(image, SelectionRect);
    }

    public override void EditorZoom(double factor, Point cursorInWindow, bool animated = false) =>
        ClipView?.ZoomAtDocumentPoint(factor, cursorInWindow);

    public override void ResetZoom()
    {
        base.ResetZoom();
        ClipView?.SetMagnification(1);
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        base.OnMouseMove(e);
        var canvasPoint = e.GetPosition(this);
        if (!SelectionRect.Contains(canvasPoint) && !PointHitsAnnotationInteraction(canvasPoint))
            Cursor = Cursors.Arrow;
    }
}

