namespace Winshot;

public partial class OverlayView
{
    private AnnotationTool currentTool = InitialTool;
    private Color currentColor = Defaults.Color("lastUsedColor") ?? MacColors.SystemRed;

    private static T ReadEnum<T>(string key, T fallback) where T : struct, Enum
    {
        int raw = Defaults.Integer(key, int.MinValue);
        return Enum.IsDefined(typeof(T), raw) ? (T)Enum.ToObject(typeof(T), raw) : fallback;
    }

    private static AnnotationTool InitialTool => Defaults.Bool("rememberLastTool", true)
        ? ReadEnum("lastUsedTool", AnnotationTool.Arrow) : AnnotationTool.Arrow;
    public static void ResetRememberedTool() => Defaults.Remove("lastUsedTool");

    public AnnotationTool CurrentTool
    {
        get => currentTool;
        set
        {
            currentTool = value;
            hasChosenCaptureTool = true;
            if (value != AnnotationTool.Measure)
                IsAwaitingMeasureReference = false;
            if (Defaults.Bool("rememberLastTool", true) && value is not (AnnotationTool.Select or AnnotationTool.Loupe))
                Defaults.Set("lastUsedTool", (int)value);
            if (value == AnnotationTool.Stamp && CurrentStampImage == null && StampEmojis.Common.FirstOrDefault() is { } emoji)
            {
                CurrentStampEmoji = emoji;
                CurrentStampImage = StampEmojis.RenderEmoji(emoji);
            }
        }
    }

    public Color CurrentColor
    {
        get => currentColor;
        set
        {
            if (value == currentColor)
                return;
            currentColor = value;
            Defaults.Set("lastUsedColor", value);
            UpdateToolbarColorSwatch();
        }
    }

    public double CurrentStrokeWidth { get; set; } = Defaults.Double("currentStrokeWidth", 3);
    public double CurrentNumberSize { get; set; } = Defaults.Double("numberStrokeWidth", 3);
    public double CurrentMarkerSize { get; set; } = Defaults.Double("markerStrokeWidth", 3);
    public double CurrentColorOpacity { get; set; } = Defaults.Double("lastUsedColorOpacity", 1);
    public int NumberCounter { get; set; }
    public int NumberStartAt { get; set; } = Defaults.Integer("numberStartAt", 1);
    public int NextNumberValue => Annotations.Where(annotation => annotation.Tool == AnnotationTool.Number)
        .Max(annotation => annotation.Number) is int max ? (max == int.MaxValue ? max : max + 1) : NumberStartAt;
    public NumberFormat CurrentNumberFormat { get; set; } = ReadEnum("numberFormat", NumberFormat.Decimal);
    public LineStyle CurrentLineStyle { get; set; } = ReadEnum("currentLineStyle", LineStyle.Solid);
    public ArrowStyle CurrentArrowStyle { get; set; } = ReadEnum("currentArrowStyle", ArrowStyle.Single);
    public bool ArrowReversed { get; set; } = Defaults.Bool("arrowReversed");
    public RectFillStyle CurrentRectFillStyle { get; set; } = ReadEnum("currentRectFillStyle", RectFillStyle.Stroke);
    public double CurrentRectCornerRadius { get; set; } = Defaults.Double("currentRectCornerRadius");
    public bool CurrentMeasureInPoints { get; set; } = Defaults.Bool("measureInPoints");
    public bool CurrentMeasureClampToSelection { get; set; } = Defaults.Bool("measureClampToSelection", true);
    public BitmapSource? CurrentStampImage { get; set; }
    public string? CurrentStampEmoji { get; set; }
    public double CurrentStampSize { get; set; } = Defaults.Double("stampSize", 64);
    public double CurrentLoupeSize { get; set; } = Defaults.Double("loupeSize", 120);
    public double CurrentLoupeMagnification { get; set; } = Defaults.Double("loupeMagnification", 2);
    public Color CurrentLoupeOutlineColor { get; set; } = Defaults.Color("loupeOutlineColor") ?? MacColors.SystemRed;
    public bool CurrentLoupeOutlineEnabled { get; set; } = Defaults.Bool("loupeOutlineEnabled");
    public int PencilSmoothMode { get; set; } = ReadPencilSmoothMode();
    public bool PencilPressureEnabled { get; set; } = Defaults.Bool("pencilPressureEnabled");
    public double CurrentPressure { get; set; } = 1;
    public bool SmartMarkerEnabled { get; set; } = Defaults.Bool("smartMarkerEnabled");
    public CensorMode CurrentCensorMode { get; set; } = ReadEnum("censorMode", CensorMode.Pixelate);
    public double? SnapGuideX { get; set; }
    public double? SnapGuideY { get; set; }
    public Point DrawingCursorPoint { get; set; }
    public MeasureCalibration? MeasureCalibration { get; set; }
    public bool IsAwaitingMeasureReference { get; set; }
    public double ImagePixelsPerPoint => CaptureRenderScale;
    public Annotation? SelectedMeasureAnnotation => SelectedAnnotation is { Tool: AnnotationTool.Measure } item ? item : null;
    public TextEditingController TextEditor { get; } = new();
    public FrameworkElement? TextEditView => TextEditor.TextView;

