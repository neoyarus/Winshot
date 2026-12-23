#if DEVTOOLS
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Windows.Interop;
using Vortice.DXGI;

namespace Winshot;

/// <summary>
/// <c>--devtest vram &lt;outDir&gt; [overlay [captures] [copy] [idle] [off]|models [now] [cpu]|windows [off]|editor &lt;video&gt;|floor]</c>: Winshot's own GPU memory at each step, as DXGI reports
/// it for this process (the per-process usage Task Manager shows).
/// <list type="bullet">
/// <item><c>overlay</c>: the overlay pool idle as after launch, then captures of new synthetic screenshots on every
/// display, each shown and dismissed as a real capture is, with the GPU memory after each dismissal and the time
/// to show; with <c>copy</c>, each is also encoded as for the clipboard; with <c>idle</c>, each follows 12 s of rest. Shown overlays are cloaked: DWM doesn't draw them and hit-testing skips them (checked first with a tiny
/// window; if that window could be hit, the overlays also get an empty window region), so nothing appears on screen
/// and no click reaches them. Nothing reads the screen.</item>
/// <item><c>models</c>: the face and text models prepared as the censor tool does, then each model run once on a
/// 4K image, then the wait for the idle unload, then a run after it (<c>now</c>: unloaded at once instead).</item>
/// <item><c>windows</c>: windows like the thumbnail, pins and editor opened (cloaked) and closed.</item>
/// <item><c>editor</c>: the video editor opened (cloaked) on a video and closed.</item>
/// <item><c>floor</c>: captures after idling on the GPU, and after idling with the whole process in software, which
/// frees the last 25 MiB but makes the next show some 75 ms slower.</item>
/// </list>
/// </summary>
internal static class VramDevTest
{
    private const int DWMWA_CLOAK = 13;

    public static async void Run(string outDir, List<string> report, string[] extra, Action finish)
    {
        try
        {
            Sample(report, "entry");
            if (extra.FirstOrDefault() == "models") await ModelsAsync(report, wait: !extra.Contains("now"), cpu: extra.Contains("cpu"));
            else if (extra.FirstOrDefault() == "windows") await WindowsAsync(report, watch: !extra.Contains("off"));
            else if (extra.FirstOrDefault() == "floor") await FloorAsync(report);
            else if (extra.FirstOrDefault() == "editor") await EditorAsync(report, extra[1]);
            else
            {
                // "off": as 1.0.12, which let hidden overlays keep their GPU memory.
                VideoMemoryTrim.Enabled = !extra.Contains("off");
                report.Add($"releasing hidden overlays' GPU memory: {VideoMemoryTrim.Enabled}");
                await OverlayAsync(report, extra.Length > 1 && int.TryParse(extra[1], out int captures) ? captures : 10,
                    copy: extra.Contains("copy"), idle: extra.Contains("idle"));
                // "hold N": stay idle N seconds after the last dismissal, with the PID in holding.txt, so a tool outside
                // can sample this process.
                int hold = Array.IndexOf(extra, "hold");
                if (hold >= 0 && hold + 1 < extra.Length && int.TryParse(extra[hold + 1], out int seconds))
                {
                    File.WriteAllText(Path.Combine(outDir, "holding.txt"), Environment.ProcessId.ToString());
                    await Task.Delay(TimeSpan.FromSeconds(seconds));
                    Sample(report, $"after holding {seconds} s");
                }
            }
        }
        catch (Exception error) { report.Add($"FAILED: {error}"); }
        finally
        {
            try { OverlayWindowController.RebuildOverlayPool([]); } catch (Exception error) { report.Add($"teardown: {error.Message}"); }
            finish();
        }
    }

    // MARK: - Overlay

