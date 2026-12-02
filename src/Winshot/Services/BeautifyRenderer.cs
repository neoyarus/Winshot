using System.Runtime.InteropServices;
using SkiaSharp;

namespace Winshot;

public enum BeautifyMode { Window = 0, Rounded = 1 }

public sealed record MeshGradientDef(int Width, int Height, IReadOnlyList<Point> Points, IReadOnlyList<Color> Colors);

public sealed record BeautifyStyle(IReadOnlyList<(Color Color, double Location)> Stops, double Angle = 135,
    MeshGradientDef? MeshDef = null, string? Name = null)
{
    public BitmapSource Preview(double size = 28) => MeshDef is { } mesh
        ? BeautifyRenderer.RenderMeshSwatch(mesh, size)
        : BitmapUtil.Render(new Size(size, size), 2, dc => dc.DrawRectangle(
            BeautifyRenderer.LinearBrush(this, new Rect(0, 0, size, size), angleOffset: -90), null, new Rect(0, 0, size, size)));
}

public sealed record BeautifyConfig(
    BeautifyMode Mode = BeautifyMode.Window,
    int StyleIndex = 0,
    double Padding = 48,
    double CornerRadius = 10,
    double ShadowRadius = 20,
    double BgRadius = 8,
    bool IsWindowSnap = false,
    BitmapSource? CustomBackgroundImage = null,
    double BackgroundBlur = 0,
    bool BackgroundEnabled = true)
{
    public BeautifyMode Mode { get; set; } = Mode;
    public int StyleIndex { get; set; } = StyleIndex;
    public double Padding { get; set; } = Padding;
    public double CornerRadius { get; set; } = CornerRadius;
    public double ShadowRadius { get; set; } = ShadowRadius;
    public double BgRadius { get; set; } = BgRadius;
    public bool IsWindowSnap { get; set; } = IsWindowSnap;
    public BitmapSource? CustomBackgroundImage { get; set; } = CustomBackgroundImage;
    public double BackgroundBlur { get; set; } = BackgroundBlur;
    public bool BackgroundEnabled { get; set; } = BackgroundEnabled;

    private BitmapSource? cachedBackgroundCGImage;
    private BitmapSource? cachedSource;
    private double cachedBlur;

    public BitmapSource? CachedBackgroundCGImage
    {
        get => ReferenceEquals(cachedSource, CustomBackgroundImage) && cachedBlur == BackgroundBlur ? cachedBackgroundCGImage : null;
        set
        {
            cachedSource = CustomBackgroundImage;
            cachedBlur = BackgroundBlur;
            cachedBackgroundCGImage = value;
        }
    }

    public bool IsCustomBackground => CustomBackgroundImage is not null;
    public BeautifyStyle Style => BeautifyRenderer.Styles[((StyleIndex % BeautifyRenderer.Styles.Count) +
        BeautifyRenderer.Styles.Count) % BeautifyRenderer.Styles.Count];

    public void PrepareBackgroundCache() => CachedBackgroundCGImage = CustomBackgroundImage is { } image
        ? BeautifyRenderer.BlurBackground(image, BackgroundBlur)
        : null;
}

public static class BeautifyRenderer
{
    private const double TitleBarHeight = 28;
    private static readonly (Color Fill, Color Ring)[] TrafficLights =
    [
        (C(1, .38, .35), C(.85, .25, .22)),
        (C(1, .75, .25), C(.85, .60, .15)),
        (C(.30, .80, .35), C(.20, .65, .25))
    ];