    public bool BeautifyEnabled { get; set; } = Defaults.Bool("beautifyEnabled");
    public int BeautifyStyleIndex { get; set; } = Defaults.Integer("beautifyStyleIndex");
    public BeautifyMode BeautifyMode { get; set; } = ReadEnum("beautifyMode", BeautifyMode.Window);
    public double BeautifyPadding { get; set; } = Defaults.Double("beautifyPadding", 48);
    public double BeautifyCornerRadius { get; set; } = Defaults.Double("beautifyCornerRadius", 10);
    public double BeautifyShadowRadius { get; set; } = Defaults.Double("beautifyShadowRadius", 20);
    public bool BeautifyBackgroundEnabled { get; set; } = Defaults.Bool("beautifyBackgroundEnabled", true);
    public double BeautifyBackgroundBlur { get; set; } = Defaults.Double("beautifyBgBlur");
    public BitmapSource? CustomBeautifyBackground { get; set; }
    public bool ShowBeautifyInOptionsRow { get; set; }

    public BeautifyConfig BeautifyConfig => new()
    {
        Mode = BeautifyMode,
        StyleIndex = BeautifyStyleIndex,
        Padding = BeautifyPadding,
        CornerRadius = BeautifyCornerRadius,
        ShadowRadius = BeautifyShadowRadius,
        BgRadius = 0,
        IsWindowSnap = SelectionIsWindowSnap,
        CustomBackgroundImage = BeautifyStyleIndex == -1 ? CustomBeautifyBackground : null,
        BackgroundBlur = BeautifyBackgroundBlur,
        BackgroundEnabled = BeautifyBackgroundEnabled
    };

    public ImageEffectPreset EffectsPreset { get; set; } = ReadEnum("effectsPreset", ImageEffectPreset.None);
    public float EffectsBrightness { get; set; } = (float)Defaults.Double("effectsBrightness");
    public float EffectsContrast { get; set; } = (float)Defaults.Double("effectsContrast", 1);
    public float EffectsSaturation { get; set; } = (float)Defaults.Double("effectsSaturation", 1);
    public float EffectsSharpness { get; set; } = (float)Defaults.Double("effectsSharpness");
    public ImageEffectsConfig EffectsConfig => new()
    {
        Preset = EffectsPreset,
        Brightness = Math.Clamp(EffectsBrightness, -.5f, .5f),
        Contrast = Math.Clamp(EffectsContrast, .5f, 2),
        Saturation = Math.Clamp(EffectsSaturation, 0, 2),
        Sharpness = Math.Clamp(EffectsSharpness, 0, 2)
    };
    public bool EffectsActive => !EffectsConfig.IsIdentity;
    public bool ToolHasOptionsRow => ShowBeautifyInOptionsRow || !StartsInSelectionMoveMode
        && (SelectedAnnotation != null || CurrentTool is not (AnnotationTool.Select or AnnotationTool.Crop or AnnotationTool.ColorSampler or AnnotationTool.TranslateOverlay));

