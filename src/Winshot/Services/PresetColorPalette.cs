namespace Winshot;

public static class PresetColorPalette
{
    public const string DefaultsKey = "presetColors";
    public const int MaxCount = 24;

    public static IReadOnlyList<Color> DefaultColors { get; } = Array.AsReadOnly(new[]
    {
        MacColors.SystemRed, MacColors.SystemOrange, MacColors.SystemYellow, MacColors.SystemGreen, MacColors.SystemBlue,
        MacColors.SystemPurple, MacColors.SystemPink, System.Windows.Media.Colors.White, ColorExtensions.White(2d / 3),
        ColorExtensions.White(.5), ColorExtensions.White(1d / 3), System.Windows.Media.Colors.Black
    });

    public static IReadOnlyList<Color> Colors
    {
        get
        {
            if (Defaults.Json(DefaultsKey) is not JsonArray stored)
                return DefaultColors;
            var colors = new List<Color>(Math.Min(stored.Count, MaxCount));
            foreach (var value in stored)
            {
                if (value is JsonValue item && item.TryGetValue<string>(out var hex) &&
                    hex is { Length: 6 } && hex.All(char.IsAsciiHexDigit) && ColorExtensions.TryParseHex(hex, out var color))
                    colors.Add(color);
                if (colors.Count == MaxCount)
                    break;
            }
            return colors;
        }
    }

    public static void Save(IEnumerable<Color> colors) => Defaults.Set(DefaultsKey, colors.Take(MaxCount).Select(Hex));
    public static void Reset() => Defaults.Remove(DefaultsKey);
    public static string Hex(Color color) => color.ToHexRGB()[1..];
}
