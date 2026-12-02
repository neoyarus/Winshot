using System.Runtime.InteropServices;

namespace Winshot;

/// <summary>
/// NSMenuItem equivalent for <see cref="NativeMenu"/>. Real Win32 popup menus (they follow the
/// Windows light/dark theme, keyboard navigation and accessibility for free).
/// </summary>
public sealed class NativeMenuItem
{
    public string Title { get; set; } = "";
    public Action? Action { get; set; }
    public bool IsEnabled { get; set; } = true;
    /// <summary>NSControl.StateValue.on</summary>
    public bool IsChecked { get; set; }
    /// <summary>Right-aligned accelerator text, e.g. "Ctrl+Shift+X" (keyEquivalent display).</summary>
    public string? Shortcut { get; set; }
    /// <summary>SF Symbol name rendered via <see cref="SymbolIcons"/> (NSMenuItem.image).</summary>
    public string? Symbol { get; set; }
    /// <summary>Explicit image (e.g. history thumbnail). Takes precedence over <see cref="Symbol"/>.</summary>
    public BitmapSource? Image { get; set; }
    public List<NativeMenuItem>? Submenu { get; set; }
    /// <summary>Builds the submenu lazily each time it opens (NSMenuDelegate.menuNeedsUpdate).</summary>
    public Func<List<NativeMenuItem>>? SubmenuProvider { get; set; }
    public bool IsSeparator { get; private init; }
    /// <summary>Arbitrary payload (NSMenuItem.tag / representedObject).</summary>
    public object? Tag { get; set; }

    public NativeMenuItem() { }
    public NativeMenuItem(string title, Action? action = null, string? symbol = null)
    {
        Title = title; Action = action; Symbol = symbol;
    }

    public static NativeMenuItem Separator() => new() { IsSeparator = true };
}

/// <summary>Shows Win32 popup menus built from <see cref="NativeMenuItem"/> trees (NSMenu.popUp).</summary>
public static class NativeMenu
{
    private const uint MF_STRING = 0x0, MF_GRAYED = 0x1, MF_CHECKED = 0x8, MF_POPUP = 0x10, MF_SEPARATOR = 0x800;
    private const uint MIIM_BITMAP = 0x80;
    private const uint TPM_RIGHTBUTTON = 0x2, TPM_RETURNCMD = 0x100, TPM_NONOTIFY = 0x80, TPM_LEFTALIGN = 0x0, TPM_BOTTOMALIGN = 0x20, TPM_TOPALIGN = 0x0, TPM_RIGHTALIGN = 0x8;

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct MENUITEMINFO
    {
        public uint cbSize, fMask, fType, fState, wID;
        public IntPtr hSubMenu, hbmpChecked, hbmpUnchecked, dwItemData;
        public string? dwTypeData;
        public uint cch;
        public IntPtr hbmpItem;
    }

    [DllImport("user32.dll")] private static extern IntPtr CreatePopupMenu();
    [DllImport("user32.dll")] private static extern bool DestroyMenu(IntPtr hMenu);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern bool AppendMenu(IntPtr hMenu, uint uFlags, UIntPtr uIDNewItem, string? lpNewItem);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern bool SetMenuItemInfo(IntPtr hmenu, uint item, bool fByPosition, ref MENUITEMINFO lpmii);
    [DllImport("user32.dll")] private static extern int GetMenuItemCount(IntPtr hMenu);
    [DllImport("user32.dll")] private static extern bool DeleteMenu(IntPtr hMenu, uint uPosition, uint uFlags);
    [DllImport("user32.dll")] private static extern uint TrackPopupMenuEx(IntPtr hmenu, uint fuFlags, int x, int y, IntPtr hwnd, IntPtr lptpm);
    [DllImport("user32.dll")] private static extern bool EndMenu();

    private sealed class Session
    {
        public readonly Dictionary<uint, NativeMenuItem> Commands = new();
        public readonly Dictionary<IntPtr, NativeMenuItem> LazySubmenus = new();
        public readonly List<IntPtr> Bitmaps = new();
        public uint NextId = 1;
        public bool IsDark;
        public double Scale = 1;
    }

