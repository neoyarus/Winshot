using System.Diagnostics;
using System.Runtime.InteropServices;

namespace Winshot;

/// <summary>Owns a scroll capture session. Call its methods on the WPF dispatcher.</summary>
public sealed class ScrollCaptureController
{
    private static readonly TimeSpan ManualCaptureInterval = TimeSpan.FromMilliseconds(50);
    private static readonly TimeSpan BurstTail = TimeSpan.FromMilliseconds(600);
    private static readonly TimeSpan SettlementInterval = TimeSpan.FromMilliseconds(250);
    private const int MaxMatchNotFound = 8;
    private const int MaxZeroShiftsBeforeStop = 6;

    public int StripCount { get; private set; }
    public BitmapSource? StitchedImage { get; private set; }
    public Size StitchedPixelSize { get; private set; }
    public bool IsActive { get; private set; }
    public bool AutoScrollActive { get; private set; }
    public bool CopyRequested { get; private set; }
    public double EstimatedTotalHeight => StitchedPixelSize.Height / backingScale;
    public Action<int>? OnStripAdded { get; set; }
    public Action<BitmapSource?>? OnSessionDone { get; set; }
    public Action? OnAutoScrollStarted { get; set; }
    public Action<BitmapSource>? OnPreviewUpdated { get; set; }
    public Action? OnSessionCancelled { get; set; }
    public List<IntPtr> ExcludedWindowIDs { get; set; } = [];

    private readonly Int32Rect captureRect;
    private readonly double backingScale;
    private readonly Dispatcher dispatcher;
    private readonly CancellationTokenSource session = new();
    private readonly DispatcherTimer burstTimer;
    private readonly DispatcherTimer settlementTimer;
    private readonly ScrollNative.HookProc mouseProc;
    private readonly ScrollNative.HookProc keyboardProc;
    private readonly Dictionary<IntPtr, uint> previousCaptureAffinity = [];
    private IntPtr mouseHook, keyboardHook, targetWindow;
    private IDisposable? elevatedMouse, elevatedKeys;
    private CancellationTokenSource? mode;
    private Task? captureInFlight;
    private ScrollStitcher? stitcher;
    private BitmapSource? firstImage;
    private bool started, ended, horizontal, stitchingHorizontally, inputRegistered;
    private bool frozenDetectionEnabled;
    private int autoScrollSpeed, maxScrollHeight, consecutiveZeroShifts;
    private long lastScrollEventTime;

    /// <param name="captureRect">Selection in global physical pixels.</param>
    /// <param name="screen">Monitor supplying the selection's backing scale.</param>
    /// <param name="horizontal">Start Auto Scroll in the horizontal direction.</param>
    public ScrollCaptureController(Rect captureRect, ScreenInfo screen, bool horizontal = false)
    {
        this.captureRect = captureRect.ToInt32Rect();
        backingScale = screen.Scale;
        this.horizontal = horizontal;
        dispatcher = Dispatcher.CurrentDispatcher;
        mouseProc = OnMouse;
        keyboardProc = OnKeyboard;
        burstTimer = new DispatcherTimer(DispatcherPriority.Normal, dispatcher) { Interval = ManualCaptureInterval };
        burstTimer.Tick += (_, _) => OnBurstTick();
        settlementTimer = new DispatcherTimer(DispatcherPriority.Normal, dispatcher) { Interval = SettlementInterval };
        settlementTimer.Tick += (_, _) =>
        {
            settlementTimer.Stop();
            if (mode is { } manual)
                BeginCapture(settled: true, manual.Token);
        };
    }

