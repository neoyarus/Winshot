namespace Winshot;

/// <summary>Port of CaptureMenuItemID (AppDelegate.swift).</summary>
public enum CaptureMenuItemID
{
    CaptureArea,
    CaptureScreen,
    CaptureOCR,
    QuickCapture,
    CaptureLastArea,
    ScrollCapture,
}

public static class CaptureMenuItemIDs
{
    public const string UserDefaultsKey = "captureMenuItemOrder";

    public static readonly CaptureMenuItemID[] DefaultOrder =
    [
        CaptureMenuItemID.CaptureArea, CaptureMenuItemID.CaptureScreen, CaptureMenuItemID.CaptureOCR,
        CaptureMenuItemID.QuickCapture, CaptureMenuItemID.CaptureLastArea, CaptureMenuItemID.ScrollCapture,
    ];

    public static string RawValue(this CaptureMenuItemID id) => id switch
    {
        CaptureMenuItemID.CaptureArea => "captureArea",
        CaptureMenuItemID.CaptureScreen => "captureScreen",
        CaptureMenuItemID.CaptureOCR => "captureOCR",
        CaptureMenuItemID.QuickCapture => "quickCapture",
        CaptureMenuItemID.CaptureLastArea => "captureLastArea",
        _ => "scrollCapture",
    };

    public static CaptureMenuItemID? FromRaw(string raw) =>
        DefaultOrder.Cast<CaptureMenuItemID?>().FirstOrDefault(i => i!.Value.RawValue() == raw);

    public static string Title(this CaptureMenuItemID id) => id switch
    {
        CaptureMenuItemID.CaptureArea => L("Capture Area"),
        CaptureMenuItemID.CaptureScreen => L("Capture Screen"),
        CaptureMenuItemID.CaptureOCR => L("Capture OCR & QR"),
        CaptureMenuItemID.QuickCapture => L("Quick Capture"),
        CaptureMenuItemID.CaptureLastArea => L("Capture Last Area"),
        _ => L("Scroll Capture"),
    };

    public static string SymbolName(this CaptureMenuItemID id) => id switch
    {
        CaptureMenuItemID.CaptureArea => "crop",
        CaptureMenuItemID.CaptureScreen => "desktopcomputer",
        CaptureMenuItemID.CaptureOCR => "text.viewfinder",
        CaptureMenuItemID.QuickCapture => "square.and.arrow.down",
        CaptureMenuItemID.CaptureLastArea => "arrow.counterclockwise.circle",
        _ => "scroll",
    };

    public static List<CaptureMenuItemID> OrderedItems() => ResolveOrder(Defaults.StringArray(UserDefaultsKey) ?? []);

    internal static List<CaptureMenuItemID> ResolveOrder(IEnumerable<string> saved)
    {
        var result = new List<CaptureMenuItemID>();
        foreach (var raw in saved)
        {
            var item = FromRaw(raw);
            if (item is { } i && !result.Contains(i)) result.Add(i);
        }
        foreach (var item in DefaultOrder)
            if (!result.Contains(item)) result.Add(item);
        return result;
    }

    public static void SaveOrder(IEnumerable<CaptureMenuItemID> items)
    {
        var sanitized = items.Where(i => DefaultOrder.Contains(i)).Distinct().ToList();
        var completed = sanitized.Concat(DefaultOrder.Where(i => !sanitized.Contains(i)));
        Defaults.Set(UserDefaultsKey, completed.Select(i => i.RawValue()));
    }

    public static void ResetOrder() => Defaults.Remove(UserDefaultsKey);
}

/// <summary>
/// Port of macshot AppDelegate: tray icon (NSStatusItem), tray menu, global hotkeys and capture
/// orchestration. Split across partial files (AppController.*.cs) by feature during the port.
/// </summary>
public sealed partial class AppController
{
    public static readonly AppController Shared = new();

    private TrayIcon? _trayIcon;
    private HUDSystemAppearanceObserver? _hudAppearanceObserver;

    // User-customizable tray icon (Settings → General → Appearance).
    public const string StatusBarIconModeKey = "statusBarIconMode";
    public const string StatusBarIconSymbolNameKey = "statusBarIconSymbolName";

    private AppController() { }

    public void ApplicationDidFinishLaunching(string[] args)
    {
        SetupStatusBar();
        RegisterHotkey();
        MessageWindow.Shared.SettingsChanged += () => { if (!IsRecordingActive) RefreshStatusBarIcon(); };
        MessageWindow.Shared.DisplaysChanged += ScreenParametersDidChange;
        MessageWindow.Shared.SystemDidWake += SystemDidWake;
        OnDidFinishLaunching();
        if (args.Length > 0) HandleExternalCommand(args);
    }

