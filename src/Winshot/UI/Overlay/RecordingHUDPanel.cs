using System.Globalization;
using System.Windows.Automation;
using System.Windows.Controls;

namespace Winshot;

public sealed class RecordingHUDPanel : Window
{
    private readonly HudView _view;
    private readonly IDisposable _colors;
    private Vector? _dragOffset;
    public Action? OnStopRecording { get; set; }
    public Action? OnPauseRecording { get; set; }
    public Action? OnResumeRecording { get; set; }
    public bool IsPaused { get; private set; }
    public bool UserHasDragged { get; private set; }

    public RecordingHUDPanel()
    {
        RecordingOverlayWindow.Configure(this, true);
        Width = 164;
        Height = 32;
        _view = new HudView
        {
            Stop = () => OnStopRecording?.Invoke(),
            TogglePause = () => { if (IsPaused) OnResumeRecording?.Invoke(); else OnPauseRecording?.Invoke(); }
        };
        Content = _view;
        _view.Handle.MouseLeftButtonDown += (_, e) =>
        {
            var bounds = this.PixelBounds;
            _dragOffset = ScreenInfo.CursorGlobalPixel - new Point(bounds.X, bounds.Y);
            _view.Handle.CaptureMouse();
            e.Handled = true;
        };
        _view.Handle.MouseMove += (_, _) =>
        {
            if (_dragOffset is not Vector offset) return;
            UserHasDragged = true;
            var mouse = ScreenInfo.CursorGlobalPixel;
            double scale = ScreenInfo.FromGlobalPixel(mouse).Scale;
            this.SetPixelBounds(RecordingOverlayWindow.Pixels(mouse - offset, 164 * scale, 32 * scale));
        };
        _view.Handle.MouseLeftButtonUp += (_, _) => _view.Handle.ReleaseMouseCapture();
        _view.Handle.LostMouseCapture += (_, _) => _dragOffset = null;
        _colors = AppNotifications.Observe("toolbarColorsDidChange", _ => Dispatcher.BeginInvoke(_view.RefreshColors));
        Closed += (_, _) => _colors.Dispose();
    }

    public void Update(int elapsedSeconds)
    {
        _view.Seconds = Math.Max(0, elapsedSeconds);
        _view.InvalidateVisual();
    }

    public void SetPaused(bool paused)
    {
        IsPaused = paused;
        _view.SetPaused(paused);
    }

    public void PositionOnScreen(Rect relativeTo, ScreenInfo? screen = null)
    {
        if (UserHasDragged) return;
        screen ??= ScreenInfo.FromGlobalPixelRect(relativeTo);
        double scale = screen.Scale;
        double w = 164 * scale, h = 32 * scale, gap = 8 * scale, margin = 4 * scale;
        var work = screen.PixelWorkArea;
        double x = relativeTo.Right - w - gap;
        double y = relativeTo.Top - h - gap;
        if (y < work.Y) y = relativeTo.Bottom + gap;
        x = Math.Clamp(x, work.X + margin, Math.Max(work.X + margin, work.X + work.Width - w - margin));
        y = Math.Clamp(y, work.Y + margin, Math.Max(work.Y + margin, work.Y + work.Height - h - margin));
        this.SetPixelBounds(RecordingOverlayWindow.Pixels(new Point(x, y), w, h));
    }

    internal static FrameworkElement Snapshot(int seconds = 76, bool paused = false)
    {
        var view = new HudView { Seconds = seconds };
        view.SetPaused(paused);
        return view;
    }

    private sealed class HudView : Canvas
    {
        public readonly Border Handle = new() { Width = 28, Height = 32, Background = Brushes.Transparent, Cursor = Cursors.Hand };
        private readonly SymbolIcon _stopIcon, _pauseIcon;
        private readonly Button _pause;
        public Action? Stop, TogglePause;
        public int Seconds;
        private bool _paused;
        private Brush _background, _foreground, _handle;
        private Pen _border, _divider;

        public HudView()
        {
            Width = 164;
            Height = 32;
            _stopIcon = new SymbolIcon { Symbol = "stop.fill", SymbolSize = 12, Width = 12, Height = 12 };
            _pauseIcon = new SymbolIcon { Symbol = "pause.fill", SymbolSize = 12, Width = 12, Height = 12 };
            AddButton(6, _stopIcon, "Stop Recording", () => Stop?.Invoke());
            _pause = AddButton(32, _pauseIcon, "Pause", () => TogglePause?.Invoke());
            SetLeft(Handle, 136);
            Children.Add(Handle);
            RefreshColors();
        }

