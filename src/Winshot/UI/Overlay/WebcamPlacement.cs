namespace Winshot;

public enum WebcamPosition { BottomRight, BottomLeft, TopRight, TopLeft }
public enum WebcamShape { Circle, RoundedRect }
public enum WebcamSize { Small, Medium, Large, Xlarge }

public static class WebcamSizeExtensions
{
    public const string DefaultsKey = "webcamSizePoints";
    public const double MinPoints = 80, MaxPoints = 480, DefaultPoints = 120;

    public static double Points(this WebcamSize size) => size switch
    {
        WebcamSize.Small => 80, WebcamSize.Large => 160, WebcamSize.Xlarge => 220, _ => 120
    };

    public static double SavedPoints
    {
        get
        {
            double current = Defaults.Double(DefaultsKey, double.NaN);
            if (double.IsFinite(current)) return Math.Clamp(current, MinPoints, MaxPoints);
            return Enum.TryParse<WebcamSize>(Defaults.String("webcamSize"), true, out var size) ? size.Points() : DefaultPoints;
        }
    }

    public static void Save(double points) => Defaults.Set(DefaultsKey, Math.Clamp(SafeNumerics.Int(points), MinPoints, MaxPoints));
}

public static class WebcamPlacement
{
    public const double Padding = 12, SnapThreshold = 24;
    public const string FreeCenterKey = "webcamFreeCenter", SnapKey = "webcamSnapToCorners";
    private static readonly WebcamPosition[] Corners = Enum.GetValues<WebcamPosition>();

    public static double MaximumSize(Rect bounds) => Math.Max(1, Math.Min(bounds.Width, bounds.Height) - 2 * Padding);

    public static double FittedSize(double size, Rect bounds) =>
        Math.Min(Math.Clamp(double.IsFinite(size) ? size : WebcamSizeExtensions.DefaultPoints,
            WebcamSizeExtensions.MinPoints, WebcamSizeExtensions.MaxPoints), MaximumSize(bounds));

    public static Rect CornerFrame(WebcamPosition position, double size, Rect bounds)
    {
        bool left = position is WebcamPosition.TopLeft or WebcamPosition.BottomLeft;
        bool top = position is WebcamPosition.TopLeft or WebcamPosition.TopRight;
        return Clamped(new Rect(left ? bounds.Left + Padding : bounds.Right - size - Padding,
            top ? bounds.Top + Padding : bounds.Bottom - size - Padding, size, size), bounds);
    }

    public static Rect Clamped(Rect frame, Rect to)
    {
        double x = frame.Width >= to.Width - 2 * Padding
            ? to.Left + (to.Width - frame.Width) / 2 : Math.Clamp(frame.Left, to.Left + Padding, to.Right - Padding - frame.Width);
        double y = frame.Height >= to.Height - 2 * Padding
            ? to.Top + (to.Height - frame.Height) / 2 : Math.Clamp(frame.Top, to.Top + Padding, to.Bottom - Padding - frame.Height);
        return new Rect(x, y, frame.Width, frame.Height);
    }

    public static WebcamPosition? SnapCorner(Rect frame, Rect bounds, double threshold = SnapThreshold)
    {
        WebcamPosition? best = null;
        double closest = double.PositiveInfinity;
        foreach (var corner in Corners)
        {
            var slot = CornerFrame(corner, frame.Width, bounds);
            double distance = (slot.Location - frame.Location).Length;
            if (distance > threshold || distance >= closest) continue;
            closest = distance;
            best = corner;
        }
        return best;
    }

    public static Rect Frame(Point center, double size, Rect bounds)
    {
        double side = FittedSize(size, bounds);
        return Clamped(new Rect(center.X - side / 2, center.Y - side / 2, side, side), bounds);
    }

    public static Rect Resized(Rect frame, double to, Point keeping, Rect bounds)
    {
        double side = FittedSize(to, bounds);
        return Clamped(new Rect(keeping.X <= frame.Left + frame.Width / 2 ? keeping.X : keeping.X - side,
            keeping.Y <= frame.Top + frame.Height / 2 ? keeping.Y : keeping.Y - side, side, side), bounds);
    }

    public static Vector HandleDirection(Rect frame, Rect bounds) =>
        new(frame.Left + frame.Width / 2 <= bounds.Left + bounds.Width / 2 ? 1 : -1,
            frame.Top + frame.Height / 2 <= bounds.Top + bounds.Height / 2 ? 1 : -1);

    public sealed class ResizeGesture
    {
        public Rect InitialFrame { get; }
        public Point Anchor { get; }
        public Vector Direction { get; }
        public double InitialDistance { get; }

        public ResizeGesture(Rect frame, Point mouse, Rect bounds)
        {
            InitialFrame = frame;
            Direction = HandleDirection(frame, bounds);
            Anchor = new Point(Direction.X > 0 ? frame.Left : frame.Right, Direction.Y > 0 ? frame.Top : frame.Bottom);
            InitialDistance = Distance(mouse);
        }

        private double Distance(Point mouse) => Math.Max((mouse.X - Anchor.X) * Direction.X, (mouse.Y - Anchor.Y) * Direction.Y);

        public Rect Frame(Point at, Rect bounds)
        {
            double room = Math.Min(Direction.X > 0 ? bounds.Right - Padding - Anchor.X : Anchor.X - bounds.Left - Padding,
                Direction.Y > 0 ? bounds.Bottom - Padding - Anchor.Y : Anchor.Y - bounds.Top - Padding);
            double side = Math.Min(FittedSize(InitialFrame.Width + Distance(at) - InitialDistance, bounds), Math.Max(1, room));
            return new Rect(Direction.X > 0 ? Anchor.X : Anchor.X - side, Direction.Y > 0 ? Anchor.Y : Anchor.Y - side, side, side);
        }
    }

    public static Point? NormalizedCenter(Rect frame, Rect bounds)
    {
        if (bounds.IsEmpty || bounds.Width <= 0 || bounds.Height <= 0) return null;
        double x = (frame.Left + frame.Width / 2 - bounds.Left) / bounds.Width;
        double y = (frame.Top + frame.Height / 2 - bounds.Top) / bounds.Height;
        if (!double.IsFinite(x) || !double.IsFinite(y)) return null;
        // The persisted normalized Y retains macshot's bottom-left convention.
        return new Point(Math.Clamp(x, 0, 1), 1 - Math.Clamp(y, 0, 1));
    }

    public static Point Center(Point fromNormalized, Rect bounds) =>
        new(bounds.Left + fromNormalized.X * bounds.Width, bounds.Top + (1 - fromNormalized.Y) * bounds.Height);

    public static bool SnapsToCorners => Defaults.Bool(SnapKey, true);
    public static WebcamPosition SavedPosition => Enum.TryParse<WebcamPosition>(Defaults.String("webcamPosition"), true, out var position)
        ? position : WebcamPosition.BottomRight;

    public static Point? SavedFreeCenter
    {
        get
        {
            var values = Defaults.Decode<double[]>(FreeCenterKey);
            return values is [>= 0 and <= 1, >= 0 and <= 1] ? new Point(values[0], values[1]) : null;
        }
    }

    public static void SaveCorner(WebcamPosition position)
    {
        string name = position.ToString();
        Defaults.Set("webcamPosition", char.ToLowerInvariant(name[0]) + name[1..]);
        ClearFreeCenter();
    }

    public static void SaveFreeCenter(Point point) => Defaults.SetJson(FreeCenterKey, new[] { point.X, point.Y });
    public static void ClearFreeCenter() => Defaults.Remove(FreeCenterKey);
}