    public async Task StartSession()
    {
        dispatcher.VerifyAccess();
        if (started || ended) return;
        started = true;
        bool autoScrollEnabled = Defaults.Bool("scrollAutoScrollEnabled", false);
        autoScrollSpeed = Defaults.Integer("scrollAutoScrollSpeed", 3);
        maxScrollHeight = Defaults.Integer("scrollMaxHeight", 30000);
        frozenDetectionEnabled = Defaults.Bool("scrollFrozenDetection", true);
        targetWindow = WindowList.Snapshot().FirstOrDefault(window =>
            !ExcludedWindowIDs.Contains(window.Handle) && window.PixelFrame.Contains(Center))?.Handle ?? IntPtr.Zero;
        ExcludeSessionWindows();
        ForegroundHelper.Activate(targetWindow);
        StartInputMonitors();

        try
        {
            var first = await GrabSettledFrame(initial: true, session.Token);
            if (ended) return;
            if (first == null)
            {
                StopSession();
                return;
            }
            firstImage = first;
            IsActive = true;
            Publish(first);
            if (!ended) ChangeMode(autoScrollEnabled);
        }
        catch (OperationCanceledException) when (ended) { }
        catch (Exception ex)
        {
            Log.Error("Scroll capture could not start.", ex);
            if (!ended) StopSession();
        }
    }

    public void StopSession() => Stop(copyRequested: false);
    public void CopySession() => Stop(copyRequested: true);

    /// <summary>Combines the session's copy request with the app's quick capture mode.</summary>
    public (bool CopyImage, bool Save, bool? CopyPath) GetDelivery(QuickCaptureMode mode)
    {
        bool save = mode is QuickCaptureMode.SaveToFile or QuickCaptureMode.SaveAndCopyImage or QuickCaptureMode.SaveAndCopyPath;
        bool copy = mode is QuickCaptureMode.CopyImage or QuickCaptureMode.SaveAndCopyImage;
        return CopyRequested ? (true, save, save ? false : null)
            : (copy, save, mode == QuickCaptureMode.SaveAndCopyPath ? true : null);
    }

    private void Stop(bool copyRequested)
    {
        dispatcher.VerifyAccess();
        if (ended) return;
        CopyRequested = copyRequested;
        EndSession();
        if (captureInFlight is { IsCompleted: false } inFlight)
            _ = DeliverAfterCapture(inFlight);
        else
            Deliver();
    }

    private async Task DeliverAfterCapture(Task inFlight)
    {
        await inFlight;
        Deliver();
    }

    private void Deliver()
    {
        BitmapSource? image = StitchedImage;
        try
        {
            image = stitcher?.Finish() ?? image;
        }
        catch (Exception ex)
        {
            Log.Error("Scroll capture could not finish stitching.", ex);
        }
        stitcher = null;
        firstImage = null;
        StitchedImage = image;
        if (image != null) StitchedPixelSize = new(image.PixelWidth, image.PixelHeight);
        OnSessionDone?.Invoke(image);
    }

    public void CancelSession()
    {
        dispatcher.VerifyAccess();
        if (ended) return;
        EndSession();
        stitcher = null;
        firstImage = null;
        StitchedImage = null;
        StitchedPixelSize = default;
    }

    private void EndSession()
    {
        ended = true;
        IsActive = false;
        StopMode();
        session.Cancel();
        session.Dispose();
        StopInputMonitors();
        foreach (var (window, affinity) in previousCaptureAffinity)
            Native.SetWindowDisplayAffinity(window, affinity);
        previousCaptureAffinity.Clear();
    }

    private void ExcludeSessionWindows()
    {
        foreach (var window in ExcludedWindowIDs)
        {
            Native.GetWindowThreadProcessId(window, out uint process);
            if (process != Environment.ProcessId || previousCaptureAffinity.ContainsKey(window)) continue;
            if (ScrollNative.GetWindowDisplayAffinity(window, out uint affinity) && affinity != Native.WDA_EXCLUDEFROMCAPTURE &&
                Native.SetWindowDisplayAffinity(window, Native.WDA_EXCLUDEFROMCAPTURE))
                previousCaptureAffinity.Add(window, affinity);
        }
    }

    public void ToggleAutoScroll()
    {
        dispatcher.VerifyAccess();
        if (IsActive) ChangeMode(!AutoScrollActive);
    }

    private void StopMode()
    {
        AutoScrollActive = false;
        burstTimer.Stop();
        settlementTimer.Stop();
        mode?.Cancel();
        mode?.Dispose();
        mode = null;
    }

