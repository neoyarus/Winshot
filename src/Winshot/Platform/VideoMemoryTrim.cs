using System.Windows.Interop;
using Microsoft.Win32;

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
    // The first pass follows a window closing; the second comes once Winshot has been left alone for a while.
    private static readonly TimeSpan Soon = TimeSpan.FromMilliseconds(500), Settled = TimeSpan.FromSeconds(10);
    private static DispatcherTimer? pending;
    private static bool settling, flushing;
    private static readonly List<Action> releases = [];

    /// <summary>Off only to measure Winshot without this (<c>--devtest vram</c>).</summary>
    internal static bool Enabled { get; set; } = true;

    /// <summary>True while a capture, scroll capture or recording is under way. Flushes wait for it to end, and one
    /// already running stops, so they never slow one down. Called on the UI thread.</summary>
    internal static Func<bool>? Busy { get; set; }
    private static bool IsBusy => Busy?.Invoke() == true;

    /// <summary>From now on, flushes after any Winshot window closes or hides (a thumbnail, pin or editor leaves its
    /// image and its window's buffers behind just as the overlays do), and when the session is unlocked or connected
    /// again, as WPF renders nothing while it is locked.</summary>
    public static void WatchWindows()
    {
        EventManager.RegisterClassHandler(typeof(Window), FrameworkElement.LoadedEvent, new RoutedEventHandler((sender, _) =>
        {
            if (sender is not Window window || pumps.Values.Any(pump => pump.Window == window)) return;
            window.IsVisibleChanged -= VisibilityChanged;
            window.IsVisibleChanged += VisibilityChanged;
        }));
        SystemEvents.SessionSwitch += (_, e) =>
        {
            if (e.Reason is SessionSwitchReason.SessionUnlock or SessionSwitchReason.ConsoleConnect or SessionSwitchReason.RemoteConnect)
                Schedule();
        };
    }

    private static void VisibilityChanged(object sender, DependencyPropertyChangedEventArgs e)
    {
        if (e.NewValue is false) Schedule();
    }

    /// <summary>Flushes shortly, once for any number of calls (each overlay asks when it is dismissed), after running
    /// <paramref name="release"/> (once however often it was passed), and again when Winshot has settled: by then what
    /// the capture was copied, saved or uploaded from is garbage too.</summary>
    public static void Schedule(Action? release = null)
    {
        var dispatcher = Application.Current?.Dispatcher;
        if (!Enabled || dispatcher == null || dispatcher.HasShutdownStarted)
            return;
        if (!dispatcher.CheckAccess())
        {
            dispatcher.BeginInvoke(() => Schedule(release));
            return;
        }
        if (release != null && !releases.Contains(release))
            releases.Add(release);
        settling = false;
        FlushAfter(Soon, dispatcher);
    }

    private static void FlushAfter(TimeSpan delay, Dispatcher dispatcher)
    {
        if (pending == null)
        {
            pending = new DispatcherTimer(DispatcherPriority.Background, dispatcher);
            pending.Tick += (_, _) =>
            {
                // While busy, check again each tick.
                if (flushing || IsBusy)
                    return;
                pending.Stop();
                _ = FlushScheduledAsync(settling);
            };
        }
        pending.Stop();
        pending.Interval = delay;
        pending.Start();
    }

    private static async Task FlushScheduledAsync(bool settled)
    {
        flushing = true;
        bool finished = true;
        try
        {
            var run = releases.ToArray();
            releases.Clear();
            foreach (var release in run)
                release();
            bool alone = settled && !Application.Current.Windows.OfType<Window>().Any(window => window.IsVisible);
            await CollectAsync(returnMemory: alone);
            finished = (!alone || await DropDeviceAsync()) && await FlushAsync(ScreenInfo.All);
        }
        catch (Exception error) { Log.Debug($"Releasing video memory failed: {error.GetType().Name}: {error.Message}"); }
        finally { flushing = false; }
        // Not when something closed meanwhile, which has scheduled its own.
        if (pending is not { IsEnabled: false } || pending.Dispatcher.HasShutdownStarted || settled && finished)
            return;
        settling = finished;
        FlushAfter(finished ? Settled : Soon, pending.Dispatcher);
    }

    /// <summary>
    /// Has WPF delete its GPU device, which the flush that follows creates again, ready for the next capture. The device
    /// keeps what it used for uploads, text and effects for as long as it lives: some 70 MiB of shared memory after a few
    /// 4K captures, and 37 MiB of video memory after the video editor. Both together take about 0.2 s. A capture that
    /// starts in the middle creates the device itself, which delays its overlay by some 75 ms.
    /// </summary>
    private static async Task<bool> DropDeviceAsync()
    {
        if (RenderOptions.ProcessRenderMode != RenderMode.Default) return true;
        RenderOptions.ProcessRenderMode = RenderMode.SoftwareOnly;
        try { return await FlushAsync(ScreenInfo.All); }
        finally { RenderOptions.ProcessRenderMode = RenderMode.Default; }
    }

    /// <summary>
    /// A screenshot's GPU texture belongs to its bitmap's native copy, which goes only when the BitmapSource is
    /// garbage collected; in the tray that can be hours away. This collects on a pool thread, so the UI thread only
    /// pauses for the collection itself. With <paramref name="returnMemory"/> the collection also gives the memory it
    /// frees back to Windows, which .NET otherwise keeps for later (hundreds of MB after a few 4K captures). That
    /// pauses for about 20 ms rather than 3, so it is for when no window is up that could stutter.
    /// </summary>
    internal static async Task CollectAsync(bool returnMemory)
    {
        var pause = GC.GetTotalPauseDuration();
        var watch = System.Diagnostics.Stopwatch.StartNew();
        await Task.Run(() =>
        {
            if (returnMemory) GC.Collect(GC.MaxGeneration, GCCollectionMode.Aggressive, blocking: true, compacting: true);
            else GC.Collect();
            GC.WaitForPendingFinalizers();
        });
        LastCollection = (watch.Elapsed, GC.GetTotalPauseDuration() - pause);
    }

    /// <summary>How long the last <see cref="CollectAsync"/> took, and how long it paused threads.</summary>
    internal static (TimeSpan Total, TimeSpan Paused) LastCollection { get; private set; }

    // Bitmaps rather than colors: WPF's renderer keeps the last bitmap it drew, which would be the closed window's.
    private static readonly ImageBrush[] Pixels = [Pixel(0), Pixel(255)];

    private static ImageBrush Pixel(byte gray)
    {
        var brush = new ImageBrush(BitmapSource.Create(1, 1, 96, 96, PixelFormats.Bgr32, null, new[] { gray, gray, gray, gray }, 4));
        brush.Freeze();
        return brush;
    }

    /// <summary>Renders the frames. False when it stopped early because a capture began.</summary>
    public static async Task<bool> FlushAsync(IEnumerable<ScreenInfo> screens)
    {
        if (IsBusy) return false;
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
                if (IsBusy) return false;
                // Each frame needs a change to draw.
                foreach (var window in windows)
                    window.Background = Pixels[frame % 2];
                await NextFrame();
            }
            return true;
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
        if (Native.DwmSetWindowAttribute(handle, DWMWA_CLOAK, ref cloak, sizeof(int)) is not 0 and var result)
        {
            window.Close();
            throw new InvalidOperationException($"The window can't be hidden from the desktop (0x{result:X8}).");
        }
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
