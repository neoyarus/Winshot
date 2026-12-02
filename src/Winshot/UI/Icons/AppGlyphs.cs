namespace Winshot;

/// <summary>
/// Winshot's tray glyph (matches the app icon, see assets/winshot-icon.svg and scripts/generate-app-icon.py):
/// viewfinder brackets around a W, drawn as round-capped strokes in a 24-unit box.
/// </summary>
internal static class AppGlyphs
{
    public const double TrayViewBox = 24;

    /// <summary>(path data, stroke width) pairs; widened into fill geometry by <see cref="SymbolIcons"/>.</summary>
    public static readonly (string Path, double Width)[] TrayStrokes =
    [
        ("M 3.5,8 V 5.5 A 2,2 0 0 1 5.5,3.5 H 8", 1.8),
        ("M 16,3.5 H 18.5 A 2,2 0 0 1 20.5,5.5 V 8", 1.8),
        ("M 20.5,16 V 18.5 A 2,2 0 0 1 18.5,20.5 H 16", 1.8),
        ("M 8,20.5 H 5.5 A 2,2 0 0 1 3.5,18.5 V 16", 1.8),
        ("M 7.4,9.4 L 9.3,14.8 L 12,10.9 L 14.7,14.8 L 16.6,9.4", 2.0),
    ];
}