    private void ChangeMode(bool auto)
    {
        StopMode();
        mode = CancellationTokenSource.CreateLinkedTokenSource(session.Token);
        AutoScrollActive = auto;
        if (!auto) return;
        var token = mode.Token;
        OnAutoScrollStarted?.Invoke();
        if (!token.IsCancellationRequested) _ = AutoScrollLoop(token);
    }

    private Point Center => new(captureRect.X + captureRect.Width / 2.0, captureRect.Y + captureRect.Height / 2.0);

    private async Task AutoScrollLoop(CancellationToken cancellation)
    {
        try
        {
            var center = Center;
            // Park the pointer off the content when there's a spot for it (see ParkingSpot). Each turn then moves it
            // to the center, waits for the app to notice it there (WinUI lists ignore a wheel turn from a pointer that
            // only passes through), turns the wheel and puts it back where it was, so a pointer the user moved stays
            // put. Windows refuses SetCursorPos while an app running as administrator is in front: the Run as
            // administrator helper moves it then.
            var park = ParkingSpot();
            bool positioned = MovePointer(park ?? center) || ElevatedHelper.IsConnected;
            ForegroundHelper.Activate(targetWindow);
            if (!positioned)
            {
                StopSession();
                return;
            }

            int notchesPerTick = autoScrollSpeed == 4 ? 2 : 1;
            int burstCount = autoScrollSpeed is 1 or 2 or 4 ? autoScrollSpeed : 3;
            int failures = 0;
            await Task.Delay(300, cancellation);
            // The first frame was taken with the pointer where the selection ended, usually over a row the app
            // highlights (and before activation scrolled a selected row into view). Nothing is stitched yet: take it
            // again now that the pointer is parked, or the stitcher reads that highlight as changing content.
            if (park != null && stitcher == null && StripCount <= 1 &&
                await GrabSettledFrame(initial: true, cancellation) is { } settledStart && !ended)
            {
                firstImage = settledStart;
                StitchedImage = settledStart;
            }
            while (!cancellation.IsCancellationRequested)
            {
                if (captureInFlight is { IsCompleted: false })
                {
                    await Task.Delay(20, cancellation);
                    continue;
                }
                var resting = ScreenInfo.CursorGlobalPixel;
                bool away = (int)resting.X != (int)center.X || (int)resting.Y != (int)center.Y;
                if (away && MovePointer(center)) await Task.Delay(40, cancellation);
                if (!ScrollNative.SendWheel(center, horizontal, notchesPerTick, burstCount))
                {
                    Log.Warn("Windows rejected scroll capture's synthetic wheel input.");
                    StopSession();
                    return;
                }
                if (away)
                {
                    await Task.Delay(60, cancellation);
                    MovePointer(resting);
                }
                var capture = BeginCapture(settled: true, cancellation);
                var outcome = await capture;
                cancellation.ThrowIfCancellationRequested();
                failures = outcome == ScrollStitcher.Outcome.Appended ? 0 : failures + 1;
                if (failures >= MaxMatchNotFound || ReachedLengthLimit())
                {
                    StopSession();
                    return;
                }
                await Task.Delay(10, cancellation);
            }
        }
        catch (OperationCanceledException) when (cancellation.IsCancellationRequested) { }
        catch (Exception ex)
        {
            Log.Error("Automatic scroll capture failed.", ex);
            if (!ended) StopSession();
        }
    }

    private static bool MovePointer(Point target) =>
        Native.SetCursorPos((int)target.X, (int)target.Y) || ElevatedHelper.TryMoveCursor(target);