    private static async Task OverlayAsync(List<string> report, int captures, bool copy, bool idle)
    {
        report.Add($"pid {Environment.ProcessId}");
        await Task.Delay(1000);
        Sample(report, "start (message window only)");

        bool hitTestable = await CloakedWindowIsHitTestable();
        report.Add($"cloaked windows hit-testable: {hitTestable}{(hitTestable ? " (overlays get an empty region)" : "")}");

        var screens = ScreenInfo.All;
        foreach (var screen in screens)
            report.Add($"screen {screen.DeviceName} {screen.PixelBounds.Width}x{screen.PixelBounds.Height} at {screen.PixelBounds.X},{screen.PixelBounds.Y} scale {screen.Scale}");
        OverlayWindowController.RebuildOverlayPool(screens);
        OverlayWindowController.PooledController(screens[0]).WarmCaptureRendering();
        await Settle();
        Sample(report, "pool built and warmed (fresh launch idle)");

        // Each capture shows a new screenshot, as real captures do; the first one also warms the process up.
        for (int capture = 0; capture <= captures; capture++)
        {
            var controllers = screens.Select(OverlayWindowController.PooledController).ToList();
            var (sync, frame) = await ShowAll(controllers, screens.Select(Synthetic).ToList(), hitTestable);
            await Task.Delay(1000);
            Sample(report, $"capture {capture}{(capture == 0 ? " (warm-up)" : "")} shown: show {sync:0.0} ms, first frame {frame:0.0} ms");
            foreach (var controller in controllers) controller.Dismiss();
            if (copy) await EncodeForClipboard(screens[0]);
            await Task.Delay(idle ? 12000 : 2500);
            Sample(report, $"  dismissed (collection {VideoMemoryTrim.LastCollection.Total.TotalMilliseconds:0.0} ms, paused {VideoMemoryTrim.LastCollection.Paused.TotalMilliseconds:0.0} ms; managed heap {GC.GetTotalMemory(false) / 1048576.0:0} MiB)");
        }

        await Task.Delay(9000);
        Sample(report, $"settled (collection {VideoMemoryTrim.LastCollection.Total.TotalMilliseconds:0.0} ms, paused {VideoMemoryTrim.LastCollection.Paused.TotalMilliseconds:0.0} ms)");
        var watch = Stopwatch.StartNew();
        await VideoMemoryTrim.FlushAsync(screens);
        report.Add($"one more flush took {watch.Elapsed.TotalMilliseconds:0.0} ms");
    }

    /// <summary>What copying a whole-screen capture encodes, without touching the clipboard.</summary>
    private static Task EncodeForClipboard(ScreenInfo screen)
    {
        var prepared = new ImageEncoder.PreparedImage(Synthetic(screen));
        return Task.Run(() => ImageEncoder.ClipboardRepresentations(prepared, false).Count);
    }

    /// <summary>Shows each overlay over its screenshot as <see cref="OverlayWindowController.ShowOverlay"/> does, but
    /// cloaked; returns the milliseconds to show them and to the first frame after.</summary>
    private static async Task<(double Sync, double Frame)> ShowAll(List<OverlayWindowController> controllers,
        List<BitmapSource> images, bool emptyRegion)
    {
        var watch = Stopwatch.StartNew();
        for (int i = 0; i < controllers.Count; i++)
        {
            var controller = controllers[i];
            var window = controller.OverlayWindow;
            var handle = new WindowInteropHelper(window).EnsureHandle();
            int cloak = 1;
            Native.DwmSetWindowAttribute(handle, DWMWA_CLOAK, ref cloak, sizeof(int));
            if (emptyRegion) SetWindowRgn(handle, CreateRectRgn(0, 0, 0, 0), false);
            controller.SetWindowSnapshot([]);
            controller.SetScreenshot(images[i]);
            window.SetClickThrough(false);
            if (!window.IsVisible)
            {
                window.RenderOnGpu(true);
                window.Show();
            }
            window.SetPixelBounds(controller.Screen.PixelBounds);
            controller.OverlayView.UpdateLayout();
            controller.OverlayView.RefreshSnapMode();
            if (!emptyRegion && Native.WindowFromPoint(Center(controller.Screen)) == handle)
                throw new InvalidOperationException("A cloaked overlay took the hit test.");
        }
        double sync = watch.Elapsed.TotalMilliseconds;
        var rendered = new TaskCompletionSource();
        EventHandler onRendering = (_, _) => rendered.TrySetResult();
        CompositionTarget.Rendering += onRendering;
        await Task.WhenAny(rendered.Task, Task.Delay(2000));
        CompositionTarget.Rendering -= onRendering;
        await Task.Run(() => Native.DwmFlush());
        return (sync, watch.Elapsed.TotalMilliseconds);
    }

