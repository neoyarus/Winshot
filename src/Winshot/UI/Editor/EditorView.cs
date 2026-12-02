using System.Windows.Controls;

namespace Winshot;

public class EditorView : OverlayView
{
    internal CenteringClipView? ClipView { get; set; }
    private bool sizeLabelUpdatePending;
    private BitmapSource? encodedBackground;
    private byte[]? backgroundPng;

    internal sealed record EditSnapshot(CaptureEditState State, BitmapSource? Background);
    public override bool IsEditorMode => true;
    public override bool IsInsideScrollView => true;
    public override Rect CaptureDrawRect => SelectionRect;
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

    internal void RestoreEditState(CaptureEditState editState)
    {
        var state = editState with { };
        state.NormalizeValues();
        EffectsPreset = state.EffectsPreset;
        EffectsBrightness = state.EffectsBrightness;
        EffectsContrast = state.EffectsContrast;
        EffectsSaturation = state.EffectsSaturation;
        EffectsSharpness = state.EffectsSharpness;
        BeautifyEnabled = state.BeautifyEnabled;
        BeautifyMode = state.BeautifyMode;
        BeautifyStyleIndex = state.BeautifyStyleIndex;
        BeautifyPadding = state.BeautifyPadding;
        BeautifyCornerRadius = state.BeautifyCornerRadius;
        BeautifyShadowRadius = state.BeautifyShadowRadius;
        BeautifyBackgroundBlur = state.BeautifyBackgroundBlur;
        BeautifyBackgroundEnabled = state.BeautifyBackgroundEnabled;
        SelectionIsWindowSnap = state.BeautifyIsWindowSnap;
        MeasureCalibration = state.MeasureCalibration;
        CustomBeautifyBackground = encodedBackground = state.CustomBeautifyBackground;
        backgroundPng = encodedBackground == null ? null : state.CustomBeautifyBackgroundPNG;
    }

    internal EditSnapshot SnapshotEditState() => new(
        CaptureEditState() with { CustomBeautifyBackgroundPNG = null },
        BeautifyStyleIndex == -1 ? CustomBeautifyBackground : null);

    internal CaptureEditState PersistentEditState(EditSnapshot snapshot)
    {
        if (snapshot.Background == null) return snapshot.State;
        if (!ReferenceEquals(snapshot.Background, encodedBackground))
        {
            backgroundPng = BitmapUtil.EncodePng(snapshot.Background);
            encodedBackground = snapshot.Background;
        }
        return snapshot.State with { CustomBeautifyBackgroundPNG = backgroundPng };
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

    protected override HitTestResult? HitTestCore(PointHitTestParameters hitTestParameters)
    {
        double margin = EditorDocumentMargin;
        var document = new Rect(-margin, -margin, ActualWidth, ActualHeight);
        return document.Contains(hitTestParameters.HitPoint)
            ? new PointHitTestResult(this, hitTestParameters.HitPoint)
            : null;
    }

    public override void DrawEditorBackground(DrawingContext context)
    {
        // OverlayView retains the committed annotations on a separate drawing layer.
        if (!BeautifyEnabled && ScreenshotImage is { } image && !SelectionRect.IsEmpty)
            context.DrawImage(image, SelectionRect);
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
