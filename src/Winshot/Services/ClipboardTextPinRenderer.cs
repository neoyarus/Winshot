using System.Globalization;
using System.Text;
using System.Text.RegularExpressions;
using System.Windows.Documents;
using TextList = System.Windows.Documents.List;

namespace Winshot;

public static partial class ClipboardTextPinRenderer
{
    public const int MaxCharacters = 20_000;
    private const double HorizontalPadding = 24, VerticalPadding = 22;
    private const double MaxPointArea = 24_000_000;
    private static readonly HashSet<string> BlockTags =
    [
        "p", "div", "pre", "blockquote", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "table", "hr"
    ];

    public static string TruncatedForPinning(string text)
    {
        if (text.Length <= MaxCharacters) return text;
        var enumerator = StringInfo.GetTextElementEnumerator(text);
        for (int count = 0; enumerator.MoveNext(); count++)
            if (count == MaxCharacters) return text[..enumerator.ElementIndex] + "\n…";
        return text;
    }

    public static byte[] SanitizedHTML(byte[] data) => ClipboardHTML.Sanitized(data, MaxCharacters);

    public static FlowDocument? AttributedStringFromHTML(byte[] data)
    {
        if (ClipboardHTML.Parse(data, MaxCharacters) is not { } root) return null;
        var document = NewDocument();
        AddBlocks(document.Blocks, root.Children, preserveSpace: false);
        return document;
    }

    public static FlowDocument? AttributedStringFromRTF(byte[] data)
    {
        if (data.Length == 0 || data.Length > ClipboardHTML.MaximumInputBytes ||
            !data.AsSpan().StartsWith(@"{\rtf"u8)) return null;
        try
        {
            var document = NewDocument();
            var range = new TextRange(document.ContentStart, document.ContentEnd);
            using var input = new MemoryStream(data, writable: false);
            range.Load(input, DataFormats.Rtf);
            string text = range.Text;
            if (text.Length > MaxCharacters)
            {
                int remaining = ClipboardHTML.TruncateUtf16(text, MaxCharacters).Length;
                var cursor = document.ContentStart;
                while (cursor is not null && remaining >= 0)
                {
                    // TextPointer offsets count structural edges as well as characters.
                    if (cursor.GetPointerContext(LogicalDirection.Forward) == TextPointerContext.Text)
                    {
                        int length = cursor.GetTextRunLength(LogicalDirection.Forward);
                        if (length > remaining)
                        {
                            var cut = cursor.GetPositionAtOffset(remaining, LogicalDirection.Forward);
                            if (cut is not null) new TextRange(cut, document.ContentEnd).Text = "\n…";
                            break;
                        }
                        remaining -= length;
                    }
                    else if (cursor.GetAdjacentElement(LogicalDirection.Backward) is LineBreak or Paragraph)
                        remaining -= 2;
                    cursor = cursor.GetNextContextPosition(LogicalDirection.Forward);
                }
            }
            NormalizeSpacing(document.Blocks);
            return document;
        }
        catch (Exception ex) when (ex is ArgumentException or InvalidOperationException or IOException or FormatException)
        {
            return null;
        }
    }

    public static FlowDocument PlainAttributedString(string text)
    {
        var document = NewDocument();
        document.FontFamily = UIFonts.Monospaced;
        document.FontSize = 18;
        document.Blocks.Add(new Paragraph(new Run(TruncatedForPinning(text))) { Margin = new Thickness(0) });
        return document;
    }

    public static bool ContainsAttachments(FlowDocument document)
    {
        for (TextPointer? pointer = document.ContentStart; pointer is not null && pointer.CompareTo(document.ContentEnd) < 0;
            pointer = pointer.GetNextContextPosition(LogicalDirection.Forward))
            if (pointer.GetPointerContext(LogicalDirection.Forward) == TextPointerContext.EmbeddedElement) return true;
        return false;
    }

