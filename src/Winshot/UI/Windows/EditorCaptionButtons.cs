using System.Runtime.InteropServices;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Shell;

namespace Winshot;

internal sealed class EditorCaptionButtons : StackPanel
{
    internal const double ButtonWidth = 46;
    internal const double TotalWidth = 3 * ButtonWidth;
    private const string MaximizeGlyph = "\uE922", RestoreGlyph = "\uE923";
    private static readonly Brush Hover = Colors.Gray.WithAlpha(.20).ToBrush();
    private readonly Button maximize;
    private bool dark = true;

    public EditorCaptionButtons(double height)
    {
        Orientation = Orientation.Horizontal;
        HorizontalAlignment = HorizontalAlignment.Right;
        Children.Add(Create("\uE921", L("Minimize"), SystemCommands.MinimizeWindow, Hover));
        maximize = Create(MaximizeGlyph, L("Maximize"), window =>
        {
            if (window.WindowState == WindowState.Maximized) SystemCommands.RestoreWindow(window);
            else SystemCommands.MaximizeWindow(window);
        }, Hover);
        Children.Add(maximize);
        var close = Create("\uE8BB", L("Close"), SystemCommands.CloseWindow,
            Color.FromRgb(196, 43, 28).ToBrush());
        close.MouseEnter += (_, _) => ((TextBlock)close.Content).Foreground = Brushes.White;
        close.MouseLeave += (_, _) => SetDark(dark);
        Children.Add(close);

        Button Create(string glyph, string name, Action<Window> command, Brush hoverBrush)
        {
            var icon = new TextBlock
            {
                Text = glyph, FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"),
                FontSize = 10, Foreground = Brushes.White
            };
            var button = EditorWindowChrome.Button(icon, () =>
            {
                if (Window.GetWindow(this) is { } window) command(window);
            }, ButtonWidth, height, hover: hoverBrush);
            button.Focusable = false;
            AutomationProperties.SetName(button, name);
            WindowChrome.SetIsHitTestVisibleInChrome(button, true);
            return button;
        }
    }

    public void SetDark(bool value)
    {
        dark = value;
        foreach (Button button in Children)
            ((TextBlock)button.Content).Foreground = value ? Brushes.White : Brushes.Black;
    }

    public void Attach(Window window, FrameworkElement bar, FrameworkElement content)
    {
        var chrome = new WindowChrome
        {
            CaptionHeight = bar.Height,
            ResizeBorderThickness = SystemParameters.WindowResizeBorderThickness,
            GlassFrameThickness = new Thickness(0),
            UseAeroCaptionButtons = false
        };
        // Register before WindowChrome so we can override its hit test over the maximize button.
        window.SourceInitialized += (_, _) =>
        {
            var handle = new WindowInteropHelper(window).Handle;
            HwndSource.FromHwnd(handle)?.AddHook(HitTest);
        };
        WindowChrome.SetWindowChrome(window, chrome);
        window.StateChanged += (_, _) => UpdateState(window, content);
        window.SizeChanged += (_, _) => UpdateState(window, content);
        window.DpiChanged += (_, _) => UpdateState(window, content);
        UpdateState(window, content);

        nint HitTest(nint hwnd, int message, nint wParam, nint lParam, ref bool handled)
        {
            const int ncHitTest = 0x0084, ncMouseMove = 0x00A0, ncMouseLeave = 0x02A2, clientMouseMove = 0x0200;
            const int client = 1, caption = 2, maxButton = 9;
            if (message == ncHitTest && bar.IsLoaded)
            {
                var screenPoint = new Point(unchecked((short)lParam), unchecked((short)(lParam.ToInt64() >> 16)));
                var point = bar.PointFromScreen(screenPoint);
                var overBar = new Rect(bar.RenderSize).Contains(point);
                if (OperatingSystem.IsWindowsVersionAtLeast(10, 0, 22000) &&
                    overBar && new Rect(maximize.RenderSize).Contains(bar.TranslatePoint(point, maximize)))
                {
                    handled = true;
                    return maxButton;
                }

                // The visible maximized bar starts inside the window's clipped resize frame.
                if (window.WindowState == WindowState.Maximized && overBar &&
                    bar.InputHitTest(point) is { } element)
                {
                    handled = true;
                    return WindowChrome.GetIsHitTestVisibleInChrome(element) ? client : caption;
                }

                // WindowChrome adds the top resize border to CaptionHeight. Stop the caption at the bar.
                var border = chrome.ResizeBorderThickness;
                if (point.Y >= bar.ActualHeight && point.Y < bar.ActualHeight + border.Top &&
                    point.X >= border.Left && point.X < bar.ActualWidth - border.Right)
                {
                    handled = true;
                    return client;
                }
            }
            else if (message == ncMouseMove && wParam == maxButton)
            {
                if (maximize.Background != Hover)
                {
                    const uint trackLeave = 0x02, trackNonClient = 0x10;
                    var tracking = new MouseTracking
                    {
                        Size = (uint)Marshal.SizeOf<MouseTracking>(), Flags = trackLeave | trackNonClient, Window = hwnd
                    };
                    TrackMouseEvent(ref tracking);
                }
                maximize.Background = Hover;
            }
            else if (message is ncMouseMove or ncMouseLeave or clientMouseMove)
            {
                maximize.Background = Brushes.Transparent;
            }
            return 0;
        }
    }