    // MARK: - Other windows

    /// <summary>Windows like the thumbnail and pins (see-through) and the editor (opaque), each with its own 4K image,
    /// opened cloaked and closed one after another.</summary>
    private static async Task WindowsAsync(List<string> report, bool watch)
    {
        report.Add($"flushing after windows close: {watch}");
        if (watch) VideoMemoryTrim.WatchWindows();
        if (await CloakedWindowIsHitTestable()) throw new InvalidOperationException("Cloaked windows take clicks here.");
        // As after a capture that leaves a thumbnail.
        var screens = ScreenInfo.All;
        OverlayWindowController.RebuildOverlayPool(screens);
        var controllers = screens.Select(OverlayWindowController.PooledController).ToList();
        await ShowAll(controllers, screens.Select(Synthetic).ToList(), false);
        await Task.Delay(500);
        foreach (var controller in controllers) controller.Dismiss();
        await Task.Delay(1500);
        Sample(report, "a capture dismissed");
        for (int i = 0; i < 6; i++)
        {
            var closed = await OpenAndClose(i);
            await Task.Delay(2000);
            Sample(report, $"  closed (still referenced: {closed.TryGetTarget(out _)}; paused {VideoMemoryTrim.LastCollection.Paused.TotalMilliseconds:0.0} ms)");
        }

        await Task.Delay(10000);
        Sample(report, "settled");

        // Apart, so that this test holds neither the window nor its image once it returns.
        async Task<WeakReference<BitmapSource>> OpenAndClose(int i)
        {
            var area = ScreenInfo.Primary.PixelBounds;
            bool panel = i % 2 == 0;
            var picture = new System.Windows.Controls.Image { Source = Synthetic(ScreenInfo.Primary), Stretch = Stretch.Uniform };
            var window = panel ? EditorWindowChrome.Panel(picture)
                : new Window { Content = picture, ShowInTaskbar = false, ShowActivated = false, Background = Brushes.Black };
            var handle = new WindowInteropHelper(window).EnsureHandle();
            window.MakeToolWindow();
            window.SetExStyle(Native.WS_EX_NOACTIVATE, true);
            int cloak = 1;
            Native.DwmSetWindowAttribute(handle, DWMWA_CLOAK, ref cloak, sizeof(int));
            window.SetPixelBounds(new Int32Rect(area.X, area.Y, area.Width * 3 / 4, area.Height * 3 / 4));
            window.Show();
            await Task.Delay(700);
            Sample(report, $"{(panel ? "see-through" : "opaque")} window {i} open");
            var image = new WeakReference<BitmapSource>((BitmapSource)picture.Source);
            window.Close();
            return image;
        }
    }

    // MARK: - Video editor

    /// <summary>The video editor opened (cloaked) on a recording and closed, twice, as after a recording.</summary>
    private static async Task EditorAsync(List<string> report, string video)
    {
        VideoMemoryTrim.WatchWindows();
        if (await CloakedWindowIsHitTestable()) throw new InvalidOperationException("Cloaked windows take clicks here.");
        var screens = ScreenInfo.All;
        OverlayWindowController.RebuildOverlayPool(screens);
        await Settle();
        Sample(report, "before");
        for (int i = 0; i < 2; i++)
        {
            var parts = await VideoEditorWindowController.OpenCloakedAndClose(video, () => Sample(report, $"editor {i} open"));
            await Task.Delay(2000);
            Sample(report, "  closed");
            await Task.Delay(10500);
            Sample(report, $"  settled (managed heap {GC.GetTotalMemory(false) / 1048576.0:0} MiB; still referenced: " +
                           $"{string.Join(", ", parts.Where(part => part.Part.IsAlive).Select(part => part.Name).DefaultIfEmpty("nothing"))})");
        }
    }

