using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Interop;

namespace Winshot;

/// <summary>The seven preference panes and their shared window layout.</summary>
public sealed partial class SettingsWindowController
{
    private sealed record Tab(string Id, Func<string> Label, string Symbol);

    private static readonly Tab[] Tabs =
    [
        new("general", () => L("General"), "gearshape"),
        new("capture", () => L("Capture"), "camera.viewfinder"),
        new("shortcuts", () => L("Shortcuts"), "keyboard"),
        new("tools", () => L("Tools"), "paintbrush"),
        new("recording", () => L("Recording"), "record.circle"),
#if !OFFLINE
        new("uploads", () => L("Uploads"), "icloud.and.arrow.up"),
#endif
        new("about", () => L("About"), "info.circle"),
    ];

    private const double ContentWidth = 620;
    private const double ContentHeight = 520;
    private const double ToolbarHeight = 58;
    private const double ClientHeight = ContentHeight + ToolbarHeight;
    private const double LabelColumnWidth = 180;
    private const double Indent = LabelColumnWidth + 8;

    public static SettingsWindowController Shared { get; } = new();

    public Window? Window { get; private set; }
    public Action? OnHotkeyChanged { get; set; }
    public Action? OnEditorCommandShortcutChanged { get; set; }
    public string CurrentTabId { get; private set; } = "general";

    private readonly Dictionary<string, FrameworkElement> _panes = [];
    private readonly Dictionary<string, Button> _tabButtons = [];
    private readonly Dictionary<string, double> _scrollOffsets = [];
    private ContentControl _paneHost = null!;
    private bool _dark;
    private Popup? _infoPopup;

    private Brush Background => Gray(_dark ? 0x27 : 0xEC);
    private Brush Foreground => Gray(_dark ? 0xF1 : 0x19);
    private Brush Secondary => Gray(_dark ? 0xAF : 0x63);
    private Brush Tertiary => Gray(_dark ? 0x82 : 0x79);
    private Brush Separator => Gray(_dark ? 0x52 : 0xC4);
    private Brush LinkBrush => Paint(_dark ? Color.FromRgb(93, 173, 255) : Color.FromRgb(0, 102, 204));

    public static void Show(string? tabId = null) => Shared.ShowWindow(tabId);

    public void ShowWindow(string? tabId = null)
    {
        MigrateSettings();
        if (Window == null)
        {
            _dark = SystemAppearance.IsDarkMode;
            var window = new Window
            {
                ResizeMode = ResizeMode.NoResize,
                WindowStartupLocation = WindowStartupLocation.CenterScreen,
                SizeToContent = SizeToContent.WidthAndHeight,
                Icon = AppIcon(),
                Content = BuildWindowContent(),
            };
            Window = window;
            window.SourceInitialized += (_, _) =>
            {
                window.SetDarkTitleBar(_dark);
                HwndSource.FromHwnd(window.Handle)?.AddHook(WindowMessage);
            };
            window.Activated += (_, _) => RefreshTheme();
            window.Deactivated += (_, _) => StopShortcutRecording();
            window.PreviewKeyDown += WindowKeyDown;
            window.PreviewKeyUp += (_, e) => RecordShortcutKeyUp(e);
            window.Closed += (_, _) =>
            {
                SaveScrollOffsets();
                StopShortcutRecording();
                DismissInfo();
                window.Content = null;
                _paneHost.Content = null;
                _panes.Clear();
                _recorderRows.Clear();
                _tabButtons.Clear();
#if !OFFLINE
                _uploadHistory = null;
                _refreshGoogleAccount = null;
#endif
                Window = null;
                AppController.Shared.ReturnFocusIfNeeded();
            };
        }
        else
        {
            SaveScrollOffsets();
            StopShortcutRecording();
            DismissInfo();
            _dark = SystemAppearance.IsDarkMode;
            Window.SetDarkTitleBar(_dark);
            Window.Content = BuildWindowContent();
        }

        ShowTab(tabId ?? CurrentTabId);
        Window.MakeKeyAndOrderFront();
    }

