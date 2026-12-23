using System.Windows.Interop;

namespace Winshot;

/// <summary>
/// Gets WPF to destroy the video memory it has already released. WPF frees a released texture or window buffer (a
/// dismissed capture's screenshot, a closed window's back buffer) only after its device has rendered two more frames,
/// and a device renders only for windows that are shown. Once every Winshot window is hidden nothing renders, so that
/// memory stayed allocated until the next capture. This renders a few frames in a 1-pixel window on each display. The
/// window is cloaked, so DWM never draws it and clicks go to the window below, and it never takes the focus.
/// </summary>
internal static class VideoMemoryTrim
{
    private const int DWMWA_CLOAK = 13;
    // WPF destroys most released resources at the next frame and the rest a frame later; two more for slack.
    private const int Frames = 4;
    private static DispatcherTimer? pending;
    private static bool flushing, flushAgain;
    private static readonly List<Action> releases = [];

    /// <summary>Off only to measure Winshot without this (<c>--devtest vram</c>).</summary>
    internal static bool Enabled { get; set; } = true;

    /// <summary>True while a capture, scroll capture or recording is under way. The flush waits for it to end, so its
    /// garbage collection never pauses one.</summary>
    internal static Func<bool>? Busy { get; set; }

    /// <summary>Flushes shortly, once for any number of calls (each overlay asks when it is dismissed), after running
    /// <paramref name="release"/> (once however often it was passed).</summary>
    public static void Schedule(Action? release = null)
    {
        var dispatcher = Application.Current?.Dispatcher;
        if (!Enabled || dispatcher == null || dispatcher.HasShutdownStarted)
            return;
        if (release != null && !releases.Contains(release))
            releases.Add(release);
        if (pending == null)
        {
            pending = new DispatcherTimer(DispatcherPriority.Background, dispatcher) { Interval = TimeSpan.FromMilliseconds(500) };
            pending.Tick += (_, _) =>
            {
                // While busy, check again each tick.
                if (Busy?.Invoke() == true)
                    return;
                pending.Stop();
                _ = FlushScheduledAsync();
            };
        }
        pending.Stop();
        pending.Start();
    }

    private static async Task FlushScheduledAsync()
    {
        if (flushing)
        {
            flushAgain = true;
            return;
        }
        flushing = true;
        try
        {
            do
            {
                flushAgain = false;
                var run = releases.ToArray();
                releases.Clear();
                foreach (var release in run)
                    release();
                await CollectAsync();
                await FlushAsync(ScreenInfo.All);
            }
            while (flushAgain);
        }
        catch (Exception error) { Log.Debug($"Releasing video memory failed: {error.GetType().Name}: {error.Message}"); }
        finally { flushing = false; }
    }

    /// <summary>
    /// A screenshot's GPU texture belongs to its bitmap's native copy, which goes only when the BitmapSource is
    /// garbage collected; in the tray that can be hours away. This collects on a pool thread, so the UI thread only
    /// pauses for the collection itself.
    /// </summary>
    internal static async Task CollectAsync()
    {
        var pause = GC.GetTotalPauseDuration();
        var watch = System.Diagnostics.Stopwatch.StartNew();
        await Task.Run(() =>
        {
            GC.Collect();
            GC.WaitForPendingFinalizers();
        });
        LastCollection = (watch.Elapsed, GC.GetTotalPauseDuration() - pause);
    }

    /// <summary>How long the last <see cref="CollectAsync"/> took, and how long it paused threads.</summary>
    internal static (TimeSpan Total, TimeSpan Paused) LastCollection { get; private set; }

    public static async Task FlushAsync(IEnumerable<ScreenInfo> screens)
    {
        var windows = new List<Window>();
        var current = screens.ToList();
        foreach (var (name, (_, stale)) in pumps.ToArray())
            if (!current.Any(screen => screen.DeviceName == name))
            {
                pumps.Remove(name);
                stale.Close();
            }
        try
        {
            foreach (var screen in current)
                windows.Add(Show(screen));
            for (int frame = 0; frame < Frames; frame++)
            {
                // Each frame needs a change to draw.
                foreach (var window in windows)
                    window.Background = frame % 2 == 0 ? Brushes.White : Brushes.Black;
                await NextFrame();
            }
        }
        finally
        {
            foreach (var window in windows)
                window.Hide();
        }
    }

    // One window per display, kept hidden between flushes (its buffer is a pixel).
    private static readonly Dictionary<string, (Int32Rect Bounds, Window Window)> pumps = [];

    private static Window Show(ScreenInfo screen)
    {
        if (pumps.TryGetValue(screen.DeviceName, out var pump) && pump.Bounds != screen.PixelBounds)
        {
            pumps.Remove(screen.DeviceName);
            pump.Window.Close();
        }
        if (!pumps.TryGetValue(screen.DeviceName, out pump))
        {
            var created = Create(screen);
            pumps[screen.DeviceName] = pump = (screen.PixelBounds, created);
            created.Closed += (_, _) =>
            {
                if (pumps.TryGetValue(screen.DeviceName, out var entry) && entry.Window == created)
                    pumps.Remove(screen.DeviceName);
            };
        }
        pump.Window.Show();
        return pump.Window;
    }

    private static Window Create(ScreenInfo screen)
    {
        var window = new Window
        {
            WindowStyle = WindowStyle.None,
            ResizeMode = ResizeMode.NoResize,
            WindowStartupLocation = WindowStartupLocation.Manual,
            ShowInTaskbar = false,
            ShowActivated = false,
            Focusable = false,
            Background = Brushes.Black,
            Width = 1,
            Height = 1,
        };
        var handle = new WindowInteropHelper(window).EnsureHandle();
        window.MakeToolWindow();
        window.SetExStyle(Native.WS_EX_NOACTIVATE, true);
        int cloak = 1;
        Native.DwmSetWindowAttribute(handle, DWMWA_CLOAK, ref cloak, sizeof(int));
        // On the display, or WPF gives the window no renderer on that display's GPU.
        window.SetPixelBounds(new Int32Rect(screen.PixelBounds.X, screen.PixelBounds.Y, 1, 1));
        return window;
    }

    /// <summary>Completes after WPF has rendered the next frame, or after a quarter of a second if it renders none
    /// (while the session is locked, for instance).</summary>
    private static async Task NextFrame()
    {
        var rendered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        int ticks = 0;
        EventHandler onRendering = (_, _) =>
        {
            // Rendering fires before WPF draws a frame: the second one comes after the first frame is drawn.
            if (++ticks >= 2) rendered.TrySetResult();
        };
        CompositionTarget.Rendering += onRendering;
        try { await Task.WhenAny(rendered.Task, Task.Delay(250)); }
        finally { CompositionTarget.Rendering -= onRendering; }
    }
}
