using Microsoft.Win32;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;

namespace Winshot;

public partial class OverlayView
{
    public enum ColorPickerTarget { DrawColor, TextBg, TextOutline, TextGlyphStroke, AnnotationOutline, LoupeOutline }

    private int intelligenceGeneration;
    private int effectsGeneration;
    private List<Color> customColors = Defaults.StringArray("customColors")?
        .Select(ColorExtensions.FromHex).ToList() ?? [];
    private int selectedColorSlot = -1;

    private static void ClosePopovers() => PopoverHelper.Dismiss();

    private void ShowPopover(FrameworkElement content, Size size, FrameworkElement? anchor, Rect rect)
    {
        if (anchor is { IsVisible: true } && PresentationSource.FromVisual(anchor) != null)
        {
            PopoverHelper.Show(content, size, new Rect(anchor.RenderSize), anchor, PlacementMode.Bottom);
            return;
        }
        if (PresentationSource.FromVisual(this) != null)
            PopoverHelper.ShowAtPoint(content, size, Center(HasArea(rect) ? rect : Bounds), this, PlacementMode.Bottom);
    }

    public void ShowColorPickerPopover(ColorPickerTarget target, FrameworkElement? anchorView = null, Rect anchorRect = default)
    {
        if (PopoverHelper.ToggleClosedIfOpen())
            return;
        var picker = new ColorPickerView { CustomColors = customColors, SelectedColorSlot = selectedColorSlot };
        var initial = target switch
        {
            ColorPickerTarget.TextBg => TextEditor.BgColor,
            ColorPickerTarget.TextOutline => TextEditor.OutlineColor,
            ColorPickerTarget.TextGlyphStroke => TextEditor.GlyphStrokeColor,
            ColorPickerTarget.AnnotationOutline => SelectedAnnotation?.OutlineColor ?? Defaults.Color("annotationOutlineColor") ?? Colors.White,
            ColorPickerTarget.LoupeOutline => SelectedAnnotation?.OutlineColor ?? CurrentLoupeOutlineColor,
            _ => CurrentColor
        };
        picker.SetColor(initial, CurrentColorOpacity);
        picker.OnColorChanged = color =>
        {
            ApplyPickedColor(target, color);
            picker.SaveToSelectedSlot(color);
            toolOptionsRow.UpdateSwatchColors();
            DrawLive();
        };
        picker.OnOpacityChanged = opacity =>
        {
            CurrentColorOpacity = opacity;
            Defaults.Set("lastUsedColorOpacity", opacity);
            EditSelectedAnnotations(annotation => annotation.Color = OpacityAppliedColor(annotation.Tool));
        };
        picker.OnCustomSlotSelected = index => selectedColorSlot = index;
        picker.OnCustomColorsChanged = colors =>
        {
            customColors = colors;
            Defaults.Set("customColors", colors.Select(color => color.ToHexARGB()));
        };
        ShowPopover(picker, picker.PreferredSize, anchorView, anchorRect);
    }

    private void ApplyPickedColor(ColorPickerTarget target, Color color)
    {
        switch (target)
        {
            case ColorPickerTarget.DrawColor:
                CurrentColor = color;
                TextEditor.ApplyColorToLiveText(color);
                EditSelectedAnnotations(annotation => annotation.Color = OpacityAppliedColor(annotation.Tool));
                break;
            case ColorPickerTarget.TextBg:
                TextEditor.BgColor = color;
                Defaults.Set("textBgColor", color);
                ApplyTextBgOutlineToSelectedAnnotations();
                break;
            case ColorPickerTarget.TextOutline:
                TextEditor.OutlineColor = color;
                Defaults.Set("textOutlineColor", color);
                ApplyTextBgOutlineToSelectedAnnotations();
                break;
            case ColorPickerTarget.TextGlyphStroke:
                TextEditor.GlyphStrokeColor = color;
                Defaults.Set("textGlyphStrokeColor", color);
                ApplyGlyphStrokeToLiveTextView();
                ApplyTextBgOutlineToSelectedAnnotations();
                break;
            case ColorPickerTarget.AnnotationOutline:
                Defaults.Set("annotationOutlineColor", color);
                EditSelectedAnnotations(annotation => annotation.OutlineColor = color);
                break;
            case ColorPickerTarget.LoupeOutline:
                CurrentLoupeOutlineColor = color;
                CurrentLoupeOutlineEnabled = true;
                Defaults.Set("loupeOutlineColor", color);
                Defaults.Set("loupeOutlineEnabled", true);
                EditSelectedAnnotations(annotation => { annotation.OutlineColor = color; annotation.LoupeOutlineEnabled = true; },
                    annotation => annotation.Tool == AnnotationTool.Loupe);
                break;
        }
    }