    public void ShowTab(string id)
    {
        var tab = Array.Find(Tabs, tab => tab.Id == id);
        if (tab == null) return;
        if (CurrentTabId != id)
        {
            StopShortcutRecording();
            DismissInfo();
        }
        CurrentTabId = id;
        if (!_panes.TryGetValue(id, out var pane)) return;
        _paneHost.Content = pane;
        foreach (var (key, button) in _tabButtons)
        {
            button.Background = key == id ? Gray(_dark ? 0x47 : 0xD5) : Brushes.Transparent;
        }
#if !OFFLINE
        if (id == "uploads") ReloadUploadsTab();
#endif
        if (id == "shortcuts") RefreshShortcutDisplaysForKeyboardLayout();
        if (Window is { } window) window.Title = $"{BuildVariant.DisplayName} {L("Settings")} · {tab.Label()}";
    }

    private IntPtr WindowMessage(IntPtr hwnd, int message, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (message is 0x001A or 0x031A) // WM_SETTINGCHANGE / WM_THEMECHANGED
            Window?.Dispatcher.BeginInvoke(RefreshTheme);
        if (message == 0x0051) // WM_INPUTLANGCHANGE
            Window?.Dispatcher.BeginInvoke(RefreshShortcutDisplaysForKeyboardLayout);
        return IntPtr.Zero;
    }

    private void RefreshTheme()
    {
        if (Window == null) return;
        bool dark = SystemAppearance.IsDarkMode;
        if (_dark == dark) return;
        SaveScrollOffsets();
        StopShortcutRecording();
        DismissInfo();
        _dark = dark;
        Window.SetDarkTitleBar(_dark);
        Window.Content = BuildWindowContent();
        ShowTab(CurrentTabId);
    }

    private void SaveScrollOffsets()
    {
        foreach (var (id, view) in _panes)
            if (view is ScrollViewer scroll) _scrollOffsets[id] = scroll.VerticalOffset;
    }

    internal Grid BuildWindowContent()
    {
        _panes.Clear();
        _tabButtons.Clear();

        var root = new Grid
        {
            Width = ContentWidth,
            Height = ClientHeight,
            Background = Background,
            UseLayoutRounding = true,
        };
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(ToolbarHeight) });
        root.RowDefinitions.Add(new RowDefinition());
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(35) });
        var toolbar = new Border
        {
            Background = Gray(_dark ? 0x30 : 0xF3),
            BorderBrush = Separator,
            BorderThickness = new Thickness(0, 0, 0, 1),
            Child = BuildTabs(),
        };
        root.Children.Add(toolbar);
        _paneHost = new ContentControl
        {
            HorizontalContentAlignment = HorizontalAlignment.Stretch,
            VerticalContentAlignment = VerticalAlignment.Stretch,
            IsTabStop = false,
        };
        Grid.SetRow(_paneHost, 1);
        root.Children.Add(_paneHost);
        var footer = BuildFooter();
        Grid.SetRow(footer, 2);
        root.Children.Add(footer);

        _panes["general"] = MakeGeneralTabView();
        _panes["capture"] = MakeCaptureTabView();
        _panes["shortcuts"] = MakeShortcutsTabView();
        _panes["tools"] = MakeToolsTabView();
        _panes["recording"] = MakeRecordingTabView();
#if !OFFLINE
        _panes["uploads"] = MakeUploadsTabView();
