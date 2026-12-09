using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;

namespace Winshot;

public class ToolOptionsRowView : Canvas
{
    public const int MeasureScaleButtonTag = 960;
    private const double RowHeight = 34;
    private const double Padding = 8;
    private Annotation? editingSnapshot;
    private WeakReference<OverlayView>? overlay;
    private double x;
    private readonly Dictionary<int, FrameworkElement> tagged = [];
    private readonly List<Button> alignmentButtons = [];
    private Button? cancelButton;
    private Button? confirmButton;

    public ToolOptionsRowView()
    {
        Cursor = Cursors.Arrow;
        Height = RowHeight;
        Width = ContentWidth;
        MacControls.ObserveColors(this, () =>
        {
            InvalidateVisual();
            UpdateSwatchColors();
            if (OverlayView is { } ov)
            {
                foreach (var (button, alignment) in alignmentButtons.Zip(Alignments))
                    TintTextButton(button, ov.TextEditor.Alignment == alignment.Value);
            }
        });
    }

    public OverlayView? OverlayView
    {
        get => overlay != null && overlay.TryGetTarget(out var target) ? target : null;
        set
        {
            if (OverlayView == value) return;
            ClearEditingAnnotation();
            overlay = value == null ? null : new WeakReference<OverlayView>(value);
        }
    }

    public AnnotationTool? CurrentTool { get; private set; }
    public Annotation? EditingAnnotation { get; private set; }
    public double ContentWidth { get; private set; } = 200;
    public Size PreferredSize => new(ContentWidth, RowHeight);
    public static Color SavedOutlineColor => Defaults.Color("annotationOutlineColor") ?? Colors.White;
    public FrameworkElement? ViewWithTag(int tag) => tagged.GetValueOrDefault(tag);

    public void Rebuild(Annotation annotation) => RebuildForAnnotation(annotation);

    public void RebuildForAnnotation(Annotation annotation)
    {
        if (EditingAnnotation != annotation)
        {
            ClearEditingAnnotation();
            EditingAnnotation = annotation;
        }
        Rebuild(annotation.Tool);
    }

    public void ClearEditingAnnotation()
    {
        if (EditingAnnotation is { } annotation && editingSnapshot is { } snapshot)
        {
            OverlayView?.PushPropertyChangeUndo(annotation, snapshot);
            OverlayView?.InvalidateLoupeCaches();
        }
        EditingAnnotation = null;
        editingSnapshot = null;
    }

    public void Rebuild(AnnotationTool tool)
    {
        if (EditingAnnotation != null && EditingAnnotation.Tool != tool) ClearEditingAnnotation();
        Children.Clear();
        tagged.Clear();
        alignmentButtons.Clear();
        cancelButton = confirmButton = null;
        CurrentTool = tool;
        x = Padding;
        if (OverlayView is { } ov)
        {
            if (ov.ShowBeautifyInOptionsRow) AddBeautify(ov);
            else AddTool(tool, ov);
        }
        ContentWidth = Math.Max(200, x + Padding);
        Width = ContentWidth;
    }

    protected override Size ArrangeOverride(Size arrangeSize)
    {
        if (cancelButton != null) SetLeft(cancelButton, arrangeSize.Width - Padding - 60);
        if (confirmButton != null) SetLeft(confirmButton, arrangeSize.Width - Padding - 28);
        return base.ArrangeOverride(arrangeSize);
    }

    protected override void OnRender(DrawingContext dc)
    {
        dc.DrawRoundedRectangle(MacControls.Brush(ToolbarLayout.BgColor), null, new Rect(RenderSize), 6, 6);
    }