    // MARK: - Floor

    /// <summary>What the memory left after a flush belongs to: whether rendering the whole process in software lets it
    /// go too, and what the next show then costs.</summary>
    private static async Task FloorAsync(List<string> report)
    {
        await Task.Delay(1000);
        Sample(report, "1 s after start, no window");
        bool hitTestable = await CloakedWindowIsHitTestable();
        var screens = ScreenInfo.All;
        OverlayWindowController.RebuildOverlayPool(screens);
        var controllers = screens.Select(OverlayWindowController.PooledController).ToList();
        for (int round = 0; round < 8; round++)
        {
            bool software = round % 2 == 1;
            var (sync, frame) = await ShowAll(controllers, screens.Select(Synthetic).ToList(), hitTestable);
            await Task.Delay(500);
            foreach (var controller in controllers) controller.Dismiss();
            await Task.Delay(1500);
            Sample(report, $"round {round}: show {sync:0.0} ms, first frame {frame:0.0} ms{(round > 0 ? software ? " (after GPU idle)" : " (after software idle)" : "")}; dismissed");
            if (software)
            {
                RenderOptions.ProcessRenderMode = RenderMode.SoftwareOnly;
                await VideoMemoryTrim.FlushAsync(screens);
                await Task.Delay(1500);
                Sample(report, "  whole process in software");
                RenderOptions.ProcessRenderMode = RenderMode.Default;
            }
        }
    }

    private static async Task<bool> CloakedWindowIsHitTestable()
    {
        var probe = new Window
        {
            WindowStyle = WindowStyle.None, ResizeMode = ResizeMode.NoResize, ShowInTaskbar = false,
            ShowActivated = false, Topmost = true, Width = 8, Height = 8, Left = 0, Top = 0,
            WindowStartupLocation = WindowStartupLocation.Manual,
        };
        var handle = new WindowInteropHelper(probe).EnsureHandle();
        int cloak = 1;
        Native.DwmSetWindowAttribute(handle, DWMWA_CLOAK, ref cloak, sizeof(int));
        var origin = ScreenInfo.Primary.PixelBounds;
        Native.SetWindowPos(handle, Native.HWND_TOPMOST, origin.X, origin.Y, 4, 4, Native.SWP_NOACTIVATE);
        probe.Show();
        Native.SetWindowPos(handle, Native.HWND_TOPMOST, origin.X, origin.Y, 4, 4, Native.SWP_NOACTIVATE);
        bool hit = Native.WindowFromPoint(new Native.POINT { X = origin.X + 1, Y = origin.Y + 1 }) == handle;
        probe.Close();
        await Task.Yield();
        return hit;
    }

    private static Native.POINT Center(ScreenInfo screen) => new()
    {
        X = screen.PixelBounds.X + screen.PixelBounds.Width / 2,
        Y = screen.PixelBounds.Y + screen.PixelBounds.Height / 2,
    };

    private static BitmapSource Synthetic(ScreenInfo screen)
    {
        int width = screen.PixelBounds.Width, height = screen.PixelBounds.Height;
        // Native memory, as ScreenGrabber's: a managed array this size would show up in the memory measured.
        nint pixels = Marshal.AllocHGlobal(width * height * 4);
        try
        {
            unsafe
            {
                byte* pixel = (byte*)pixels;
                for (int y = 0; y < height; y++)
                for (int x = 0; x < width; x++, pixel += 4)
                {
                    pixel[0] = (byte)(x * 255 / width);
                    pixel[1] = (byte)(y * 255 / height);
                    pixel[2] = (byte)((x ^ y) & 0xFF);
                    pixel[3] = 0;
                }
            }
            var image = BitmapSource.Create(width, height, 96 * screen.Scale, 96 * screen.Scale, PixelFormats.Bgr32, null,
                pixels, width * height * 4, width * 4);
            image.Freeze();
            return image;
        }
        finally { Marshal.FreeHGlobal(pixels); }
    }

