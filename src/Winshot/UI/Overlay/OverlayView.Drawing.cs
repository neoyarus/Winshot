using System.Windows.Controls;

namespace Winshot;

public partial class OverlayView
{
    private sealed class DrawingLayers : FrameworkElement
    {
        public DrawingVisual Screenshot { get; } = new();
        public DrawingVisual Mask { get; } = new();
        public DrawingVisual ZoomedScreenshot { get; } = new();
        public DrawingVisual Beautify { get; } = new();
        public DrawingVisual Chrome { get; } = new();
        public DrawingVisual Committed { get; } = new();
        public DrawingVisual Live { get; } = new();
        public DrawingVisual Status { get; } = new();
        private readonly VisualCollection layers;

        public DrawingLayers()
        {
            layers = new VisualCollection(this) { Screenshot, Mask, ZoomedScreenshot, Beautify, Chrome, Committed, Live, Status };
            IsHitTestVisible = false;
        }

        protected override int VisualChildrenCount => layers.Count;
        protected override Visual GetVisualChild(int index) => layers[index];
    }

    private readonly DrawingLayers visuals = new();
    private readonly MatrixTransform canvasTransform = new();
    private readonly RectangleGeometry annotationClip = new();
    private static readonly Brush DimBrush = Colors.Black.WithAlpha(.45).ToBrush();
    private static readonly Brush SnapBrush = MacColors.SystemBlue.WithAlpha(.08).ToBrush();
    private static readonly Pen SnapPen = MakePen(MacColors.SystemBlue.WithAlpha(.85), 2);
    private static readonly Pen GuidePen = MakePen(MacColors.SystemBlue.WithAlpha(.8), 1);
    private static readonly Pen LassoPen = MakePen(MacColors.SystemBlue.WithAlpha(.85), 1);
    private static readonly Brush LassoFill = MacColors.SystemBlue.WithAlpha(.10).ToBrush();
    private static readonly Pen WhitePen = MakePen(Colors.White.WithAlpha(.85), 1);
    private static readonly Brush ErrorBrush = ColorExtensions.RGBA(.8, .2, .2, .9).ToBrush();
    private Brush accentBrush = ToolbarLayout.AccentColor.ToBrush();
    private Pen accentPen = MakePen(ToolbarLayout.AccentColor, 2);
    private Pen annotationAccentPen = MakePen(ToolbarLayout.AccentColor, 1.5);
    private Color helperPrimaryColor;
    private Brush helperPillBrush = Brushes.Transparent;
    private FormattedText? selectingHint;
    private FormattedText[]? idleHint;
    private (SnapMode Mode, bool Light, double Scale) hintLayout;
    private string? overlayMessage;
    private bool overlayMessageIsError;
    private DispatcherTimer? overlayMessageTimer;

    private static Pen MakePen(Color color, double width)
    {
        var pen = new Pen(color.ToBrush(), width);
        pen.Freeze();
        return pen;
    }

    protected override void OnRender(DrawingContext drawingContext)
    {
        base.OnRender(drawingContext);
        if (IsEditorMode)
            DrawEditorBackground(drawingContext);
        DrawCommittedAnnotations();
        DrawLive();
    }

    private void DrawAllLayers()
    {
        DrawBackground();
        DrawChrome();
        DrawBeautifyPreview();
        DrawCommittedAnnotations();
        DrawLive();
        DrawStatus();
        UpdateAnnotationClip();
        DrawZoomedBackground();
    }

    private void DrawBackground()
    {
        using var dc = visuals.Screenshot.RenderOpen();
        if (!IsScrollCapturing && !UsesExternalScreenshotPreview && HasArea(CaptureDrawRect)
            && (IsEditorMode ? CachedEffectsScreenshot : ScreenshotImage) is { } bitmap)
            dc.DrawImage(bitmap, CaptureDrawRect);
    }

    private void UpdateAnnotationClip()
    {
        var clip = ShouldClipSelectionImage() ? SelectionRect : CaptureDrawRect;
        annotationClip.Rect = HasArea(clip) ? clip : new Rect();
    }