    public void ApplicationWillTerminate()
    {
        OnWillTerminate();
        GlobalHotkeys.UnregisterAll();
        _trayIcon?.Dispose();
    }

    /// <summary>Arguments forwarded from a second launch (files to open, URL commands, or "--reopen").</summary>
    public void HandleExternalCommand(string[] args)
    {
        var real = args.Where(a => !string.IsNullOrWhiteSpace(a) && a != RelaunchHandoff.Argument).ToArray();
        if (real.Length == 0) return;
        if (!_readyForOpenRequests)
        {
            _pendingOpenArguments.AddRange(real);
            return;
        }
        HandleOpenArguments(real);
    }

    // MARK: - Tray icon (NSStatusItem)

    private void SetupStatusBar()
    {
        _trayIcon = new TrayIcon();
        _trayIcon.Clicked += anchor => ShowStatusBarMenu(anchor);
        ApplyNormalStatusBarIcon();
        _trayIcon.IsVisible = !Defaults.Bool("hideMenuBarIcon");
        _hudAppearanceObserver ??= new HUDSystemAppearanceObserver();
    }

    public void SetMenuBarIconVisible(bool visible)
    {
        if (_trayIcon != null) _trayIcon.IsVisible = visible || IsRecordingActive;
    }

    private void ApplyNormalStatusBarIcon()
    {
        if (_trayIcon == null) return;
        _trayIcon.SetImage(RenderTrayGlyph(PreferredTraySymbol()));
        _trayIcon.Tooltip = PlatformText.AppName;
    }

    /// <summary>"default" → bundled icon; "symbol" → user-chosen symbol name (falls back to default).</summary>
    private static string PreferredTraySymbol()
    {
        var mode = Defaults.String(StatusBarIconModeKey) ?? "default";
        var symbolName = Defaults.String(StatusBarIconSymbolNameKey) ?? "";
        if (mode == "symbol" && symbolName.Length > 0 && SymbolIcons.Has(symbolName)) return symbolName;
        return "_app.statusbar";
    }

    /// <summary>Renders a template-style (monochrome) tray glyph that matches the taskbar theme.</summary>
    public static BitmapSource RenderTrayGlyph(string symbol, Color? tint = null)
    {
        int px = TrayIcon.PreferredPixelSize;
        var color = tint ?? (SystemAppearance.IsSystemDark ? Colors.White : Colors.Black);
        return SymbolIcons.Render(symbol, px, color);
    }

    /// <summary>Re-applies the tray icon preference (live from Settings). No-op while recording.</summary>
    public void RefreshStatusBarIcon()
    {
        if (IsRecordingActive) return;
        ApplyNormalStatusBarIcon();
    }

    /// <summary>Shows the tray menu at the icon (macOS shows the status item menu on click).</summary>
    private void ShowStatusBarMenu(Point anchor)
    {
        if (NativeMenu.IsOpen) return;
        if (IsRecordingActive)
        {
            // Recording mode: clicking the icon stops the recording (menu bar stop button).
            StopRecordingFromStatusItem();
            return;
        }
        _menuPreviousApp = Native.GetForegroundWindow();
        try
        {
            MenuWillOpen();
            if (ShowNativeMenu(BuildStatusBarMenu(), anchor) is null && IsExternalWindow(_menuPreviousApp))
                ForegroundHelper.Activate(_menuPreviousApp);
        }
        finally { _menuPreviousApp = IntPtr.Zero; }
    }