    public static BitmapSource? Render(string text, Color? fallbackBackground = null)
    {
        if (string.IsNullOrWhiteSpace(text)) return null;
        var limits = Limits();
        var formatted = new FormattedText(TruncatedForPinning(text), CultureInfo.CurrentUICulture, FlowDirection.LeftToRight,
            UIFonts.Typeface(mono: true), 18, Brushes.Black, limits.Scale) { MaxTextWidth = limits.Width };
        Size size = ImageSize(formatted.WidthIncludingTrailingWhitespace, formatted.Height, limits.Height);
        return BitmapUtil.Render(size, limits.Scale, dc =>
        {
            var frame = new Rect(size);
            dc.DrawRectangle((fallbackBackground ?? Colors.White).ToBrush(), null, frame);
            dc.PushClip(new RectangleGeometry(new Rect(HorizontalPadding, VerticalPadding,
                Math.Max(1, size.Width - 2 * HorizontalPadding), Math.Max(1, size.Height - 2 * VerticalPadding))));
            dc.DrawText(formatted, new Point(HorizontalPadding, VerticalPadding));
            dc.Pop();
        });
    }

    public static BitmapSource? Render(FlowDocument document, Color? fallbackBackground = null)
    {
        if (string.IsNullOrWhiteSpace(new TextRange(document.ContentStart, document.ContentEnd).Text) &&
            !ContainsAttachments(document)) return null;
        var limits = Limits();
        var paginator = ((IDocumentPaginatorSource)document).DocumentPaginator;
        double width = limits.Width + 2 * HorizontalPadding;
        paginator.PageSize = new Size(width, limits.Height);
        var page = paginator.GetPage(0);
        if (page == DocumentPage.Missing) return null;
        var bounds = InkBounds(page.Visual);
        if (bounds.IsEmpty) bounds = VisualTreeHelper.GetDescendantBounds(page.Visual);
        if (bounds.IsEmpty || bounds.Width <= 0 || bounds.Height <= 0) return null;
        var size = ImageSize(Math.Min(limits.Width, bounds.Right - HorizontalPadding),
            bounds.Bottom - VerticalPadding, limits.Height);
        Color background = DominantBackground(document) ?? fallbackBackground ?? Colors.White;

        // The page visual has already been laid out by the paginator. Clip only the output canvas.
        var brush = new VisualBrush(page.Visual)
        {
            Stretch = Stretch.None,
            AlignmentX = AlignmentX.Left,
            AlignmentY = AlignmentY.Top,
            ViewboxUnits = BrushMappingMode.Absolute,
            Viewbox = new Rect(size),
            ViewportUnits = BrushMappingMode.Absolute,
            Viewport = new Rect(size)
        };
        return BitmapUtil.Render(size, limits.Scale, dc =>
        {
            dc.DrawRectangle(background.ToBrush(), null, new Rect(size));
            dc.DrawRectangle(brush, null, new Rect(size));
        });
    }

    private static Rect InkBounds(Visual page)
    {
        Rect bounds = Rect.Empty;
        VisitVisual(page);
        return bounds;

        void VisitVisual(Visual visual)
        {
            if (VisualTreeHelper.GetDrawing(visual) is { } drawing)
                VisitDrawing(drawing, Matrix.Identity, visual == page ? null : visual.TransformToAncestor(page));
            for (int i = 0; i < VisualTreeHelper.GetChildrenCount(visual); i++)
                if (VisualTreeHelper.GetChild(visual, i) is Visual child) VisitVisual(child);
        }

        void VisitDrawing(Drawing drawing, Matrix transform, GeneralTransform? toPage)
        {
            if (drawing is DrawingGroup group)
            {
                Matrix next = group.Transform?.Value ?? Matrix.Identity;
                next.Append(transform);
                foreach (var child in group.Children) VisitDrawing(child, next, toPage);
                return;
            }
            if (drawing is not (GlyphRunDrawing or ImageDrawing) || drawing.Bounds.IsEmpty) return;
            Rect ink = new MatrixTransform(transform).TransformBounds(drawing.Bounds);
            bounds.Union(toPage?.TransformBounds(ink) ?? ink);
        }
    }

