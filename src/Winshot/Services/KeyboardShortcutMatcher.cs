using System.Globalization;
using System.Runtime.InteropServices;

namespace Winshot;

/// <summary>Resolves semantic shortcuts using the active keyboard layout.</summary>
public static class KeyboardShortcutMatcher
{
    public const ModifierKeys RelevantModifiers =
        ModifierKeys.Control | ModifierKeys.Shift | ModifierKeys.Alt | ModifierKeys.Windows;

    private const uint VirtualKeyToScan = 4;
    private const uint ScanToVirtualKey = 3;
    private static IntPtr _lastLayout;
    private static IntPtr _lastAsciiLayout;

    public static ModifierKeys Modifiers(KeyEventArgs e) => e.KeyboardDevice.Modifiers & RelevantModifiers;

    public static Key EventKey(KeyEventArgs e) => e.Key switch
    {
        Key.System => e.SystemKey,
        Key.ImeProcessed => e.ImeProcessedKey,
        Key.DeadCharProcessed => e.DeadCharProcessedKey,
        _ => e.Key,
    };

    public static bool Matches(KeyEventArgs e, string character, ModifierKeys modifiers) =>
        Matches(SemanticCharacter(e), Modifiers(e), character, modifiers);

    public static bool Matches(string? actual, ModifierKeys actualModifiers, string expected, ModifierKeys expectedModifiers) =>
        (actualModifiers & RelevantModifiers) == (expectedModifiers & RelevantModifiers) &&
        actual != null && Normalize(actual) is { } character && character == Normalize(expected);

    public static string? SemanticCharacter(KeyEventArgs e) =>
        CharactersForKey((uint)KeyInterop.VirtualKeyFromKey(EventKey(e))).Semantic;

    public static IReadOnlyList<string> ToolCharacters(KeyEventArgs e)
    {
        var (direct, semantic) = CharactersForKey((uint)KeyInterop.VirtualKeyFromKey(EventKey(e)));
        if (direct == null) return semantic == null ? [] : [semantic];
        return semantic == null || semantic == direct ? [direct] : [direct, semantic];
    }

    public static string? CurrentLayoutCharacter(uint keyCode) =>
        Translate(keyCode, SettingsNative.GetKeyboardLayout(0));

    internal static string? Normalize(string value)
    {
        if (value.Length == 0 || new StringInfo(value).LengthInTextElements != 1 ||
            value.Any(c => char.IsControl(c) || c is '\u2028' or '\u2029'))
            return null;
        return value.ToLowerInvariant();
    }

    internal static (string? Direct, string? Semantic) CharactersForKey(uint keyCode)
    {
        var layout = SettingsNative.GetKeyboardLayout(0);
        if (_lastLayout != layout)
        {
            _lastLayout = layout;
            if (IsAsciiLayout(layout)) _lastAsciiLayout = layout;
        }

        var direct = Translate(keyCode, layout);
        if (IsAscii(direct)) return (direct, direct);

        var scan = SettingsNative.MapVirtualKeyEx(keyCode, VirtualKeyToScan, layout);
        if (scan == 0) return (direct, direct);

        // Transfer the physical position to the Latin layout. A virtual key
        // from an AZERTY or Dvorak layout is not a portable scan code.
        var fallback = _lastAsciiLayout != IntPtr.Zero ? _lastAsciiLayout : FindAsciiLayout();
        if (fallback != IntPtr.Zero)
        {
            var fallbackKey = SettingsNative.MapVirtualKeyEx(scan, ScanToVirtualKey, fallback);
            return (direct, Translate(fallbackKey, fallback) ?? direct);
        }

        // A Windows profile can have no Latin keyboard enabled. Map the
        // standard US printable scan positions without changing that profile.
        return (direct, UsCharacter(scan) ?? direct);
    }

    private static bool IsAsciiLayout(IntPtr layout) =>
        IsAscii(Translate('A', layout)) && IsAscii(Translate('Q', layout)) && IsAscii(Translate('Z', layout));