    /// <summary>
    /// Windows apps highlight the row under the pointer (Task Manager, File Explorer). A highlight that stays put while
    /// rows scroll under it looks like changing content and spoils the stitch, so Auto Scroll keeps the pointer where
    /// the window under it isn't the captured one: just beside the selection or the captured window (the preview
    /// panel, another window). Null when every nearby spot is still that window.
    /// </summary>
    private Point? ParkingSpot()
    {
        if (targetWindow == IntPtr.Zero) return null;
        var screens = ScreenInfo.All;
        double margin = 24 * backingScale;
        var selection = new Rect(captureRect.X, captureRect.Y, captureRect.Width, captureRect.Height);
        var frames = new List<Rect> { selection };
        if (Native.GetWindowRect(targetWindow, out var window))
            frames.Add(new Rect(window.Left, window.Top, window.Right - window.Left, window.Bottom - window.Top));
        double midX = selection.X + selection.Width / 2, midY = selection.Y + selection.Height / 2;
        foreach (var frame in frames)
        {
            foreach (var spot in new[]
                     {
                         new Point(frame.Right + margin, midY), new Point(frame.Left - margin, midY),
                         new Point(midX, frame.Bottom + margin), new Point(midX, frame.Top - margin),
                     })
            {
                if (!screens.Any(screen => screen.ContainsGlobalPixel(spot))) continue;
                var hit = Native.WindowFromPoint(new Native.POINT((int)spot.X, (int)spot.Y));
                if (hit != IntPtr.Zero && Native.GetAncestor(hit, 2 /* GA_ROOT */) != targetWindow) return spot;
            }
        }
        return null;
    }

    /// <summary>The pointer's area in a frame (frame pixels), generous enough for large accessibility pointers;
    /// the stitcher ignores changes there (macshot's pointerRect).</summary>
    private Rect? PointerRect()
    {
        var mouse = ScreenInfo.CursorGlobalPixel;
        double scale = backingScale, pad = 40 * scale;
        if (mouse.X < captureRect.X - pad || mouse.Y < captureRect.Y - pad ||
            mouse.X > captureRect.X + captureRect.Width + pad || mouse.Y > captureRect.Y + captureRect.Height + pad)
            return null;
        // The hotspot is the arrow's tip: the pointer extends down and right.
        return new Rect(mouse.X - captureRect.X - 8 * scale, mouse.Y - captureRect.Y - 8 * scale, 48 * scale, 56 * scale);
    }

    private bool ReachedLengthLimit() => maxScrollHeight > 0 &&
        (stitchingHorizontally ? StitchedPixelSize.Width : StitchedPixelSize.Height) >= maxScrollHeight;

    private void OnManualScrollEvent(bool horizontalWheel)
    {
        if (ended || AutoScrollActive) return;
        // An axis can be selected while waiting for the first movement.
        if (StripCount <= 1) horizontal = horizontalWheel;
        if (!IsActive || mode == null) return;
        lastScrollEventTime = Stopwatch.GetTimestamp();
        settlementTimer.Stop();
        if (burstTimer.IsEnabled) return;
        BeginCapture(settled: false, mode.Token);
        burstTimer.Start();
    }

    private void OnBurstTick()
    {
        if (!IsActive || mode == null) return;
        if (Stopwatch.GetElapsedTime(lastScrollEventTime) > BurstTail)
        {
            burstTimer.Stop();
            settlementTimer.Start();
        }
        else
        {
            BeginCapture(settled: false, mode.Token);
        }
    }

    private Task<ScrollStitcher.Outcome> BeginCapture(bool settled, CancellationToken cancellation)
    {
        if (captureInFlight is { IsCompleted: false })
            return Task.FromResult(ScrollStitcher.Outcome.Pending);
        var capture = CaptureAndCompare(settled, cancellation);
        captureInFlight = capture;
        return capture;
    }

