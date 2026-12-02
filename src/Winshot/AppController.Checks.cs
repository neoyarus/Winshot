using System.Diagnostics;

namespace Winshot;

public sealed partial class AppController
{
    [SelfTestCheck("app.menu")]
    public static string CheckMenu(string outDir)
    {
        var items = new AppController().BuildStatusBarMenu();
        var lines = new List<string>();

        void Visit(IEnumerable<NativeMenuItem> menu, string indent)
        {
            foreach (var item in menu)
            {
                if (item.IsSeparator)
                {
                    lines.Add($"{indent}---");
                    continue;
                }
                lines.Add($"{indent}{item.Title}\t{item.Shortcut}\t{(item.IsEnabled ? "enabled" : "disabled")}" +
                          (item.IsChecked ? "\tchecked" : ""));
                if ((item.Submenu ?? item.SubmenuProvider?.Invoke()) is { } children)
                    Visit(children, indent + "  ");
            }
        }

        Visit(items, "");
        if (items.Count < CaptureMenuItemIDs.DefaultOrder.Length ||
            !items.Take(CaptureMenuItemIDs.DefaultOrder.Length).Select(item => item.Title)
                .SequenceEqual(CaptureMenuItemIDs.OrderedItems().Select(id => id.Title())))
            throw new InvalidOperationException("Tray capture commands are out of order.");

        File.WriteAllLines(Path.Combine(outDir, "app.menu.txt"), lines);
        return $"{items.Count} top-level menu entries";
    }

    [SelfTestCheck("app.capturepath")]
    public static string CheckCapturePath(string outDir)
    {
        var app = new AppController();
        app.PrewarmCapturePath();
        var screen = app._screens.FirstOrDefault() ?? throw new InvalidOperationException("No display found.");
        var original = OverlayWindowController.PooledController(screen);
        var capture = new CapturedScreen { Screen = screen, Image = BitmapUtil.Empty(64, 64, 96 * screen.Scale) };
        var dispatcher = Dispatcher.CurrentDispatcher;
        var pump = new DispatcherFrame();
        var elapsed = 0d;
        Exception? failure = null;
        app._captureStartedAt = Stopwatch.GetTimestamp();

        // The simulated pixel grab uses the same worker-to-dispatcher
        // transition and controller install as the first real screen, with the window kept hidden.
        _ = Task.Run(() =>
        {
            dispatcher.Invoke(() =>
            {
                try
                {
                    var installed = app.InstallOverlay(capture, CaptureMode.Area, null);
                    elapsed = Stopwatch.GetElapsedTime(app._captureStartedAt).TotalMilliseconds;
                    if (!ReferenceEquals(installed, original) || !ReferenceEquals(installed.ScreenshotImage, capture.Image) ||
                        installed.OverlayWindow.IsVisible)
                        throw new InvalidOperationException("Capture did not reuse the prewarmed overlay controller.");
                }
                catch (Exception ex) { failure = ex; }
                finally { pump.Continue = false; }
            }, DispatcherPriority.Input);
        });
        Dispatcher.PushFrame(pump);
        OverlayWindowController.RebuildOverlayPool([]);
        if (failure is not null) throw failure;

        string result = $"{elapsed:F2} ms from simulated hotkey to pooled overlay ready (synthetic pixels)";
        File.WriteAllText(Path.Combine(outDir, "app.capturepath.txt"), result);
        return result;
    }
}