    private static bool IsAscii(string? value) => value is { Length: 1 } && char.IsAscii(value[0]);

    private static IntPtr FindAsciiLayout()
    {
        var layouts = new IntPtr[SettingsNative.GetKeyboardLayoutList(0, null)];
        int count = SettingsNative.GetKeyboardLayoutList(layouts.Length, layouts);
        for (int i = 0; i < count; i++)
        {
            if (IsAsciiLayout(layouts[i])) return _lastAsciiLayout = layouts[i];
        }
        return IntPtr.Zero;
    }

    internal static unsafe string? Translate(uint keyCode, IntPtr layout)
    {
        if (keyCode == 0) return null;
        var scan = SettingsNative.MapVirtualKeyEx(keyCode, VirtualKeyToScan, layout);
        byte* state = stackalloc byte[256];
        new Span<byte>(state, 256).Clear();
        char* buffer = stackalloc char[8];
        // Bit 2 keeps this query from consuming a pending dead-key state.
        int length = SettingsNative.ToUnicodeEx(keyCode, scan & 0xff, state, buffer, 8, 4, layout);
        if (length < 0) length = 1; // Use the spacing version of a dead key.
        return length is > 0 and <= 8 ? Normalize(new string(buffer, 0, length)) : null;
    }

    private static string? UsCharacter(uint scan)
    {
        const string numberRow = "1234567890-=";
        const string upperRow = "qwertyuiop[]";
        const string homeRow = "asdfghjkl;'";
        const string lowerRow = "zxcvbnm,./";
        return scan switch
        {
            >= 0x02 and <= 0x0D => numberRow[(int)scan - 0x02].ToString(),
            >= 0x10 and <= 0x1B => upperRow[(int)scan - 0x10].ToString(),
            >= 0x1E and <= 0x28 => homeRow[(int)scan - 0x1E].ToString(),
            0x29 => "\x60",
            0x2B => "\\",
            >= 0x2C and <= 0x35 => lowerRow[(int)scan - 0x2C].ToString(),
            0x39 => " ",
            _ => null,
        };
    }

    internal static unsafe string? KeyName(uint keyCode)
    {
        uint scan = SettingsNative.MapVirtualKeyEx(keyCode, VirtualKeyToScan, SettingsNative.GetKeyboardLayout(0));
        int keyData = (int)((scan & 0xff) << 16) | (scan >= 0xE000 ? 1 << 24 : 0);
        char* buffer = stackalloc char[64];
        int length = SettingsNative.GetKeyNameText(keyData, buffer, 64);
        return length > 0 ? new string(buffer, 0, length) : null;
    }
}

internal static partial class SettingsNative
{
    [LibraryImport("user32.dll")]
    internal static partial IntPtr GetActiveWindow();

    [LibraryImport("user32.dll")]
    internal static partial IntPtr GetWindow(IntPtr hwnd, uint command);

    [LibraryImport("user32.dll", EntryPoint = "SendMessageW")]
    internal static partial IntPtr SendMessage(IntPtr hwnd, uint message, IntPtr wParam, IntPtr lParam);

    [LibraryImport("user32.dll")]
    internal static partial IntPtr GetKeyboardLayout(uint threadId);

    [LibraryImport("user32.dll")]
    internal static partial int GetKeyboardLayoutList(int count, [Out, MarshalAs(UnmanagedType.LPArray, SizeParamIndex = 0)] IntPtr[]? layouts);

    [LibraryImport("user32.dll", EntryPoint = "MapVirtualKeyExW")]
    internal static partial uint MapVirtualKeyEx(uint code, uint mapType, IntPtr layout);

    [LibraryImport("user32.dll")]
    internal static unsafe partial int ToUnicodeEx(uint virtualKey, uint scanCode, byte* state, char* buffer,
        int bufferLength, uint flags, IntPtr layout);

    [LibraryImport("user32.dll", EntryPoint = "GetKeyNameTextW")]
    internal static unsafe partial int GetKeyNameText(int keyData, char* buffer, int bufferLength);
}
