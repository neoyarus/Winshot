using System.Windows.Controls;
using System.Windows.Documents;

namespace Winshot;

public interface TextEditingCanvas
{
    Point ViewToCanvas(Point point);
    Point CanvasToView(Point point);
    Color OpacityAppliedColor(AnnotationTool tool);
    double CurrentStrokeWidth { get; }
    List<Annotation> Annotations { get; set; }
    List<UndoEntry> UndoStack { get; set; }
    List<UndoEntry> RedoStack { get; set; }
    Color CurrentColor { get; }
}

public sealed class TextEditingController
{
    private const double Inset = 4;
    private Canvas? parent;
    private TextEditingCanvas? currentCanvas;
    private Point origin;
    private double viewScaleX = 1;
    private double viewScaleY = 1;
    private LiveTextView? view;

    public double FontSize { get; set; } = Defaults.Double("textFontSize", 20);
    public bool Bold { get; set; }
    public bool Italic { get; set; }
    public bool Underline { get; set; }
    public bool Strikethrough { get; set; }
    public TextAlignment Alignment { get; set; }
    public string FontFamily { get; set; } = Defaults.String("textFontFamily", "System");
    public bool BgEnabled { get; set; } = Defaults.Bool("textBgEnabled");
    public bool OutlineEnabled { get; set; } = Defaults.Bool("textOutlineEnabled");
    public bool GlyphStrokeEnabled { get; set; } = Defaults.Bool("textGlyphStrokeEnabled");
    public Color BgColor { get; set; } = Defaults.Color("textBgColor") ?? Colors.Black.WithAlpha(.5);
    public Color OutlineColor { get; set; } = Defaults.Color("textOutlineColor") ?? Colors.White;
    public Color GlyphStrokeColor { get; set; } = Defaults.Color("textGlyphStrokeColor") ?? Colors.White;
    public ScopedUndoTextView? TextView => view;
    public ScrollViewer? ScrollView => view?.Template?.FindName("PART_ContentHost", view) as ScrollViewer;
    public bool IsEditing => view is not null;
    public Annotation? EditingAnnotation { get; set; }
    public event Action? EditingEnded;

    private double SafeFontSize => SavedCaptureValidation.Bounded(FontSize, 1, 4096, 20);
    private double MinimumHeight => Math.Max(28, SafeFontSize + 12);

    public Typeface CurrentFont() => ApplyBoldItalic(
        new Typeface(OutlineTextRenderer.Font(FontFamily), FontStyles.Normal, FontWeights.Normal, FontStretches.Normal), Bold, Italic);

    public Typeface ApplyBoldItalic(Typeface font, bool bold, bool italic) =>
        new(font.FontFamily, italic ? FontStyles.Italic : FontStyles.Normal, bold ? FontWeights.Bold : FontWeights.Normal, font.Stretch);

    public void Show(Canvas parentView, Point canvasPoint, Color color, string? existingText,
        Rect existingFrame, TextEditingCanvas canvas)
    {
        var richText = EditingAnnotation?.AttributedText;
        if (richText is null && existingText is not null)
            richText = new AttributedText([new AttributedTextRun(existingText, FontFamily, SafeFontSize,
                Bold, Italic, Underline, Strikethrough, color)], Alignment);
        ShowRichText(parentView, canvasPoint, color, richText, existingFrame, canvas);
    }

