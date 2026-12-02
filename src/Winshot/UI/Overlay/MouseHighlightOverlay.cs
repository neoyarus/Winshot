using System.Runtime.InteropServices;

namespace Winshot;

public sealed class MouseHighlightOverlay : Window
{
    private readonly ScreenInfo _screen;
    private readonly HighlightView _view = new();
    private RecordingInputHook? _hook;

    public MouseHighlightOverlay(ScreenInfo screen)
    {
        _screen = screen;
        Content = _view;
        RecordingOverlayWindow.Configure(this, false, true);
        this.SetPixelBounds(screen.PixelBounds);
        Closed += (_, _) => StopMonitoring();
    }

    public void StartMonitoring()
    {
        if (_hook is not null) return;
        try
        {
            _hook = new RecordingInputHook(14, (message, data) =>
            {
                if (message is not (0x0201 or 0x0204)) return;
                var point = new Point(Marshal.ReadInt32(data), Marshal.ReadInt32(data, 4));
                if (!_screen.ContainsGlobalPixel(point)) return;
                Dispatcher.BeginInvoke(() =>
                {
                    if (_hook is not null) _view.Add(_screen.GlobalPixelToLocal(point));
                });
            });
        }
        catch (System.ComponentModel.Win32Exception ex) { Log.Warn($"Mouse highlighting unavailable: {ex.Message}"); }
    }

    public void StopMonitoring()
    {
        _hook?.Dispose();
        _hook = null;
        _view.Clear();
    }

    internal static FrameworkElement Snapshot()
    {
        var view = new HighlightView { SnapshotAge = .09 };
        view.Add(new Point(64, 64));
        return view;
    }

    private sealed class HighlightView : FrameworkElement
    {
        private readonly List<(Point Point, double Timestamp)> _highlights = [];
        private readonly DispatcherTimer _timer;
        public double? SnapshotAge;

        public HighlightView()
        {
            _timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1d / 30) };
            _timer.Tick += (_, _) =>
            {
                var now = RecordingClock.Now;
                _highlights.RemoveAll(entry => now - entry.Timestamp > .3);
                if (_highlights.Count == 0) _timer.Stop();
                InvalidateVisual();
            };
        }

        public void Add(Point point)
        {
            _highlights.Add((point, RecordingClock.Now));
            if (SnapshotAge is null) _timer.Start();
            InvalidateVisual();
        }

        public void Clear()
        {
            _timer.Stop();
            _highlights.Clear();
            InvalidateVisual();
        }

        protected override void OnRender(DrawingContext dc)
        {
            var now = RecordingClock.Now;
            foreach (var entry in _highlights)
            {
                double age = SnapshotAge ?? now - entry.Timestamp;
                if (age > .3) continue;
                double fade = 1 - age / .3;
                double radius = 18 + age * 60;
                dc.DrawEllipse(RecordingOverlayWindow.Brush(MacColors.SystemYellow.WithAlpha(.35 * fade)), null, entry.Point, radius, radius);
                dc.DrawEllipse(null, RecordingOverlayWindow.Pen(MacColors.SystemYellow.WithAlpha(.6 * fade), 2),
                    entry.Point, radius - 2, radius - 2);
            }
        }
    }
}