    private static Session? _active;
    private static bool _hooked;

    public static bool IsOpen => _active != null;

    /// <summary>Closes an open menu (NSMenu.cancelTracking).</summary>
    public static void Cancel() { if (_active != null) EndMenu(); }

    /// <summary>
    /// Shows the menu at a global-pixel point (default: the pointer) and runs the chosen item's action
    /// after the menu closes. Blocks in a modal loop like NSMenu.popUp.
    /// </summary>
    public static NativeMenuItem? Show(IList<NativeMenuItem> items, Point? globalPixel = null, IntPtr owner = default, bool alignBottom = false)
    {
        if (_active != null) return null;
        EnsureHook();
        owner = owner == IntPtr.Zero ? MessageWindow.Shared.Handle : owner;
        // Native menus are only dark when the owner is opted in; icons are tinted to match.
        SystemAppearance.AllowDarkMenus(owner);
        var session = new Session { IsDark = SystemAppearance.IsDarkMode };
        var pos = globalPixel ?? ScreenInfo.CursorGlobalPixel;
        session.Scale = ScreenInfo.FromGlobalPixel(pos).Scale;
        var hmenu = Build(items, session);
        _active = session;
        NativeMenuItem? chosen = null;
        try
        {
            Native.SetForegroundWindow(owner);
            uint flags = TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY | (alignBottom ? TPM_BOTTOMALIGN : TPM_TOPALIGN) | TPM_LEFTALIGN;
            uint cmd = TrackPopupMenuEx(hmenu, flags, (int)Math.Round(pos.X), (int)Math.Round(pos.Y), owner, IntPtr.Zero);
            Native.PostMessage(owner, 0 /* WM_NULL */, IntPtr.Zero, IntPtr.Zero);
            if (cmd != 0 && session.Commands.TryGetValue(cmd, out var item)) chosen = item;
        }
        finally
        {
            _active = null;
            DestroyMenu(hmenu);
            foreach (var b in session.Bitmaps) Native.DeleteObject(b);
        }
        if (chosen?.Action != null)
        {
            try { chosen.Action(); } catch (Exception ex) { Log.Error($"Menu action '{chosen.Title}' failed", ex); }
        }
        return chosen;
    }

    private static IntPtr Build(IList<NativeMenuItem> items, Session s)
    {
        var h = CreatePopupMenu();
        Fill(h, items, s);
        return h;
    }

    private static void Fill(IntPtr h, IList<NativeMenuItem> items, Session s)
    {
        foreach (var item in items)
        {
            if (item.IsSeparator) { AppendMenu(h, MF_SEPARATOR, UIntPtr.Zero, null); continue; }
            var text = (item.Title ?? "").Replace("&", "&&");
            if (!string.IsNullOrEmpty(item.Shortcut)) text += "\t" + item.Shortcut;
            uint flags = MF_STRING | (item.IsEnabled ? 0 : MF_GRAYED) | (item.IsChecked ? MF_CHECKED : 0);
            if (item.Submenu != null || item.SubmenuProvider != null)
            {
                var sub = CreatePopupMenu();
                if (item.Submenu != null) Fill(sub, item.Submenu, s);
                else { s.LazySubmenus[sub] = item; AppendMenu(sub, MF_STRING | MF_GRAYED, UIntPtr.Zero, "…"); }
                AppendMenu(h, flags | MF_POPUP, (UIntPtr)(ulong)sub.ToInt64(), text);
            }
            else
            {
                uint id = s.NextId++;
                s.Commands[id] = item;
                AppendMenu(h, flags, (UIntPtr)id, text);
            }
            var bmp = MakeBitmap(item, s);
            if (bmp != IntPtr.Zero)
            {
                s.Bitmaps.Add(bmp);
                var mii = new MENUITEMINFO { cbSize = (uint)Marshal.SizeOf<MENUITEMINFO>(), fMask = MIIM_BITMAP, hbmpItem = bmp };
                SetMenuItemInfo(h, (uint)(GetMenuItemCount(h) - 1), true, ref mii);
            }
        }
    }

