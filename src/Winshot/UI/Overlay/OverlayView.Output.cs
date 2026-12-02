namespace Winshot;

public partial class OverlayView
{
    private BitmapSource? cachedCompositedImage;
    public BitmapSource? CachedCompositedImage
    {
        get => cachedCompositedImage;
        set
        {
            if (ReferenceEquals(cachedCompositedImage, value))
                return;
            cachedCompositedImage = value;
            if (IsEditorMode)
                InvalidateVisual();
        }
    }
    public BitmapSource? CachedEffectsScreenshot { get; set; }
    public BitmapSource? AnnotationLayerCache { get; private set; }
    private BitmapSource? cachedBeautifyPreview;
    private Rect cachedBeautifySelection;
    private Size cachedBeautifyInputSize;
    private BeautifyConfig? cachedBeautifyConfig;
    private bool beautifyRenderPending;
    private int beautifyGeneration;

    private void InvalidateAnnotationCaches()
    {
        CachedCompositedImage = null;
        AnnotationLayerCache = null;
        InvalidateBeautifyPreview();
    }

    public void AppendToAnnotationCache(Annotation annotation, BitmapSource previousCache)
    {
        var rect = CaptureDrawRect;
        if (!HasArea(rect) || annotation.Tool is AnnotationTool.Pixelate or AnnotationTool.Highlight or AnnotationTool.Blur)
        {
            AnnotationLayerCache = null;
            return;
        }

        AnnotationLayerCache = BitmapUtil.Render(rect.Size, CaptureRenderScale, dc =>
        {
            dc.DrawImage(previousCache, new Rect(rect.Size));
            dc.PushTransform(new TranslateTransform(-rect.Left, -rect.Top));
            annotation.Draw(dc);
            dc.Pop();
        });
    }

    public double CaptureRenderScale
    {
        get
        {
            if (CaptureScreen is { } screen && !IsEditorMode)
                return screen.Scale;
            if ((CaptureSourceImage ?? ScreenshotImage) is { } image)
            {
                var rect = CaptureDrawRect;
                return HasArea(rect) ? image.PixelWidth / rect.Width : BitmapUtil.ScaleOf(image);
            }

            return VisualTreeHelper.GetDpi(this).DpiScaleX;
        }
    }

    public Rect PixelSnappedSelectionRect => PixelSnapped(SelectionRect, CaptureRenderScale);

    public static Rect PixelSnapped(Rect rect, double scale)
    {
        if (rect.IsEmpty)
            return rect;
        return new Rect(Snap(rect.X), Snap(rect.Y), Snap(rect.Width), Snap(rect.Height));

        double Snap(double value) => Math.Round(value * scale, MidpointRounding.AwayFromZero) / scale;
    }

    public BitmapSource? CompositedImage()
    {
        if (CachedCompositedImage != null)
            return CachedCompositedImage;
        if (!HasArea(CaptureDrawRect) || (CaptureSourceImage ?? ScreenshotImage) == null)
            return null;
        return CachedCompositedImage = RenderCapture(CaptureDrawRect, includeAnnotations: true);
    }

    public BitmapSource? CaptureSelectedRegion() => RenderCapture(PixelSnappedSelectionRect, includeAnnotations: true);
    public BitmapSource? CaptureSelectedRegionRaw() => RenderCapture(PixelSnappedSelectionRect, includeAnnotations: false);