    private async Task<ScrollStitcher.Outcome> CaptureAndCompare(bool settled, CancellationToken cancellation)
    {
        try
        {
            var frame = settled
                ? await GrabSettledFrame(initial: false, cancellation)
                : await Task.Run(GrabFrame, cancellation);
            if (frame == null || cancellation.IsCancellationRequested || ended)
                return ScrollStitcher.Outcome.Pending;

            bool captureHorizontally = StripCount > 1 ? stitchingHorizontally : horizontal;
            var activeStitcher = stitcher;
            BitmapSource seed = firstImage!;
            bool reset = activeStitcher == null || (StripCount <= 1 && stitchingHorizontally != captureHorizontally);
            var pointer = PointerRect();
            var result = await Task.Run(() =>
            {
                var current = reset ? new ScrollStitcher(seed, frozenDetectionEnabled, captureHorizontally) : activeStitcher!;
                var outcome = current.Add(frame, pointer);
                return (Stitcher: current, Outcome: outcome,
                    Image: outcome == ScrollStitcher.Outcome.Appended ? current.Image : null);
            }, cancellation);

            // Keep changes from a frame already being stitched when the mode
            // switches, so the reference and the preview stay in sync.
            if (ended && StitchedImage == null) return ScrollStitcher.Outcome.Pending;
            stitcher = result.Stitcher;
            stitchingHorizontally = captureHorizontally;
            if (result.Image != null)
            {
                horizontal = stitchingHorizontally;
                consecutiveZeroShifts = 0;
                if (!ended) Publish(result.Image);
            }
            else if (!ended && settled && result.Outcome == ScrollStitcher.Outcome.NoMovement)
            {
                if (++consecutiveZeroShifts >= MaxZeroShiftsBeforeStop && StripCount > 1)
                    StopSession();
            }
            return result.Outcome;
        }
        catch (OperationCanceledException) when (cancellation.IsCancellationRequested)
        {
            return ScrollStitcher.Outcome.Pending;
        }
        catch (Exception ex)
        {
            Log.Error("Could not register a scroll capture frame.", ex);
            return ScrollStitcher.Outcome.NoMatch;
        }
    }

    private BitmapSource? GrabFrame() => ScreenGrabber.CaptureGlobalPixels(captureRect, backingScale);

    private Task<BitmapSource?> GrabSettledFrame(bool initial, CancellationToken cancellation) => Task.Run(async () =>
    {
        if (!initial) await Task.Delay(50, cancellation);
        BitmapSource? last = null;
        byte[]? previous = null;
        // At least two 60 Hz screen refreshes apart: a grab takes a few milliseconds here, so grabs 10-12 ms apart
        // (macshot's spacing) often land on the same refresh and look settled in the middle of a smooth scroll or a
        // fading highlight.
        double delay = 34;
        for (int attempt = 0; attempt < 30; attempt++)
        {
            cancellation.ThrowIfCancellationRequested();
            var current = GrabFrame();
            if (current == null)
            {
                await Task.Delay(30, cancellation);
                continue;
            }
            // Compare decoded pixels directly for the same exact settlement
            // check as the reference, without encoding a TIFF for every grab.
            var pixels = BitmapUtil.GetBgraPixels(current, out _);
            if (previous != null && pixels.AsSpan().SequenceEqual(previous))
                return current;
            last = current;
            previous = pixels;
            await Task.Delay(TimeSpan.FromMilliseconds(delay), cancellation);
            delay = Math.Min(delay * 1.5, 80);
        }
        return initial ? last : null;
    }, cancellation);

    private void Publish(BitmapSource image)
    {
        StitchedImage = image;
        StitchedPixelSize = new(image.PixelWidth, image.PixelHeight);
        StripCount++;
        OnPreviewUpdated?.Invoke(image);
        if (!ended) OnStripAdded?.Invoke(StripCount);
    }

    private void StartInputMonitors()
    {
        var module = Native.GetModuleHandle(null);
        mouseHook = ScrollNative.SetWindowsHookEx(ScrollNative.WhMouseLl, mouseProc, module, 0);
        keyboardHook = ScrollNative.SetWindowsHookEx(ScrollNative.WhKeyboardLl, keyboardProc, module, 0);
        if (mouseHook == IntPtr.Zero || keyboardHook == IntPtr.Zero)
            Log.Warn("Windows could not install all scroll capture input monitors.");
        // Wheel turns and Esc in administrator windows, which these hooks can't see (Run as administrator).
        elevatedMouse = ElevatedHelper.SubscribeMouse((message, _) =>
        {
            if (message is not (Native.WM_MOUSEWHEEL or Native.WM_MOUSEHWHEEL)) return;
            bool horizontalWheel = message == Native.WM_MOUSEHWHEEL;
            dispatcher.BeginInvoke(DispatcherPriority.Input, () =>
            {
                if (!ended && !AutoScrollActive) OnManualScrollEvent(horizontalWheel);
            });
        });
        elevatedKeys = ElevatedHelper.SubscribeKeys(ElevatedProtocol.KeyStream.Escape, (message, data) =>
        {
            if (message is Native.WM_KEYDOWN or ScrollNative.WmSysKeyDown && BitConverter.ToInt32(data, 0) == 0x1B)
                dispatcher.BeginInvoke(DispatcherPriority.Input, () => HandleKeyAction(ScrollCaptureKeyAction.Cancel));
        });
        inputRegistered = true;
        dispatcher.ShutdownStarted += OnDispatcherShutdown;
    }

