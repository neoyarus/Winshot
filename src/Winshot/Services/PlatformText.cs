using System.Text;
using System.Text.RegularExpressions;

namespace Winshot;

/// <summary>
/// The single place where macshot's user-facing text is adapted for Windows.
/// Rule: text is only changed when the OS difference makes the original wrong
/// (app name, Finder, ⌘ shortcuts, menu bar → tray, Retina, System Settings).
/// Everything else is shown exactly as macshot shows it.
/// </summary>
public static partial class PlatformText
{
    public const string AppName = "Winshot";

    internal static string CurrentLanguage { get; set; } = "en";

    /// <summary>English replacements for whole keys whose meaning is macOS-specific.</summary>
    private static readonly Dictionary<string, string> EnglishOverrides = new(StringComparer.Ordinal)
    {
        ["Quick Look"] = "Preview",
        ["Hide menu bar icon"] = "Hide tray icon",
        ["Menu Bar Order"] = "Tray Menu Order",
        ["Choose the order of capture actions in the macshot menu bar menu."] = "Choose the order of capture actions in the Winshot tray menu.",
        ["Menu bar icon:"] = "Tray icon:",
        ["Stop recording from the menu bar icon instead."] = "Stop recording from the tray icon instead.",
        ["Halves dimensions on Retina displays, ~4x smaller files"] = "Halves dimensions on high-DPI displays, ~4x smaller files",
        ["A free, open-source screenshot & screen recording tool for macOS.\nFully native, built with Swift and AppKit."] =
            "A free, open-source screenshot & screen recording tool for Windows.\nFully native, built with C# and WPF.",
        ["Download language packs in System Settings…"] = "Download language packs in Windows Settings…",
    };

    /// <summary>Plain substring replacements applied to English text only.</summary>
    private static readonly (string From, string To)[] EnglishReplacements =
    [
        ("System Settings › Privacy & Security", "Windows Settings › Privacy & security"),
        ("System Settings", "Windows Settings"),
        ("System Preferences", "Windows Settings"),
        ("another Mac", "another PC"),
        ("inside macshot's app container", "in Winshot's app data folder"),
        ("menu bar icon", "tray icon"),
        ("Menu bar icon", "Tray icon"),
        ("menu bar", "system tray"),
        ("Menu Bar", "System Tray"),
        ("Menu bar", "System tray"),
        ("Retina", "high-DPI"),
        ("in Terminal", "in a terminal"),
    ];

    /// <summary>Replacements applied to every language (brand names are untranslated in all tables).</summary>
    private static readonly (string From, string To)[] UniversalReplacements =
    [
        ("macshot", AppName),
        ("MacShot", AppName),
        ("Macshot", AppName),
        ("Finder", "File Explorer"),
    ];

    public static string Adapt(string key, string value)
    {
        bool english = CurrentLanguage == "en" || ReferenceEquals(key, value) || key == value;
        if (english && EnglishOverrides.TryGetValue(key, out var ov)) return ov;

        var s = value;
        if (english)
        {
            foreach (var (from, to) in EnglishReplacements)
                if (s.Contains(from, StringComparison.Ordinal)) s = s.Replace(from, to, StringComparison.Ordinal);
        }
        foreach (var (from, to) in UniversalReplacements)
            if (s.Contains(from, StringComparison.Ordinal)) s = s.Replace(from, to, StringComparison.Ordinal);
        if (s.IndexOfAny(MacKeyGlyphs) >= 0) s = ConvertShortcutGlyphs(s);
        return s;
    }

    private static readonly char[] MacKeyGlyphs = ['⌘', '⌥', '⌃', '⇧', '↩', '⏎', '⌫', '⌦', '⎋', '⇥'];

    /// <summary>
    /// Converts macOS shortcut glyph notation to Windows notation:
    /// "⇧⌘S" → "Ctrl+Shift+S", "⌘↩" → "Ctrl+Enter", "(⌘, ⌥, ⌃, ⇧)" → "(Ctrl, Alt, Win, Shift)".
    /// Mapping: ⌘ Command → Ctrl, ⌥ Option → Alt, ⌃ Control → Win, ⇧ Shift → Shift.
    /// </summary>
    public static string ConvertShortcutGlyphs(string s)
    {
        return ShortcutRunRegex().Replace(s, m =>
        {
            var mods = m.Groups["mods"].Value;
            var key = m.Groups["key"].Value;
            if (mods.Length == 0) return KeyName(key);
            var parts = new List<string>();
            if (mods.Contains('⌘')) parts.Add("Ctrl");
            if (mods.Contains('⌃')) parts.Add("Win");
            if (mods.Contains('⌥')) parts.Add("Alt");
            if (mods.Contains('⇧')) parts.Add("Shift");
            if (key.Length == 0) return string.Join(", ", parts); // isolated modifier glyph
            parts.Add(KeyName(key));
            return string.Join("+", parts);
        });
    }

    private static string KeyName(string key) => key switch
    {
        "↩" or "⏎" => "Enter",
        "⌫" => "Backspace",
        "⌦" => "Delete",
        "⎋" => "Esc",
        "⇥" => "Tab",
        "" => "",
        _ => key.ToUpperInvariant(),
    };

    [GeneratedRegex(@"(?<mods>[⌘⌥⌃⇧]+)(?<key>[↩⏎⌫⌦⎋⇥]|[A-Za-z0-9.\-=\[\];'/\\`+]|,(?!\s)|←|→|↑|↓)?|(?<mods>)(?<key>[↩⏎⌫⌦⎋⇥])")]
    private static partial Regex ShortcutRunRegex();

    /// <summary>
    /// Display string for a Windows shortcut (used for menus, tooltips and settings).
    /// Order follows Windows convention: Ctrl+Win+Alt+Shift+Key.
    /// </summary>
    public static string ShortcutDisplay(ModifierKeys modifiers, string keyName)
    {
        var sb = new StringBuilder();
        if (modifiers.HasFlag(ModifierKeys.Control)) sb.Append("Ctrl+");
        if (modifiers.HasFlag(ModifierKeys.Windows)) sb.Append("Win+");
        if (modifiers.HasFlag(ModifierKeys.Alt)) sb.Append("Alt+");
        if (modifiers.HasFlag(ModifierKeys.Shift)) sb.Append("Shift+");
        sb.Append(keyName);
        return sb.ToString();
    }
}