    private void DrawChrome()
    {
        bool visibleRemote = HasSelectionArea(RemoteSelectionRect);
        bool visibleSelection = State != SelectionState.Idle && HasSelectionArea(SelectionRect);
        using (var mask = visuals.Mask.RenderOpen())
        {
            if (!IsEditorMode && !IsScrollCapturing && ScreenshotImage != null
                && !Defaults.Bool("disableSelectionOutsideShadow") && HasArea(Bounds))
            {
                // These are axis-aligned cut-outs. Splitting the dim into
                // rectangles avoids rebuilding a combined geometry on each drag.
                var clearRect = visibleRemote ? RemoteSelectionRect : visibleSelection ? SelectionRect : Rect.Empty;
                clearRect.Intersect(Bounds);
                if (!HasArea(clearRect))
                {
                    mask.DrawRectangle(DimBrush, null, Bounds);
                }
                else
                {
                    DrawDim(0, 0, Bounds.Width, clearRect.Top);
                    DrawDim(0, clearRect.Bottom, Bounds.Width, Bounds.Bottom - clearRect.Bottom);
                    DrawDim(0, clearRect.Top, clearRect.Left, clearRect.Height);
                    DrawDim(clearRect.Right, clearRect.Top, Bounds.Right - clearRect.Right, clearRect.Height);
                }

                void DrawDim(double x, double y, double width, double height)
                {
                    if (width > 0 && height > 0)
                        mask.DrawRectangle(DimBrush, null, new Rect(x, y, width, height));
                }
            }
        }

        using var dc = visuals.Chrome.RenderOpen();
        if (IsScrollCapturing || IsEditorMode || !HasArea(Bounds))
            return;

        if (visibleRemote)
            DrawSelectionOutline(dc, RemoteSelectionRect, handles: true);
        if (visibleSelection && ShouldDrawSelectionBorder())
            DrawSelectionOutline(dc, SelectionRect, handles: State == SelectionState.Selected,
                border: cachedBeautifyPreview == null && CachedEffectsScreenshot == null);

        if (State == SelectionState.Idle && HoveredSnapRect is { } hover && HasArea(hover) && !visibleRemote)
        {
            dc.DrawRoundedRectangle(SnapBrush, null, hover, 4, 4);
            if (hover.Width > 1 && hover.Height > 1)
            {
                hover.Inflate(-.5, -.5);
                dc.DrawRoundedRectangle(null, SnapPen, hover, 4, 4);
            }
        }

        DrawInstructions(dc);
    }

    private void DrawSelectionOutline(DrawingContext dc, Rect rect, bool handles, bool border = true)
    {
        if (border)
            dc.DrawRectangle(null, accentPen, rect);
        if (!handles)
            return;
        foreach (var handle in Handles)
            dc.DrawEllipse(accentBrush, null, HandlePoint(handle, rect), HandleSize / 2, HandleSize / 2);
    }

    private void UpdateChromePalette()
    {
        accentBrush = ToolbarLayout.AccentColor.ToBrush();
        accentPen = MakePen(ToolbarLayout.AccentColor, 2);
        annotationAccentPen = MakePen(ToolbarLayout.AccentColor, 1.5);
        helperPrimaryColor = ToolbarLayout.UsesLightPalette ? ToolbarLayout.IconColor : Colors.White;
        helperPillBrush = (ToolbarLayout.UsesLightPalette
            ? ToolbarLayout.BgColor.WithAlpha(.92) : Colors.Black.WithAlpha(.65)).ToBrush();
        idleHint = null;
    }