    private void UpdateState(Window window, FrameworkElement content)
    {
        bool maximized = window.WindowState == WindowState.Maximized;
        var margin = maximized ? SystemParameters.WindowResizeBorderThickness : default;
        if (maximized && window.IsVisible)
        {
            var bounds = window.PixelBounds;
            var work = window.Screen.PixelWorkArea;
            var dpi = VisualTreeHelper.GetDpi(window);
            margin = new Thickness(Math.Max(0, work.X - bounds.X) / dpi.DpiScaleX,
                Math.Max(0, work.Y - bounds.Y) / dpi.DpiScaleY,
                Math.Max(0, bounds.X + bounds.Width - work.X - work.Width) / dpi.DpiScaleX,
                Math.Max(0, bounds.Y + bounds.Height - work.Y - work.Height) / dpi.DpiScaleY);
        }
        content.Margin = margin;
        ((TextBlock)maximize.Content).Text = maximized ? RestoreGlyph : MaximizeGlyph;
        AutomationProperties.SetName(maximize, maximized ? L("Restore") : L("Maximize"));
    }

    internal void SaveOffscreenRenders(Window window, FrameworkElement bar, FrameworkElement content, Size size,
        string outDir, string prefix)
    {
        window.Content = content;
        Attach(window, bar, content);
        try
        {
            Render(WindowState.Normal, "normal");
            Render(WindowState.Maximized, "maximized");
        }
        finally { window.Close(); }

        void Render(WindowState state, string suffix)
        {
            window.WindowState = state;
            UpdateState(window, content);
            content.Measure(size);
            content.Arrange(new Rect(size));
            content.UpdateLayout();
            var margin = state == WindowState.Maximized ? SystemParameters.WindowResizeBorderThickness : default;
            if (window.IsVisible || content.Margin != margin ||
                ((TextBlock)maximize.Content).Text != (state == WindowState.Maximized ? RestoreGlyph : MaximizeGlyph) ||
                Math.Abs(bar.ActualWidth - size.Width + margin.Left + margin.Right) > 1 ||
                Math.Abs(TranslatePoint(new Point(ActualWidth, 0), bar).X - bar.ActualWidth) > 1 ||
                Children.Cast<Button>().Any(button => button.RenderSize != new Size(ButtonWidth, bar.Height)))
                throw new InvalidOperationException("The editor title bar did not lay out its caption buttons.");

            var image = new RenderTargetBitmap((int)Math.Ceiling(bar.ActualWidth), (int)bar.Height, 96, 96, PixelFormats.Pbgra32);
            image.Render(bar);
            SelfTest.SavePng(image, Path.Combine(outDir, $"{prefix}-titlebar-{suffix}.png"));
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MouseTracking
    {
        public uint Size, Flags;
        public nint Window;
        public uint HoverTime;
    }

    [DllImport("user32.dll", ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool TrackMouseEvent(ref MouseTracking tracking);
}