    // Keep each style in the reference order. The integer index is persisted in captures and Defaults.
    public static IReadOnlyList<BeautifyStyle> Styles { get; } = Array.AsReadOnly<BeautifyStyle>(
    [
        new([
            (C(0.55, 0.10, 0.95), 0), (C(0.90, 0.40, 0.90), 0.5), (C(0.85, 0.35, 0.70), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.7, 0), new(1, 0),
            new(0, 0.3), new(0.25, 0.7), new(1, 0.6),
            new(0, 1), new(0.65, 1), new(1, 1)
        ],
        [
            C(0.55, 0.10, 0.95), C(0.80, 0.15, 0.80), C(1.0, 0.30, 0.55),
            C(0.30, 0.15, 0.98), C(0.90, 0.40, 0.90), C(1.0, 0.50, 0.60),
            C(0.15, 0.20, 0.95), C(0.50, 0.25, 0.95), C(0.85, 0.35, 0.70)
        ]), "Ultraviolet"),
        new([
            (C(1.0, 0.25, 0.40), 0), (C(1.0, 0.65, 0.30), 0.5), (C(1.0, 0.85, 0.25), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.3, 0), new(1, 0),
            new(0, 0.65), new(0.75, 0.35), new(1, 0.5),
            new(0, 1), new(0.4, 1), new(1, 1)
        ],
        [
            C(1.0, 0.25, 0.40), C(1.0, 0.50, 0.20), C(1.0, 0.85, 0.25),
            C(0.95, 0.15, 0.50), C(1.0, 0.65, 0.30), C(1.0, 0.90, 0.40),
            C(0.85, 0.10, 0.35), C(1.0, 0.40, 0.25), C(1.0, 0.75, 0.20)
        ]), "Inferno"),
        new([
            (C(0.05, 0.15, 0.60), 0), (C(0.20, 0.90, 0.95), 0.5), (C(0.05, 0.18, 0.55), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.6, 0), new(1, 0),
            new(0, 0.4), new(0.3, 0.65), new(1, 0.55),
            new(0, 1), new(0.7, 1), new(1, 1)
        ],
        [
            C(0.05, 0.15, 0.60), C(0.10, 0.40, 0.90), C(0.05, 0.20, 0.70),
            C(0.08, 0.25, 0.75), C(0.20, 0.90, 0.95), C(0.10, 0.50, 0.85),
            C(0.03, 0.10, 0.45), C(0.08, 0.35, 0.80), C(0.05, 0.18, 0.55)
        ]), "Deep Ocean"),
        new([
            (C(1.0, 0.60, 0.70), 0), (C(1.0, 0.85, 0.70), 0.5), (C(0.70, 0.50, 0.98), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.45, 0), new(1, 0),
            new(0, 0.6), new(0.7, 0.4), new(1, 0.55),
            new(0, 1), new(0.35, 1), new(1, 1)
        ],
        [
            C(1.0, 0.60, 0.70), C(1.0, 0.75, 0.55), C(0.95, 0.55, 0.75),
            C(0.95, 0.50, 0.80), C(1.0, 0.85, 0.70), C(0.80, 0.55, 0.95),
            C(0.85, 0.45, 0.90), C(0.95, 0.70, 0.80), C(0.70, 0.50, 0.98)
        ]), "Candy Floss"),
        new([
            (C(0.10, 0.85, 0.40), 0), (C(0.60, 0.90, 0.30), 0.5), (C(1.0, 0.45, 0.10), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.55, 0), new(1, 0),
            new(0, 0.5), new(0.25, 0.55), new(1, 0.4),
            new(0, 1), new(0.6, 1), new(1, 1)
        ],
        [
            C(0.10, 0.85, 0.40), C(0.30, 0.95, 0.50), C(0.90, 0.75, 0.15),
            C(0.05, 0.70, 0.35), C(0.60, 0.90, 0.30), C(1.0, 0.60, 0.15),
            C(0.08, 0.55, 0.30), C(0.40, 0.80, 0.25), C(1.0, 0.45, 0.10)
        ]), "Emerald Fire"),
        new([
            (C(1.0, 0.50, 0.30), 0), (C(0.85, 0.30, 0.60), 0.5), (C(0.08, 0.08, 0.40), 1)
        ], 180, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.5, 0), new(1, 0),
            new(0, 0.35), new(0.65, 0.55), new(1, 0.4),
            new(0, 1), new(0.45, 1), new(1, 1)
        ],
        [
            C(1.0, 0.50, 0.30), C(1.0, 0.35, 0.50), C(0.90, 0.25, 0.70),
            C(1.0, 0.65, 0.20), C(0.85, 0.30, 0.60), C(0.45, 0.15, 0.80),
            C(0.15, 0.10, 0.50), C(0.10, 0.12, 0.55), C(0.08, 0.08, 0.40)
        ]), "Electric Dusk"),
        new([
            (C(0.95, 0.20, 0.60), 0), (C(0.20, 0.85, 0.85), 0.5), (C(0.25, 0.15, 0.95), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.25, 0), new(1, 0),
            new(0, 0.7), new(0.8, 0.3), new(1, 0.5),
            new(0, 1), new(0.55, 1), new(1, 1)
        ],
        [
            C(0.95, 0.20, 0.60), C(1.0, 0.50, 0.15), C(1.0, 0.90, 0.20),
            C(0.70, 0.10, 0.90), C(0.20, 0.85, 0.85), C(0.50, 0.95, 0.40),
            C(0.25, 0.15, 0.95), C(0.15, 0.60, 0.95), C(0.10, 0.90, 0.70)
        ]), "Plasma"),
        new([
            (C(0.92, 0.90, 0.95), 0), (C(0.85, 0.75, 0.95), 0.5), (C(0.65, 0.75, 0.95), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.65, 0), new(1, 0),
            new(0, 0.45), new(0.3, 0.6), new(1, 0.55),
            new(0, 1), new(0.5, 1), new(1, 1)
        ],
        [
            C(0.92, 0.90, 0.95), C(0.70, 0.80, 0.98), C(0.55, 0.60, 0.98),
            C(0.95, 0.85, 0.88), C(0.85, 0.75, 0.95), C(0.50, 0.70, 0.95),
            C(0.98, 0.92, 0.88), C(0.90, 0.82, 0.90), C(0.65, 0.75, 0.95)
        ]), "Silk Storm"),
        new([
            (C(1.0, 0.60, 0.15), 0), (C(0.65, 0.70, 0.95), 0.5), (C(0.60, 0.15, 0.85), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.7, 0), new(1, 0),
            new(0, 0.4), new(0.25, 0.65), new(1, 0.5),
            new(0, 1), new(0.6, 1), new(1, 1)
        ],
        [
            C(1.0, 0.60, 0.15), C(1.0, 0.85, 0.30), C(0.20, 0.90, 0.90),
            C(0.95, 0.40, 0.40), C(0.65, 0.70, 0.95), C(0.15, 0.75, 0.95),
            C(0.60, 0.15, 0.85), C(0.40, 0.35, 0.95), C(0.20, 0.55, 0.95)
        ]), "Opal"),
        new([
            (C(0.10, 0.05, 0.40), 0), (C(1.0, 0.30, 0.55), 0.5), (C(0.10, 0.40, 0.75), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.55, 0), new(1, 0),
            new(0, 0.55), new(0.3, 0.4), new(1, 0.65),
            new(0, 1), new(0.7, 1), new(1, 1)
        ],
        [
            C(0.10, 0.05, 0.40), C(0.30, 0.08, 0.60), C(0.08, 0.15, 0.55),
            C(0.50, 0.10, 0.65), C(1.0, 0.30, 0.55), C(0.15, 0.30, 0.80),
            C(0.65, 0.15, 0.50), C(0.35, 0.20, 0.70), C(0.10, 0.40, 0.75)
        ]), "Nebula"),
        new([
            (C(1.0, 0.85, 0.25), 0), (C(0.90, 0.25, 0.40), 0.5), (C(0.08, 0.05, 0.35), 1)
        ], 180, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.5, 0), new(1, 0),
            new(0, 0.35), new(0.4, 0.55), new(1, 0.4),
            new(0, 1), new(0.6, 1), new(1, 1)
        ],
        [
            C(1.0, 0.85, 0.25), C(1.0, 0.55, 0.15), C(1.0, 0.30, 0.25),
            C(1.0, 0.50, 0.10), C(0.90, 0.25, 0.40), C(0.55, 0.12, 0.60),
            C(0.12, 0.08, 0.35), C(0.10, 0.06, 0.45), C(0.08, 0.05, 0.35)
        ]), "Sunset Blaze"),
        new([
            (C(0.10, 0.95, 0.70), 0), (C(0.15, 0.90, 0.85), 0.5), (C(0.10, 0.35, 0.85), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.4, 0), new(1, 0),
            new(0, 0.5), new(0.7, 0.6), new(1, 0.45),
            new(0, 1), new(0.35, 1), new(1, 1)
        ],
        [
            C(0.10, 0.95, 0.70), C(0.20, 0.95, 0.90), C(0.15, 0.65, 0.98),
            C(0.05, 0.80, 0.55), C(0.15, 0.90, 0.85), C(0.25, 0.50, 0.95),
            C(0.03, 0.55, 0.40), C(0.08, 0.70, 0.65), C(0.10, 0.35, 0.85)
        ]), "Lagoon"),
        new([
            (C(0.08, 0.05, 0.05), 0), (C(1.0, 0.70, 0.15), 0.5), (C(0.08, 0.04, 0.04), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.6, 0), new(1, 0),
            new(0, 0.5), new(0.35, 0.45), new(1, 0.6),
            new(0, 1), new(0.5, 1), new(1, 1)
        ],
        [
            C(0.08, 0.05, 0.05), C(0.20, 0.05, 0.02), C(0.10, 0.03, 0.05),
            C(0.30, 0.08, 0.02), C(1.0, 0.70, 0.15), C(0.45, 0.10, 0.03),
            C(0.05, 0.03, 0.03), C(0.85, 0.35, 0.05), C(0.08, 0.04, 0.04)
        ]), "Molten Core"),
        new([
            (C(0.05, 0.90, 0.50), 0), (C(0.15, 0.85, 0.70), 0.5), (C(0.04, 0.06, 0.20), 1)
        ], 180, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.35, 0), new(1, 0),
            new(0, 0.6), new(0.75, 0.35), new(1, 0.55),
            new(0, 1), new(0.45, 1), new(1, 1)
        ],
        [
            C(0.05, 0.90, 0.50), C(0.10, 0.95, 0.80), C(0.20, 0.70, 0.95),
            C(0.08, 0.70, 0.40), C(0.15, 0.85, 0.70), C(0.30, 0.50, 0.90),
            C(0.03, 0.08, 0.18), C(0.05, 0.10, 0.25), C(0.04, 0.06, 0.20)
        ]), "Aurora Borealis"),
        new([
            (C(0.20, 0.40, 1.0), 0), (C(1.0, 0.95, 0.50), 0.5), (C(0.60, 0.10, 0.95), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.3, 0), new(1, 0),
            new(0, 0.55), new(0.7, 0.5), new(1, 0.45),
            new(0, 1), new(0.4, 1), new(1, 1)
        ],
        [
            C(0.20, 0.40, 1.0), C(1.0, 0.60, 0.10), C(1.0, 0.25, 0.50),
            C(0.10, 0.85, 0.70), C(1.0, 0.95, 0.50), C(0.90, 0.20, 0.80),
            C(0.15, 0.90, 0.35), C(0.95, 0.80, 0.15), C(0.60, 0.10, 0.95)
        ]), "Prism Burst"),
        new([
            (C(0.25, 0.05, 0.15), 0), (C(0.95, 0.65, 0.50), 0.5), (C(0.25, 0.08, 0.22), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.55, 0), new(1, 0),
            new(0, 0.55), new(0.3, 0.4), new(1, 0.5),
            new(0, 1), new(0.65, 1), new(1, 1)
        ],
        [
            C(0.25, 0.05, 0.15), C(0.40, 0.08, 0.20), C(0.30, 0.06, 0.25),
            C(0.35, 0.10, 0.18), C(0.95, 0.65, 0.50), C(0.45, 0.12, 0.35),
            C(0.20, 0.05, 0.15), C(0.60, 0.30, 0.30), C(0.25, 0.08, 0.22)
        ]), "Velvet Night"),
        new([
            (C(0.06, 0.04, 0.20), 0), (C(0.90, 0.45, 0.30), 0.4), (C(1.0, 0.80, 0.25), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.65, 0), new(1, 0),
            new(0, 0.4), new(0.25, 0.65), new(1, 0.55),
            new(0, 1), new(0.55, 1), new(1, 1)
        ],
        [
            C(0.06, 0.04, 0.20), C(0.15, 0.60, 0.70), C(0.08, 0.08, 0.30),
            C(0.90, 0.45, 0.30), C(0.10, 0.10, 0.25), C(0.20, 0.50, 0.80),
            C(1.0, 0.80, 0.25), C(0.06, 0.06, 0.22), C(0.12, 0.35, 0.65)
        ]), "Cosmic Reef"),
        new([
            (C(1.0, 0.85, 0.35), 0), (C(0.95, 0.40, 0.35), 0.5), (C(0.75, 0.15, 0.40), 1)
        ], 135, new MeshGradientDef(3, 3,
        [
            new(0, 0), new(0.45, 0), new(1, 0),
            new(0, 0.6), new(0.7, 0.4), new(1, 0.5),
            new(0, 1), new(0.35, 1), new(1, 1)
        ],
        [
            C(1.0, 0.85, 0.35), C(1.0, 0.65, 0.25), C(1.0, 0.50, 0.30),
            C(1.0, 0.55, 0.20), C(0.95, 0.40, 0.35), C(0.90, 0.30, 0.45),
            C(0.80, 0.20, 0.25), C(0.90, 0.30, 0.30), C(0.75, 0.15, 0.40)
        ]), "Ember Glow"),
        new([(C(1.00, 0.60, 0.15), 0), (C(0.98, 0.35, 0.30), 0.45), (C(0.85, 0.18, 0.45), 1)], 135),
        new([(C(0.98, 0.82, 0.68), 0), (C(0.95, 0.60, 0.55), 1)], 135),
        new([(C(0.90, 0.25, 0.10), 0), (C(0.95, 0.55, 0.05), 0.5), (C(1.00, 0.85, 0.20), 1)], 135),
        new([(C(0.10, 0.70, 0.95), 0), (C(0.22, 0.40, 0.90), 0.55), (C(0.35, 0.20, 0.80), 1)], 135),
        new([(C(0.72, 0.90, 0.98), 0), (C(0.50, 0.75, 0.95), 1)], 160),
        new([(C(0.05, 0.15, 0.55), 0), (C(0.15, 0.35, 0.85), 0.5), (C(0.30, 0.60, 0.95), 1)], 150),
        new([(C(0.98, 0.40, 0.55), 0), (C(0.90, 0.30, 0.70), 0.4), (C(0.60, 0.25, 0.90), 0.75), (C(0.35, 0.30, 0.95), 1)], 135),
        new([(C(0.95, 0.25, 0.45), 0), (C(0.92, 0.50, 0.55), 1)], 150),
        new([(C(0.75, 0.65, 0.95), 0), (C(0.90, 0.78, 0.98), 1)], 135),
        new([(C(0.98, 0.20, 0.60), 0), (C(0.90, 0.50, 0.15), 0.3), (C(0.20, 0.90, 0.60), 0.6), (C(0.25, 0.50, 0.98), 1)], 135),
        new([(C(0.05, 0.45, 0.30), 0), (C(0.10, 0.60, 0.40), 0.5), (C(0.30, 0.80, 0.50), 1)], 150),
        new([(C(0.10, 0.75, 0.50), 0), (C(0.15, 0.55, 0.80), 0.35), (C(0.40, 0.30, 0.85), 0.65), (C(0.70, 0.25, 0.75), 1)], 135),
        new([(C(0.55, 0.90, 0.20), 0), (C(0.30, 0.75, 0.35), 0.5), (C(0.15, 0.60, 0.45), 1)], 135),
        new([(C(0.55, 0.85, 0.98), 0), (C(0.75, 0.60, 0.95), 0.35), (C(0.95, 0.45, 0.70), 0.7), (C(0.98, 0.55, 0.40), 1)], 150),
        new([(C(0.95, 0.30, 0.30), 0), (C(0.95, 0.70, 0.20), 0.25), (C(0.30, 0.85, 0.40), 0.5), (C(0.30, 0.60, 0.95), 0.75), (C(0.70, 0.30, 0.90), 1)], 135),
        new([(C(0.15, 0.10, 0.35), 0), (C(0.45, 0.20, 0.60), 0.4), (C(0.85, 0.40, 0.50), 0.7), (C(0.95, 0.70, 0.40), 1)], 135),
        new([(C(0.40, 0.90, 0.85), 0), (C(0.50, 0.65, 0.98), 0.35), (C(0.80, 0.50, 0.95), 0.65), (C(0.95, 0.60, 0.80), 1)], 120),
        new([(C(0.05, 0.05, 0.15), 0), (C(0.10, 0.10, 0.30), 0.5), (C(0.20, 0.15, 0.45), 1)], 150),
        new([(C(0.02, 0.05, 0.12), 0), (C(0.05, 0.15, 0.30), 0.4), (C(0.10, 0.35, 0.50), 0.75), (C(0.15, 0.50, 0.55), 1)], 135),
        new([(C(0.03, 0.03, 0.03), 0), (C(0.15, 0.15, 0.15), 1)], 135),
        new([(C(0.96, 0.96, 0.97), 0), (C(0.90, 0.91, 0.93), 1)], 160),
        new([(C(0.98, 0.96, 0.90), 0), (C(0.95, 0.90, 0.80), 1)], 135),
        new([(C(0.30, 0.35, 0.42), 0), (C(0.45, 0.50, 0.58), 0.5), (C(0.60, 0.65, 0.72), 1)], 135),
        new([(C(0.15, 0.15, 0.18), 0), (C(0.25, 0.25, 0.30), 0.5), (C(0.35, 0.35, 0.40), 1)], 150),
        new([(C(0.0, 0.6, 0.4), 0), (C(0.1, 0.85, 0.6), 0.5), (C(0.0, 0.5, 0.3), 1)], 135),
        new([(C(0.7, 0.1, 0.2), 0), (C(0.9, 0.2, 0.3), 0.5), (C(0.55, 0.05, 0.15), 1)], 150),
        new([(C(0.1, 0.15, 0.5), 0), (C(0.2, 0.3, 0.75), 0.5), (C(0.05, 0.1, 0.4), 1)], 120),
        new([(C(0.85, 0.75, 0.55), 0), (C(0.95, 0.88, 0.7), 0.5), (C(0.75, 0.65, 0.45), 1)], 135),
        new([(C(0.95, 0.95, 0.95), 0), (C(1.0, 1.0, 1.0), 0.5), (C(0.92, 0.92, 0.92), 1)], 180),
        new([(C(0.05, 0.05, 0.05), 0), (C(0.12, 0.12, 0.12), 0.5), (C(0.0, 0.0, 0.0), 1)], 180),
    ]);

    private static Color C(double r, double g, double b) =>
        Color.FromRgb((byte)Math.Round(r * 255), (byte)Math.Round(g * 255), (byte)Math.Round(b * 255));

    private static double TitleHeight(BeautifyConfig config) =>
        config.Mode == BeautifyMode.Window && !config.IsWindowSnap ? TitleBarHeight : 0;

    private static double Bound(double value, double max, double fallback) =>
        double.IsFinite(value) ? Math.Clamp(value, 0, max) : fallback;

    public static Rect ContentRect(Size size, BeautifyConfig config)
    {
        double padding = Bound(config.Padding, 1024, 48);
        return new Rect(padding, padding + TitleHeight(config), size.Width, size.Height);
    }

    public static double ShadowAlpha(double radius) => radius > 0 ? .42 + Math.Min(radius / 100, 1) * .38 : 0;
    public static double ContactShadowAlpha(double radius) => radius > 0 ? .20 + Math.Min(radius / 100, 1) * .30 : 0;
    public static double ShadowOffset(double radius) => radius > 0 ? Math.Min(4 + radius * .35, 18) : 0;
    public static double ContactShadowOffset(double radius) => radius > 0 ? Math.Min(2 + radius * .12, 10) : 0;
    public static double ContactShadowBlur(double radius) => radius > 0 ? Math.Min(4 + radius * .18, 16) : 0;

    public static BitmapSource Render(BitmapSource image, BeautifyConfig config)
    {
        Size original = BitmapUtil.PointSize(image);
        double scale = BitmapUtil.ScaleOf(image);
        var contents = ContentRect(original, config);
        double padding = contents.X;
        var size = new Size(original.Width + padding * 2, original.Height + padding * 2 + TitleHeight(config));
        var canvas = new Rect(size);
        double radius = Bound(config.CornerRadius, 1024, 10);
        double shadowRadius = Bound(config.ShadowRadius, 100, 20);
        bool window = TitleHeight(config) > 0;
        var body = window ? new Rect(padding, padding, contents.Width, contents.Height + TitleBarHeight) : contents;
        var box = new RectangleGeometry(body, radius, radius);
        BitmapSource? mesh = config.BackgroundEnabled ? PrerenderBackground(config,
            (int)Math.Round(size.Width * scale), (int)Math.Round(size.Height * scale)) : null;
        BitmapSource? shadow = shadowRadius > 0
            ? ShadowBitmap(size, scale, body, config.IsWindowSnap ? 0 : radius, window ? null : image, shadowRadius)
            : null;

        return BitmapUtil.Render(size, scale, dc =>
        {
            if (config.BackgroundEnabled) DrawGradientBackground(dc, canvas, config, mesh);
            if (shadow is not null) dc.DrawImage(shadow, canvas);
            if (!config.IsWindowSnap) dc.PushClip(box);
            if (window) DrawChrome(dc, body);
            dc.DrawImage(image, contents);
            if (!config.IsWindowSnap) dc.Pop();
        });
    }

    private static void DrawChrome(DrawingContext dc, Rect body)
    {
        dc.DrawRectangle(C(.97, .97, .97).ToBrush(), null, body);
        dc.DrawRectangle(C(.94, .94, .94).ToBrush(), null, new Rect(body.X, body.Y, body.Width, TitleBarHeight));
        // The screenshot starts at the same y coordinate as the separator in the reference.
        dc.DrawRectangle(C(.82, .82, .82).ToBrush(), null, new Rect(body.X, body.Y + TitleBarHeight, body.Width, .5));
        for (int i = 0; i < TrafficLights.Length; i++)
        {
            var (fill, ring) = TrafficLights[i];
            var center = new Point(body.X + 14 + i * 20, body.Y + 14);
            dc.DrawEllipse(fill.ToBrush(), null, center, 6, 6);
            dc.DrawEllipse(null, new Pen(ring.ToBrush(), .5), center, 5.5, 5.5);
        }
    }

    public static void DrawRoundedImageWithShadow(DrawingContext dc, BitmapSource image, Geometry clipPath, Rect rect,
        double shadowRadius)
    {
        if (shadowRadius > 0)
        {
            double margin = shadowRadius * 3 + ShadowOffset(shadowRadius);
            var bounds = rect;
            bounds.Inflate(margin, margin);
            double radius = clipPath is RectangleGeometry rounded ? rounded.RadiusX : 0;
            var local = new Rect(margin, margin, rect.Width, rect.Height);
            dc.DrawImage(ShadowBitmap(bounds.Size, BitmapUtil.ScaleOf(image), local, radius, image, shadowRadius), bounds);
        }
        dc.PushClip(clipPath);
        dc.DrawImage(image, rect);
        dc.Pop();
    }

    public static void DrawShadowedPath(DrawingContext dc, RectangleGeometry path, double radius)
    {
        if (radius <= 0) return;
        double margin = radius * 3 + ShadowOffset(radius);
        var bounds = path.Rect;
        bounds.Inflate(margin, margin);
        var local = new Rect(margin, margin, path.Rect.Width, path.Rect.Height);
        dc.DrawImage(ShadowBitmap(bounds.Size, 1, local, path.RadiusX, null, radius), bounds);
        dc.DrawGeometry(Brushes.White, null, path);
    }

    public static BitmapSource? PrerenderBackground(BeautifyConfig config, int width, int height) =>
        config.IsCustomBackground || config.Style.MeshDef is not { } mesh ? null : RenderMeshGradient(mesh, width, height);

    public static void DrawGradientBackground(DrawingContext dc, Rect rect, BeautifyConfig config, BitmapSource? prerenderedMesh = null)
    {
        if (rect.IsEmpty || rect.Width <= 0 || rect.Height <= 0) return;
        if (config.CustomBackgroundImage is { } custom)
        {
            var image = config.CachedBackgroundCGImage ?? BlurBackground(custom, config.BackgroundBlur);
            double ratio = Math.Max(rect.Width / image.PixelWidth, rect.Height / image.PixelHeight);
            double width = image.PixelWidth * ratio, height = image.PixelHeight * ratio;
            dc.PushClip(new RectangleGeometry(rect));
            dc.DrawImage(image, new Rect(rect.X + (rect.Width - width) / 2, rect.Y + (rect.Height - height) / 2, width, height));
            dc.Pop();
            return;
        }

        BitmapSource? background = prerenderedMesh ??
            PrerenderBackground(config, (int)Math.Ceiling(rect.Width), (int)Math.Ceiling(rect.Height));
        if (background is not null) dc.DrawImage(background, rect);
        else dc.DrawRectangle(LinearBrush(config.Style, rect), null, rect);
    }

    internal static LinearGradientBrush LinearBrush(BeautifyStyle style, Rect rect, double angleOffset = 0)
    {
        double angle = (style.Angle + angleOffset) * Math.PI / 180;
        double dx = Math.Cos(angle), dy = -Math.Sin(angle);
        double w = rect.Width / 2, h = rect.Height / 2;
        double length = Math.Sqrt(w * w + h * h);
        var brush = new LinearGradientBrush
        {
            MappingMode = BrushMappingMode.Absolute,
            ColorInterpolationMode = ColorInterpolationMode.SRgbLinearInterpolation,
            StartPoint = new Point(rect.X + w - dx * length, rect.Y + h - dy * length),
            EndPoint = new Point(rect.X + w + dx * length, rect.Y + h + dy * length)
        };
        foreach (var (color, location) in style.Stops) brush.GradientStops.Add(new GradientStop(color, location));
        brush.Freeze();
        return brush;
    }

    public static BitmapSource RenderMeshSwatch(MeshGradientDef mesh, double size) =>
        BitmapUtil.WithDpi(RenderMeshGradient(mesh, Math.Max(1, (int)(size * 2)), Math.Max(1, (int)(size * 2))), 192);

    public static BitmapSource RenderMeshGradient(MeshGradientDef mesh, int width, int height)
    {
        width = Math.Max(1, width);
        height = Math.Max(1, height);
        int expected = checked(mesh.Width * mesh.Height);
        if (mesh.Width < 2 || mesh.Height < 2 || mesh.Points.Count != expected || mesh.Colors.Count != expected)
            throw new ArgumentException("The mesh needs a point and color at each grid intersection.", nameof(mesh));

        const int divisions = 24;
        int columns = (mesh.Width - 1) * divisions + 1, rows = (mesh.Height - 1) * divisions + 1;
        var positions = new SKPoint[checked(columns * rows)];
        if (positions.Length > ushort.MaxValue) throw new ArgumentException("Mesh contains too many vertices.", nameof(mesh));
        var colors = new SKColor[positions.Length];
        var triangles = new ushort[checked((columns - 1) * (rows - 1) * 6)];
        int triangle = 0;

        for (int y = 0; y < rows; y++)
        for (int x = 0; x < columns; x++)
        {
            int cellX = Math.Min(x / divisions, mesh.Width - 2), cellY = Math.Min(y / divisions, mesh.Height - 2);
            double u = (double)(x - cellX * divisions) / divisions, v = (double)(y - cellY * divisions) / divisions;
            int tl = cellY * mesh.Width + cellX, bl = tl + mesh.Width;
            Point a = mesh.Points[tl], b = mesh.Points[tl + 1], c = mesh.Points[bl], d = mesh.Points[bl + 1];
            int index = y * columns + x;
            positions[index] = new SKPoint((float)(width * Bilinear(a.X, b.X, c.X, d.X, u, v)),
                (float)(height * Bilinear(a.Y, b.Y, c.Y, d.Y, u, v)));
            var ca = mesh.Colors[tl];
            var cb = mesh.Colors[tl + 1];
            var cc = mesh.Colors[bl];
            var cd = mesh.Colors[bl + 1];
            // Smooth the transitions between cells while retaining the exact color at every control point.
            u = u * u * (3 - 2 * u);
            v = v * v * (3 - 2 * v);
            colors[index] = new SKColor(
                (byte)Math.Round(Bilinear(ca.R, cb.R, cc.R, cd.R, u, v)),
                (byte)Math.Round(Bilinear(ca.G, cb.G, cc.G, cd.G, u, v)),
                (byte)Math.Round(Bilinear(ca.B, cb.B, cc.B, cd.B, u, v)),
                (byte)Math.Round(Bilinear(ca.A, cb.A, cc.A, cd.A, u, v)));
            if (x == columns - 1 || y == rows - 1) continue;
            triangles[triangle++] = (ushort)index;
            triangles[triangle++] = (ushort)(index + 1);
            triangles[triangle++] = (ushort)(index + columns);
            triangles[triangle++] = (ushort)(index + 1);
            triangles[triangle++] = (ushort)(index + columns + 1);
            triangles[triangle++] = (ushort)(index + columns);
        }

        using var bitmap = NewSkBitmap(width, height);
        using var canvas = new SKCanvas(bitmap);
        using var vertices = SKVertices.CreateCopy(SKVertexMode.Triangles, positions, null, colors, triangles);
        using var paint = new SKPaint();
        canvas.Clear(SKColors.Transparent);
        canvas.DrawVertices(vertices, SKBlendMode.Dst, paint);
        canvas.Flush();
        return ToWpf(bitmap, 96);
    }

    private static double Bilinear(double a, double b, double c, double d, double u, double v) =>
        (a + (b - a) * u) * (1 - v) + (c + (d - c) * u) * v;

    internal static BitmapSource BlurBackground(BitmapSource image, double radius)
    {
        float sigma = (float)Bound(radius, 50, 0);
        if (sigma == 0) return image.IsFrozen ? image : BitmapUtil.Materialize(image);
        using var input = ToSkImage(image);
        using var bitmap = NewSkBitmap(image.PixelWidth, image.PixelHeight);
        using var canvas = new SKCanvas(bitmap);
        using var blur = SKImageFilter.CreateBlur(sigma, sigma, SKShaderTileMode.Clamp);
        using var paint = new SKPaint { ImageFilter = blur };
        canvas.DrawImage(input, 0, 0, paint);
        canvas.Flush();
        return ToWpf(bitmap, image.DpiX);
    }

    private static BitmapSource ShadowBitmap(Size size, double scale, Rect body, double radius, BitmapSource? source, double shadowRadius)
    {
        using var bitmap = NewSkBitmap(Math.Max(1, (int)Math.Round(size.Width * scale)), Math.Max(1, (int)Math.Round(size.Height * scale)));
        using var canvas = new SKCanvas(bitmap);
        canvas.Clear(SKColors.Transparent);
        canvas.Scale((float)scale);
        var rect = new SKRect((float)body.Left, (float)body.Top, (float)body.Right, (float)body.Bottom);
        using var rounded = new SKRoundRect(rect, (float)radius, (float)radius);
        using var image = source is null ? null : ToSkImage(source);
        DrawShadow(ShadowAlpha(shadowRadius), ShadowOffset(shadowRadius), shadowRadius);
        DrawShadow(ContactShadowAlpha(shadowRadius), ContactShadowOffset(shadowRadius), ContactShadowBlur(shadowRadius));
        canvas.Flush();
        return ToWpf(bitmap, 96 * scale);

        void DrawShadow(double opacity, double offset, double blurRadius)
        {
            using var filter = SKImageFilter.CreateDropShadowOnly(0, (float)offset, (float)(blurRadius / 2), (float)(blurRadius / 2),
                new SKColor(0, 0, 0, (byte)Math.Round(opacity * 255)));
            using var paint = new SKPaint { IsAntialias = true, ImageFilter = filter, Color = SKColors.White };
            if (image is null) canvas.DrawRoundRect(rounded, paint);
            else
            {
                // Clip inside the layer so the blur extends beyond the rounded image.
                canvas.SaveLayer(paint);
                canvas.ClipRoundRect(rounded, SKClipOperation.Intersect, antialias: true);
                canvas.DrawImage(image, rect, new SKSamplingOptions(SKFilterMode.Linear));
                canvas.Restore();
            }
        }
    }

    private static SKBitmap NewSkBitmap(int width, int height) => new(width, height, SKColorType.Bgra8888, SKAlphaType.Premul);

    private static SKImage ToSkImage(BitmapSource source)
    {
        byte[] pixels = BitmapUtil.GetBgraPixels(source, out int stride);
        var info = new SKImageInfo(source.PixelWidth, source.PixelHeight, SKColorType.Bgra8888, SKAlphaType.Unpremul);
        using var data = SKData.CreateCopy(pixels);
        return SKImage.FromPixels(info, data, stride);
    }

    private static BitmapSource ToWpf(SKBitmap bitmap, double dpi)
    {
        byte[] pixels = new byte[checked(bitmap.RowBytes * bitmap.Height)];
        Marshal.Copy(bitmap.GetPixels(), pixels, 0, pixels.Length);
        return BitmapUtil.FromBgraPixels(pixels, bitmap.Width, bitmap.Height, dpi, premultiplied: true);
    }
}