    private List<NativeMenuItem> BuildStatusBarMenu()
    {
        var menu = new List<NativeMenuItem>();
        foreach (var itemID in CaptureMenuItemIDs.OrderedItems())
            menu.Add(MakeCaptureMenuItem(itemID));

        // Capture Delay submenu
        int currentDelay = Defaults.Integer("captureDelaySeconds");
        var delaySubmenu = new List<NativeMenuItem>();
        foreach (var seconds in new[] { 0, 3, 5, 10, 30 })
        {
            var title = seconds == 0 ? L("None") : LF("%d seconds", seconds);
            int s = seconds;
            delaySubmenu.Add(new NativeMenuItem(title, () => SetDelaySeconds(s)) { IsChecked = seconds == currentDelay, Tag = seconds });
        }
        menu.Add(new NativeMenuItem(L("Capture Delay"), null, "timer") { Submenu = delaySubmenu });

        menu.Add(NativeMenuItem.Separator());

        menu.Add(new NativeMenuItem(L("Record Area"), RecordArea, "record.circle") { Shortcut = MenuShortcut(HotkeySlotName.RecordArea) });
        menu.Add(new NativeMenuItem($"{L("Record")} {L("GIF")}", RecordGIF, "photo.stack") { Shortcut = MenuShortcut(HotkeySlotName.RecordGIF) });
        menu.Add(new NativeMenuItem(L("Record Screen"), RecordFullScreen, "menubar.dock.rectangle") { Shortcut = MenuShortcut(HotkeySlotName.RecordScreen) });

        menu.Add(NativeMenuItem.Separator());

        // Recent Captures submenu (built when opened — menuNeedsUpdate)
        menu.Add(new NativeMenuItem(L("Recent Captures"), null, "clock.arrow.circlepath") { SubmenuProvider = BuildHistoryMenu });
        menu.Add(new NativeMenuItem(L("Show History Panel"), ShowHistoryOverlay, "square.grid.2x2") { Shortcut = MenuShortcut(HotkeySlotName.HistoryOverlay) });

        menu.Add(NativeMenuItem.Separator());

        var openImage = new NativeMenuItem(L("Open Image..."), OpenImageFromMenu, "photo.on.rectangle.angled")
        {
            IsEnabled = _overlayControllers.Count == 0,
        };
        menu.Add(openImage);
        menu.Add(new NativeMenuItem(L("Open Video..."), OpenVideoFromMenu, "film"));
        menu.Add(new NativeMenuItem(L("Show Recordings in Finder"), ShowRecordingsInFinder, "folder"));
        var openClipboard = new NativeMenuItem(L("Open from Clipboard"), OpenImageFromClipboard, "doc.on.clipboard")
        {
            Shortcut = MenuShortcut(HotkeySlotName.OpenFromClipboard),
        };
        menu.Add(openClipboard);
        menu.Add(new NativeMenuItem(L("Pin from Clipboard"), PinFromClipboard, "pin.fill") { Shortcut = MenuShortcut(HotkeySlotName.PinFromClipboard) });

        menu.Add(NativeMenuItem.Separator());

        menu.Add(new NativeMenuItem(L("Settings..."), OpenSettings, "gear") { Shortcut = PlatformText.ShortcutDisplay(ModifierKeys.Control, ",") });
        menu.Add(new NativeMenuItem(L("Check for Updates..."), CheckForUpdates, "arrow.triangle.2.circlepath"));

        menu.Add(NativeMenuItem.Separator());

        menu.Add(new NativeMenuItem(L("Quit macshot"), QuitApp) { Shortcut = PlatformText.ShortcutDisplay(ModifierKeys.Control, "Q") });
        ApplyDefaultMenuKeyEquivalent("v", openClipboard, menu);
        ApplyDefaultMenuKeyEquivalent("o", openImage, menu);
        return menu;
    }

    private NativeMenuItem MakeCaptureMenuItem(CaptureMenuItemID itemID)
    {
        Action action = itemID switch
        {
            CaptureMenuItemID.CaptureArea => CaptureScreen,
            CaptureMenuItemID.CaptureScreen => CaptureFullScreen,
            CaptureMenuItemID.CaptureOCR => CaptureOCR,
            CaptureMenuItemID.QuickCapture => QuickCapture,
            CaptureMenuItemID.CaptureLastArea => CaptureLastArea,
            _ => ScrollCapture,
        };
        return new NativeMenuItem(itemID.Title(), action, itemID.SymbolName()) { Shortcut = MenuShortcut(itemID.HotkeySlot()) };
    }

    private void SetDelaySeconds(int seconds) => Defaults.Set("captureDelaySeconds", seconds);

    private void QuitApp() => RequestQuit();
}

/// <summary>Names of the global hotkey slots (HotkeyManager.HotkeySlot raw values).</summary>
public static class HotkeySlotName
{
    public const string CaptureArea = "captureArea";
    public const string CaptureFullScreen = "captureFullScreen";
    public const string RecordArea = "recordArea";
    public const string RecordScreen = "recordScreen";
    public const string HistoryOverlay = "historyOverlay";
    public const string CaptureOCR = "captureOCR";
    public const string QuickCapture = "quickCapture";
    public const string ScrollCapture = "scrollCapture";
    public const string OpenFromClipboard = "openFromClipboard";
    public const string CaptureLastArea = "captureLastArea";
    public const string PinFromClipboard = "pinFromClipboard";
    public const string ClearHistory = "clearHistory";
    public const string RecordGIF = "recordGIF";

    public static string HotkeySlot(this CaptureMenuItemID id) => id switch
    {
        CaptureMenuItemID.CaptureArea => CaptureArea,
        CaptureMenuItemID.CaptureScreen => CaptureFullScreen,
        CaptureMenuItemID.CaptureOCR => CaptureOCR,
        CaptureMenuItemID.QuickCapture => QuickCapture,
        CaptureMenuItemID.CaptureLastArea => CaptureLastArea,
        _ => ScrollCapture,
    };
}