    public void ShowRichText(Canvas parentView, Point canvasPoint, Color color, AttributedText? existingText,
        Rect existingFrame, TextEditingCanvas canvas)
    {
        Dismiss();
        if (EditingAnnotation is { } previous && canvas.Annotations.Contains(previous))
            canvas.Annotations = canvas.Annotations.Where(a => a != previous).ToList();
        parent = parentView;
        currentCanvas = canvas;
        bool reediting = !existingFrame.IsZeroSize;
        origin = reediting ? existingFrame.TopLeft : canvasPoint;
        var topLeft = canvas.CanvasToView(origin);
        var unit = canvas.CanvasToView(origin + new Vector(1, 1)) - topLeft;
        viewScaleX = unit.X > 0 && double.IsFinite(unit.X) ? unit.X : 1;
        viewScaleY = unit.Y > 0 && double.IsFinite(unit.Y) ? unit.Y : 1;

        var document = existingText?.ToDocument() ?? AttributedText.NewDocument();
        if (document.Blocks.Count == 0)
            document.Blocks.Add(new Paragraph { Margin = new Thickness(0) });
        document.TextAlignment = Alignment;
        foreach (Block paragraph in document.Blocks)
            paragraph.TextAlignment = Alignment;
        var typeface = CurrentFont();
        view = new LiveTextView(this, document)
        {
            Width = reediting ? existingFrame.Width : 200,
            Height = reediting ? Math.Max(MinimumHeight, existingFrame.Height) : MinimumHeight,
            BorderThickness = new Thickness(0),
            Padding = new Thickness(0),
            Background = Brushes.Transparent,
            FontFamily = typeface.FontFamily,
            FontStyle = typeface.Style,
            FontWeight = typeface.Weight,
            FontSize = SafeFontSize,
            Foreground = color.ToBrush(),
            CaretBrush = color.ToBrush(),
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            VerticalScrollBarVisibility = ScrollBarVisibility.Disabled,
            AcceptsReturn = true,
            LayoutTransform = new ScaleTransform(viewScaleX, viewScaleY)
        };
        document.FontFamily = typeface.FontFamily;
        document.FontSize = SafeFontSize;
        document.FontStyle = typeface.Style;
        document.FontWeight = typeface.Weight;
        document.Foreground = color.ToBrush();
        Canvas.SetLeft(view, topLeft.X);
        Canvas.SetTop(view, topLeft.Y);
        Panel.SetZIndex(view, int.MaxValue);
        parent.Children.Add(view);
        parent.PreviewMouseDown += OnOutsideClick;
        view.PreviewKeyDown += OnEditingKey;
        view.TextChanged += OnTextChanged;
        view.CaretPosition = view.Document.ContentEnd.GetInsertionPosition(LogicalDirection.Backward) ?? view.Document.ContentStart;
        if (existingText is null)
            view.Selection.ApplyPropertyValue(Inline.TextDecorationsProperty, OutlineTextRenderer.Decorations(Underline, Strikethrough));
        view.DiscardUndoHistory();
        view.Focus();
        ResizeToFit();
    }

    public void Show(Canvas parentView, Point canvasPoint, Color color, TextEditingCanvas canvas) =>
        Show(parentView, canvasPoint, color, null, default, canvas);

    public void Edit(Canvas parentView, Annotation annotation, TextEditingCanvas canvas)
    {
        if (annotation.Tool != AnnotationTool.Text)
            return;
        if (IsEditing)
            Commit(canvas);
        EditingAnnotation = annotation;
        RestoreState(annotation);
        Show(parentView, annotation.TextDrawRect.TopLeft, annotation.Color, annotation.Text, annotation.TextDrawRect, canvas);
    }

    public void ToggleBold()
    {
        Bold = !Bold;
        ApplyToSelection(TextElement.FontWeightProperty, Bold ? FontWeights.Bold : FontWeights.Normal);
    }

    public void ToggleItalic()
    {
        Italic = !Italic;
        ApplyToSelection(TextElement.FontStyleProperty, Italic ? FontStyles.Italic : FontStyles.Normal);
    }

    public void ToggleUnderline()
    {
        Underline = !Underline;
        ToggleDecoration(TextDecorationLocation.Underline, TextDecorations.Underline[0]);
    }

    public void ToggleStrikethrough()
    {
        Strikethrough = !Strikethrough;
        ToggleDecoration(TextDecorationLocation.Strikethrough, TextDecorations.Strikethrough[0]);
    }

    private void ToggleDecoration(TextDecorationLocation location, TextDecoration decoration)
    {
        if (view is null)
            return;
        var range = SelectionOrAll(view);
        var start = range.Start;
        var end = range.End;
        var spans = new List<(TextPointer Start, TextPointer End, TextDecorationCollection Decorations)>();
        for (var pos = start; pos.CompareTo(end) < 0;)
        {
            var next = pos.GetNextContextPosition(LogicalDirection.Forward);
            if (next is null)
                break;
            if (next.CompareTo(end) > 0)
                next = end;
            if (pos.GetPointerContext(LogicalDirection.Forward) == TextPointerContext.Text)
            {
                var current = new TextRange(pos, next).GetPropertyValue(Inline.TextDecorationsProperty) as TextDecorationCollection;
                var changed = new TextDecorationCollection();
                bool found = false;
                if (current is not null)
                {
                    foreach (var item in current)
                    {
                        if (item.Location == location)
                            found = true;
                        else
                            changed.Add(item);
                    }
                }
                if (!found)
                    changed.Add(decoration);
                spans.Add((pos, next, changed));
            }
            pos = next;
        }

        view.BeginChange();
        try
        {
            foreach (var (from, to, decorations) in spans)
                new TextRange(from, to).ApplyPropertyValue(Inline.TextDecorationsProperty, decorations);
            if (view.Selection.IsEmpty)
                view.Selection.ApplyPropertyValue(Inline.TextDecorationsProperty, OutlineTextRenderer.Decorations(Underline, Strikethrough));
        }
        finally { view.EndChange(); }
        view.Focus();
        ResizeToFit();
    }

