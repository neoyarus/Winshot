namespace Winshot;

/// <summary>
/// CGRect/CGPoint-style helpers for WPF geometry types, so ported code stays readable.
///
/// IMPORTANT — y axis: WPF is top-left origin, y grows DOWN. AppKit is bottom-left, y grows UP.
/// Here <c>MinY</c> is the visual TOP edge and <c>MaxY</c> the visual BOTTOM edge.
/// When porting AppKit code: AppKit <c>maxY</c> (top) → <c>rect.Top</c>/<c>MinY</c>;
/// AppKit <c>minY</c> (bottom) → <c>rect.Bottom</c>/<c>MaxY</c>; "above" means smaller y.
/// </summary>
public static class GeometryExtensions
{
    extension(Rect r)
    {
        public double MinX => r.Left;
        public double MaxX => r.Right;
        public double MidX => r.Left + r.Width / 2;
        /// <summary>Top edge (y-down).</summary>
        public double MinY => r.Top;
        /// <summary>Bottom edge (y-down).</summary>
        public double MaxY => r.Bottom;
        public double MidY => r.Top + r.Height / 2;
        public Point Center => new(r.Left + r.Width / 2, r.Top + r.Height / 2);

        /// <summary>CGRect.insetBy(dx:dy:) — negative values grow the rect. Never throws.</summary>
        public Rect InsetBy(double dx, double dy)
        {
            if (r.IsEmpty) return r;
            double w = r.Width - 2 * dx, h = r.Height - 2 * dy;
            if (w < 0 || h < 0) return new Rect(r.Left + r.Width / 2, r.Top + r.Height / 2, 0, 0);
            return new Rect(r.Left + dx, r.Top + dy, w, h);
        }

        /// <summary>CGRect.offsetBy(dx:dy:)</summary>
        public Rect OffsetBy(double dx, double dy) => r.IsEmpty ? r : new Rect(r.Left + dx, r.Top + dy, r.Width, r.Height);

        /// <summary>CGRect.intersection — returns Rect.Empty when disjoint.</summary>
        public Rect Intersection(Rect other) { var i = Rect.Intersect(r, other); return i; }

        /// <summary>CGRect.union</summary>
        public Rect UnionWith(Rect other) { if (r.IsEmpty) return other; if (other.IsEmpty) return r; var u = r; u.Union(other); return u; }

        /// <summary>CGRect.intersects (strict: touching edges do not intersect).</summary>
        public bool Intersects(Rect other) =>
            !r.IsEmpty && !other.IsEmpty && r.Left < other.Right && other.Left < r.Right && r.Top < other.Bottom && other.Top < r.Bottom;

        /// <summary>CGRect.integral — smallest integer rect containing this one.</summary>
        public Rect Integral()
        {
            if (r.IsEmpty) return r;
            double x0 = Math.Floor(r.Left), y0 = Math.Floor(r.Top), x1 = Math.Ceiling(r.Right), y1 = Math.Ceiling(r.Bottom);
            return new Rect(x0, y0, x1 - x0, y1 - y0);
        }

        /// <summary>Rounds origin and size to whole numbers.</summary>
        public Rect Rounded() => r.IsEmpty ? r : new Rect(Math.Round(r.X), Math.Round(r.Y), Math.Round(r.Width), Math.Round(r.Height));

        /// <summary>Scales origin and size (DIP → pixel conversion).</summary>
        public Rect Scaled(double s) => r.IsEmpty ? r : new Rect(r.X * s, r.Y * s, r.Width * s, r.Height * s);

        /// <summary>CGRect.contains(point) with AppKit semantics (min inclusive, max exclusive).</summary>
        public bool ContainsPoint(Point p) => !r.IsEmpty && p.X >= r.Left && p.X < r.Right && p.Y >= r.Top && p.Y < r.Bottom;

        public bool IsZeroSize => r.IsEmpty || r.Width <= 0 || r.Height <= 0;

        public Int32Rect ToInt32Rect() => r.IsEmpty ? Int32Rect.Empty : new Int32Rect((int)Math.Round(r.X), (int)Math.Round(r.Y), (int)Math.Round(r.Width), (int)Math.Round(r.Height));
    }

    /// <summary>A rect from two corner points (any order) — NSRect(from:to:) idiom used by selection code.</summary>
    public static Rect RectFromPoints(Point a, Point b) =>
        new(Math.Min(a.X, b.X), Math.Min(a.Y, b.Y), Math.Abs(a.X - b.X), Math.Abs(a.Y - b.Y));

    /// <summary>Rect that never throws for negative sizes (Swift NSRect allows them; WPF throws).</summary>
    public static Rect SafeRect(double x, double y, double w, double h) =>
        new(w < 0 ? x + w : x, h < 0 ? y + h : y, Math.Abs(w), Math.Abs(h));

    extension(Point p)
    {
        public double DistanceTo(Point o) { double dx = p.X - o.X, dy = p.Y - o.Y; return Math.Sqrt(dx * dx + dy * dy); }
        public Point Plus(Vector v) => new(p.X + v.X, p.Y + v.Y);
        public Point OffsetBy(double dx, double dy) => new(p.X + dx, p.Y + dy);
        public Point Scaled(double s) => new(p.X * s, p.Y * s);
        public Point Rounded() => new(Math.Round(p.X), Math.Round(p.Y));
    }

    extension(Size s)
    {
        public bool IsZero => s.IsEmpty || s.Width <= 0 || s.Height <= 0;
        public Size ScaledBy(double f) => s.IsEmpty ? s : new Size(s.Width * f, s.Height * f);
    }

    extension(Int32Rect r)
    {
        public Rect ToRect() => r.IsEmpty ? Rect.Empty : new Rect(r.X, r.Y, r.Width, r.Height);
        public int Right => r.X + r.Width;
        public int Bottom => r.Y + r.Height;
    }
}