    private static (double Width, double Height, double Scale) Limits()
    {
        var screen = ScreenInfo.Preferred;
        Rect work = screen?.WindowWorkArea ?? new Rect(0, 0, 1440, 900);
        return (Math.Max(320, Math.Min(980, work.Width * .72)), Math.Max(240, work.Height * .82), screen?.Scale ?? 1);
    }

    private static Size ImageSize(double contentWidth, double contentHeight, double maxHeight)
    {
        double width = Math.Max(2 * HorizontalPadding + 1, Math.Ceiling(contentWidth + 2 * HorizontalPadding));
        double height = Math.Max(2 * VerticalPadding + 1, Math.Min(maxHeight, Math.Ceiling(contentHeight + 2 * VerticalPadding)));
        if (width * height <= MaxPointArea) return new Size(width, height);
        double scale = Math.Sqrt(MaxPointArea / (width * height));
        return new Size(Math.Max(320, Math.Floor(width * scale)), Math.Max(180, Math.Floor(height * scale)));
    }

    private static FlowDocument NewDocument() => new()
    {
        FontFamily = UIFonts.System,
        FontSize = 16,
        Foreground = Brushes.Black,
        PagePadding = new Thickness(HorizontalPadding, VerticalPadding, HorizontalPadding, VerticalPadding),
        ColumnWidth = double.PositiveInfinity,
        IsHyphenationEnabled = false
    };

    private static void AddBlocks(BlockCollection blocks, IEnumerable<ClipboardHTML.Node> nodes, bool preserveSpace)
    {
        Paragraph? paragraph = null;
        foreach (var node in nodes)
        {
            if (node.Tag.Length == 0)
            {
                paragraph = null;
                AddBlocks(blocks, node.Children, preserveSpace);
                continue;
            }
            if (!BlockTags.Contains(node.Tag))
            {
                if (paragraph is null && node.Tag == "#text" && string.IsNullOrWhiteSpace(node.Text)) continue;
                if (paragraph is null)
                {
                    paragraph = new Paragraph { Margin = new Thickness(0) };
                    blocks.Add(paragraph);
                }
                AddInline(paragraph.Inlines, node, preserveSpace);
                continue;
            }
            paragraph = null;
            Block block = BlockFor(node, preserveSpace);
            ApplyStyle(block, node);
            blocks.Add(block);
        }
    }