    private void DrawInstructions(DrawingContext dc)
    {
        presetButton.Visibility = Visibility.Collapsed;
        if (Defaults.Bool("hideCaptureInstructions") || ScreenshotImage == null)
            return;

        double dpi = VisualTreeHelper.GetDpi(this).PixelsPerDip;
        if (State == SelectionState.Idle)
        {
            var mode = SnapModeSetting;
            var state = (mode, ToolbarLayout.UsesLightPalette, dpi);
            if (idleHint == null || hintLayout != state)
            {
                UpdateChromePalette();
                hintLayout = state;
                (string instruction, string name) = mode switch
                {
                    SnapMode.Window => (L("Click a window  ·  Drag for custom area  ·  F for full screen"), L("WINDOW")),
                    SnapMode.Element => (L("Click an element  ·  Drag for custom area  ·  F for full screen"), L("ELEMENT")),
                    _ => (L("Drag to select  ·  Click for full screen"), L("OFF"))
                };
                Color subtitle = helperPrimaryColor.WithAlpha(.7);
                idleHint =
                [
                    UIFonts.Text(instruction, 13, helperPrimaryColor, 500, pixelsPerDip: dpi),
                    UIFonts.Text(L("Snap mode: "), 12, subtitle, pixelsPerDip: dpi),
                    UIFonts.Text(name, 12, mode == SnapMode.Off ? MacColors.SystemOrange : MacColors.SystemGreen, 600, pixelsPerDip: dpi),
                    UIFonts.Text(L("  (Tab to switch)"), 12, subtitle, pixelsPerDip: dpi)
                ];
            }

            var text = idleHint!;
            double lineWidth = text[1].WidthIncludingTrailingWhitespace + text[2].Width + text[3].WidthIncludingTrailingWhitespace;
            bool showPreset = !AutoOCRMode && !AutoQuickSaveMode && !AutoScrollCaptureMode && !AutoConfirmMode && !AutoEnterRecordingMode;
            double width = Math.Max(text[0].Width, lineWidth) + 28;
            double height = text[0].Height + 6 + text[1].Height + 28 + (showPreset ? 38 : 0);
            var center = Center(Bounds);
            var frame = new Rect(center.X - width / 2, center.Y - height / 2, width, height);
            dc.DrawRoundedRectangle(helperPillBrush, null, frame, 8, 8);
            dc.DrawText(text[0], new Point(center.X - text[0].Width / 2, frame.Top + 14));
            double x = center.X - lineWidth / 2;
            double y = frame.Top + 14 + text[0].Height + 6;
            for (int i = 1; i < text.Length; i++)
            {
                dc.DrawText(text[i], new Point(x, y));
                x += text[i].WidthIncludingTrailingWhitespace;
            }
            if (showPreset)
            {
                Canvas.SetLeft(presetButton, center.X - 17);
                Canvas.SetTop(presetButton, frame.Bottom - 42);
                presetButton.Visibility = Visibility.Visible;
            }
        }
        else if (State == SelectionState.Selecting && HasSelectionArea(SelectionRect))
        {
            var label = AutoQuickSaveMode ? L("Hold Space to move. Release to finish")
                : L("Hold Space to move. Release to annotate and edit");
            if (selectingHint?.Text != label)
                selectingHint = UIFonts.Text(label, 12, helperPrimaryColor, 500, pixelsPerDip: dpi);
            double width = selectingHint.Width + 20;
            double height = selectingHint.Height + 10;
            double x = Math.Max(4, Math.Min(Center(SelectionRect).X - width / 2, Bounds.Right - width - 4));
            double y = SelectionRect.Bottom + 8;
            if (y + height > Bounds.Bottom - 4)
                y = SelectionRect.Top - height - 8;
            dc.DrawRoundedRectangle(helperPillBrush, null, new Rect(x, y, width, height), 6, 6);
            dc.DrawText(selectingHint, new Point(x + 10, y + 5));
        }
    }

    private void DrawCommittedAnnotations()
    {
        using var dc = visuals.Committed.RenderOpen();
        if (IsScrollCapturing || !HasArea(CaptureDrawRect))
            return;

        dc.PushClip(annotationClip);
        dc.PushTransform(canvasTransform);
        DrawAnnotations(dc, Annotations, HighlightDimBounds, manipulationSnapshots, ActiveAnnotation);
        dc.Pop();
        dc.Pop();
    }

    private void InvalidateHighlightLayer()
    {
        if (Annotations.Exists(annotation => annotation.Tool == AnnotationTool.Highlight))
            DrawCommittedAnnotations();
    }

    private static void DrawAnnotations(DrawingContext context, List<Annotation> annotations, Rect dimBounds,
        List<(Annotation Annotation, Annotation Snapshot)>? excluding = null, Annotation? active = null)
    {
        foreach (var annotation in annotations)
        {
            if (annotation.Tool is AnnotationTool.Pixelate or AnnotationTool.Blur && !IsExcluded(annotation))
                annotation.Draw(context);
        }

        if (HasArea(dimBounds))
            Annotation.DrawHighlightDim(context, annotations, dimBounds, active?.Tool == AnnotationTool.Highlight ? active : null);

        foreach (var annotation in annotations)
        {
            if (annotation.Tool is not (AnnotationTool.Pixelate or AnnotationTool.Blur) && !IsExcluded(annotation))
                annotation.Draw(context);
        }

        bool IsExcluded(Annotation annotation) => excluding?.Exists(snapshot => ReferenceEquals(snapshot.Annotation, annotation)) == true;
    }