    public void ApplyAlignment()
    {
        if (view is null)
            return;
        new TextRange(view.Document.ContentStart, view.Document.ContentEnd).ApplyPropertyValue(Block.TextAlignmentProperty, Alignment);
        view.Document.TextAlignment = Alignment;
        view.Focus();
        ResizeToFit();
    }

    public void ApplyFontSizeChange()
    {
        if (view is null)
            return;
        var typeface = CurrentFont();
        var range = SelectionOrAll(view);
        view.BeginChange();
        try
        {
            range.ApplyPropertyValue(TextElement.FontSizeProperty, SafeFontSize);
            range.ApplyPropertyValue(TextElement.FontFamilyProperty, typeface.FontFamily);
            range.ApplyPropertyValue(TextElement.FontStyleProperty, typeface.Style);
            range.ApplyPropertyValue(TextElement.FontWeightProperty, typeface.Weight);
        }
        finally { view.EndChange(); }
        ResizeToFit();
    }

    public void ApplyColorToLiveText(Color color)
    {
        if (view is null)
            return;
        view.CaretBrush = color.ToBrush();
        ApplyToSelection(TextElement.ForegroundProperty, color.ToBrush());
    }

    private static TextRange SelectionOrAll(ScopedUndoTextView textView) => textView.Selection.IsEmpty &&
        textView.Document.ContentStart.CompareTo(textView.Document.ContentEnd) != 0
        ? new TextRange(textView.Document.ContentStart, textView.Document.ContentEnd) : textView.Selection;

    private void ApplyToSelection(DependencyProperty property, object value)
    {
        if (view is null)
            return;
        view.BeginChange();
        try
        {
            SelectionOrAll(view).ApplyPropertyValue(property, value);
            if (view.Selection.IsEmpty)
                view.Selection.ApplyPropertyValue(property, value);
        }
        finally { view.EndChange(); }
        view.Focus();
        ResizeToFit();
    }

    public void Commit(TextEditingCanvas canvas)
    {
        if (view is null)
            return;
        var richText = AttributedText.FromDocument(view.Document);
        if (richText.Text.Length > 0)
        {
            var ink = canvas.OpacityAppliedColor(AnnotationTool.Text);
            var measured = OutlineTextRenderer.Format(richText, view.Width - Inset * 2, SafeFontSize, ink, pixelsPerDip: 2);
            double width = Math.Max(20, Math.Min(view.Width, Math.Ceiling(measured.WidthIncludingTrailingWhitespace) + Inset * 2));
            double height = Math.Max(MinimumHeight, Math.Ceiling(measured.Height) + Inset * 2);
            var topLeft = new Point(Canvas.GetLeft(view), Canvas.GetTop(view));
            Rect frame = new(canvas.ViewToCanvas(topLeft),
                canvas.ViewToCanvas(topLeft + new Vector(width * viewScaleX, height * viewScaleY)));
            if (SavedCaptureValidation.CanRenderText(frame.Size))
            {
                var annotation = new Annotation(AnnotationTool.Text, frame.TopLeft, frame.BottomRight, ink, canvas.CurrentStrokeWidth)
                {
                    AttributedText = richText, Text = richText.Text, TextDrawRect = frame, FontSize = SafeFontSize,
                    IsBold = Bold, IsItalic = Italic, IsUnderline = Underline, IsStrikethrough = Strikethrough,
                    FontFamilyName = FontFamily == "System" ? null : FontFamily, TextAlignment = Alignment,
                    TextBgColor = BgEnabled ? BgColor : null, TextOutlineColor = OutlineEnabled ? OutlineColor : null,
                    TextGlyphStrokeColor = GlyphStrokeEnabled ? GlyphStrokeColor : null,
                    TextImage = OutlineTextRenderer.RenderImage(richText, frame.Size, Inset, GlyphStrokeEnabled ? GlyphStrokeColor : null, SafeFontSize, ink)
                };
                canvas.UndoStack.Add(new UndoEntry.Added(annotation));
                canvas.RedoStack.Clear();
                canvas.Annotations = [.. canvas.Annotations, annotation];
            }
        }
        EditingAnnotation = null;
        FinishEditing();
    }