    private void StopInputMonitors()
    {
        if (!inputRegistered) return;
        dispatcher.ShutdownStarted -= OnDispatcherShutdown;
        if (mouseHook != IntPtr.Zero) ScrollNative.UnhookWindowsHookEx(mouseHook);
        if (keyboardHook != IntPtr.Zero) ScrollNative.UnhookWindowsHookEx(keyboardHook);
        mouseHook = keyboardHook = IntPtr.Zero;
        elevatedMouse?.Dispose();
        elevatedKeys?.Dispose();
        elevatedMouse = elevatedKeys = null;
        inputRegistered = false;
    }

    private void OnDispatcherShutdown(object? sender, EventArgs args) => CancelSession();

    private IntPtr OnMouse(int code, IntPtr message, IntPtr data)
    {
        if (code >= 0 && !ended && !AutoScrollActive && (int)message is Native.WM_MOUSEWHEEL or Native.WM_MOUSEHWHEEL)
        {
            bool horizontalWheel = (int)message == Native.WM_MOUSEHWHEEL;
            dispatcher.BeginInvoke(DispatcherPriority.Input, () => OnManualScrollEvent(horizontalWheel));
        }
        return ScrollNative.CallNextHookEx(IntPtr.Zero, code, message, data);
    }

    public enum ScrollCaptureKeyAction { Cancel, Stop, StopAndCopy }

    public static ScrollCaptureKeyAction? ScrollCaptureKeyActionFor(Key key, ModifierKeys modifiers, char? character)
    {
        if (key == Key.Escape) return ScrollCaptureKeyAction.Cancel;
        if (key == Key.Enter && modifiers == ModifierKeys.None) return ScrollCaptureKeyAction.Stop;
        if (modifiers == ModifierKeys.Control && character is 'c' or 'C') return ScrollCaptureKeyAction.StopAndCopy;
        return null;
    }

    private IntPtr OnKeyboard(int code, IntPtr message, IntPtr data)
    {
        if (code >= 0 && !ended && ((int)message == Native.WM_KEYDOWN || (int)message == ScrollNative.WmSysKeyDown))
        {
            int virtualKey = Marshal.ReadInt32(data);
            var key = KeyInterop.KeyFromVirtualKey(virtualKey);
            // The low-level hook reports a layout-mapped virtual key. The
            // scan code would instead bind Copy to a physical key position.
            char? character = virtualKey is >= 'A' and <= 'Z' ? (char)virtualKey : null;
            var action = ScrollCaptureKeyActionFor(key, ScrollNative.Modifiers(), character);
            Native.GetWindowThreadProcessId(Native.GetForegroundWindow(), out uint process);
            bool local = process == Environment.ProcessId;
            if (action is { } requested && (local || requested == ScrollCaptureKeyAction.Cancel))
            {
                dispatcher.BeginInvoke(DispatcherPriority.Input, () => HandleKeyAction(requested));
                if (local) return new IntPtr(1);
            }
        }
        return ScrollNative.CallNextHookEx(IntPtr.Zero, code, message, data);
    }

