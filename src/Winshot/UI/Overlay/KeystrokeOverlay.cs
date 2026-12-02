using System.Runtime.InteropServices;
using System.Text;

namespace Winshot;

public sealed class KeystrokeOverlay : Window
{
    private const uint Shift = 1u << 17, Ctrl = 1u << 18, Alt = 1u << 19, Win = 1u << 20, Caps = 1u << 16;
    private readonly ScreenInfo _screen;
    private readonly KeystrokeView _view = new();
    private RecordingInputHook? _hook;
    public Action<ushort, uint, string>? OnKey { get; set; }

    public KeystrokeOverlay(ScreenInfo screen)
    {
        _screen = screen;
        Content = _view;
        RecordingOverlayWindow.Configure(this, false, true);
        this.SetPixelBounds(screen.PixelBounds);
        Closed += (_, _) => StopMonitoring();
    }

    public void SetRecordingRect(Rect rect)
    {
        _view.RecordingRect = _screen.GlobalPixelToLocal(rect);
        _view.InvalidateVisual();
    }

    public void StartMonitoring()
    {
        if (_hook is not null) return;
        var keys = new bool[256];
        for (int vk = 0; vk < keys.Length; vk++) keys[vk] = RecordingNative.IsKeyDown(vk);
        bool caps = (RecordingNative.GetKeyState(0x14) & 1) != 0;
        try
        {
            _hook = new RecordingInputHook(13, (message, data) =>
            {
                bool down = message is 0x0100 or 0x0104;
                if (!down && message is not (0x0101 or 0x0105)) return;
                var vk = (uint)Marshal.ReadInt32(data);
                if (vk >= keys.Length) return;
                bool repeat = keys[vk] && down;
                keys[vk] = down;
                if (repeat) return;
                if (vk == 0x14 && down) caps = !caps;
                uint modifiers = (keys[0xa0] || keys[0xa1] ? Shift : 0) |
                    (keys[0xa2] || keys[0xa3] ? Ctrl : 0) |
                    (keys[0xa4] || keys[0xa5] ? Alt : 0) |
                    (keys[0x5b] || keys[0x5c] ? Win : 0) | (caps ? Caps : 0);
                if (vk is >= 0xa0 and <= 0xa5 or 0x5b or 0x5c or 0x14)
                {
                    Dispatcher.BeginInvoke(() =>
                    {
                        if (_hook is not null && Defaults.Bool("keystrokeShowAll")) _view.SetModifiers(Combine(modifiers, ""));
                    });
                    return;
                }
                if (!down) return;
                uint scan = (uint)Marshal.ReadInt32(data, 4);
                string text = KeyText(vk, scan, keys, modifiers);
                if (text.Length == 0) return;
                Dispatcher.BeginInvoke(() =>
                {
                    if (_hook is null) return;
                    OnKey?.Invoke((ushort)vk, modifiers & ~Caps, text);
                    if (Defaults.Bool("keystrokeShowAll") || (modifiers & (Ctrl | Alt | Win)) != 0)
                        _view.Show(Combine(modifiers & ~Caps, text.Length == 1 ? text.ToUpperInvariant() : text));
                });
            });
        }
        catch (System.ComponentModel.Win32Exception ex) { Log.Warn($"Keystroke overlay unavailable: {ex.Message}"); }
    }

    public void StopMonitoring()
    {
        _hook?.Dispose();
        _hook = null;
        _view.Clear();
    }

    private static string Combine(uint modifiers, string text)
    {
        var keys = new List<string>(6);
        if ((modifiers & Ctrl) != 0) keys.Add("Ctrl");
        if ((modifiers & Alt) != 0) keys.Add("Alt");
        if ((modifiers & Shift) != 0) keys.Add("Shift");
        if ((modifiers & Win) != 0) keys.Add("Win");
        if ((modifiers & Caps) != 0) keys.Add("Caps Lock");
        if (text.Length > 0) keys.Add(text);
        return string.Join(" ", keys);
    }