    private BitmapSource? RenderCapture(Rect region, bool includeAnnotations, BitmapSource? source = null)
    {
        if (!HasArea(region) || !HasArea(CaptureDrawRect) || (source ?? CaptureSourceImage ?? ScreenshotImage) is not { } screenshot)
            return null;

        var drawRect = CaptureDrawRect;
        double scale = CaptureRenderScale;
        int pixelWidth = (int)Math.Round(region.Width * scale);
        int pixelHeight = (int)Math.Round(region.Height * scale);
        if (pixelWidth <= 0 || pixelHeight <= 0)
            return null;

        if ((!includeAnnotations || Annotations.Count == 0) && drawRect.Contains(region)
            && Math.Abs(drawRect.Width * scale - screenshot.PixelWidth) < .001
            && Math.Abs(drawRect.Height * scale - screenshot.PixelHeight) < .001)
        {
            int x = (int)Math.Round((region.X - drawRect.X) * scale);
            int y = (int)Math.Round((region.Y - drawRect.Y) * scale);
            if (x == 0 && y == 0 && pixelWidth == screenshot.PixelWidth && pixelHeight == screenshot.PixelHeight)
                return screenshot;
            return BitmapUtil.Crop(screenshot, new Int32Rect(x, y, pixelWidth, pixelHeight));
        }

        var visual = new DrawingVisual();
        RenderOptions.SetBitmapScalingMode(visual, BitmapScalingMode.NearestNeighbor);
        using (var dc = visual.RenderOpen())
        {
            dc.PushTransform(new TranslateTransform(-region.X, -region.Y));
            dc.DrawImage(screenshot, drawRect);
            if (includeAnnotations)
                DrawAnnotations(dc, Annotations, HighlightDimBounds);
            dc.Pop();
        }

        var result = new RenderTargetBitmap(pixelWidth, pixelHeight, 96 * scale, 96 * scale, PixelFormats.Pbgra32);
        result.Render(visual);
        result.Freeze();
        return result;
    }

    public BitmapSource EffectsProcessedScreenshot(BitmapSource screenshot) =>
        EffectsActive ? ImageEffects.Apply(screenshot, EffectsConfig) : screenshot;

    public CaptureEditState CaptureEditState() => new()
    {
        EffectsPresetRaw = (int)EffectsPreset,
        EffectsBrightness = EffectsBrightness,
        EffectsContrast = EffectsContrast,
        EffectsSaturation = EffectsSaturation,
        EffectsSharpness = EffectsSharpness,
        BeautifyEnabled = BeautifyEnabled,
        BeautifyModeRaw = (int)BeautifyMode,
        BeautifyStyleIndex = BeautifyStyleIndex,
        BeautifyPadding = BeautifyPadding,
        BeautifyCornerRadius = BeautifyCornerRadius,
        BeautifyShadowRadius = BeautifyShadowRadius,
        BeautifyBackgroundEnabled = BeautifyBackgroundEnabled,
        BeautifyBackgroundBlur = BeautifyBackgroundBlur,
        BeautifyIsWindowSnap = SelectionIsWindowSnap,
        CustomBeautifyBackgroundPNG = BeautifyStyleIndex == -1 ? customBeautifyBackgroundPng : null,
        MeasureCalibration = MeasureCalibration
    };

    public void ApplyCaptureEditState(CaptureEditState state)
    {
        var effects = state.EffectsConfig;
        EffectsPreset = effects.Preset;
        EffectsBrightness = effects.Brightness;
        EffectsContrast = effects.Contrast;
        EffectsSaturation = effects.Saturation;
        EffectsSharpness = effects.Sharpness;
        var beautify = state.BeautifyConfig();
        BeautifyEnabled = state.BeautifyEnabled;
        BeautifyMode = beautify.Mode;
        BeautifyStyleIndex = beautify.StyleIndex;
        BeautifyPadding = beautify.Padding;
        BeautifyCornerRadius = beautify.CornerRadius;
        BeautifyShadowRadius = beautify.ShadowRadius;
        BeautifyBackgroundEnabled = beautify.BackgroundEnabled;
        BeautifyBackgroundBlur = beautify.BackgroundBlur;
        SelectionIsWindowSnap = beautify.IsWindowSnap;
        CustomBeautifyBackground = beautify.CustomBackgroundImage;
        customBeautifyBackgroundPng = state.CustomBeautifyBackgroundPNG;
        MeasureCalibration = state.MeasureCalibration;
        foreach (var annotation in Annotations)
        {
            if (annotation.Tool == AnnotationTool.Measure)
                annotation.MeasureCalibration = MeasureCalibration;
        }
        InvalidateBeautifyPreview();
        RefreshEffectsPreview();
        RefreshAnnotations(rebuildToolbar: true);
    }