    private void HandleKeyAction(ScrollCaptureKeyAction action)
    {
        if (ended) return;
        switch (action)
        {
            case ScrollCaptureKeyAction.Cancel:
                CancelSession();
                OnSessionCancelled?.Invoke();
                break;
            case ScrollCaptureKeyAction.Stop:
                StopSession();
                break;
            case ScrollCaptureKeyAction.StopAndCopy:
                CopySession();
                break;
        }
    }
}

internal static class ScrollNative
{
    internal const int WhMouseLl = 14, WhKeyboardLl = 13, WmSysKeyDown = 0x0104;
    private const int MouseEventfWheel = 0x0800, MouseEventfHWheel = 0x1000, WheelDelta = 120;
    private const int MouseEventfMove = 0x0001, MouseEventfAbsolute = 0x8000, MouseEventfVirtualDesk = 0x4000;

    internal delegate IntPtr HookProc(int code, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll", EntryPoint = "SetWindowsHookExW", SetLastError = true)]
    internal static extern IntPtr SetWindowsHookEx(int hookId, HookProc procedure, IntPtr module, uint threadId);

    [DllImport("user32.dll")]
    internal static extern IntPtr CallNextHookEx(IntPtr hook, int code, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool UnhookWindowsHookEx(IntPtr hook);

    [DllImport("user32.dll")]
    private static extern short GetAsyncKeyState(int virtualKey);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool GetWindowDisplayAffinity(IntPtr window, out uint affinity);

    [StructLayout(LayoutKind.Sequential)]
    private struct MouseInput
    {
        public int X, Y, MouseData, Flags, Time;
        public UIntPtr ExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Input
    {
        public uint Type;
        public MouseInput Mouse;
    }

    [DllImport("user32.dll", SetLastError = true)]
    private static extern uint SendInput(uint count, [In] Input[] inputs, int inputSize);

    internal static bool SendWheel(Point target, bool horizontal, int notches, int count)
    {
        // The Run as administrator helper's wheel turns also reach administrator windows; Windows drops ours there.
        if (ElevatedHelper.TrySendWheel(target, horizontal, notches, count)) return true;
        var cursor = ScreenInfo.CursorGlobalPixel;
        bool move = (int)target.X != (int)cursor.X || (int)target.Y != (int)cursor.Y;
        var inputs = new Input[move ? count + 2 : count];
        var wheel = new Input
        {
            Mouse = new MouseInput
            {
                Flags = horizontal ? MouseEventfHWheel : MouseEventfWheel,
                MouseData = (horizontal ? notches : -notches) * WheelDelta
            }
        };
        if (move)
        {
            // SendInput queues the move, wheel and return together. Keep the
            // pointer available for clicks on Stop and Auto Scroll.
            var desktop = ScreenInfo.VirtualScreenPixels;
            if (desktop.Width <= 0 || desktop.Height <= 0) return false;
            inputs[0] = MoveTo(target, desktop);
            inputs[^1] = MoveTo(cursor, desktop);
        }
        inputs.AsSpan(move ? 1 : 0, count).Fill(wheel);
        return SendInput((uint)inputs.Length, inputs, Marshal.SizeOf<Input>()) == inputs.Length;
    }

    private static Input MoveTo(Point point, Int32Rect desktop) => new()
    {
        Mouse = new MouseInput
        {
            X = (int)(((int)point.X - desktop.X + 0.5) * 65536 / desktop.Width),
            Y = (int)(((int)point.Y - desktop.Y + 0.5) * 65536 / desktop.Height),
            Flags = MouseEventfMove | MouseEventfAbsolute | MouseEventfVirtualDesk,
        }
    };

    internal static ModifierKeys Modifiers()
    {
        var result = ModifierKeys.None;
        if (GetAsyncKeyState(0x10) < 0) result |= ModifierKeys.Shift;
        if (GetAsyncKeyState(0x11) < 0) result |= ModifierKeys.Control;
        if (GetAsyncKeyState(0x12) < 0) result |= ModifierKeys.Alt;
        if (GetAsyncKeyState(0x5B) < 0 || GetAsyncKeyState(0x5C) < 0) result |= ModifierKeys.Windows;
        return result;
    }
}