    private static Block BlockFor(ClipboardHTML.Node node, bool preserveSpace)
    {
        if (node.Tag is "ol" or "ul")
        {
            var list = new TextList
            {
                MarkerStyle = node.Tag == "ul" ? TextMarkerStyle.Disc : TextMarkerStyle.Decimal,
                StartIndex = Number(node, "start"),
                Margin = new Thickness(0, 0, 0, 12),
                Padding = new Thickness(26, 0, 0, 0)
            };
            foreach (var child in node.Children.Where(child => child.Tag == "li"))
            {
                var item = new ListItem();
                AddBlocks(item.Blocks, child.Children, preserveSpace);
                ApplyStyle(item, child);
                list.ListItems.Add(item);
            }
            return list;
        }

        if (node.Tag == "table")
        {
            var table = new Table { CellSpacing = 0, Margin = new Thickness(0, 0, 0, 8) };
            var group = new TableRowGroup();
            table.RowGroups.Add(group);
            var rows = node.Children.SelectMany(child => child.Tag is "thead" or "tbody" or "tfoot" ? child.Children : [child]);
            foreach (var rowNode in rows.Where(child => child.Tag == "tr"))
            {
                var row = new TableRow();
                ApplyStyle(row, rowNode);
                group.Rows.Add(row);
                foreach (var cellNode in rowNode.Children.Where(child => child.Tag is "th" or "td"))
                {
                    var cell = new TableCell
                    {
                        ColumnSpan = Number(cellNode, "colspan"),
                        RowSpan = Number(cellNode, "rowspan"),
                        Padding = new Thickness(4, 1, 4, 1)
                    };
                    if (cellNode.Tag == "th") cell.FontWeight = FontWeights.Bold;
                    AddBlocks(cell.Blocks, cellNode.Children, preserveSpace);
                    ApplyStyle(cell, cellNode);
                    row.Cells.Add(cell);
                }
            }
            return table;
        }

        if (node.Tag is "div" or "blockquote")
        {
            var section = new Section { Margin = node.Tag == "blockquote" ? new Thickness(26, 0, 0, 8) : new Thickness(0) };
            AddBlocks(section.Blocks, node.Children, preserveSpace);
            return section;
        }

        var paragraph = new Paragraph { Margin = new Thickness(0, 0, 0, 8) };
        if (node.Tag == "hr")
        {
            paragraph.BorderBrush = Brushes.Gray;
            paragraph.BorderThickness = new Thickness(0, 0, 0, 1);
            return paragraph;
        }
        if (node.Tag.Length == 2 && node.Tag[0] == 'h')
        {
            paragraph.FontWeight = FontWeights.Bold;
            paragraph.FontSize = node.Tag[1] switch { '1' => 32, '2' => 24, '3' => 19, '4' => 16, '5' => 13, _ => 11 };
        }
        if (node.Tag == "pre") paragraph.FontFamily = UIFonts.Monospaced;
        foreach (var child in node.Children)
            AddInline(paragraph.Inlines, child, preserveSpace || node.Tag == "pre" || PreservesSpace(node));
        return paragraph;
    }

    private static void AddInline(InlineCollection inlines, ClipboardHTML.Node node, bool preserveSpace)
    {
        if (node.Tag == "#text")
        {
            inlines.Add(new Run(preserveSpace ? node.Text : CollapsibleSpace().Replace(node.Text, " ")));
            return;
        }
        if (node.Tag == "br") { inlines.Add(new LineBreak()); return; }

        var span = new System.Windows.Documents.Span();
        switch (node.Tag)
        {
            case "b" or "strong": span.FontWeight = FontWeights.Bold; break;
            case "i" or "em": span.FontStyle = FontStyles.Italic; break;
            case "u": span.TextDecorations = TextDecorations.Underline; break;
            case "s" or "del" or "strike": span.TextDecorations = TextDecorations.Strikethrough; break;
            case "sub": span.BaselineAlignment = BaselineAlignment.Subscript; span.FontSize = 12; break;
            case "sup": span.BaselineAlignment = BaselineAlignment.Superscript; span.FontSize = 12; break;
            case "code": span.FontFamily = UIFonts.Monospaced; break;
        }
        ApplyStyle(span, node);
        inlines.Add(span);
        foreach (var child in node.Children) AddInline(span.Inlines, child, preserveSpace || PreservesSpace(node));
    }

    private static int Number(ClipboardHTML.Node node, string key) =>
        int.TryParse(node.Attributes.GetValueOrDefault(key), out int number) ? number : 1;

    private static bool PreservesSpace(ClipboardHTML.Node node) =>
        node.Attributes.GetValueOrDefault("style")?.Contains("white-space:pre", StringComparison.Ordinal) == true;