    private static IntPtr MakeBitmap(NativeMenuItem item, Session s)
    {
        try
        {
            int px = (int)Math.Round(16 * s.Scale);
            BitmapSource? src = item.Image;
            if (src == null && item.Symbol != null)
            {
                var color = s.IsDark ? Color.FromRgb(0xF2, 0xF2, 0xF2) : Color.FromRgb(0x1A, 0x1A, 0x1A);
                if (!item.IsEnabled) color = color.WithAlpha(0.4);
                src = SymbolIcons.Render(item.Symbol, px, color);
            }
            if (src == null) return IntPtr.Zero;
            if (item.Image != null)
            {
                // Thumbnails: fit into a wider slot so they stay legible (history submenu).
                int h = (int)Math.Round(18 * s.Scale);
                double scale = Math.Min((h * 1.6) / src.PixelWidth, (double)h / src.PixelHeight);
                src = new TransformedBitmap(src, new ScaleTransform(scale, scale));
            }
            return HBitmapFactory.CreatePremultiplied(src);
        }
        catch (Exception ex)
        {
            Log.Error("Menu bitmap failed", ex);
            return IntPtr.Zero;
        }
    }

    private static void EnsureHook()
    {
        if (_hooked) return;
        _hooked = true;
        MessageWindow.Shared.AddHook(HandleInitMenuPopup);
    }

    /// <summary>Owners other than the message window must forward WM_INITMENUPOPUP here for lazy submenus.</summary>
    public static IntPtr? HandleInitMenuPopup(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam)
    {
        if (msg != Native.WM_INITMENUPOPUP || _active == null) return null;
        var hmenu = wParam;
        if (_active.LazySubmenus.TryGetValue(hmenu, out var item) && item.SubmenuProvider != null)
        {
            _active.LazySubmenus.Remove(hmenu);
            while (GetMenuItemCount(hmenu) > 0) DeleteMenu(hmenu, 0, 0x400 /* MF_BYPOSITION */);
            List<NativeMenuItem> children;
            try { children = item.SubmenuProvider(); }
            catch (Exception ex) { Log.Error("Submenu provider failed", ex); children = new(); }
            Fill(hmenu, children, _active);
            return IntPtr.Zero;
        }
        return null;
    }
}

/// <summary>BitmapSource → GDI HBITMAP / HICON conversions.</summary>
public static class HBitmapFactory
{
    /// <summary>32-bpp top-down premultiplied DIB (menu item images, layered windows).</summary>
    public static IntPtr CreatePremultiplied(BitmapSource src) => CreateDib(src, PixelFormats.Pbgra32);

    /// <summary>32-bpp top-down DIB in the given format (Pbgra32 for menus/layered windows, Bgra32 for icons).</summary>
    public static IntPtr CreateDib(BitmapSource src, PixelFormat format)
    {
        var pbgra = src.Format == format ? src : new FormatConvertedBitmap(src, format, null, 0);
        int w = pbgra.PixelWidth, h = pbgra.PixelHeight, stride = w * 4;
        var bmi = new Native.BITMAPINFOHEADER
        {
            biSize = Marshal.SizeOf<Native.BITMAPINFOHEADER>(), biWidth = w, biHeight = -h, biPlanes = 1, biBitCount = 32, biCompression = Native.BI_RGB,
        };
        var hbmp = Native.CreateDIBSection(IntPtr.Zero, ref bmi, Native.DIB_RGB_COLORS, out var bits, IntPtr.Zero, 0);
        if (hbmp == IntPtr.Zero) return IntPtr.Zero;
        pbgra.CopyPixels(new Int32Rect(0, 0, w, h), bits, stride * h, stride);
        return hbmp;
    }

    /// <summary>HICON for tray/window icons (caller must DestroyIcon).</summary>
    public static IntPtr CreateIcon(BitmapSource src)
    {
        var color = CreateDib(src, PixelFormats.Bgra32);
        var mask = Native.CreateBitmap(src.PixelWidth, src.PixelHeight, 1, 1, IntPtr.Zero);
        var info = new Native.ICONINFO { fIcon = true, hbmColor = color, hbmMask = mask };
        var icon = Native.CreateIconIndirect(ref info);
        Native.DeleteObject(color);
        Native.DeleteObject(mask);
        return icon;
    }
}