    // MARK: - Models

    private static async Task ModelsAsync(List<string> report, bool wait, bool cpu)
    {
        report.Add($"pid {Environment.ProcessId}");
        var gpu = cpu ? InferenceDevices.Cpu : InferenceDevices.Gpus().FirstOrDefault();
        if (gpu == null) { report.Add("no GPU"); return; }
        InferenceDevices.Use(gpu);
        report.Add($"models on {gpu.Name}; unloaded after {InferenceDevices.IdleRelease.TotalSeconds:0} s unused");
        await Task.Delay(1000);
        Sample(report, "start");
        var image = Synthetic(ScreenInfo.Primary);

        var watch = Stopwatch.StartNew();
        FaceDetection.Prepare();
        TextDetection.Prepare();
        // Prepare runs in the background; a search on a tiny image waits behind it at each model's gate.
        var tiny = BitmapSource.Create(8, 8, 96, 96, PixelFormats.Bgr32, null, new byte[8 * 8 * 4], 32);
        tiny.Freeze();
        await FaceDetection.DetectFacesAsync(tiny);
        await TextDetection.DetectTextAsync(tiny);
        await Task.Delay(1000);
        Sample(report, $"censor tool chosen: face and text models prepared ({watch.Elapsed.TotalMilliseconds:0} ms)");

        await Step("face search", () => FaceDetection.DetectFacesAsync(image));
        await Step("text search", () => TextDetection.DetectTextAsync(image));
        await Step("people search", () => PersonDetector.DetectPeopleAsync(image));
        await Step("background removal", () => BackgroundRemover.RemoveBackgroundAsync(image));
        await Step("face search again (loaded)", () => FaceDetection.DetectFacesAsync(image));

        if (!wait)
        {
            await InferenceDevices.ReleaseModelsAsync();
            await Task.Delay(1500);
            Sample(report, "unloaded");
            await VideoMemoryTrim.CollectAsync(returnMemory: true);
            await VideoMemoryTrim.FlushAsync(ScreenInfo.All);
            await Task.Delay(1000);
            Sample(report, $"flushed (paused {VideoMemoryTrim.LastCollection.Paused.TotalMilliseconds:0.0} ms)");
            await Step("face search after the unload", () => FaceDetection.DetectFacesAsync(image));
            await Step("background removal after the unload", () => BackgroundRemover.RemoveBackgroundAsync(image));
            return;
        }
        var idle = Stopwatch.StartNew();
        while (idle.Elapsed < InferenceDevices.IdleRelease + TimeSpan.FromSeconds(30) && LocalMib() > 100)
            await Task.Delay(2000);
        Sample(report, $"{idle.Elapsed.TotalSeconds:0} s after the last use");

        await Step("face search after the unload", () => FaceDetection.DetectFacesAsync(image));
        await InferenceDevices.ReleaseModelsAsync();
        await Task.Delay(1500);
        Sample(report, "unloaded");

        async Task Step(string name, Func<Task> run)
        {
            var time = Stopwatch.StartNew();
            await run();
            double ms = time.Elapsed.TotalMilliseconds;
            await Task.Delay(1000);
            Sample(report, $"{name}: {ms:0} ms");
        }
    }

    // MARK: - Measuring

    private static async Task Settle()
    {
        await Task.Delay(1500);
        await Task.Run(() => Native.DwmFlush());
        GC.Collect();
        GC.WaitForPendingFinalizers();
        await Task.Delay(1500);
    }

    private static double LocalMib() => Usage().FirstOrDefault().Local;