    private void ConfirmUpload()
    {
        var title = Defaults.String("uploadProvider") switch
        {
            "gdrive" => L("Upload to Google Drive?"),
            "s3" => L("Upload to S3?"),
            _ => L("Upload to imgbb.com?")
        };
        var dialog = new Alert { MessageText = title, InformativeText = L("Your screenshot will be uploaded."), AlertStyle = Alert.Style.Informational };
        dialog.AddButton(L("Upload"));
        dialog.AddButton(L("Cancel"));
        if (dialog.RunModal(Window.GetWindow(this)) == 0)
            OverlayDelegate?.OverlayViewDidRequestUpload();
    }

    public void ShowUploadConfirmPopover(Rect anchorRect, FrameworkElement? anchorView = null)
    {
        if (PopoverHelper.ToggleClosedIfOpen())
            return;
        var toggle = new CheckBox
        {
            Content = L("Confirm before upload"), IsChecked = Defaults.Bool("uploadConfirmEnabled"),
            Margin = new Thickness(10), Foreground = ToolbarLayout.IconColor.ToBrush()
        };
        toggle.Checked += (_, _) => Defaults.Set("uploadConfirmEnabled", true);
        toggle.Unchecked += (_, _) => Defaults.Set("uploadConfirmEnabled", false);
        ShowPopover(toggle, new Size(190, 38), anchorView, anchorRect);
    }

    public void ShowRedactTypePopover(Rect anchorRect, FrameworkElement? anchorView = null)
    {
        if (PopoverHelper.ToggleClosedIfOpen())
            return;
        var picker = new ListPickerView();
        picker.SetItems(AutoRedactor.RedactTypes.Select(type => new ListPickerView.Item(type.Key,
            L(type.Label), Defaults.Bool(type.Key, true))).ToList());
        picker.OnSelect = key =>
        {
            Defaults.Set(key, !Defaults.Bool(key, true));
            picker.SetItems(AutoRedactor.RedactTypes.Select(type => new ListPickerView.Item(type.Key,
                L(type.Label), Defaults.Bool(type.Key, true))).ToList());
        };
        ShowPopover(picker, picker.PreferredSize, anchorView, anchorRect);
    }

    public void ShowTranslatePopover(Rect anchorRect, FrameworkElement? anchorView = null)
    {
        if (PopoverHelper.ToggleClosedIfOpen())
            return;
        var picker = new ListPickerView();
        picker.SetItems(TranslationService.AvailableLanguages.Select(item => new ListPickerView.Item(
            item.Code, L(item.Name), item.Code == TranslationService.TargetLanguage)).ToList());
        picker.OnSelect = lang =>
        {
            Defaults.Set("translateTargetLang", lang);
            PopoverHelper.Dismiss();
            if (TranslateEnabled)
                _ = PerformTranslate(lang);
        };
        ShowPopover(picker, picker.PreferredSize, anchorView, anchorRect);
    }