    protected override HitTestResult? HitTestCore(PointHitTestParameters hitTestParameters) =>
        OverlayView?.IsEditorMode == true ? null : base.HitTestCore(hitTestParameters);

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e) => e.Handled = true;
    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e) => e.Handled = true;

    private void AddTool(AnnotationTool tool, OverlayView ov)
    {
        bool hasStroke = tool is AnnotationTool.Pencil or AnnotationTool.Line or AnnotationTool.Arrow or
            AnnotationTool.Rectangle or AnnotationTool.Ellipse or AnnotationTool.Marker or AnnotationTool.Number or AnnotationTool.Loupe;
        if (hasStroke) AddStroke(tool, ov);

        if (tool is AnnotationTool.Pencil or AnnotationTool.Line or AnnotationTool.Arrow or AnnotationTool.Rectangle or AnnotationTool.Ellipse)
        {
            Separator();
            AddLineStyle(tool, ov);
        }

        switch (tool)
        {
            case AnnotationTool.Arrow:
                Separator();
                AddArrowStyle(ov);
                Separator();
                AddOutline(ov, tool);
                Separator();
                Checkbox(L("Flip"), EditingAnnotation?.ArrowReversed ?? ov.ArrowReversed, on =>
                {
                    Edit(ov, annotation => annotation.ArrowReversed = on);
                    ov.ArrowReversed = on;
                    Defaults.Set("arrowReversed", on);
                    ov.InvalidateVisual();
                });
                break;
            case AnnotationTool.Rectangle:
            case AnnotationTool.Ellipse:
                Separator();
                AddShapeFill(ov, tool);
                if (tool == AnnotationTool.Rectangle)
                {
                    Separator();
                    Slider(L("Radius"), EditingAnnotation?.RectCornerRadius ?? ov.CurrentRectCornerRadius,
                        0, 30, 80, 28, Pixels, value =>
                        {
                            Edit(ov, annotation => annotation.RectCornerRadius = value);
                            ov.CurrentRectCornerRadius = value;
                            Defaults.Set("currentRectCornerRadius", value);
                            ov.InvalidateVisual();
                        });
                }
                break;
            case AnnotationTool.Pencil:
                Separator();
                Segments([L("None"), L("Smooth"), L("Refined")], ov.PencilSmoothMode, index =>
                {
                    ov.PencilSmoothMode = index;
                    Defaults.Set("pencilSmoothMode", index);
                });
                x += 4;
                Separator();
                Checkbox(L("Pressure"), ov.PencilPressureEnabled, on =>
                {
                    ov.PencilPressureEnabled = on;
                    Defaults.Set("pencilPressureEnabled", on);
                });
                break;
            case AnnotationTool.Marker:
                Separator();
                Checkbox(L("Smart"), ov.SmartMarkerEnabled, on =>
                {
                    ov.SmartMarkerEnabled = on;
                    Defaults.Set("smartMarkerEnabled", on);
                    ov.UpdateCursorForCurrentTool();
                    ov.InvalidateVisual();
                    Rebuild(tool);
                }, L("Smart snaps the highlighter to lines of text. Hold Shift for a straight line."));
                break;
            case AnnotationTool.Number:
                Separator();
                AddNumber(ov);
                break;
            case AnnotationTool.Text:
                AddText(ov);
                break;
            case AnnotationTool.Measure:
                AddMeasure(ov);
                break;
            case AnnotationTool.Stamp:
                AddStamp(ov);
                break;
            case AnnotationTool.Pixelate:
            case AnnotationTool.Blur:
                AddCensor(ov);
                break;
            case AnnotationTool.Highlight:
                AddHighlight(ov);
                break;
            case AnnotationTool.Loupe:
                Separator();
                AddLoupe(ov);
                break;
        }

        if (tool is AnnotationTool.Line or AnnotationTool.Rectangle or AnnotationTool.Ellipse or AnnotationTool.Number)
        {
            Separator();
            AddOutline(ov, tool);
        }
    }

    private void Edit(OverlayView ov, Action<Annotation> change)
    {
        if (EditingAnnotation is not { } annotation) return;
        editingSnapshot ??= annotation.Clone();
        change(annotation);
        ov.InvalidateLoupeCaches();
    }

    private void AddStroke(AnnotationTool tool, OverlayView ov)
    {
        bool loupe = tool == AnnotationTool.Loupe;
        double value = loupe && EditingAnnotation is { } annotation
            ? Math.Min(annotation.BoundingRect.Width, annotation.BoundingRect.Height)
            : EditingAnnotation?.StrokeWidth ?? ov.ActiveStrokeWidthForTool(tool);
        bool enabled = tool != AnnotationTool.Marker || !ov.SmartMarkerEnabled;
        Slider(loupe ? L("Size") : L("Stroke"), value, loupe ? 40 : 1, loupe ? 320 : 30, 100, loupe ? 32 : 28,
            loupe ? value => ((int)value).ToString() : Pixels, value =>
            {
                Edit(ov, edited =>
                {
                    edited.StrokeWidth = value;
                    if (!loupe) return;
                    ResizeAnnotation(edited, value, value);
                    edited.BakedBlurNSImage = null;
                    edited.BakeLoupe();
                });
                ov.SetActiveStrokeWidth(value, tool);
                ov.InvalidateVisual();
            }, enabled);
    }

    private void AddLineStyle(AnnotationTool tool, OverlayView ov)
    {
        var styles = Enum.GetValues<LineStyle>();
        var current = EditingAnnotation?.LineStyle ?? ov.CurrentLineStyle;
        bool restrict = tool is AnnotationTool.Rectangle or AnnotationTool.Ellipse &&
            (EditingAnnotation?.OutlineColor != null || Defaults.Bool("annotationOutlineEnabled"));
        if (restrict && current != LineStyle.Solid)
        {
            current = LineStyle.Solid;
            if (EditingAnnotation is { } annotation)
            {
                annotation.LineStyle = LineStyle.Solid;
                ov.InvalidateLoupeCaches();
            }
            else ov.CurrentLineStyle = LineStyle.Solid;
        }

        var grid = Segments(styles.Select(LineSample).ToArray(), (int)current, index =>
        {
            var style = styles[index];
            Edit(ov, annotation => annotation.LineStyle = style);
            ov.CurrentLineStyle = style;
            Defaults.Set("currentLineStyle", (int)style);
            ov.InvalidateVisual();
        }, 36);
        if (restrict)
            foreach (var child in grid.Children.OfType<ToggleButton>().Skip(1)) child.IsEnabled = false;
    }

    private void AddArrowStyle(OverlayView ov)
    {
        var styles = Enum.GetValues<ArrowStyle>();
        Segments(styles.Select(ArrowSample).ToArray(), (int)(EditingAnnotation?.ArrowStyle ?? ov.CurrentArrowStyle), index =>
        {
            var style = styles[index];
            Edit(ov, annotation => annotation.ArrowStyle = style);
            ov.CurrentArrowStyle = style;
            Defaults.Set("currentArrowStyle", (int)style);
            ov.InvalidateVisual();
        }, 30);
    }

    private void AddShapeFill(OverlayView ov, AnnotationTool tool)
    {
        var styles = Enum.GetValues<RectFillStyle>();
        Segments(styles.Select(style => ShapeSample(style, tool == AnnotationTool.Ellipse)).ToArray(),
            (int)(EditingAnnotation?.RectFillStyle ?? ov.CurrentRectFillStyle), index =>
            {
                var style = styles[index];
                Edit(ov, annotation => annotation.RectFillStyle = style);
                ov.CurrentRectFillStyle = style;
                Defaults.Set("currentRectFillStyle", (int)style);
                ov.InvalidateVisual();
            }, 30);
    }

    private void AddOutline(OverlayView ov, AnnotationTool tool)
    {
        bool loupe = tool == AnnotationTool.Loupe;
        bool isOn = loupe ? EditingAnnotation?.LoupeOutlineEnabled ?? ov.CurrentLoupeOutlineEnabled :
            EditingAnnotation != null ? EditingAnnotation.OutlineColor != null : Defaults.Bool("annotationOutlineEnabled");
        Color color = EditingAnnotation?.OutlineColor ?? (loupe ? ov.CurrentLoupeOutlineColor : SavedOutlineColor);
        var target = loupe ? Winshot.OverlayView.ColorPickerTarget.LoupeOutline : Winshot.OverlayView.ColorPickerTarget.AnnotationOutline;

        Border? swatch = null;
        Toggle(L("Outline"), 50, isOn, on =>
        {
            if (swatch != null) swatch.Opacity = on ? 1 : 0.3;
            if (loupe)
            {
                ov.CurrentLoupeOutlineEnabled = on;
                Defaults.Set("loupeOutlineEnabled", on);
                Edit(ov, annotation =>
                {
                    annotation.LoupeOutlineEnabled = on;
                    if (on) annotation.OutlineColor ??= ov.CurrentLoupeOutlineColor;
                });
            }
            else
            {
                Defaults.Set("annotationOutlineEnabled", on);
                Edit(ov, annotation => annotation.OutlineColor = on ? SavedOutlineColor : null);
                if (tool is AnnotationTool.Rectangle or AnnotationTool.Ellipse) Rebuild(tool);
            }
            ov.InvalidateVisual();
        });
        x += 2;
        swatch = Swatch(ov, target, color, isOn, 978);
    }

    private void AddLoupe(OverlayView ov)
    {
        Slider(L("Zoom"), EditingAnnotation?.LoupeMagnification ?? ov.CurrentLoupeMagnification, 1.1, 6, 84, 38,
            value => $"{value:F1}x", value =>
            {
                Edit(ov, annotation =>
                {
                    annotation.LoupeMagnification = value;
                    annotation.SyncLoupeSourceToMagnification();
                    annotation.BakedBlurNSImage = null;
                    annotation.BakeLoupe();
                });
                ov.SetActiveLoupeMagnification(value);
                ov.InvalidateVisual();
            });
        Separator();
        AddOutline(ov, AnnotationTool.Loupe);
    }

    private void AddHighlight(OverlayView ov)
    {
        string dimKey = HighlightToolHandler.DimOpacityKey;
        string borderKey = HighlightToolHandler.DashedBorderKey;
        double dim = EditingAnnotation?.DimOpacity ?? (Defaults.Has(dimKey) ? Defaults.Double(dimKey) : 0.55);
        bool dashed = EditingAnnotation != null ? EditingAnnotation.LineStyle == LineStyle.Dashed :
            !Defaults.Has(borderKey) || Defaults.Bool(borderKey);
        Slider(L("Dim"), dim, 0.1, 0.95, 84, 38, value => $"{Math.Round(value * 100, MidpointRounding.AwayFromZero)}%",
            value =>
            {
                EditHighlights(ov, annotation => annotation.DimOpacity = value);
                Defaults.Set(dimKey, value);
                ov.InvalidateVisual();
            });
        Separator();
        Segments([LineSample(LineStyle.Solid), LineSample(LineStyle.Dashed)], dashed ? 1 : 0, index =>
        {
            var style = index == 1 ? LineStyle.Dashed : LineStyle.Solid;
            EditHighlights(ov, annotation => annotation.LineStyle = style);
            Defaults.Set(borderKey, index == 1);
            ov.InvalidateVisual();
        }, 36);
    }

    private void EditHighlights(OverlayView ov, Action<Annotation> update)
    {
        if (EditingAnnotation != null)
        {
            Edit(ov, update);
            return;
        }
        bool changed = false;
        foreach (var annotation in ov.Annotations)
        {
            if (annotation.Tool != AnnotationTool.Highlight) continue;
            update(annotation);
            changed = true;
        }
        if (changed) ov.InvalidateLoupeCaches();
    }

    private void AddNumber(OverlayView ov)
    {
        var preview = MacControls.Label(ov.CurrentNumberFormat.Format(ov.NumberStartAt), 11, 0.85, 500, true);
        Segments(["1", "I", "A", "a"], (int)ov.CurrentNumberFormat, index =>
        {
            ov.CurrentNumberFormat = (NumberFormat)index;
            Defaults.Set("numberFormat", index);
            preview.Text = ov.CurrentNumberFormat.Format(ov.NumberStartAt);
            ov.InvalidateVisual();
        }, 25);

        Separator();
        Put(MacControls.Label(L("Start:"), 9.5, 0.4, 500));
        x += 4;
        var stepper = new StackPanel { Width = 19, Height = 22 };
        foreach (int delta in new[] { 1, -1 })
        {
            var button = MacControls.Repeat(delta > 0 ? "▴" : "▾", () =>
            {
                ov.NumberStartAt = Math.Clamp(ov.NumberStartAt + delta, 1, 999);
                Defaults.Set("numberStartAt", ov.NumberStartAt);
                preview.Text = ov.CurrentNumberFormat.Format(ov.NumberStartAt);
                ov.InvalidateVisual();
            });
            button.FontSize = 8;
            button.Height = 11;
            button.Padding = new Thickness(0);
            button.Focusable = false;
            stepper.Children.Add(button);
        }
        Put(stepper);
        x += 3;
        Put(preview, 28);
    }

    private static readonly (string Symbol, TextAlignment Value)[] Alignments =
    [
        ("text.alignleft", TextAlignment.Left),
        ("text.aligncenter", TextAlignment.Center),
        ("text.alignright", TextAlignment.Right)
    ];

    private void AddText(OverlayView ov)
    {
        var editor = ov.TextEditor;
        var family = Button($"{editor.FontFamily} ▾", anchor => OpenFontPicker(ov, anchor), minWidth: 65);
        family.FontSize = 10;
        Put(family);
        x += 6;
        var styles = new (string Label, bool On, Action Toggle)[]
        {
            ("B", editor.Bold, editor.ToggleBold), ("I", editor.Italic, editor.ToggleItalic),
            ("U", editor.Underline, editor.ToggleUnderline), ("S", editor.Strikethrough, editor.ToggleStrikethrough)
        };
        foreach (var style in styles)
        {
            var button = Button(style.Label, _ =>
            {
                style.Toggle();
                ov.ApplyTextFormattingToSelectedAnnotations();
                ov.InvalidateVisual();
                Rebuild(ov.CurrentTool);
            }, bordered: false);
            button.FontSize = 12;
            button.FontWeight = FontWeights.SemiBold;
            TintTextButton(button, style.On);
            MacControls.ObserveColors(button, () => TintTextButton(button, style.On));
            Put(button, 26);
            x += 2;
        }

        Separator();
        foreach (var alignment in Alignments)
        {
            var glyph = MacControls.Icon(alignment.Symbol, 12);
            var button = Button(glyph, _ =>
            {
                editor.Alignment = alignment.Value;
                editor.ApplyAlignment();
                ov.ApplyTextFormattingToSelectedAnnotations();
                foreach (var (item, value) in alignmentButtons.Zip(Alignments))
                    TintTextButton(item, value.Value == alignment.Value);
                ov.InvalidateVisual();
            }, bordered: false);
            AutomationProperties.SetName(button, L(alignment.Value.ToString()));
            TintTextButton(button, editor.Alignment == alignment.Value);
            alignmentButtons.Add(button);
            Put(button, 26);
            x += 2;
        }

        Separator();
        var size = MacControls.Label(((int)editor.FontSize).ToString(), 10, 0.7, 500, true);
        size.TextAlignment = TextAlignment.Center;
        void ChangeSize(int delta)
        {
            editor.FontSize = Math.Clamp(editor.FontSize + delta, 8, 200);
            Defaults.Set("textFontSize", editor.FontSize);
            editor.ApplyFontSizeChange();
            editor.ResizeToFit();
            ov.ApplyTextFormattingToSelectedAnnotations();
            size.Text = ((int)editor.FontSize).ToString();
            ov.InvalidateVisual();
        }
        Repeat("−", () => ChangeSize(-1));
        Put(size, 26);
        Repeat("+", () => ChangeSize(1));
        x += 4;
        Separator();

        AddTextSwatch(ov, L("Fill"), 30, editor.BgEnabled, editor.BgColor, "textBgEnabled",
            Winshot.OverlayView.ColorPickerTarget.TextBg, 975, on => editor.BgEnabled = on);
        x += 6;
        AddTextSwatch(ov, L("Outline"), 50, editor.OutlineEnabled, editor.OutlineColor, "textOutlineEnabled",
            Winshot.OverlayView.ColorPickerTarget.TextOutline, 976, on => editor.OutlineEnabled = on);
        x += 6;
        AddTextSwatch(ov, L("Stroke"), 46, editor.GlyphStrokeEnabled, editor.GlyphStrokeColor, "textGlyphStrokeEnabled",
            Winshot.OverlayView.ColorPickerTarget.TextGlyphStroke, 977, on =>
            {
                editor.GlyphStrokeEnabled = on;
                ov.ApplyGlyphStrokeToLiveTextView();
            });

        if (!editor.IsEditing) return;
        Separator();
        cancelButton = Button("✕", _ => ov.CancelTextEditing(), bordered: false);
        confirmButton = Button("✓", _ => ov.CommitTextFieldIfNeeded(), bordered: false);
        cancelButton.Background = MacControls.Brush(MacColors.SystemRed.WithAlpha(0.8));
        confirmButton.Background = MacControls.Brush(MacColors.SystemGreen.WithAlpha(0.8));
        cancelButton.Foreground = confirmButton.Foreground = Brushes.White;
        cancelButton.FontWeight = confirmButton.FontWeight = FontWeights.Bold;
        confirmButton.FontSize = 12;
        AutomationProperties.SetName(cancelButton, L("Cancel"));
        AutomationProperties.SetName(confirmButton, L("Confirm"));
        Put(cancelButton, 28);
        x += 4;
        Put(confirmButton, 28);
        x += 8;
    }

    private static void TintTextButton(Button button, bool selected)
    {
        button.Background = selected ? MacControls.Brush(ToolbarLayout.AccentColor.WithAlpha(0.85)) : Brushes.Transparent;
        button.Foreground = MacControls.Brush(ToolbarLayout.IconColor.WithAlpha(selected ? 1 : 0.6));
    }

    private void AddTextSwatch(OverlayView ov, string title, double minWidth, bool on, Color color,
        string key, OverlayView.ColorPickerTarget target, int tag, Action<bool> apply)
    {
        Border? swatch = null;
        Toggle(title, minWidth, on, enabled =>
        {
            apply(enabled);
            Defaults.Set(key, enabled);
            if (swatch != null) swatch.Opacity = enabled ? 1 : 0.3;
            ov.ApplyTextBgOutlineToSelectedAnnotations();
            ov.InvalidateVisual();
        });
        x += 2;
        swatch = Swatch(ov, target, color, on, tag);
    }

    private static void OpenFontPicker(OverlayView ov, Button anchor)
    {
        if (PopoverHelper.ToggleClosedIfOpen()) return;
        var weakOverlay = new WeakReference<OverlayView>(ov);
        var picker = new FontPickerView(ov.TextEditor.FontFamily);
        picker.OnSelect = family =>
        {
            if (!weakOverlay.TryGetTarget(out var target)) return;
            target.TextEditor.FontFamily = family;
            Defaults.Set("textFontFamily", family);
            target.TextEditor.ApplyFontSizeChange();
            target.ApplyTextFormattingToSelectedAnnotations();
            target.RebuildToolbarLayout();
            target.InvalidateVisual();
            PopoverHelper.Dismiss();
        };
        PopoverHelper.Show(picker, picker.PreferredSize, new Rect(anchor.RenderSize), anchor, PopoverHelper.Edge.Top);
        picker.Dispatcher.BeginInvoke(picker.ScrollToTop);
    }

    private void AddMeasure(OverlayView ov)
    {
        if (ov.MeasureCalibration == null)
        {
            Segments(["px", "pt"], ov.CurrentMeasureInPoints ? 1 : 0, index =>
            {
                ov.CurrentMeasureInPoints = index == 1;
                Defaults.Set("measureInPoints", ov.CurrentMeasureInPoints);
                ov.InvalidateVisual();
            }, 30);
            x += 8;
        }

        string scaleTitle = ov.MeasureCalibration is { } calibration
            ? LF("Scale: %@", MeasureScalePopoverView.Symbol(calibration.Unit)) : L("Set Scale...");
        var scale = Button(MacControls.IconLabel("ruler", scaleTitle), ov.BeginMeasureScale);
        scale.ToolTip = L("Measure in mm, cm, m, inches or feet using something of known length in the image");
        AutomationProperties.SetName(scale, scaleTitle);
        scale.Tag = MeasureScaleButtonTag;
        tagged[MeasureScaleButtonTag] = scale;
        Put(scale);
        x += 8;

        Checkbox(L("Limit to selection"), ov.CurrentMeasureClampToSelection, on =>
        {
            ov.CurrentMeasureClampToSelection = on;
            Defaults.Set("measureClampToSelection", on);
        });
        Put(MacControls.Label(L("Hold 1 auto-vertical  ·  Hold 2 auto-horizontal"), 9.5, 0.3, 500));
        x += 8;
    }

    private void AddStamp(OverlayView ov)
    {
        if (EditingAnnotation?.IsCaptureStamp != true)
        {
            double size = EditingAnnotation is { } annotation ?
                Math.Max(annotation.BoundingRect.Width, annotation.BoundingRect.Height) : ov.CurrentStampSize;
            Slider(L("Size"), size, 16, 256, 80, 34, Pixels, value =>
            {
                Edit(ov, edited =>
                {
                    var rect = edited.BoundingRect;
                    double aspect = rect.Width / Math.Max(rect.Height, 1);
                    ResizeAnnotation(edited, aspect >= 1 ? value : value * aspect, aspect >= 1 ? value / aspect : value);
                });
                ov.SetActiveStampSize(value);
                ov.InvalidateVisual();
            });
            Separator();
        }

        foreach (string emoji in StampEmojis.Common)
        {
            var button = Button(EmojiPickerView.CreateEmoji(emoji, 18), _ =>
            {
                ov.CurrentStampImage = StampEmojis.RenderEmoji(emoji);
                ov.CurrentStampEmoji = emoji;
                ov.InvalidateVisual();
            }, bordered: false);
            AutomationProperties.SetName(button, emoji);
            Put(button, 26, 26);
        }
        x += 4;
        Separator();
        IconButton("face.smiling", L("More Emojis"), anchor =>
        {
            if (!PopoverHelper.ToggleClosedIfOpen()) ov.ShowEmojiPopover(anchor);
        });
        IconButton("photo", L("Load Image"), _ =>
        {
            var weakOverlay = new WeakReference<OverlayView>(ov);
            StampEmojis.LoadStampImage(image =>
            {
                if (!weakOverlay.TryGetTarget(out var target)) return;
                target.CurrentStampImage = image;
                target.CurrentStampEmoji = null;
                target.InvalidateVisual();
            });
        });
    }

    private void AddCensor(OverlayView ov)
    {
        var modes = Enum.GetValues<CensorMode>();
        var defaultMode = Defaults.Integer("censorMode");
        if (!Enum.IsDefined((CensorMode)defaultMode)) defaultMode = (int)CensorMode.Pixelate;
        Segments(modes.Select(mode => (object)mode.Label).ToArray(),
            EditingAnnotation is { } annotation ? (int)annotation.CensorMode : defaultMode, index =>
            {
                ov.CurrentCensorMode = modes[index];
                Defaults.Set("censorMode", (int)modes[index]);
                Edit(ov, edited =>
                {
                    edited.CensorMode = modes[index];
                    edited.BakedBlurNSImage = null;
                    edited.BakePixelate();
                });
                ov.InvalidateVisual();
            });
        Separator();
        Put(MacControls.Label(L("Draw:"), 9.5, 0.4, 500));
        x += 4;
        Segments([L("All"), L("Text Only")], Defaults.Bool("censorTextOnly") ? 1 : 0,
            index => Defaults.Set("censorTextOnly", index == 1));
        x += 4;
        Separator();
        Put(MacControls.Label(L("Auto:"), 9.5, 0.4, 500));
        x += 4;
        RedactButton(L("All Text"), ov.PerformRedactAllText);
        Grid? pii = null;
        double titleWidth = TextWidth(L("PII"), 10, 500) + 16;
        pii = MacControls.Segmented([L("PII"), "▾"], -1, index =>
        {
            if (index == 0) ov.PerformAutoRedact();
            else if (!PopoverHelper.ToggleClosedIfOpen() && pii != null) ov.ShowRedactTypePopover(new Rect(), pii);
        }, [titleWidth, 18], momentary: true);
        foreach (var button in pii.Children.OfType<ToggleButton>())
        {
            button.Focusable = false;
            if (Grid.GetColumn(button) == 1)
            {
                button.Padding = new Thickness(0);
                AutomationProperties.SetName(button, L("Redaction Types"));
            }
        }
        Put(pii, titleWidth + 18);
        x += 4;
        RedactButton(L("Faces"), ov.PerformRedactFaces);
        FaceDetection.Prepare();
        TextDetection.Prepare();
        RedactButton(L("People"), ov.PerformRedactPeople);
    }

    private void AddBeautify(OverlayView ov)
    {
        bool enabled = ov.BeautifyEnabled;
        bool isSnap = ov.SelectionIsWindowSnap;
        Checkbox(L("Beautify"), enabled, on =>
        {
            ov.SetBeautifyEnabled(on);
            ov.RebuildToolbarLayout();
        }, gap: 4);
        Separator();
        if (!isSnap)
        {
            Segments(["W", "R"], ov.BeautifyMode == BeautifyMode.Window ? 0 : 1, index =>
            {
                ov.BeautifyMode = index == 0 ? BeautifyMode.Window : BeautifyMode.Rounded;
                SaveBeautify(ov, "beautifyMode", (int)ov.BeautifyMode);
            }, 28).IsEnabled = enabled;
            Separator();
        }

        BeautifySlider(L("Padding"), ov.BeautifyPadding, 16, 96, enabled, value =>
        {
            ov.BeautifyPadding = value;
            SaveBeautify(ov, "beautifyPadding", value);
        });
        if (!isSnap)
            BeautifySlider(L("Radius"), ov.BeautifyCornerRadius, 0, 30, enabled, value =>
            {
                ov.BeautifyCornerRadius = value;
                SaveBeautify(ov, "beautifyCornerRadius", value);
            });
        BeautifySlider(L("Shadow"), ov.BeautifyShadowRadius, 0, 100, enabled, value =>
        {
            ov.BeautifyShadowRadius = value;
            SaveBeautify(ov, "beautifyShadowRadius", value);
        });
        Checkbox(L("Background"), ov.BeautifyBackgroundEnabled, on =>
        {
            ov.BeautifyBackgroundEnabled = on;
            Defaults.Set("beautifyBackgroundEnabled", on);
            ov.InvalidateBeautifyPreview();
            ov.RebuildToolbarLayout();
            ov.OnContentChanged?.Invoke();
        }, gap: 4).IsEnabled = enabled;

        bool usesBackground = enabled && ov.BeautifyBackgroundEnabled;
        if (ov.BeautifyStyleIndex == -1)
            BeautifySlider(L("Blur"), ov.BeautifyBackgroundBlur, 0, 50, usesBackground, value =>
            {
                ov.BeautifyBackgroundBlur = value;
                SaveBeautify(ov, "beautifyBgBlur", value);
            });

        Separator();
        x += 2;
        var sample = new Border { Width = 22, Height = 22, CornerRadius = new CornerRadius(4),
            Background = GradientPickerView.StyleBrush(ov.BeautifyStyleIndex, 22), IsHitTestVisible = false };
        tagged[995] = sample;
        var swatch = Button(sample, anchor =>
        {
            if (!PopoverHelper.ToggleClosedIfOpen()) ov.ShowBeautifyGradientPopover(anchor);
        }, bordered: false);
        swatch.IsEnabled = usesBackground;
        swatch.ToolTip = L("Gradient Style");
        AutomationProperties.SetName(swatch, L("Gradient Style"));
        Put(swatch, 22);
        x += 2;

        var chevron = Button(MacControls.Icon("chevron.down", 9), _ =>
        {
            if (!PopoverHelper.ToggleClosedIfOpen()) ov.ShowBeautifyGradientPopover(swatch);
        }, bordered: false);
        chevron.IsEnabled = usesBackground;
        AutomationProperties.SetName(chevron, L("Gradient Style"));
        Put(chevron, 14, 16);
        x += 4;
    }

    private static void SaveBeautify(OverlayView ov, string key, object value)
    {
        Defaults.SetObject(key, value);
        ov.InvalidateBeautifyPreview();
        ov.OnContentChanged?.Invoke();
    }

    public void UpdateBeautifySwatch(int styleIndex)
    {
        if (ViewWithTag(995) is Border border) border.Background = GradientPickerView.StyleBrush(styleIndex, 22);
    }

    public void UpdateSwatchColors()
    {
        if (OverlayView is not { } ov) return;
        SetSwatchColor(975, ov.TextEditor.BgColor);
        SetSwatchColor(976, ov.TextEditor.OutlineColor);
        SetSwatchColor(977, ov.TextEditor.GlyphStrokeColor);
        SetSwatchColor(978, CurrentTool == AnnotationTool.Loupe
            ? EditingAnnotation?.OutlineColor ?? ov.CurrentLoupeOutlineColor
            : EditingAnnotation?.OutlineColor ?? SavedOutlineColor);
    }

    private void SetSwatchColor(int tag, Color color)
    {
        if (ViewWithTag(tag) is Border border) border.Background = MacControls.Brush(color);
    }

    private Border Swatch(OverlayView ov, OverlayView.ColorPickerTarget target, Color color, bool on, int tag)
    {
        var swatch = new Border { Width = 18, Height = 18, CornerRadius = new CornerRadius(3),
            Background = MacControls.Brush(color), BorderThickness = new Thickness(1.5), Opacity = on ? 1 : 0.3,
            BorderBrush = MacControls.Brush(ToolbarLayout.IconColor.WithAlpha(0.4)), IsHitTestVisible = false };
        MacControls.ObserveColors(swatch, () => swatch.BorderBrush = MacControls.Brush(ToolbarLayout.IconColor.WithAlpha(0.4)));
        tagged[tag] = swatch;
        var button = Button(swatch, anchor =>
        {
            if (!PopoverHelper.ToggleClosedIfOpen()) ov.ShowColorPickerPopover(target, anchor);
        }, bordered: false);
        Put(button, 18, 18);
        return swatch;
    }

    private void Slider(string name, double value, double min, double max, double width, double valueWidth,
        Func<double, string> format, Action<double> change, bool enabled = true)
    {
        var nameLabel = MacControls.Label(name, 9.5, 0.4, 500);
        var preview = MacControls.Label(format(value), 10, 0.6, 500, true);
        if (!enabled) nameLabel.Opacity = preview.Opacity = 0.35;
        preview.TextAlignment = TextAlignment.Right;
        Put(nameLabel);
        x += 4;
        var slider = MacControls.Slider(value, min, max, updated =>
        {
            preview.Text = format(updated);
            change(updated);
        }, width);
        slider.Focusable = false;
        slider.IsEnabled = enabled;
        AutomationProperties.SetName(slider, name);
        Put(slider);
        x += 4;
        Put(preview, valueWidth);
    }

    private void BeautifySlider(string name, double value, double min, double max, bool enabled, Action<double> change)
    {
        Put(MacControls.Label(name, 9, enabled ? 0.5 : 0.22, 500));
        x += 3;
        var slider = MacControls.Slider(value, min, max, change, 60);
        slider.Focusable = false;
        slider.IsEnabled = enabled;
        AutomationProperties.SetName(slider, name);
        Put(slider, height: 18);
        x += 4;
    }

    private CheckBox Checkbox(string title, bool on, Action<bool> change, string? tooltip = null, double gap = 8)
    {
        var checkbox = MacControls.Checkbox(title, on, change);
        checkbox.Focusable = false;
        checkbox.ToolTip = tooltip;
        Put(checkbox);
        x += gap;
        return checkbox;
    }

    private void Toggle(string title, double minWidth, bool on, Action<bool> change)
    {
        var toggle = MacControls.Toggle(title, on, change);
        toggle.Focusable = false;
        toggle.MinWidth = minWidth;
        Put(toggle);
    }

    private Grid Segments(IReadOnlyList<object> content, int selected, Action<int> change, double? equalWidth = null)
    {
        var widths = equalWidth is { } w ? Enumerable.Repeat(w, content.Count).ToArray() : null;
        var grid = MacControls.Segmented(content, selected, change, widths);
        foreach (var button in grid.Children.OfType<ToggleButton>())
        {
            button.Focusable = false;
            if (button.Content is FrameworkElement) button.Padding = new Thickness(0);
        }
        Put(grid);
        return grid;
    }

    private static Button Button(object content, Action<Button> change, bool bordered = true, double minWidth = 0)
    {
        var button = MacControls.Button(content, change, bordered);
        button.Focusable = false;
        button.MinWidth = minWidth;
        if (!bordered) button.Padding = new Thickness(0);
        return button;
    }

    private void IconButton(string icon, string tooltip, Action<Button> change)
    {
        var button = Button(MacControls.Icon(icon, 14), change, bordered: false);
        button.ToolTip = tooltip;
        AutomationProperties.SetName(button, tooltip);
        Put(button, 28, 26);
        x += 2;
    }

    private void Repeat(string title, Action action)
    {
        var button = MacControls.Repeat(title, action);
        button.Focusable = false;
        button.FontSize = 14;
        button.Background = Brushes.Transparent;
        button.Padding = new Thickness(0);
        Put(button, 20);
    }

    private void RedactButton(string title, Action action)
    {
        var button = Button(title, _ => action());
        button.FontSize = 10;
        Put(button);
        x += 4;
    }

    private void Separator()
    {
        var divider = new Border { Width = 1, Height = 18, IsHitTestVisible = false };
        MacControls.Theme(divider);
        divider.SetResourceReference(Border.BackgroundProperty, "MacSurface");
        MacControls.Place(this, divider, x + 6, 8);
        x += 13;
    }

    private void Put(FrameworkElement view, double width = double.NaN, double height = double.NaN)
    {
        if (!double.IsNaN(width)) view.Width = width;
        if (!double.IsNaN(height)) view.Height = height;
        view.Measure(new Size(double.PositiveInfinity, RowHeight));
        var size = view.DesiredSize;
        MacControls.Place(this, view, x, (RowHeight - size.Height) / 2);
        x += size.Width;
    }

    private double TextWidth(string title, double size, int weight) =>
        Math.Ceiling(MacControls.Format(title, this, size, Colors.Black, weight).Width);

    private static string Pixels(double value) => $"{(int)value}px";

    private static void ResizeAnnotation(Annotation annotation, double width, double height)
    {
        var rect = annotation.BoundingRect;
        var center = new Point(rect.Left + rect.Width / 2, rect.Top + rect.Height / 2);
        annotation.StartPoint = new Point(center.X - width / 2, center.Y - height / 2);
        annotation.EndPoint = new Point(center.X + width / 2, center.Y + height / 2);
    }

    private static object LineSample(LineStyle lineStyle) => new SampleView(L(lineStyle.ToString()), 28, (dc, color) =>
    {
        var pen = new Pen(MacControls.Brush(color), 2)
        {
            StartLineCap = PenLineCap.Round,
            EndLineCap = PenLineCap.Round
        };
        lineStyle.Apply(pen);
        pen.Freeze();
        dc.DrawLine(pen, new Point(4, 8), new Point(24, 8));
    });

    private static object ShapeSample(RectFillStyle style, bool oval) => new SampleView(L(style.ToString()), 22, (dc, color) =>
    {
        var pen = style == RectFillStyle.Fill ? null : MacControls.Pen(color, 1.5);
        var fill = style == RectFillStyle.Stroke ? null : MacControls.Brush(
            style == RectFillStyle.StrokeAndFill ? color.WithAlpha(0.4) : color);
        if (oval) dc.DrawEllipse(fill, pen, new Point(11, 8), 8, 6);
        else dc.DrawRoundedRectangle(fill, pen, new Rect(3, 2, 16, 12), 2, 2);
    });

    private static object ArrowSample(ArrowStyle style) => new SampleView(L(style.ToString()), 24, (dc, color) =>
    {
        var pen = MacControls.Pen(color, style == ArrowStyle.Thick ? 2.5 : 1.5);
        var fill = MacControls.Brush(color);
        if (style == ArrowStyle.Sketchy)
        {
            var geometry = new StreamGeometry();
            using (var path = geometry.Open())
            {
                path.BeginFigure(new Point(3, 8.5), false, false);
                path.BezierTo(new Point(8, 9.6), new Point(10, 6.4), new Point(14.5, 7.7), true, true);
                path.BeginFigure(new Point(20, 8), false, false);
                path.BezierTo(new Point(17.5, 6.6), new Point(16.4, 5.8), new Point(14.5, 4.5), true, true);
                path.BeginFigure(new Point(20, 8), false, false);
                path.BezierTo(new Point(17.5, 9.6), new Point(16.6, 10.4), new Point(14.5, 11.5), true, true);
            }
            geometry.Freeze();
            dc.DrawGeometry(null, MacControls.Pen(color, 1.6), geometry);
            return;
        }

        double start = style == ArrowStyle.Double ? 7 : style == ArrowStyle.Tail ? 5.6 : 3;
        double end = style == ArrowStyle.Thick ? 15 : style == ArrowStyle.Open ? 21 : 17;
        dc.DrawLine(pen, new Point(start, 8), new Point(end, 8));
        if (style == ArrowStyle.Open)
        {
            dc.DrawLine(pen, new Point(16, 5), new Point(21, 8));
            dc.DrawLine(pen, new Point(21, 8), new Point(16, 11));
        }
        else if (style == ArrowStyle.Thick)
            dc.DrawGeometry(fill, null, MacControls.Polygon(new(21, 8), new(14, 3), new(14, 13)));
        else
            dc.DrawGeometry(fill, null, MacControls.Polygon(new(21, 8), new(16, 5), new(16, 11)));

        if (style == ArrowStyle.Double)
            dc.DrawGeometry(fill, null, MacControls.Polygon(new(3, 8), new(8, 5), new(8, 11)));
        if (style == ArrowStyle.Tail) dc.DrawEllipse(fill, null, new Point(3, 8), 2.6, 2.6);
    });

    private sealed class SampleView : FrameworkElement
    {
        private readonly Action<DrawingContext, Color> draw;

        public SampleView(string name, double width, Action<DrawingContext, Color> draw)
        {
            AutomationProperties.SetName(this, name);
            Width = width;
            Height = 16;
            this.draw = draw;
            MacControls.ObserveColors(this, InvalidateVisual);
        }

        protected override void OnRender(DrawingContext dc) => draw(dc, ToolbarLayout.IconColor);
    }
}
