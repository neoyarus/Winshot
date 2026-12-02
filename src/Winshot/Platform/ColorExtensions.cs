using System.Globalization;

namespace Winshot;

/// <summary>NSColor-style helpers on <see cref="System.Windows.Media.Color"/>.</summary>
public static class ColorExtensions
{
    /// <summary>NSColor(calibratedRed:green:blue:alpha:) / NSColor(srgbRed:…) with 0…1 components.</summary>
    public static Color RGBA(double r, double g, double b, double a = 1.0) =>
        Color.FromArgb(ToByte(a), ToByte(r), ToByte(g), ToByte(b));

    /// <summary>NSColor(white:alpha:)</summary>
    public static Color White(double white, double alpha = 1.0) => RGBA(white, white, white, alpha);

    /// <summary>NSColor(hue:saturation:brightness:alpha:) — HSB/HSV with 0…1 components.</summary>
    public static Color HSBA(double h, double s, double v, double a = 1.0)
    {
        h = ((h % 1) + 1) % 1;
        s = Math.Clamp(s, 0, 1); v = Math.Clamp(v, 0, 1);
        double r, g, b;
        if (s <= 0) { r = g = b = v; }
        else
        {
            double hh = h * 6; int i = (int)Math.Floor(hh) % 6; double f = hh - Math.Floor(hh);
            double p = v * (1 - s), q = v * (1 - s * f), t = v * (1 - s * (1 - f));
            (r, g, b) = i switch { 0 => (v, t, p), 1 => (q, v, p), 2 => (p, v, t), 3 => (p, q, v), 4 => (t, p, v), _ => (v, p, q) };
        }
        return RGBA(r, g, b, a);
    }

    public static byte ToByte(double v) => (byte)Math.Clamp(Math.Round(v * 255.0), 0, 255);

    extension(Color c)
    {
        public double RedComponent => c.R / 255.0;
        public double GreenComponent => c.G / 255.0;
        public double BlueComponent => c.B / 255.0;
        public double AlphaComponent => c.A / 255.0;

        /// <summary>NSColor.withAlphaComponent(_:)</summary>
        public Color WithAlpha(double alpha) => Color.FromArgb(ToByte(alpha), c.R, c.G, c.B);

        /// <summary>NSColor.getHue(_:saturation:brightness:alpha:) — returns (h, s, b, a), each 0…1.</summary>
        public (double Hue, double Saturation, double Brightness, double Alpha) HSB
        {
            get
            {
                double r = c.R / 255.0, g = c.G / 255.0, b = c.B / 255.0;
                double max = Math.Max(r, Math.Max(g, b)), min = Math.Min(r, Math.Min(g, b));
                double d = max - min, h = 0;
                if (d > 1e-9)
                {
                    if (max == r) h = ((g - b) / d) % 6;
                    else if (max == g) h = (b - r) / d + 2;
                    else h = (r - g) / d + 4;
                    h /= 6; if (h < 0) h += 1;
                }
                double s = max <= 0 ? 0 : d / max;
                return (h, s, max, c.A / 255.0);
            }
        }

        /// <summary>Relative luminance 0…1 (sRGB).</summary>
        public double Luminance => (0.2126 * c.R + 0.7152 * c.G + 0.0722 * c.B) / 255.0;

        /// <summary>NSColor.blended(withFraction:of:)</summary>
        public Color Blended(double fraction, Color other)
        {
            fraction = Math.Clamp(fraction, 0, 1);
            byte L(byte a, byte b) => (byte)Math.Round(a + (b - a) * fraction);
            return Color.FromArgb(L(c.A, other.A), L(c.R, other.R), L(c.G, other.G), L(c.B, other.B));
        }

        /// <summary>"#RRGGBB" (alpha dropped) — the hex format macshot shows/copies.</summary>
        public string ToHexRGB() => $"#{c.R:X2}{c.G:X2}{c.B:X2}";

        /// <summary>"#AARRGGBB" — persistence format.</summary>
        public string ToHexARGB() => $"#{c.A:X2}{c.R:X2}{c.G:X2}{c.B:X2}";

        public SolidColorBrush ToBrush()
        {
            var b = new SolidColorBrush(c);
            b.Freeze();
            return b;
        }
    }

    /// <summary>Parses "#RGB", "#RRGGBB", "#AARRGGBB", "RRGGBB" (with or without #).</summary>
    public static bool TryParseHex(string? s, out Color color)
    {
        color = Colors.Transparent;
        if (string.IsNullOrWhiteSpace(s)) return false;
        var h = s.Trim().TrimStart('#');
        if (h.Length == 3) h = string.Concat(h.Select(ch => $"{ch}{ch}"));
        if (h.Length == 6) h = "FF" + h;
        if (h.Length != 8 || !uint.TryParse(h, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var v)) return false;
        color = Color.FromArgb((byte)(v >> 24), (byte)(v >> 16), (byte)(v >> 8), (byte)v);
        return true;
    }

    public static Color FromHex(string s) => TryParseHex(s, out var c) ? c : Colors.Black;
}

/// <summary>macOS NSColor system colors (dark-appearance values): <c>NSColor.systemRed</c> → <c>MacColors.SystemRed</c>.</summary>
public static class MacColors
{
        public static readonly Color SystemRed = Color.FromRgb(0xFF, 0x45, 0x3A);
        public static readonly Color SystemOrange = Color.FromRgb(0xFF, 0x9F, 0x0A);
        public static readonly Color SystemYellow = Color.FromRgb(0xFF, 0xD6, 0x0A);
        public static readonly Color SystemGreen = Color.FromRgb(0x30, 0xD1, 0x58);
        public static readonly Color SystemBlue = Color.FromRgb(0x0A, 0x84, 0xFF);
        public static readonly Color SystemPurple = Color.FromRgb(0xBF, 0x5A, 0xF2);
        public static readonly Color SystemPink = Color.FromRgb(0xFF, 0x37, 0x5F);
        public static readonly Color SystemTeal = Color.FromRgb(0x40, 0xC8, 0xE0);
        public static readonly Color SystemIndigo = Color.FromRgb(0x5E, 0x5C, 0xE6);
        public static readonly Color SystemGray = Color.FromRgb(0x98, 0x98, 0x9D);
        /// <summary>Default macOS accent (controlAccentColor, blue).</summary>
        public static readonly Color ControlAccent = Color.FromRgb(0x0A, 0x84, 0xFF);
    }
