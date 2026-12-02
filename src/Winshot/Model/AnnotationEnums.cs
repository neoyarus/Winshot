namespace Winshot;

// Port of the enum section at the top of macshot Model/Annotation.swift.
// Raw values are persisted (enabledTools, annotation JSON) — never renumber.

public enum AnnotationTool
{
    Pencil = 0,          // freeform draw
    Line = 1,            // straight line
    Arrow = 2,           // arrow
    Rectangle = 3,       // outlined rect
    FilledRectangle = 4, // filled rect (opaque/redact)
    Ellipse = 5,         // outlined ellipse
    Marker = 6,          // highlighter (semi-transparent wide)
    Text = 7,            // text annotation
    Number = 8,          // auto-incrementing numbered circle
    Pixelate = 9,        // pixelate/blur region
    Blur = 10,           // gaussian blur region
    Measure = 11,        // pixel ruler / measurement line
    Loupe = 12,          // magnifying glass
    Select = 13,         // select & move existing annotations
    TranslateOverlay = 14, // translated text painted over original
    Crop = 15,           // crop image (detached editor only)
    ColorSampler = 16,   // pick color from screen
    Stamp = 17,          // emoji or image stamp
    Highlight = 18,      // spotlight: dims everything outside the drawn rect
}

public static class AnnotationToolCases
{
    /// <summary>AnnotationTool.allCases (declaration order).</summary>
    public static readonly AnnotationTool[] AllCases = Enum.GetValues<AnnotationTool>();
}

public enum LineStyle
{
    Solid = 0,
    Dashed = 1,
    Dotted = 2,
}

public enum RectFillStyle
{
    Stroke = 0,        // outline only
    StrokeAndFill = 1, // outline + semi-transparent fill
    Fill = 2,          // filled only (respects color opacity)
}

public enum NumberFormat
{
    Decimal = 0,    // 1, 2, 3
    Roman = 1,      // I, II, III
    Alpha = 2,      // A, B, C
    AlphaLower = 3, // a, b, c
}

public enum CensorMode
{
    Pixelate = 0,
    Blur = 1,
    Solid = 2,
    Erase = 3,
}

public enum ArrowStyle
{
    Single = 0,  // arrowhead at end only
    Thick = 1,   // solid filled banner arrow shape
    Double = 2,  // arrowheads at both ends
    Open = 3,    // open/unfilled chevron arrowhead
    Tail = 4,    // filled arrowhead at end + circle at start
    Sketchy = 5, // hand-drawn wobbly shaft with open chevron head
}

public static class AnnotationEnumExtensions
{
    extension(LineStyle style)
    {
        /// <summary>
        /// LineStyle.apply(to:) for a WPF pen. NOTE: WPF dash lengths are multiples of the pen thickness,
        /// so macshot's absolute pattern [w*3, w*2] becomes [3, 2].
        /// </summary>
        public void Apply(Pen pen)
        {
            double w = Math.Max(pen.Thickness, 0.0001);
            switch (style)
            {
                case LineStyle.Solid:
                    pen.DashStyle = DashStyles.Solid;
                    break;
                case LineStyle.Dashed:
                    pen.DashStyle = new DashStyle([3.0, 2.0], 0);
                    pen.DashCap = PenLineCap.Flat;
                    break;
                case LineStyle.Dotted:
                    // Zero-length dash + round cap = perfect circles
                    pen.DashCap = PenLineCap.Round;
                    pen.StartLineCap = PenLineCap.Round;
                    pen.EndLineCap = PenLineCap.Round;
                    double gap = Math.Max(w * 2, 6);
                    pen.DashStyle = new DashStyle([0.0, gap / w], 0);
                    break;
            }
        }

        /// <summary>LineStyle.applyFitted(to:pathLength:) — evenly spaced segments for a known path length.</summary>
        public void ApplyFitted(Pen pen, double pathLength)
        {
            if (pathLength <= 0) { style.Apply(pen); return; }
            double w = Math.Max(pen.Thickness, 0.0001);
            switch (style)
            {
                case LineStyle.Solid:
                    pen.DashStyle = DashStyles.Solid;
                    break;
                case LineStyle.Dashed:
                {
                    double dashLen = w * 3, gapLen = w * 2, cycle = dashLen + gapLen;
                    double count = Math.Max(1, Math.Round(pathLength / cycle));
                    double adjustedCycle = pathLength / count;
                    double ratio = dashLen / cycle;
                    double adjDash = adjustedCycle * ratio, adjGap = adjustedCycle * (1 - ratio);
                    // Center dashes on the path start so the pattern wraps symmetrically
                    pen.DashStyle = new DashStyle([adjDash / w, adjGap / w], (adjDash / 2) / w);
                    pen.DashCap = PenLineCap.Flat;
                    break;
                }
                case LineStyle.Dotted:
                {
                    pen.DashCap = PenLineCap.Round;
                    double gap = Math.Max(w * 2, 6);
                    double count = Math.Max(1, Math.Round(pathLength / gap));
                    double adjustedGap = pathLength / count;
                    // Offset by half a gap so dots are centered on each side, not bunched at the path start
                    pen.DashStyle = new DashStyle([0.0, adjustedGap / w], (adjustedGap / 2) / w);
                    break;
                }
            }
        }
    }

    extension(NumberFormat format)
    {
        public string Format(int number) => format switch
        {
            NumberFormat.Decimal => number.ToString(System.Globalization.CultureInfo.InvariantCulture),
            NumberFormat.Roman => ToRoman(number),
            NumberFormat.Alpha => ToAlpha(number, true),
            NumberFormat.AlphaLower => ToAlpha(number, false),
            _ => number.ToString(System.Globalization.CultureInfo.InvariantCulture),
        };
    }

    extension(CensorMode mode)
    {
        public string Label => mode switch
        {
            CensorMode.Pixelate => "Pixelate",
            CensorMode.Blur => "Blur",
            CensorMode.Solid => "Solid",
            CensorMode.Erase => "Erase",
            _ => "",
        };
    }

    private static string ToRoman(int n)
    {
        (int, string)[] values = [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")];
        var result = new System.Text.StringBuilder();
        int remaining = Math.Max(1, Math.Min(n, 3999));
        foreach (var (value, numeral) in values)
        {
            while (remaining >= value)
            {
                result.Append(numeral);
                remaining -= value;
            }
        }
        return result.ToString();
    }

    private static string ToAlpha(int n, bool uppercase)
    {
        char b = uppercase ? 'A' : 'a';
        int idx = (Math.Max(1, n) - 1) % 26;
        return ((char)(b + idx)).ToString();
    }
}