    public BitmapSource CompositeSnappedWindow(BitmapSource image)
    {
        if (Annotations.Count == 0)
            return image;
        var selection = PixelSnappedSelectionRect;
        var size = BitmapUtil.PointSize(image);
        return BitmapUtil.Render(size, BitmapUtil.ScaleOf(image), dc =>
        {
            dc.DrawImage(image, new Rect(size));
            dc.PushTransform(new TranslateTransform(-selection.X, -selection.Y));
            DrawAnnotations(dc, Annotations, selection);
            dc.Pop();
        });
    }

    public BitmapSource? ProcessedSelectedRegion()
    {
        var image = BeautifyEnabled && SelectionIsWindowSnap && SnappedWindowImage is { } snapped
            ? CompositeSnappedWindow(snapped) : CaptureSelectedRegion();
        if (image == null)
            return null;
        image = EffectsProcessedScreenshot(image);
        return BeautifyEnabled ? BeautifyRenderer.Render(image, BeautifyConfig) : image;
    }

    private void DrawBeautifyPreview()
    {
        using var dc = visuals.Beautify.RenderOpen();
        if (!BeautifyEnabled || IsRecording || IsScrollCapturing || State != SelectionState.Selected || !HasArea(SelectionRect))
            return;

        var config = BeautifyConfig;
        if (cachedBeautifyPreview != null && cachedBeautifySelection == SelectionRect && Equals(cachedBeautifyConfig, config))
        {
            var content = BeautifyRenderer.ContentRect(cachedBeautifyInputSize, config);
            var size = BitmapUtil.PointSize(cachedBeautifyPreview);
            dc.DrawImage(cachedBeautifyPreview, new Rect(new Point(SelectionRect.X - content.X, SelectionRect.Y - content.Y), size));
        }
        else if (!beautifyRenderPending)
        {
            beautifyRenderPending = true;
            Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(PrepareBeautifyPreview));
        }
    }

    private async void PrepareBeautifyPreview()
    {
        beautifyRenderPending = false;
        if (!BeautifyEnabled || IsRecording || IsScrollCapturing || State != SelectionState.Selected)
            return;
        var rect = SelectionRect;
        var config = BeautifyConfig;
        var image = SelectionIsWindowSnap ? SnappedWindowImage ?? CapturePreviewRegion() : CapturePreviewRegion();
        if (image == null)
            return;
        int generation = ++beautifyGeneration;
        beautifyRenderPending = true;
        try
        {
            var result = await Task.Run(() => BeautifyRenderer.Render(image, config with { }));
            if (generation != beautifyGeneration || rect != SelectionRect)
                return;
            cachedBeautifyPreview = result;
            cachedBeautifySelection = rect;
            cachedBeautifyInputSize = BitmapUtil.PointSize(image);
            cachedBeautifyConfig = config;
        }
        catch (Exception ex)
        {
            Log.Warn($"Beautify preview unavailable: {ex.Message}");
        }
        finally
        {
            beautifyRenderPending = false;
            if (cachedBeautifyPreview != null || generation != beautifyGeneration || rect != SelectionRect)
            {
                DrawBeautifyPreview();
                DrawChrome();
            }
        }
    }

    private BitmapSource? CapturePreviewRegion() => RenderCapture(PixelSnappedSelectionRect, includeAnnotations: false,
        source: CachedEffectsScreenshot);

    public void InvalidateBeautifyPreview()
    {
        beautifyGeneration++;
        cachedBeautifyPreview = null;
        DrawBeautifyPreview();
    }

    private void RebindEffectSourcesToCanvas(bool keepBaked = false)
    {
        foreach (var annotation in Annotations)
        {
            if (annotation.Tool is not (AnnotationTool.Loupe or AnnotationTool.Pixelate or AnnotationTool.Blur))
                continue;
            annotation.SourceImage = CaptureSourceImage ?? ScreenshotImage;
            annotation.SourceImageBounds = CaptureDrawRect;
            if (annotation.Tool == AnnotationTool.Loupe)
                annotation.BakeLoupe();
            else if (!keepBaked || annotation.BakedBlurNSImage == null)
                annotation.BakePixelate();
        }
    }
}
