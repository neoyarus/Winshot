using System.Globalization;
using System.Runtime.InteropServices;
using System.Text;

namespace Winshot;

public static class EmojiCatalog
{
    public sealed record Entry(string Emoji, string Name);

    private static readonly Lazy<IReadOnlyList<Entry>> Catalog = new(() => Build());
    public static IReadOnlyList<Entry> All => Catalog.Value;

    public static IReadOnlyList<Entry> Search(string query, IReadOnlyList<Entry>? entries = null)
    {
        entries ??= All;
        var trimmed = query.Trim();
        if (trimmed.Length == 0)
            return entries;
        var words = trimmed.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
        return entries.Where(entry => entry.Emoji == trimmed ||
            words.All(word => entry.Name.Contains(word, StringComparison.OrdinalIgnoreCase))).ToList();
    }

    public static IReadOnlyList<Entry> Build(GlyphTypeface? font = null)
    {
        font ??= EmojiFont();
        List<Entry> results = [];
        if (font is null)
            return results;

        (int Start, int End)[] ranges = [(0x00A9, 0x00AE), (0x203C, 0x3299), (0x1F000, 0x1FAFF)];
        foreach (var (start, end) in ranges)
        {
            for (int codepoint = start; codepoint <= end; codepoint++)
            {
                if (codepoint is >= 0x1F1E6 and <= 0x1F1FF ||
                    !ModelNative.HasUnicodeProperty(codepoint, ModelUnicodeProperty.Emoji) ||
                    ModelNative.HasUnicodeProperty(codepoint, ModelUnicodeProperty.EmojiModifier) ||
                    !font.CharacterToGlyphMap.ContainsKey(codepoint))
                    continue;

                var emoji = char.ConvertFromUtf32(codepoint);
                if (!ModelNative.HasUnicodeProperty(codepoint, ModelUnicodeProperty.EmojiPresentation))
                    emoji += "\uFE0F";
                results.Add(new Entry(emoji, UnicodeName(codepoint).ToLowerInvariant()));
            }
        }

        // Windows' emoji font may omit regional indicators or draw them as
        // separate letters. Include flags only when the font shapes the pair.
        var regions = CultureInfo.GetCultures(CultureTypes.SpecificCultures)
            .Select(culture => new RegionInfo(culture.Name))
            .GroupBy(region => region.TwoLetterISORegionName)
            .Select(group => group.First())
            .OrderBy(region => region.TwoLetterISORegionName, StringComparer.Ordinal);
        foreach (var region in regions)
        {
            var code = region.TwoLetterISORegionName;
            if (code.Length != 2 || !code.All(char.IsAsciiLetterUpper))
                continue;
            var flag = string.Concat(code.Select(c => char.ConvertFromUtf32(0x1F1E6 + c - 'A')));
            if (CanDraw(flag, font) && ModelEmojiRenderer.CanDrawFlag(flag))
                results.Add(new Entry(flag, $"flag {code} {region.EnglishName} {region.DisplayName}".ToLowerInvariant()));
        }

        return results.AsReadOnly();
    }

    public static bool CanDraw(string text, GlyphTypeface? font = null)
    {
        font ??= EmojiFont();
        if (font is null)
            return false;
        bool any = false;
        foreach (var scalar in text.EnumerateRunes())
        {
            if (scalar.Value == 0xFE0F)
                continue;
            if (!font.CharacterToGlyphMap.TryGetValue(scalar.Value, out ushort glyph) || glyph == 0)
                return false;
            any = true;
        }
        return any;
    }

    private static GlyphTypeface? EmojiFont()
    {
        var typeface = new Typeface(UIFonts.Emoji, FontStyles.Normal, FontWeights.Normal, FontStretches.Normal);
        return typeface.TryGetGlyphTypeface(out var face) ? face : null;
    }

    private static unsafe string UnicodeName(int scalar)
    {
        const int capacity = 256;
        byte* buffer = stackalloc byte[capacity];
        int error = 0;
        int length = ModelNative.UnicodeName(scalar, 0, buffer, capacity, &error);
        return error <= 0 && length > 0 ? Encoding.ASCII.GetString(buffer, length) : "";
    }
}

internal enum ModelUnicodeProperty
{
    Emoji = 57,
    EmojiPresentation = 58,
    EmojiModifier = 59
}

internal static partial class ModelNative
{
    [DllImport("icu.dll", EntryPoint = "u_hasBinaryProperty", CallingConvention = CallingConvention.Cdecl)]
    [return: MarshalAs(UnmanagedType.I1)]
    internal static extern bool HasUnicodeProperty(int scalar, ModelUnicodeProperty property);

    [DllImport("icu.dll", EntryPoint = "u_charName", CallingConvention = CallingConvention.Cdecl)]
    internal static extern unsafe int UnicodeName(int scalar, int choice, byte* buffer, int capacity, int* error);
}