#endif
        _panes["about"] = MakeAboutTabView();
        foreach (var (id, offset) in _scrollOffsets)
            if (_panes.GetValueOrDefault(id) is ScrollViewer scroll) scroll.ScrollToVerticalOffset(offset);
        ShowTab(CurrentTabId);
        return root;
    }

    private UIElement BuildTabs()
    {
        var tabs = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
        };
        foreach (var tab in Tabs)
        {
            var label = tab.Label();
            var content = new StackPanel();
            var icon = Icon(tab.Symbol, 22, Foreground);
            icon.HorizontalAlignment = HorizontalAlignment.Center;
            Put(content, icon, 3);
            var caption = Text(label, 11);
            caption.HorizontalAlignment = HorizontalAlignment.Center;
            Put(content, caption);
            var button = Button(content, _ => ShowTab(tab.Id), bordered: false);
            button.MinWidth = 76;
            button.Height = 48;
            button.Margin = new Thickness(2, 0, 2, 0);
            AutomationProperties.SetName(button, label);
            _tabButtons[tab.Id] = button;
            tabs.Children.Add(button);
        }
        return tabs;
    }

    private Border BuildFooter()
    {
        var row = new DockPanel { LastChildFill = false, Margin = new Thickness(20, 6, 20, 8) };
        var credit = Note(LF("Based on %@", "macshot by sw33tLie"), 11);
        credit.Cursor = Cursors.Hand;
        credit.ToolTip = "https://github.com/sw33tLie/macshot";
        credit.MouseLeftButtonUp += (_, _) => Shell.Open("https://github.com/sw33tLie/macshot");
        row.Children.Add(credit);
        var link = Text("github.com/neoyarus/Winshot", 11);
        link.Foreground = LinkBrush;
        link.TextDecorations = TextDecorations.Underline;
        var button = Button(link, _ => OpenGitHub(), bordered: false);
        button.Height = 20;
        button.Padding = new Thickness(0);
        DockPanel.SetDock(button, Dock.Right);
        row.Children.Add(button);
        return new Border { BorderBrush = Separator, BorderThickness = new Thickness(0, 1, 0, 0), Child = row };
    }

    private static void OpenGitHub() => Shell.Open("https://github.com/neoyarus/Winshot");

    private static BitmapSource AppIcon() =>
        new BitmapImage(new Uri("pack://application:,,,/Winshot;component/Resources/Images/AppIcon256.png"));

    private void WindowKeyDown(object sender, KeyEventArgs e)
    {
        if (RecordShortcutKey(e)) return;
        if (e.Key == Key.Escape && _infoPopup?.IsOpen == true)
        {
            DismissInfo();
            e.Handled = true;
            return;
        }
        if (KeyboardShortcutMatcher.Matches(e, "q", ModifierKeys.Control))
        {
            e.Handled = true;
            Window?.Close();
        }
    }

    [SelfTestCheck("settings.render")]
    public static string RenderSettings(string outDir)
    {
        // A self-test image must use fixtures, including when the running user
        // has provider credentials or recent uploads stored in their settings.
        Defaults.Flush();
        var originalStore = Defaults.FilePath;
        Defaults.UseStore(Path.Combine(Path.GetTempPath(), $"winshot-settings-render-{Guid.NewGuid():N}.json"));
        try
        {
            foreach (bool dark in new[] { false, true })
            {
                var controller = new SettingsWindowController { _dark = dark };
                var root = controller.BuildWindowContent();
                string appearance = dark ? "dark" : "light";
                foreach (var tab in Tabs)
                {
                    controller.ShowTab(tab.Id);
                    Render(root, Path.Combine(outDir, $"settings-{tab.Id}-{appearance}.png"), ContentWidth, ClientHeight);
                    RenderFullPane(controller, tab.Id, appearance, outDir);
                }
            }
        }
        finally { Defaults.UseStore(originalStore); }
        return $"Rendered {Tabs.Length} panes in Dark and Light";
    }

    private static void RenderFullPane(SettingsWindowController controller, string id, string appearance, string outDir)
    {
        if (controller._panes[id] is not ScrollViewer { Content: FrameworkElement content } scroll) return;
        scroll.Content = null;
        var full = new Border { Background = controller.Background, Child = content };
        full.Measure(new Size(ContentWidth, double.PositiveInfinity));
        Render(full, Path.Combine(outDir, $"settings-{id}-{appearance}-full.png"), ContentWidth,
            Math.Ceiling(full.DesiredSize.Height));
        full.Child = null;
        scroll.Content = content;
    }

    private static void Render(FrameworkElement view, string path, double width, double height)
    {
        var size = new Size(width, height);
        view.Measure(size);
        view.Arrange(new Rect(size));
        view.UpdateLayout();
        var bitmap = new RenderTargetBitmap((int)width * 2, (int)height * 2, 192, 192, PixelFormats.Pbgra32);
        bitmap.Render(view);
        SelfTest.SavePng(bitmap, path);
    }
}
