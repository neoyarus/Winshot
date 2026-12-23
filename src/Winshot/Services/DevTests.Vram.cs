#if DEVTOOLS
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Windows.Interop;
using Vortice.DXGI;

namespace Winshot;

/// <summary>
/// <c>--devtest vram &lt;outDir&gt; [overlay [captures] [off]|models]</c>: Winshot's own GPU memory at each step, as DXGI reports
/// it for this process (the per-process usage Task Manager shows).
/// <list type="bullet">
/// <item><c>overlay</c>: the overlay pool idle as after launch, then captures of new synthetic screenshots on every
/// display, each shown and dismissed as a real capture is, with the GPU memory after each dismissal and the time
/// to show. Shown overlays are cloaked: DWM doesn't draw them and hit-testing skips them (checked first with a tiny
/// window; if that window could be hit, the overlays also get an empty window region), so nothing appears on screen
/// and no click reaches them. Nothing reads the screen.</item>
/// <item><c>models</c>: the face and text models prepared as the censor tool does, then each model run once on a
/// 4K image, then the wait for the idle unload, then a run after it.</item>
/// </list>
/// </summary>
internal static class VramDevTest
{
    private const int DWMWA_CLOAK = 13;

    public static async void Run(string outDir, List<string> report, string[] extra, Action finish)
    {
        try
        {
            if (extra.FirstOrDefault() == "models") await ModelsAsync(report);
            else
            {
                // "off": as 1.0.12, which let hidden overlays keep their GPU memory.
                VideoMemoryTrim.Enabled = !extra.Contains("off");
                report.Add($"releasing hidden overlays' GPU memory: {VideoMemoryTrim.Enabled}");
                await OverlayAsync(report, extra.Length > 1 && int.TryParse(extra[1], out int captures) ? captures : 10);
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

    private static async Task OverlayAsync(List<string> report, int captures)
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
            await Task.Delay(2500);
            Sample(report, $"  dismissed (collection {VideoMemoryTrim.LastCollection.Total.TotalMilliseconds:0.0} ms, paused {VideoMemoryTrim.LastCollection.Paused.TotalMilliseconds:0.0} ms; managed heap {GC.GetTotalMemory(false) / 1048576.0:0} MiB)");
        }

        var watch = Stopwatch.StartNew();
        await VideoMemoryTrim.FlushAsync(screens);
        report.Add($"one more flush took {watch.Elapsed.TotalMilliseconds:0.0} ms");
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
        await rendered.Task;
        CompositionTarget.Rendering -= onRendering;
        await Task.Run(() => Native.DwmFlush());
        return (sync, watch.Elapsed.TotalMilliseconds);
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
        var pixels = new byte[width * height * 4];
        for (int y = 0, i = 0; y < height; y++)
        for (int x = 0; x < width; x++, i += 4)
        {
            pixels[i] = (byte)(x * 255 / width);
            pixels[i + 1] = (byte)(y * 255 / height);
            pixels[i + 2] = (byte)((x ^ y) & 0xFF);
        }
        var image = BitmapSource.Create(width, height, 96 * screen.Scale, 96 * screen.Scale, PixelFormats.Bgr32, null, pixels, width * 4);
        image.Freeze();
        return image;
    }

    // MARK: - Models

    private static async Task ModelsAsync(List<string> report)
    {
        report.Add($"pid {Environment.ProcessId}");
        var gpu = InferenceDevices.Gpus().FirstOrDefault();
        if (gpu == null) { report.Add("no GPU"); return; }
        InferenceDevices.Use(gpu);
        report.Add($"models on {gpu.Name}; unloaded after {InferenceDevices.GpuIdleRelease.TotalSeconds:0} s unused");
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

        var idle = Stopwatch.StartNew();
        while (idle.Elapsed < InferenceDevices.GpuIdleRelease + TimeSpan.FromSeconds(30) && LocalMib() > 100)
            await Task.Delay(2000);
        Sample(report, $"{idle.Elapsed.TotalSeconds:0} s after the last use");

        await Step("face search after the unload", () => FaceDetection.DetectFacesAsync(image));
        await InferenceDevices.ReleaseGpuModelsAsync();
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
        report.Add($"    {gpu}; private {Mib((ulong)process.PrivateMemorySize64):0} MiB");
    }

    private static double Mib(ulong bytes) => bytes / 1048576.0;

    [DllImport("gdi32.dll")] private static extern IntPtr CreateRectRgn(int left, int top, int right, int bottom);
    [DllImport("user32.dll")] private static extern int SetWindowRgn(IntPtr hwnd, IntPtr region, bool redraw);
}
#endif