    private static string KeyText(uint vk, uint scan, bool[] keys, uint modifiers)
    {
        string? special = vk switch
        {
            0x08 => "Backspace", 0x09 => "Tab", 0x0d => "Enter", 0x1b => "Esc", 0x20 => L("Space"),
            0x21 => "Page Up", 0x22 => "Page Down", 0x23 => "End", 0x24 => "Home",
            0x25 => "←", 0x26 => "↑", 0x27 => "→", 0x28 => "↓", 0x2e => "Delete",
            >= 0x70 and <= 0x87 => $"F{vk - 0x6f}", _ => null
        };
        if (special is not null) return special;
        var chars = new StringBuilder(8);
        uint thread = RecordingNative.GetWindowThreadProcessId(RecordingNative.GetForegroundWindow(), 0);
        nint layout = RecordingNative.GetKeyboardLayout(thread);
        var state = new byte[256];
        if ((modifiers & Shift) != 0) state[0x10] = 0x80;
        if ((modifiers & Caps) != 0) state[0x14] = 1;
        // Preserve AltGr text on layouts that use the right Alt key for third-level characters.
        if (keys[0xa5] && (modifiers & Ctrl) != 0)
        {
            state[0x11] = state[0xa2] = state[0x12] = state[0xa5] = 0x80;
        }
        int count = RecordingNative.ToUnicodeEx(vk, scan, state, chars, chars.Capacity, 4, layout);
        return count != 0 ? chars.ToString(0, Math.Min(Math.Abs(count), chars.Length)) :
            vk is >= 0x41 and <= 0x5a ? ((char)vk).ToString() : "";
    }

    internal static FrameworkElement Snapshot() => new KeystrokeView { Text = "Ctrl Shift R", Fade = 1 };

    private sealed class KeystrokeView : FrameworkElement
    {
        public Rect RecordingRect = Rect.Empty;
        public string Text = "";
        public double Fade;
        private bool _combo;
        private double _expires;
        private readonly DispatcherTimer _timer;

        public KeystrokeView()
        {
            _timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1d / 30) };
            _timer.Tick += (_, _) =>
            {
                Fade = Math.Clamp(1 - (RecordingClock.Now - _expires) * 1.5, 0, 1);
                if (Fade <= 0) Clear();
                InvalidateVisual();
            };
        }

        public void Show(string text)
        {
            _combo = true;
            Text = text;
            Fade = 1;
            _expires = RecordingClock.Now + 1.5;
            _timer.Start();
            InvalidateVisual();
        }

        public void SetModifiers(string text)
        {
            if (_combo && Fade >= .1) return;
            _timer.Stop();
            _combo = false;
            Text = text;
            Fade = text.Length > 0 ? 1 : 0;
            InvalidateVisual();
        }

        public void Clear()
        {
            _timer.Stop();
            Text = "";
            Fade = 0;
            _combo = false;
            InvalidateVisual();
        }

        protected override void OnRender(DrawingContext dc)
        {
            if (Fade <= 0 || Text.Length == 0) return;
            var text = RecordingOverlayWindow.Text(Text, UIFonts.Typeface(500), 28,
                RecordingOverlayWindow.Brush(Colors.White.WithAlpha(Fade)), this);
            var area = RecordingRect.IsEmpty ? new Rect(RenderSize) : RecordingRect;
            double width = text.Width + 48, height = text.Height + 28;
            double x = area.Left + (area.Width - width) / 2, y = area.Bottom - 40 - height;
            dc.DrawRoundedRectangle(RecordingOverlayWindow.Brush(Colors.Black.WithAlpha(.65 * Fade)),
                RecordingOverlayWindow.Pen(Colors.White.WithAlpha(.15 * Fade), 1),
                new Rect(x + .5, y + .5, width - 1, height - 1), 14, 14);
            dc.DrawText(text, new Point(x + 24, y + 14));
        }
    }
}