    private static int ReadPencilSmoothMode()
    {
        if (!Defaults.Has("pencilSmoothEnabled"))
            return Defaults.Integer("pencilSmoothMode", 1);
        int mode = Defaults.Bool("pencilSmoothEnabled") ? 1 : 0;
        Defaults.Set("pencilSmoothMode", mode);
        Defaults.Remove("pencilSmoothEnabled");
        return mode;
    }

    private void ResetToolSettings()
    {
        currentTool = InitialTool;
        currentColor = Defaults.Color("lastUsedColor") ?? MacColors.SystemRed;
        CurrentColorOpacity = Defaults.Double("lastUsedColorOpacity", 1);
        CurrentStrokeWidth = Defaults.Double("currentStrokeWidth", 3);
        CurrentNumberSize = Defaults.Double("numberStrokeWidth", 3);
        CurrentMarkerSize = Defaults.Double("markerStrokeWidth", 3);
        CurrentLineStyle = ReadEnum("currentLineStyle", LineStyle.Solid);
        CurrentArrowStyle = ReadEnum("currentArrowStyle", ArrowStyle.Single);
        CurrentRectFillStyle = ReadEnum("currentRectFillStyle", RectFillStyle.Stroke);
        CurrentRectCornerRadius = Defaults.Double("currentRectCornerRadius");
        NumberCounter = 0;
        MeasureCalibration = null;
        IsAwaitingMeasureReference = false;
        pendingAutoAdjustSelection = false;
        ShowBeautifyInOptionsRow = false;
        BeautifyEnabled = Defaults.Bool("beautifyEnabled");
        BeautifyStyleIndex = Defaults.Integer("beautifyStyleIndex");
        BeautifyMode = ReadEnum("beautifyMode", BeautifyMode.Window);
        BeautifyPadding = Defaults.Double("beautifyPadding", 48);
        BeautifyCornerRadius = Defaults.Double("beautifyCornerRadius", 10);
        BeautifyShadowRadius = Defaults.Double("beautifyShadowRadius", 20);
        BeautifyBackgroundBlur = Defaults.Double("beautifyBgBlur");
        BeautifyBackgroundEnabled = Defaults.Bool("beautifyBackgroundEnabled", true);
        CustomBeautifyBackground = null;
        customBeautifyBackgroundPng = null;
        EffectsPreset = ReadEnum("effectsPreset", ImageEffectPreset.None);
        EffectsBrightness = (float)Defaults.Double("effectsBrightness");
        EffectsContrast = (float)Defaults.Double("effectsContrast", 1);
        EffectsSaturation = (float)Defaults.Double("effectsSaturation", 1);
        EffectsSharpness = (float)Defaults.Double("effectsSharpness");
        LockedAspect = PreSelectionRatio;
    }

    public double ActiveStrokeWidthForTool(AnnotationTool tool) => tool switch
    {
        AnnotationTool.Number => CurrentNumberSize,
        AnnotationTool.Marker => CurrentMarkerSize,
        AnnotationTool.Loupe => CurrentLoupeSize,
        _ => CurrentStrokeWidth
    };

    public void SetActiveStrokeWidth(double value, AnnotationTool tool)
    {
        switch (tool)
        {
            case AnnotationTool.Number:
                CurrentNumberSize = value;
                Defaults.Set("numberStrokeWidth", value);
                break;
            case AnnotationTool.Marker:
                CurrentMarkerSize = value;
                Defaults.Set("markerStrokeWidth", value);
                break;
            case AnnotationTool.Loupe:
                CurrentLoupeSize = value;
                Defaults.Set("loupeSize", value);
                break;
            default:
                CurrentStrokeWidth = value;
                Defaults.Set("currentStrokeWidth", value);
                break;
        }
        DrawLive();
    }

