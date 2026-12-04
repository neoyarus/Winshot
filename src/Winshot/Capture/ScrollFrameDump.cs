namespace Winshot;

/// <summary>
/// Saves every scroll capture frame and what the stitcher made of it, for diagnosing a capture on someone else's PC.
/// Off unless the WINSHOT_SCROLL_FRAMES environment variable names a folder; each session gets its own subfolder
/// (000.png is the first frame, then one PNG per frame, and steps.txt with each frame's outcome).
/// </summary>
internal sealed class ScrollFrameDump
{
    private readonly string folder;
    private int count;

    private ScrollFrameDump(string folder) => this.folder = folder;

    public static ScrollFrameDump? StartIfRequested()
    {
        if (Environment.GetEnvironmentVariable("WINSHOT_SCROLL_FRAMES") is not { Length: > 0 } root) return null;
        try
        {
            string folder = Path.Combine(root, $"scroll-{DateTime.Now:yyyyMMdd-HHmmss}");
            Directory.CreateDirectory(folder);
            Log.Info($"Scroll capture frames go to {folder}");
            return new ScrollFrameDump(folder);
        }
        catch (Exception ex)
        {
            Log.Warn($"Could not create the scroll capture frame folder: {ex.Message}");
            return null;
        }
    }

    /// <summary>Saves the first frame (once) and the next one; returns the next frame's number.</summary>
    public int Save(BitmapSource first, BitmapSource frame)
    {
        if (count == 0) Write(first, 0);
        Write(frame, ++count);
        return count;
    }

    public void Outcome(int number, string outcome, bool forward, Rect? pointer)
    {
        try
        {
            File.AppendAllText(Path.Combine(folder, "steps.txt"),
                $"{number:000} {DateTime.Now:HH:mm:ss.fff} {outcome} forward={forward} pointer={pointer}{Environment.NewLine}");
        }
        catch (Exception ex) { Log.Warn($"Could not write the scroll capture steps: {ex.Message}"); }
    }

    private void Write(BitmapSource image, int number)
    {
        try
        {
            var encoder = new PngBitmapEncoder();
            encoder.Frames.Add(BitmapFrame.Create(image));
            using var stream = File.Create(Path.Combine(folder, $"{number:000}.png"));
            encoder.Save(stream);
        }
        catch (Exception ex) { Log.Warn($"Could not save scroll capture frame {number}: {ex.Message}"); }
    }
}