    public void ShowBeautifyGradientPopover(FrameworkElement? anchorView = null, Rect anchorRect = default)
    {
        if (PopoverHelper.ToggleClosedIfOpen())
            return;
        var picker = new GradientPickerView(BeautifyStyleIndex)
        {
            OnSelect = index =>
            {
                UpdateBeautifySwatch(index);
                SetBeautifyEnabled(true);
                PopoverHelper.Dismiss();
            },
            OnCustomImage = PickCustomBeautifyBackground
        };
        ShowPopover(picker, picker.PreferredSize, anchorView, anchorRect);
    }

    public async void PickCustomBeautifyBackground()
    {
        PopoverHelper.Dismiss();
        var dialog = new OpenFileDialog { CheckFileExists = true, Multiselect = false };
        var owner = Window.GetWindow(this);
        if ((owner == null ? dialog.ShowDialog() : dialog.ShowDialog(owner)) != true)
            return;
        try
        {
            var image = await Task.Run(() => BitmapUtil.Load(dialog.FileName));
            var data = await Task.Run(() => BitmapUtil.EncodePng(image));
            CustomBeautifyBackground = image;
            Defaults.Set("beautifyCustomBgImageData", data);
            UpdateBeautifySwatch(-1);
            SetBeautifyEnabled(true);
        }
        catch (Exception ex)
        {
            Log.Warn(ex.Message);
            ShowOverlayError(L("Could not open image"));
        }
    }

    public void EnsureCustomBeautifyBackgroundLoaded()
    {
        if (BeautifyStyleIndex == -1 && CustomBeautifyBackground == null)
            LoadCustomBeautifyBackground();
    }

    public void LoadCustomBeautifyBackground()
    {
        if (Defaults.Data("beautifyCustomBgImageData") is not { } bytes)
            return;
        try { CustomBeautifyBackground = BitmapUtil.LoadFromBytes(bytes); }
        catch (Exception ex) { Log.Warn(ex.Message); }
    }

    public void PrepareBeautifyBackgroundCache() => EnsureCustomBeautifyBackgroundLoaded();

    public void SetBeautifyEnabled(bool enabled)
    {
        BeautifyEnabled = enabled;
        Defaults.Set("beautifyEnabled", enabled);
        EnsureCustomBeautifyBackgroundLoaded();
        InvalidateBeautifyPreview();
        RebuildToolbarLayout();
        OnContentChanged?.Invoke();
    }

    public void UpdateBeautifySwatch(int styleIndex)
    {
        BeautifyStyleIndex = styleIndex;
        Defaults.Set("beautifyStyleIndex", styleIndex);
        EnsureCustomBeautifyBackgroundLoaded();
        toolOptionsRow.UpdateBeautifySwatch(styleIndex);
        InvalidateBeautifyPreview();
    }

    public void ShowEmojiPopover(FrameworkElement? anchorView = null, Rect anchorRect = default)
    {
        if (PopoverHelper.ToggleClosedIfOpen())
            return;
        var picker = new EmojiPickerView
        {
            OnSelectEmoji = emoji =>
            {
                CurrentStampImage = StampEmojis.RenderEmoji(emoji);
                CurrentStampEmoji = emoji;
                CurrentTool = AnnotationTool.Stamp;
                PopoverHelper.Dismiss();
                RebuildToolbarLayout();
                DrawLive();
            }
        };
        ShowPopover(picker, picker.PreferredSize, anchorView, anchorRect);
    }

    public void ShowEffectsPopover(FrameworkElement? anchorView = null, Rect anchorRect = default)
    {
        if (PopoverHelper.ToggleClosedIfOpen())
            return;
        var picker = new EffectsPickerView(EffectsConfig) { OnConfigChanged = ApplyEffectsConfig };
        ShowPopover(picker, picker.PreferredSize, anchorView, anchorRect);
    }