    private void DrawLive()
    {
        using var dc = visuals.Live.RenderOpen();
        if (IsScrollCapturing)
            return;
        dc.PushClip(annotationClip);
        dc.PushTransform(canvasTransform);
        if (manipulationSnapshots != null)
        {
            foreach (var (annotation, _) in manipulationSnapshots)
                annotation.Draw(dc);
        }
        ActiveAnnotation?.Draw(dc);
        autoMeasurePreview?.Draw(dc);
        DrawToolPreview(dc);
        dc.Pop();
        dc.Pop();

        if (CurrentTool == AnnotationTool.ColorSampler && cursorCanvasPoint is { } samplerPoint
            && !StartsInSelectionMoveMode && State == SelectionState.Selected)
        {
            dc.PushTransform(canvasTransform);
            DrawColorSampler(dc, samplerPoint);
            dc.Pop();
        }
        if (IsEditorMode || State == SelectionState.Selected)
            DrawAnnotationControls(dc);
        if (HasArea(lassoRect))
            dc.DrawRectangle(LassoFill, LassoPen, lassoRect);
        DrawGuide(dc, boundarySnapGuideX, boundarySnapGuideY, true);
        DrawGuide(dc, SnapGuideX, SnapGuideY, false);
        if (colorWheel.IsVisible)
            colorWheel.Draw(dc, CurrentColor);
    }

    private void DrawGuide(DrawingContext dc, double? x, double? y, bool viewSpace)
    {
        if (x is { } xValue)
        {
            double guideX = viewSpace ? xValue : CanvasToView(new Point(xValue, 0)).X;
            dc.DrawLine(GuidePen, new Point(guideX, 0), new Point(guideX, Bounds.Height));
        }
        if (y is { } yValue)
        {
            double guideY = viewSpace ? yValue : CanvasToView(new Point(0, yValue)).Y;
            dc.DrawLine(GuidePen, new Point(0, guideY), new Point(Bounds.Width, guideY));
        }
    }

    public void ShowOverlayError(string message, bool isError = true)
    {
        overlayMessage = message;
        overlayMessageIsError = isError;
        overlayMessageTimer ??= new DispatcherTimer(TimeSpan.FromSeconds(2), DispatcherPriority.Normal,
            (_, _) => ResetStatus(), Dispatcher);
        overlayMessageTimer.Stop();
        overlayMessageTimer.Start();
        DrawStatus();
    }

    private void ResetStatus()
    {
        overlayMessageTimer?.Stop();
        overlayMessage = null;
        DrawStatus();
    }

    private void DrawStatus()
    {
        using var dc = visuals.Status.RenderOpen();
        if (!HasArea(Bounds) || IsScrollCapturing)
            return;
        if (overlayMessage != null)
        {
            double dpi = VisualTreeHelper.GetDpi(this).PixelsPerDip;
            var text = UIFonts.Text(overlayMessage, 13, overlayMessageIsError ? Colors.White : helperPrimaryColor, 500, pixelsPerDip: dpi);
            var rect = new Rect((Bounds.Width - text.Width - 24) / 2, IsInsideScrollView ? 16 : 40, text.Width + 24, text.Height + 12);
            dc.DrawRoundedRectangle(overlayMessageIsError ? ErrorBrush : helperPillBrush, null, rect, 8, 8);
            dc.DrawText(text, new Point(rect.Left + 12, rect.Top + 6));
        }

        if (IsRecognizingText || IsTranslating || IsWorking)
            recognitionSpinner.Visibility = Visibility.Visible;
        else
            recognitionSpinner.Visibility = Visibility.Collapsed;
        // Centered on the selection, or on the view when the selection is smaller than the indicator (as in macshot).
        // The editor's chrome sits in the window around the scrolling image, so there it centers in that window.
        const double side = OverlayRecognitionSpinner.Side;
        var area = IsEditorMode && ChromeParentView is { } parent ? new Rect(parent.RenderSize)
            : SelectionRect.Width >= side && SelectionRect.Height >= side ? SelectionRect : Bounds;
        if (HasArea(area))
        {
            var center = Center(area);
            Canvas.SetLeft(recognitionSpinner, Math.Round(center.X - side / 2));
            Canvas.SetTop(recognitionSpinner, Math.Round(center.Y - side / 2));
        }
    }
}