    /// <summary>This process's local (dedicated) and non-local GPU memory on each GPU it uses. A GPU can be listed
    /// again under another LUID (one per virtual display driver) with the same usage; each is reported once.</summary>
    private static List<(string Name, double Local, double NonLocal)> Usage()
    {
        var usage = new List<(string Name, double Local, double NonLocal)>();
        using var factory = DXGI.CreateDXGIFactory1<IDXGIFactory1>();
        var seen = new HashSet<string>();
        for (uint index = 0; factory.EnumAdapters1(index, out var adapter).Success; index++)
        {
            using (adapter)
            {
                var description = adapter.Description1;
                using var adapter3 = adapter.QueryInterfaceOrNull<IDXGIAdapter3>();
                if (adapter3 == null) continue;
                var local = adapter3.QueryVideoMemoryInfo(0, MemorySegmentGroup.Local);
                var nonLocal = adapter3.QueryVideoMemoryInfo(0, MemorySegmentGroup.NonLocal);
                if (local.CurrentUsage == 0 && nonLocal.CurrentUsage == 0) continue;
                if (!seen.Add($"{description.VendorId}:{description.DeviceId}:{description.SubsystemId}")) continue;
                usage.Add((description.Description.Trim(), Mib(local.CurrentUsage), Mib(nonLocal.CurrentUsage)));
            }
        }
        return usage;
    }

    private static void Sample(List<string> report, string step)
    {
        string gpu;
        try
        {
            var usage = Usage();
            gpu = usage.Count == 0 ? "no GPU memory"
                : string.Join("; ", usage.Select(item => $"{item.Name}: local {item.Local:0.0} MiB, non-local {item.NonLocal:0.0} MiB"));
        }
        catch (Exception error) { gpu = $"query failed: {error.Message}"; }
        using var process = Process.GetCurrentProcess();
        report.Add($"{DateTime.Now:HH:mm:ss} {step}");
        report.Add($"    {gpu}; private {Mib((ulong)process.PrivateMemorySize64):0} MiB, working set {Mib((ulong)process.WorkingSet64):0} MiB, " +
                   $".NET committed {Mib((ulong)GC.GetGCMemoryInfo(GCKind.Any).TotalCommittedBytes):0} MiB");
    }

    private static double Mib(ulong bytes) => bytes / 1048576.0;

    [DllImport("gdi32.dll")] private static extern IntPtr CreateRectRgn(int left, int top, int right, int bottom);
    [DllImport("user32.dll")] private static extern int SetWindowRgn(IntPtr hwnd, IntPtr region, bool redraw);
}

public sealed partial class VideoEditorWindowController
{
    /// <summary>The editor as <see cref="Show"/> opens it, but cloaked and without taking the focus, then closed.
    /// Returns weak references to its parts, to see what stays alive.</summary>
    internal static async Task<List<(string Name, WeakReference Part)>> OpenCloakedAndClose(string path, Action opened)
    {
        var controller = new VideoEditorWindowController();
        var source = await Task.Run(() => VideoSourceSnapshot.Prepare(path, false));
        controller.EditorDocument = new VideoEditorDocument(await PreparedVideoSource.Load(source, default));
        var window = controller.Window = controller.NewWindow("devtest", 1210, 2200);
        window.Content = controller.BuildInterface(null);
        window.ShowInTaskbar = window.ShowActivated = false;
        window.WindowStartupLocation = WindowStartupLocation.Manual;
        window.Closed += (_, _) => controller.TearDown();
        var handle = new System.Windows.Interop.WindowInteropHelper(window).EnsureHandle();
        window.MakeToolWindow();
        window.SetExStyle(Native.WS_EX_NOACTIVATE, true);
        int cloak = 1;
        if (Native.DwmSetWindowAttribute(handle, 13, ref cloak, sizeof(int)) != 0) throw new InvalidOperationException("Can't cloak.");
        var area = ScreenInfo.All[^1].PixelBounds;
        window.SetPixelBounds(new Int32Rect(area.X + 100, area.Y + 100, 1814, 3302));
        window.Show();
        await Task.Delay(3500);
        opened();
        List<(string, WeakReference)> parts = [("controller", new(controller)), ("window", new(window)), ("document", new(controller.EditorDocument)),
            ("playback", new(controller.Playback)), ("stage", new(controller.Stage)), ("timeline", new(controller.TimelineView)),
            ("inspector", new(controller.Inspector)), ("top bar", new(controller.TopBar))];
        window.Close();
        return parts;
    }
}
#endif