    private void ApplyEffectsConfig(ImageEffectsConfig config)
    {
        EffectsPreset = config.Preset;
        EffectsBrightness = config.Brightness;
        EffectsContrast = config.Contrast;
        EffectsSaturation = config.Saturation;
        EffectsSharpness = config.Sharpness;
        Defaults.Set("effectsPreset", (int)EffectsPreset);
        Defaults.Set("effectsBrightness", EffectsBrightness);
        Defaults.Set("effectsContrast", EffectsContrast);
        Defaults.Set("effectsSaturation", EffectsSaturation);
        Defaults.Set("effectsSharpness", EffectsSharpness);
        RefreshEffectsPreview();
        RebuildToolbarLayout();
        OnContentChanged?.Invoke();
    }

    public async void RefreshEffectsPreview()
    {
        int generation = ++effectsGeneration;
        if (!EffectsActive || ScreenshotImage is not { } screenshot)
        {
            CachedEffectsScreenshot = null;
            DrawBackground();
            DrawZoomedBackground();
            return;
        }

        var config = EffectsConfig;
        try
        {
            var rendered = await Task.Run(() => ImageEffects.Apply(screenshot, config));
            if (generation != effectsGeneration || !ReferenceEquals(ScreenshotImage, screenshot))
                return;
            CachedEffectsScreenshot = rendered;
            DrawBackground();
            DrawZoomedBackground();
            InvalidateBeautifyPreview();
        }
        catch (Exception ex)
        {
            Log.Warn(ex.Message);
        }
    }

    public void ShowMeasureScalePopover(Annotation? reference, FrameworkElement? anchorView)
    {
        double? length = reference == null ? null : (reference.EndPoint - reference.StartPoint).Length;
        var picker = new MeasureScalePopoverView(length, ImagePixelsPerPoint, MeasureCalibration)
        {
            OnApply = calibration => { SetMeasureCalibration(calibration); PopoverHelper.Dismiss(); },
            OnRemove = () => { SetMeasureCalibration(null); PopoverHelper.Dismiss(); },
            OnDrawReference = () => { PopoverHelper.Dismiss(); StartDrawingMeasureReference(); }
        };
        ShowPopover(picker, picker.PreferredSize, anchorView, SelectionRect);
    }

    private void ShowResolutionPresetsPopover(FrameworkElement anchor, bool preSelection)
    {
        if (PopoverHelper.ToggleClosedIfOpen())
            return;
        var picker = new ResolutionPresetsView
        {
            KeepRatioOn = KeepRatioForNextCaptures,
            ShowsKeepRatioToggle = !preSelection,
            ShowsUnitSelector = !preSelection,
            ShowsAutoAdjustButton = !preSelection,
            UnitIndex = ResolutionUnitIsPoints ? 1 : 0,
            OnPickUnit = index => { ResolutionUnitIsPoints = index == 1; UpdateResolutionBox(); },
            OnToggleKeepRatio = enabled =>
            {
                KeepRatioForNextCaptures = enabled;
                if (enabled)
                    Defaults.Set("keepAspectRatioValue", LockedAspect ?? 0);
            },
            OnAutoAdjust = () => { PopoverHelper.Dismiss(); AutoAdjustSelection(); }
        };

        foreach (var preset in ResolutionPresetCatalog.Ratios)
        {
            var ratio = preset.AspectValue;
            picker.RatioRows.Add(new ResolutionPresetsView.Row(preset.Label,
                (preSelection ? PreSelectionRatio : LockedAspect) == ratio, () =>
                {
                    if (preSelection)
                    {
                        Defaults.Set("preSelectionResolutionPresetKind", ratio.HasValue ? 2 : 1);
                        Defaults.Set("preSelectionResolutionPresetAspect", ratio ?? 0);
                        DrawChrome();
                    }
                    else
                    {
                        ApplyLockedAspect(ratio);
                        if (KeepRatioForNextCaptures)
                            Defaults.Set("keepAspectRatioValue", ratio ?? 0);
                    }
                    PopoverHelper.Dismiss();
                }));
        }
        foreach (var preset in ResolutionPresetCatalog.Resolutions.OfType<ResolutionPreset.Resolution>())
        {
            bool selected = preSelection
                ? PreSelectionKind == 3 && Defaults.Integer("preSelectionResolutionPresetWidth") == preset.W
                    && Defaults.Integer("preSelectionResolutionPresetHeight") == preset.H
                : SelectionPixelSize == (preset.W, preset.H);
            picker.ResolutionRows.Add(new ResolutionPresetsView.Row(preset.Label, selected, () =>
            {
                if (preSelection)
                {
                    Defaults.Set("preSelectionResolutionPresetKind", 3);
                    Defaults.Set("preSelectionResolutionPresetWidth", preset.W);
                    Defaults.Set("preSelectionResolutionPresetHeight", preset.H);
                    DrawChrome();
                }
                else
                {
                    LockedAspect = null;
                    ApplyPixelSize(preset.W, preset.H);
                }
                PopoverHelper.Dismiss();
            }));
        }
        picker.Build();
        ShowPopover(picker, picker.PreferredSize, anchor, SelectionRect);
    }