    public void SetActiveStampSize(double value)
    {
        CurrentStampSize = Math.Clamp(value, 16, 256);
        Defaults.Set("stampSize", CurrentStampSize);
        DrawLive();
    }

    public void SetActiveLoupeMagnification(double value)
    {
        CurrentLoupeMagnification = Math.Clamp(value, 1.1, 6);
        Defaults.Set("loupeMagnification", CurrentLoupeMagnification);
        DrawLive();
    }

    public void InvalidateLoupeCaches() => RefreshAnnotations(rebuildToolbar: false);

    public Color OpacityAppliedColor(AnnotationTool tool) => tool is AnnotationTool.Marker or AnnotationTool.Loupe
        or AnnotationTool.Measure or AnnotationTool.Pixelate or AnnotationTool.Blur or AnnotationTool.TranslateOverlay
        ? CurrentColor : CurrentColor.WithAlpha(Math.Clamp(CurrentColorOpacity, 0, 1));

    public void ApplyTextFormattingToSelectedAnnotations()
    {
        EditSelectedAnnotations(annotation =>
        {
            annotation.FontSize = TextEditor.FontSize;
            annotation.IsBold = TextEditor.Bold;
            annotation.IsItalic = TextEditor.Italic;
            annotation.IsUnderline = TextEditor.Underline;
            annotation.IsStrikethrough = TextEditor.Strikethrough;
            annotation.TextAlignment = TextEditor.Alignment;
            annotation.FontFamilyName = TextEditor.FontFamily == "System" ? null : TextEditor.FontFamily;
            annotation.ReRenderTextImage();
        }, annotation => annotation.Tool == AnnotationTool.Text);
    }

    public void ApplyGlyphStrokeToLiveTextView() => TextEditor.ApplyColorToLiveText(CurrentColor);

    public void ApplyTextBgOutlineToSelectedAnnotations() =>
        EditSelectedAnnotations(annotation =>
        {
            annotation.TextBgColor = TextEditor.BgEnabled ? TextEditor.BgColor : null;
            annotation.TextOutlineColor = TextEditor.OutlineEnabled ? TextEditor.OutlineColor : null;
            annotation.TextGlyphStrokeColor = TextEditor.GlyphStrokeEnabled ? TextEditor.GlyphStrokeColor : null;
            annotation.ReRenderTextImage();
        }, annotation => annotation.Tool == AnnotationTool.Text);

    public void SetMeasureCalibration(MeasureCalibration? calibration)
    {
        if (Equals(MeasureCalibration, calibration))
            return;
        var measurements = Annotations.Where(annotation => annotation.Tool == AnnotationTool.Measure).ToList();
        PushUndo(new UndoEntry.MeasureCalibration(MeasureCalibration, TakeSnapshots(measurements)));
        MeasureCalibration = calibration;
        foreach (var annotation in measurements)
            annotation.MeasureCalibration = calibration;
        RefreshAnnotations(rebuildToolbar: true);
        RefreshToolOptionsAfterMeasureScaleChange();
    }

    public void AdoptMeasureCalibrationFromAnnotationsIfNeeded() =>
        MeasureCalibration ??= Annotations.FirstOrDefault(annotation => annotation.MeasureCalibration != null)?.MeasureCalibration;

    public void RefreshToolOptionsAfterMeasureScaleChange() => RebuildToolbarLayout();

    public void BeginMeasureScale(FrameworkElement? anchorView = null) => ShowMeasureScalePopover(SelectedMeasureAnnotation, anchorView);

    public void StartDrawingMeasureReference()
    {
        CurrentTool = AnnotationTool.Measure;
        IsAwaitingMeasureReference = true;
        SelectAnnotations([]);
        RebuildToolbarLayout();
        UpdateCursorForCurrentTool();
    }

    public void MeasureLineCommitted(Annotation annotation)
    {
        if (!IsAwaitingMeasureReference)
            return;
        IsAwaitingMeasureReference = false;
        ShowMeasureScalePopover(annotation, toolOptionsRow);
    }
}
