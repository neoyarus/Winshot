namespace Winshot;

/// <summary>Orchestrates display captures using frozen physical-pixel images from ScreenGrabber.</summary>
public static class ScreenCaptureManager
{
    public sealed record ImmediateCaptureContext(IReadOnlyList<ScreenInfo> Screens, bool ShowsCursor);

    public static ImmediateCaptureContext MakeImmediateCaptureContext() =>
        new(ScreenInfo.All, Defaults.Bool("captureCursor"));

    public static void Prewarm()
    {
        _ = Task.Run(() =>
        {
            var screen = ScreenInfo.All.FirstOrDefault();
            if (screen is null) return;
            var bounds = screen.PixelBounds;
            _ = ScreenGrabber.CaptureGlobalPixels(new Int32Rect(bounds.X, bounds.Y, 1, 1), screen.Scale);
        }).ContinueWith(task => Log.Error("Capture prewarm failed", task.Exception),
            CancellationToken.None, TaskContinuationOptions.OnlyOnFaulted, TaskScheduler.Default);
    }

    public static List<CapturedScreen> CaptureAllScreensImmediately(
        ImmediateCaptureContext? context = null, Action<string>? timing = null,
        ScreenInfo? priorityScreen = null, Action<CapturedScreen>? onCapture = null,
        CancellationToken cancellationToken = default)
    {
        context ??= MakeImmediateCaptureContext();
        var pointer = ScreenInfo.CursorGlobalPixel;
        priorityScreen ??= context.Screens.FirstOrDefault(screen => screen.ContainsGlobalPixel(pointer));
        var order = context.Screens.OrderByDescending(screen => screen.Equals(priorityScreen));
        var captures = new List<CapturedScreen>(context.Screens.Count);
        foreach (var screen in order)
        {
            if (cancellationToken.IsCancellationRequested) break;
            timing?.Invoke($"Capture begin: {screen}");
            var capture = ScreenGrabber.CaptureScreen(screen, context.ShowsCursor);
            timing?.Invoke($"Capture end: {screen}");
            if (capture is null) continue;
            captures.Add(capture);
            onCapture?.Invoke(capture);
        }
        return captures;
    }

    public static async Task CaptureAllScreens(
        IReadOnlyList<IntPtr>? excludingWindowNumbers, Action<string>? timing,
        Action<List<CapturedScreen>> completion)
    {
        var context = MakeImmediateCaptureContext();
        // The owning area applies WDA_EXCLUDEFROMCAPTURE to any window omitted from BitBlt.
        var captures = await Task.Run(() => CaptureAllScreensImmediately(context, timing));
        completion(captures);
    }

    public static Task<BitmapSource?> CaptureWindow(IntPtr windowID, ScreenInfo screen) =>
        Task.Run(() => ScreenGrabber.CaptureWindow(windowID));

    public static BitmapSource MakeDisplayPreviewImage(BitmapSource image, int maxPixelDimension = 1400)
    {
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(maxPixelDimension);
        int dimension = Math.Max(image.PixelWidth, image.PixelHeight);
        if (dimension <= maxPixelDimension) return image;
        double scale = (double)maxPixelDimension / dimension;
        return BitmapUtil.Resize(image, (int)(image.PixelWidth * scale), (int)(image.PixelHeight * scale));
    }
}