    public void PerformAutoRedact() => PerformRedaction(AutoRedactor.RedactPII);
    public void PerformRedactAllText() => PerformRedaction(AutoRedactor.RedactAllText);
    public void PerformRedactFaces() => PerformRedaction(AutoRedactor.RedactFaces);
    public void PerformRedactPeople() => PerformRedaction(AutoRedactor.RedactPeople);

    private delegate void Redaction(BitmapSource screenshot, Rect selection, Rect drawRect, AnnotationTool tool,
        Color color, BitmapSource? source, Rect sourceBounds, Action<List<Annotation>> completion);

    private void PerformRedaction(Redaction redact)
    {
        if (ScreenshotImage is not { } image || !HasArea(SelectionRect))
            return;
        var selection = SelectionRect;
        var drawRect = CaptureDrawRect;
        var color = CurrentColor;
        var tool = CurrentTool is AnnotationTool.Pixelate or AnnotationTool.Blur ? CurrentTool : AnnotationTool.Pixelate;
        var source = CompositedImage();
        int generation = ++intelligenceGeneration;
        _ = Task.Run(() =>
        {
            try
            {
                redact(image, selection, drawRect, tool, color, source, drawRect, items =>
                    Dispatcher.InvokeAsync(() => CommitIntelligenceBatch(generation, items, translation: false)));
            }
            catch (Exception ex)
            {
                Log.Warn(ex.Message);
            }
        });
    }

    public Task PerformTranslate(string targetLang)
    {
        if (ScreenshotImage is not { } image || !HasArea(SelectionRect))
            return Task.CompletedTask;
        var selection = SelectionRect;
        var drawRect = CaptureDrawRect;
        int generation = ++intelligenceGeneration;
        IsTranslating = true;
        return Task.Run(() =>
        {
            try
            {
                TranslationOverlay.Translate(image, selection, drawRect, targetLang,
                    message => Dispatcher.InvokeAsync(() =>
                    {
                        if (generation != intelligenceGeneration)
                            return;
                        IsTranslating = false;
                        ShowOverlayError(message);
                    }),
                    items => Dispatcher.InvokeAsync(() => CommitIntelligenceBatch(generation, items, translation: true)));
            }
            catch (Exception ex)
            {
                Log.Warn(ex.Message);
                Dispatcher.InvokeAsync(() =>
                {
                    if (generation == intelligenceGeneration)
                        IsTranslating = false;
                });
            }
        });
    }

    private void CommitIntelligenceBatch(int generation, List<Annotation> items, bool translation)
    {
        if (generation != intelligenceGeneration)
            return;
        if (translation)
        {
            IsTranslating = false;
            Annotations.RemoveAll(annotation => annotation.Tool == AnnotationTool.TranslateOverlay);
        }
        var group = Guid.NewGuid();
        foreach (var annotation in items)
        {
            annotation.GroupID = group;
            Annotations.Add(annotation);
            PushUndo(new UndoEntry.Added(annotation));
        }
        RefreshAnnotations(rebuildToolbar: translation);
    }
}