    public void Cancel(TextEditingCanvas canvas)
    {
        if (EditingAnnotation is { } annotation)
            canvas.Annotations = [.. canvas.Annotations, annotation];
        EditingAnnotation = null;
        FinishEditing();
    }

    public void Dismiss()
    {
        if (view is null)
            return;
        view.TextChanged -= OnTextChanged;
        view.PreviewKeyDown -= OnEditingKey;
        view.DiscardUndoHistory();
        parent!.PreviewMouseDown -= OnOutsideClick;
        parent.Children.Remove(view);
        parent = null;
        currentCanvas = null;
        view = null;
    }

    private void FinishEditing()
    {
        var host = parent;
        Dismiss();
        host?.Focus();
        EditingEnded?.Invoke();
    }

    public void ResizeToFit()
    {
        if (view is null)
            return;
        var text = AttributedText.FromDocument(view.Document);
        var formatted = OutlineTextRenderer.Format(text, view.Width - Inset * 2, SafeFontSize);
        var height = Math.Max(MinimumHeight, Math.Ceiling(formatted.Height) + Inset * 2);
        if (text.Text.EndsWith('\n'))
            height += SafeFontSize;
        view.Height = height;
        view.InvalidateVisual();
    }

    public void RestoreState(Annotation annotation)
    {
        FontSize = annotation.FontSize;
        Bold = annotation.IsBold;
        Italic = annotation.IsItalic;
        Underline = annotation.IsUnderline;
        Strikethrough = annotation.IsStrikethrough;
        FontFamily = annotation.FontFamilyName ?? "System";
        Alignment = annotation.TextAlignment;
        BgEnabled = annotation.TextBgColor is not null;
        if (annotation.TextBgColor is { } background)
            BgColor = background;
        OutlineEnabled = annotation.TextOutlineColor is not null;
        if (annotation.TextOutlineColor is { } outline)
            OutlineColor = outline;
        GlyphStrokeEnabled = annotation.TextGlyphStrokeColor is not null;
        if (annotation.TextGlyphStrokeColor is { } glyph)
            GlyphStrokeColor = glyph;
    }

    private void OnTextChanged(object sender, TextChangedEventArgs e) => ResizeToFit();

    private void OnEditingKey(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Escape && currentCanvas is { } canvas)
        {
            e.Handled = true;
            Cancel(canvas);
        }
    }

    private void OnOutsideClick(object sender, MouseButtonEventArgs e)
    {
        if (view is null || currentCanvas is null)
            return;
        var point = e.GetPosition(view);
        if (!new Rect(new Point(), view.RenderSize).Contains(point))
            Commit(currentCanvas);
    }

    private sealed class LiveTextView(TextEditingController controller, FlowDocument document) : ScopedUndoTextView(document)
    {
        protected override void OnRender(DrawingContext dc)
        {
            if (controller.BgEnabled || controller.OutlineEnabled)
            {
                Pen? outline = controller.OutlineEnabled ? new Pen(controller.OutlineColor.ToBrush(), 2) : null;
                dc.DrawRoundedRectangle(controller.BgEnabled ? controller.BgColor.ToBrush() : null,
                    outline, new Rect(new Point(), RenderSize).InsetBy(-Inset, -Inset), 4, 4);
            }
            base.OnRender(dc);
            if (controller.GlyphStrokeEnabled && RenderSize.Width > Inset * 2)
            {
                var richText = AttributedText.FromDocument(Document);
                var text = OutlineTextRenderer.Format(richText, RenderSize.Width - Inset * 2, controller.SafeFontSize,
                    pixelsPerDip: VisualTreeHelper.GetDpi(this).PixelsPerDip);
                OutlineTextRenderer.DrawOutline(dc, text, new Point(Inset, Inset), controller.GlyphStrokeColor, controller.SafeFontSize);
            }
        }
    }
}