        private Button AddButton(int x, SymbolIcon icon, string key, Action action)
        {
            var button = new Button
            {
                Width = 24, Height = 24, Content = icon, Background = Brushes.Transparent, BorderThickness = new Thickness(0),
                Padding = new Thickness(0), Focusable = false, ToolTip = L(key)
            };
            var root = new FrameworkElementFactory(typeof(ContentPresenter));
            root.SetValue(HorizontalAlignmentProperty, HorizontalAlignment.Center);
            root.SetValue(VerticalAlignmentProperty, VerticalAlignment.Center);
            var hitArea = new FrameworkElementFactory(typeof(Border));
            hitArea.SetValue(Border.BackgroundProperty, Brushes.Transparent);
            hitArea.AppendChild(root);
            button.Template = new ControlTemplate(typeof(Button)) { VisualTree = hitArea };
            AutomationProperties.SetName(button, L(key));
            button.Click += (_, _) => action();
            SetTop(button, 4);
            SetLeft(button, x);
            Children.Add(button);
            return button;
        }

        public void SetPaused(bool paused)
        {
            _paused = paused;
            _pauseIcon.Symbol = paused ? "play.fill" : "pause.fill";
            _pause.ToolTip = L(paused ? "Resume" : "Pause");
            AutomationProperties.SetName(_pause, (string)_pause.ToolTip);
            InvalidateVisual();
        }

        public void RefreshColors()
        {
            var icon = ToolbarLayout.IconColor;
            _background = RecordingOverlayWindow.Brush(ToolbarLayout.BgColor.WithAlpha(.94));
            _foreground = RecordingOverlayWindow.Brush(icon);
            _handle = RecordingOverlayWindow.Brush(icon.WithAlpha(.35));
            _border = RecordingOverlayWindow.Pen(icon.WithAlpha(.1), .5);
            _divider = RecordingOverlayWindow.Pen(icon.WithAlpha(.12), .5);
            _stopIcon.Foreground = _pauseIcon.Foreground = _foreground;
            InvalidateVisual();
        }

        protected override void OnRender(DrawingContext dc)
        {
            dc.DrawRoundedRectangle(_background, _border, new Rect(.25, .25, 163.5, 31.5), 10, 10);
            var dot = RecordingOverlayWindow.Text("●", UIFonts.Typeface(700), 11,
                RecordingOverlayWindow.Brush(_paused ? MacColors.SystemOrange : MacColors.SystemRed), this);
            dc.DrawText(dot, new Point(62, (32 - dot.Height) / 2));
            var time = RecordingOverlayWindow.Text(FormattableString.Invariant($"{Seconds / 60:00}:{Seconds % 60:00}"),
                UIFonts.Typeface(600, mono: true), 13, _foreground, this);
            dc.DrawText(time, new Point(65 + dot.Width, (32 - time.Height) / 2));
            dc.DrawLine(_divider, new Point(134, 6), new Point(134, 26));
            SymbolIcons.Draw(dc, "line.3.horizontal", new Rect(143, 11, 10, 10), _handle);
        }
    }
}

internal static class RecordingOverlayWindow
{
    internal static void Configure(Window window, bool exclude, bool clickThrough = false)
    {
        window.WindowStyle = WindowStyle.None;
        window.ResizeMode = ResizeMode.NoResize;
        window.AllowsTransparency = true;
        window.Background = Brushes.Transparent;
        window.ShowActivated = false;
        window.ShowInTaskbar = false;
        window.Topmost = true;
        window.SourceInitialized += (_, _) =>
        {
            window.MakeToolWindow();
            window.MakeNonActivating();
            window.SetExStyle(Native.WS_EX_TRANSPARENT, clickThrough);
            if (exclude) window.ExcludeFromCapture();
        };
    }

    internal static Int32Rect Pixels(Point origin, double width, double height) =>
        new(SafeNumerics.Int(origin.X), SafeNumerics.Int(origin.Y), Math.Max(1, SafeNumerics.Int(width)), Math.Max(1, SafeNumerics.Int(height)));

    internal static Brush Brush(Color color)
    {
        var brush = new SolidColorBrush(color);
        brush.Freeze();
        return brush;
    }

    internal static Pen Pen(Color color, double width)
    {
        var pen = new Pen(Brush(color), width);
        pen.Freeze();
        return pen;
    }

    internal static FormattedText Text(string value, Typeface typeface, double size, Brush brush, Visual visual) =>
        new(value, CultureInfo.CurrentUICulture, FlowDirection.LeftToRight, typeface, size, brush,
            VisualTreeHelper.GetDpi(visual).PixelsPerDip);
}
