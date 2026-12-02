using System.Runtime.InteropServices;
using System.Windows.Interop;

namespace Winshot;

public sealed partial class AppController
{
    private static void ApplyDefaultMenuKeyEquivalent(string key, NativeMenuItem item, List<NativeMenuItem> menu)
    {
        var shortcut = PlatformText.ShortcutDisplay(ModifierKeys.Control, key.ToUpperInvariant());
        if (string.IsNullOrEmpty(item.Shortcut) && !menu.Any(other => string.Equals(other.Shortcut, shortcut, StringComparison.OrdinalIgnoreCase)))
            item.Shortcut = shortcut;
    }

    private static NativeMenuItem? ShowNativeMenu(List<NativeMenuItem> items, Point anchor)
    {
        // TrackPopupMenu uses a modal message loop. A thread-local message filter
        // gives the tray popup the same Ctrl chords as macshot's open menu.
        NativeMenuItem? shortcutItem = null;
        AppNative.MenuFilter filter = (code, wParam, lParam) =>
        {
            const int msgfMenu = 2;
            const int keyDown = 0x0100;
            if (code == msgfMenu && lParam != IntPtr.Zero && Marshal.PtrToStructure<MSG>(lParam) is { message: keyDown } message &&
                AppNative.GetKeyState(0x11) < 0 && AppNative.GetKeyState(0x10) >= 0 &&
                AppNative.GetKeyState(0x12) >= 0 && AppNative.GetKeyState(0x5B) >= 0 && AppNative.GetKeyState(0x5C) >= 0)
            {
                string? character = KeyboardShortcutMatcher.CurrentLayoutCharacter((uint)message.wParam.ToInt64())?.ToUpperInvariant();
                if (character is not null)
                {
                    var chord = PlatformText.ShortcutDisplay(ModifierKeys.Control, character);
                    shortcutItem = items.FirstOrDefault(item => item.IsEnabled && item.Action is not null &&
                        string.Equals(item.Shortcut, chord, StringComparison.OrdinalIgnoreCase));
                    if (shortcutItem is not null)
                    {
                        NativeMenu.Cancel();
                        return new IntPtr(1);
                    }
                }
            }

            return AppNative.CallNextHookEx(IntPtr.Zero, code, wParam, lParam);
        };

        const int whMsgFilter = -1;
        var hook = AppNative.SetWindowsHookEx(whMsgFilter, filter, IntPtr.Zero, Native.GetCurrentThreadId());
        NativeMenuItem? chosen;
        try { chosen = NativeMenu.Show(items, anchor, alignBottom: true); }
        finally
        {
            if (hook != IntPtr.Zero) AppNative.UnhookWindowsHookEx(hook);
            GC.KeepAlive(filter);
        }
        if (chosen is not null) return chosen;
        shortcutItem?.Action?.Invoke();
        return shortcutItem;
    }
}

internal static partial class AppNative
{
    internal delegate IntPtr MenuFilter(int code, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll")]
    internal static extern short GetKeyState(int virtualKey);

    [DllImport("user32.dll", EntryPoint = "SetWindowsHookExW")]
    internal static extern IntPtr SetWindowsHookEx(int idHook, MenuFilter filter, IntPtr module, uint threadId);

    [DllImport("user32.dll")]
    internal static extern bool UnhookWindowsHookEx(IntPtr hook);

    [DllImport("user32.dll")]
    internal static extern IntPtr CallNextHookEx(IntPtr hook, int code, IntPtr wParam, IntPtr lParam);
}