    private static void ApplyStyle(TextElement element, ClipboardHTML.Node node)
    {
        if (!node.Attributes.TryGetValue("style", out string? raw)) return;
        foreach (var (key, value) in ClipboardHTML.SafeStyle(raw))
        {
            switch (key)
            {
                case "color" when ParseColor(value) is { } fg: element.Foreground = fg.ToBrush(); break;
                case "background-color" when ParseColor(value) is { } bg: element.Background = bg.ToBrush(); break;
                case "font-weight": element.FontWeight = value == "bold" ? FontWeights.Bold :
                    int.TryParse(value, out int weight) ? FontWeight.FromOpenTypeWeight(weight) : FontWeights.Normal; break;
                case "font-style": element.FontStyle = value switch
                {
                    "italic" => FontStyles.Italic, "oblique" => FontStyles.Oblique, _ => FontStyles.Normal
                }; break;
                case "font-family":
                    var names = value.Replace("\"", "").Replace("'", "").Replace("sans-serif", "Segoe UI", StringComparison.OrdinalIgnoreCase)
                        .Replace("monospace", "Consolas", StringComparison.OrdinalIgnoreCase);
                    element.FontFamily = new FontFamily(names);
                    break;
                case "font-size" when double.TryParse(value[..^2], CultureInfo.InvariantCulture, out double size):
                    element.FontSize = size * 4 / 3; break;
                case "text-align":
                    element.SetValue(Block.TextAlignmentProperty, value switch
                    {
                        "right" or "end" => TextAlignment.Right, "center" => TextAlignment.Center,
                        "justify" => TextAlignment.Justify, _ => TextAlignment.Left
                    }); break;
                case "text-decoration" when element is Inline inline:
                    var decorations = new TextDecorationCollection();
                    foreach (string style in value.Split(' '))
                    {
                        if (style == "underline") decorations.Add(TextDecorations.Underline);
                        if (style == "line-through") decorations.Add(TextDecorations.Strikethrough);
                        if (style == "overline") decorations.Add(TextDecorations.OverLine);
                    }
                    inline.TextDecorations = decorations;
                    break;
            }
        }
    }

    private static Color? ParseColor(string value)
    {
        if (ClipboardHTML.TryRgb(value, out Color rgb)) return rgb;
        if (value.StartsWith('#') && value.Length is 5 or 9)
            value = value.Length == 5 ? $"#{value[4]}{value[1]}{value[2]}{value[3]}" : "#" + value[7..] + value[1..7];
        try { return ColorConverter.ConvertFromString(value) is Color color ? color : null; }
        catch (FormatException) { return null; }
    }

    private static void NormalizeSpacing(BlockCollection blocks)
    {
        foreach (var block in blocks)
        {
            if (block is Section section) NormalizeSpacing(section.Blocks);
            var margin = block.Margin;
            block.Margin = new Thickness(double.IsNaN(margin.Left) ? 0 : margin.Left,
                double.IsNaN(margin.Top) ? 0 : Math.Clamp(margin.Top, 0, 8),
                double.IsNaN(margin.Right) ? 0 : margin.Right,
                double.IsNaN(margin.Bottom) ? 0 : Math.Clamp(margin.Bottom, 0, 8));
        }
    }

    private static Color? DominantBackground(FlowDocument document)
    {
        if (document.Background is SolidColorBrush { Color.A: > 2 } documentBrush) return documentBrush.Color;
        var counts = new Dictionary<Color, int>();
        for (TextPointer? pointer = document.ContentStart; pointer is not null && pointer.CompareTo(document.ContentEnd) < 0;
            pointer = pointer.GetNextContextPosition(LogicalDirection.Forward))
        {
            if (pointer.GetPointerContext(LogicalDirection.Forward) != TextPointerContext.Text) continue;
            Color? color = null;
            DependencyObject? current = pointer.Parent as DependencyObject;
            while (current is TextElement parent)
            {
                if (parent.Background is SolidColorBrush { Color.A: > 2 } brush) { color = brush.Color; break; }
                current = parent.Parent;
            }
            if (color is { } value)
                counts[value] = counts.GetValueOrDefault(value) + pointer.GetTextRunLength(LogicalDirection.Forward);
        }
        return counts.Count > 0 ? counts.MaxBy(pair => pair.Value).Key : null;
    }

    [GeneratedRegex(@"[ \t\r\n\f]+")]
    private static partial Regex CollapsibleSpace();
}
