using System.Collections.Specialized;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using Microsoft.Win32;

namespace Winshot;

public sealed partial class VideoEditorWindowController
{
    public VideoExportSettings ExportSettings { get; private set; } = VideoExportSettings.Load();
    public bool IsExporting { get; private set; }
    public MediaExportCoordinator.Job? ActiveExportJob { get; private set; }
    public string? SavedUrl { get; private set; }
    public ulong? SavedRevision { get; private set; }
    private Guid? activeExportToken;

    public void ShowExportPanel(FrameworkElement sender)
    {
        if (IsExporting) return;
        var panel = new VideoExportPanel(ExportSettings, this);
        panel.Measure(new Size(320, double.PositiveInfinity));
        PopoverHelper.Show(panel, panel.DesiredSize, new Rect(sender.RenderSize), sender, PopoverHelper.Edge.Bottom);
    }

    public void ExportSettingsChanged(VideoExportSettings settings)
    {
        if (ExportSettings == settings) return;
        var previous = ExportSettings;
        ExportSettings = settings;
        var remembered = settings.Format == previous.Format ? settings with { Format = VideoExportSettings.Load().Format } : settings;
        remembered.Save();
        SavedUrl = null;
    }

    public string ExportSummary(VideoExportSettings settings)
    {
        var project = EditorDocument.Project;
        List<string> parts = [];
        if (Exporter.OutputSize(project, settings) is { } size) parts.Add($"{size.Width:F0}×{size.Height:F0}");
        parts.Add(VideoTransportBar.Format(VideoRenderPlanner.OutputDuration(project)));
        if (Exporter.EstimatedBytes(project, settings) is { } estimate) parts.Add("~" + FormatBytes(estimate));
        return string.Join("  ·  ", parts);
    }

    public void SaveAction() { PopoverHelper.Dismiss(); SaveVideo(); }
    public void SaveAsAction() { PopoverHelper.Dismiss(); SaveVideoAs(); }

    private string ExportExtension => ExportSettings.Format == VideoExportFormat.Gif ? ".gif" : ".mp4";

    public void SaveVideo()
    {
        if (IsExporting) return;
        var directory = SaveDirectoryAccess.ResolveRecordingDirectoryIfAccessible();
        if (directory is null) { SaveVideoAs(); return; }
        var name = Path.GetFileNameWithoutExtension(EditorDocument.Source.OriginalURL);
        var destination = Path.Combine(directory, name + ExportExtension);
        for (int n = 2; File.Exists(destination) && !string.Equals(destination, SavedUrl, StringComparison.OrdinalIgnoreCase); n++)
            destination = Path.Combine(directory, $"{name} {n}{ExportExtension}");
        ExportTo(destination, overwrite: string.Equals(destination, SavedUrl, StringComparison.OrdinalIgnoreCase), temporary: false);
    }

    public void SaveVideoAs()
    {
        if (IsExporting || Window is null) return;
        var extension = ExportExtension;
        var dialog = new SaveFileDialog
        {
            FileName = Path.GetFileNameWithoutExtension(EditorDocument.Source.OriginalURL) + extension,
            DefaultExt = extension, Filter = extension == ".gif" ? "GIF|*.gif" : "MP4|*.mp4",
            InitialDirectory = SaveDirectoryAccess.RecordingDirectoryHint(), OverwritePrompt = true
        };
        if (dialog.ShowDialog(Window) == true) ExportTo(dialog.FileName, overwrite: true, temporary: false);
    }

    private void ExportTo(string destination, bool overwrite, bool temporary, Action<string>? completion = null)
    {
        var settings = ExportSettings;
        var revision = EditorDocument.Revision;
        var project = EditorDocument.Project;
        var source = EditorDocument.Source;
        VideoExportJob? render = null;
        VideoSourceSnapshot? lease = null;
        try
        {
            lease = source.Retain();
            if (settings.Format == VideoExportFormat.Gif) render = Exporter.GifJob(project, settings);
            else if (Exporter.NeedsRender(project, settings) || !Path.GetExtension(lease.MediaURL).Equals(".mp4", StringComparison.OrdinalIgnoreCase))
                render = Exporter.Mp4Job(project, settings);
            var status = settings.Format == VideoExportFormat.Gif ? L("Processing GIF…") :
                render is not null || temporary ? L("Exporting...") : L("Saving...");
            var input = lease;
            var prepared = render;
            StartExport(status, Path.GetFileName(destination), async (cancellation, progress) =>
            {
                await Task.Run(async () =>
                {
                    cancellation.Check();
                    using var save = new AtomicMediaSave(destination);
                    if (prepared is not null)
                    {
                        using var bridge = new StudioMediaCancellation(cancellation);
                        await prepared.Export(save.StagingURL, new StudioProgress(progress), bridge.Token).ConfigureAwait(false);
                    }
                    else save.CopySource(input.MediaURL, checkCancellation: cancellation.Check, progress: progress);
                    save.Commit(overwritingExisting: overwrite, beforePublish: cancellation.BeginPublication);
                    if (!temporary) input.DidSave(destination);
                });
            }, error =>
            {
                prepared?.Dispose();
                input.Dispose();
                if (error is not null)
                {
                    if (temporary) DiscardTemporary(destination);
                    if (error is not OperationCanceledException)
                        ReportExportFailure(temporary ? L("Export failed") : L("Save failed"), error);
                    return;
                }
                if (temporary) { completion?.Invoke(destination); return; }
                if (EditorDocument.Revision == revision && ExportSettings == settings)
                {
                    SavedUrl = destination;
                    SavedRevision = revision;
                }
                if (Window is not null) ShowStatus(LF("Saved to %@", Path.GetFileName(destination)));
            });
        }
        catch (Exception error)
        {
            render?.Dispose();
            lease?.Dispose();
            if (temporary) DiscardTemporary(destination);
            ReportExportFailure(temporary ? L("Export failed") : L("Save failed"), error);
        }
    }

    private void ReportExportFailure(string title, Exception error)
    {
        if (Window is { IsVisible: true }) ShowStatus($"{title}: {error.Message}", isError: true);
        else new Alert { MessageText = title, InformativeText = error.Message }.RunModal();
    }

    public void RevealAction()
    {
        PopoverHelper.Dismiss();
        if (SavedUrl is { } path) Shell.RevealInExplorer(path);
    }

    public void CopyAction()
    {
        PopoverHelper.Dismiss();
        if (IsExporting) return;
        if (CurrentSavedFile() is { } path) CopyMedia(path);
        else RenderTemporary(CopyMedia);
    }

    private string? CurrentSavedFile() => SavedRevision == EditorDocument.Revision && SavedUrl is { } path &&
        File.Exists(path) && Path.GetExtension(path).Equals(ExportExtension, StringComparison.OrdinalIgnoreCase) ? path : null;

    private void RenderTemporary(Action<string> completion)
    {
        var name = Path.GetFileNameWithoutExtension(EditorDocument.Source.OriginalURL);
        ExportTo(TmpScratchDirectory.MakeURL(name + ExportExtension), overwrite: false, temporary: true, completion);
    }

    private static void DiscardTemporary(string path)
    {
        try
        {
            if (File.Exists(path)) File.Delete(path);
            if (Path.GetDirectoryName(path) is { } directory && Directory.Exists(directory)) Directory.Delete(directory);
        }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
    }

    private async void CopyMedia(string path)
    {
        try
        {
            byte[]? bytes = await Task.Run(() =>
            {
                try { return new FileInfo(path).Length <= 150_000_000 ? File.ReadAllBytes(path) : null; }
                catch (IOException) when (File.Exists(path)) { return null; }
            });
            var files = new StringCollection { path };
            var data = new DataObject();
            data.SetFileDropList(files);
            if (bytes is not null)
                data.SetData(Path.GetExtension(path).Equals(".gif", StringComparison.OrdinalIgnoreCase) ? "image/gif" : "video/mp4",
                    new MemoryStream(bytes, writable: false));
            Clipboard.SetDataObject(data, copy: true);
            if (Window is not null) ShowStatus(L("Copied to clipboard!"));
        }
        catch (Exception error) { ReportExportFailure(L("Export failed"), error); }
    }

#if !OFFLINE
    public void UploadAction()
    {
        PopoverHelper.Dismiss();
        if (IsExporting) return;
        var provider = Defaults.String("uploadProvider") ?? "imgbb";
        if (provider == "gdrive" && !GoogleDriveUploader.Shared.IsSignedIn)
        {
            ShowStatus(L("Sign in to Google Drive in Settings"), isError: true);
            return;
        }
        if (provider == "s3" && !S3Uploader.Shared.IsConfigured)
        {
            ShowStatus(L("Configure S3 in Settings"), isError: true);
            return;
        }
        if (provider is not ("gdrive" or "s3"))
        {
            ShowStatus(L("Video upload requires Google Drive or S3"), isError: true);
            return;
        }

        var label = provider == "s3" ? "S3" : "Drive";
        void Progress(double value) => MainThread.Async(() =>
        {
            if (Window is not null && double.IsFinite(value))
                ShowStatus(LF("Uploading to %@... %d%%", label, (int)(Math.Clamp(value, 0, 1) * 100)), persist: true);
        });
        void Upload(string path, bool temporary)
        {
            void Finish(string? link, Exception? error) => MainThread.Async(() =>
            {
                if (temporary) DiscardTemporary(path);
                try
                {
                    if (error is not null || string.IsNullOrEmpty(link))
                    {
                        ReportExportFailure(L("Upload failed"), error ?? new IOException(L("Upload failed")));
                        return;
                    }
                    Clipboard.SetText(link);
                    if (Window is not null) ShowStatus(L("Uploaded! Link copied."));
                }
                catch (Exception failure) { ReportExportFailure(L("Upload failed"), failure); }
            });
            if (provider == "s3") S3Uploader.Shared.UploadVideo(path, Finish, Progress);
            else GoogleDriveUploader.Shared.UploadVideo(path, Finish, Progress);
        }
        if (CurrentSavedFile() is { } path) Upload(path, temporary: false);
        else RenderTemporary(path => Upload(path, temporary: true));
    }
#endif

    public void StartExport(string status, string title, Func<MediaExportCancellation, Action<double>, Task> operation,
        Action<Exception?> completion)
    {
        if (IsExporting) { completion(new OperationCanceledException()); return; }
        IsExporting = true;
        TopBar.ExportButton.IsEnabled = TopBar.CopyButton.IsEnabled = false;
        var token = Guid.NewGuid();
        activeExportToken = token;
        ShowStatus(status, persist: true);
        ActiveExportJob = MediaExportCoordinator.Shared.Start(title, status, (cancellation, report) =>
        {
            return operation(cancellation, value =>
            {
                if (!double.IsFinite(value)) return;
                report(value);
                var percent = (int)(Math.Clamp(value, 0, 1) * 100);
                MainThread.Async(() =>
                {
                    if (activeExportToken == token && ActiveExportJob?.IsCancelling != true && Window is not null)
                        ShowStatus($"{status} {percent}%", persist: true);
                });
            });
        }, error => MainThread.Sync(() =>
        {
            IsExporting = false;
            ActiveExportJob = null;
            activeExportToken = null;
            TopBar.ExportButton.IsEnabled = TopBar.CopyButton.IsEnabled = true;
            if (error is OperationCanceledException && Window is not null) ShowStatus(L("Cancelled"));
            completion(error);
        }));
        MediaExportProgressController.Show(ActiveExportJob);
    }

    private sealed class StudioProgress(Action<double> report) : IProgress<double>
    {
        public void Report(double value) => report(value);
    }

    private sealed class StudioMediaCancellation : IDisposable
    {
        private readonly CancellationTokenSource source = new();
        private readonly Timer timer;

        public StudioMediaCancellation(MediaExportCancellation cancellation)
        {
            timer = new Timer(_ => { if (cancellation.IsCancelled) source.Cancel(); }, null, TimeSpan.Zero, TimeSpan.FromMilliseconds(30));
        }

        public CancellationToken Token => source.Token;

        public void Dispose()
        {
            using var done = new ManualResetEvent(false);
            if (timer.Dispose(done)) done.WaitOne();
            source.Dispose();
        }
    }
}

public sealed class VideoExportPanel : Border
{
    private readonly VideoEditorWindowController controller;
    private VideoExportSettings settings;
    private readonly TextBlock summary = VideoEditorStyle.Label("", 11.5, color: VideoEditorStyle.TextSecondary);
    private readonly InspectorSegmentRow quality;
    private readonly InspectorSegmentRow fps;

    public VideoExportPanel(VideoExportSettings settings, VideoEditorWindowController controller)
    {
        this.settings = settings;
        this.controller = controller;
        Width = 320;
        Padding = new Thickness(16);
        Background = VideoEditorStyle.Panel.ToBrush();

        var format = new InspectorSegmentRow(L("Format"), ["MP4", "GIF"], settings.Format == VideoExportFormat.Gif ? 1 : 0, i =>
        {
            this.settings.Format = i == 1 ? VideoExportFormat.Gif : VideoExportFormat.Mp4;
            Changed();
        });

        var resolutions = Resolutions(controller.Exporter.NativeCanvasSize(controller.EditorDocument.Project));
        var selected = resolutions.Count == 0 ? -1 : Enumerable.Range(0, resolutions.Count).MinBy(i => Math.Abs(resolutions[i].Scale - settings.Scale));
        var popup = VideoEditorStyle.PopUpButton(resolutions.Select(value => value.Label).ToArray(), selected);
        popup.SelectionChanged += (_, _) =>
        {
            if (popup.SelectedIndex < 0) return;
            this.settings.Scale = resolutions[popup.SelectedIndex].Scale;
            Changed();
        };
        var resolution = VideoEditorStyle.Stack(Orientation.Vertical, 6, VideoEditorStyle.Label(L("Resolution")), popup);
        VideoQuality[] qualities = [VideoQuality.High, VideoQuality.Medium, VideoQuality.Low];
        quality = new InspectorSegmentRow(L("Quality"), [L("High"), L("Medium"), L("Low")], Math.Max(0, Array.IndexOf(qualities, settings.Quality)),
            i => { this.settings.Quality = qualities[i]; Changed(); });
        int[] rates = [10, 15, 20, 25, 30];
        var rateIndex = Array.IndexOf(rates, settings.GifFPS);
        fps = new InspectorSegmentRow(L("Frame rate"), rates.Select(rate => rate.ToString()).ToArray(), rateIndex < 0 ? 1 : rateIndex,
            i => { this.settings.GifFPS = rates[i]; Changed(); });
        var primary = ButtonRow(
            new VideoPillButton(L("Copy"), "doc.on.doc", controller.CopyAction),
            new VideoPillButton(L("Save As…"), action: controller.SaveAsAction),
            new VideoPillButton(L("Save"), "square.and.arrow.down", controller.SaveAction).Primary());
        List<VideoPillButton> secondary = [];
#if !OFFLINE
        secondary.Add(new VideoPillButton(L("Upload"), "icloud.and.arrow.up", controller.UploadAction));
#endif
        if (controller.SavedUrl is not null)
            secondary.Add(new VideoPillButton(L("Show in Finder"), "folder", controller.RevealAction));
        var stack = VideoEditorStyle.Stack(Orientation.Vertical, 12, VideoEditorStyle.Label(L("Export"), 14, 600),
            format, resolution, quality, fps, summary, primary);
        if (secondary.Count > 0)
        {
            var row = ButtonRow(secondary.ToArray());
            row.Margin = new Thickness(0, 12, 0, 0);
            stack.Children.Add(row);
        }
        Child = stack;
        UpdateVisibility();
    }

    private static Grid ButtonRow(params VideoPillButton[] buttons)
    {
        var row = new Grid();
        for (int i = 0; i < buttons.Length; i++)
        {
            if (i > 0) row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(8) });
            row.ColumnDefinitions.Add(new ColumnDefinition());
            Grid.SetColumn(buttons[i], i * 2);
            row.Children.Add(buttons[i]);
        }
        return row;
    }

    private static List<(double Scale, string Label)> Resolutions(Size? size)
    {
        if (size is not { } native) return [];
        var longest = Math.Max(native.Width, native.Height);
        List<double> scales = [1];
        foreach (double target in new[] { 3840, 2560, 1920, 1280, 960, 640 })
            if (target < longest * .98) scales.Add(target / longest);
        return scales.Select(scale =>
        {
            var w = Math.Round(native.Width * scale / 2, MidpointRounding.AwayFromZero) * 2;
            var h = Math.Round(native.Height * scale / 2, MidpointRounding.AwayFromZero) * 2;
            var label = $"{w:F0} × {h:F0}" + (scale >= .999 ? $"  ({L("Original")})" : "");
            return (scale, label);
        }).ToList();
    }

    private void Changed()
    {
        controller.ExportSettingsChanged(settings);
        UpdateVisibility();
    }

    private void UpdateVisibility()
    {
        var gif = settings.Format == VideoExportFormat.Gif;
        quality.Visibility = gif ? Visibility.Collapsed : Visibility.Visible;
        fps.Visibility = gif ? Visibility.Visible : Visibility.Collapsed;
        summary.Text = controller.ExportSummary(settings);
    }
}

/// <summary>Animated viewer for GIF input, backed by the same source lease as Studio.</summary>
public sealed class GIFPreviewController
{
    private readonly PreparedVideoSource prepared;
    private readonly IReadOnlyList<GifFrame> frames;
    private readonly Image image = new() { Stretch = Stretch.Uniform };
    private readonly DispatcherTimer timer = new(DispatcherPriority.Render);
    private readonly Size canvasSize;
    private BitmapSource? previous;
    private Rect previousRect;
    private int previousDisposal;
    private int frameIndex;
    private int completedLoops;
    private readonly int loopCount;

    private sealed record GifFrame(BitmapSource Image, Rect Rect, int Delay, int Disposal);

    private GIFPreviewController(PreparedVideoSource prepared, IReadOnlyList<GifFrame> frames, Size canvasSize, int loopCount)
    {
        this.prepared = prepared;
        this.frames = frames;
        this.canvasSize = canvasSize;
        this.loopCount = loopCount;
        timer.Tick += (_, _) => DisplayNextFrame();
    }

    public static async void Show(PreparedVideoSource prepared)
    {
        try
        {
            var (frames, size, loops) = await Task.Run(() => ReadAnimation(prepared.Snapshot.MediaURL));
            new GIFPreviewController(prepared, frames, size, loops).ShowWindow();
        }
        catch (Exception error)
        {
            prepared.Snapshot.Dispose();
            new Alert { MessageText = L("Could not open the video"), InformativeText = error.Message }.RunModal();
        }
    }

    private static (GifFrame[] Frames, Size Size, int Loops) ReadAnimation(string path)
    {
        using var stream = File.OpenRead(path);
        var decoder = new GifBitmapDecoder(stream, BitmapCreateOptions.PreservePixelFormat, BitmapCacheOption.OnLoad);
        var frames = decoder.Frames.Select(frame =>
        {
            var metadata = frame.Metadata as BitmapMetadata;
            var rect = new Rect(Query(metadata, "/imgdesc/Left", 0), Query(metadata, "/imgdesc/Top", 0),
                Query(metadata, "/imgdesc/Width", frame.PixelWidth), Query(metadata, "/imgdesc/Height", frame.PixelHeight));
            int delay = Math.Max(20, Query(metadata, "/grctlext/Delay", 10) * 10);
            int disposal = Query(metadata, "/grctlext/Disposal", 0);
            if (!frame.IsFrozen) frame.Freeze();
            return new GifFrame(frame, rect, delay, disposal);
        }).ToArray();
        var global = decoder.Metadata as BitmapMetadata;
        int width = Query(global, "/logscrdesc/Width", (int)frames.Max(frame => frame.Rect.Right));
        int height = Query(global, "/logscrdesc/Height", (int)frames.Max(frame => frame.Rect.Bottom));
        byte[]? loopData = ReadQuery(global, "/appext/data") as byte[];
        int loops = loopData is [_, 1, _, _, ..] ? loopData[2] | loopData[3] << 8 : 1;
        return (frames, new Size(Math.Max(1, width), Math.Max(1, height)), loops);
    }

    private void ShowWindow()
    {
        var scale = Math.Min(1, Math.Min(900 / canvasSize.Width, 700 / canvasSize.Height));
        var window = new Window
        {
            Title = Path.GetFileName(prepared.Snapshot.OriginalURL),
            Width = Math.Max(360, canvasSize.Width * scale), Height = Math.Max(240, canvasSize.Height * scale),
            Content = image, Background = VideoEditorStyle.Window.ToBrush(), WindowStartupLocation = WindowStartupLocation.CenterScreen
        };
        window.SourceInitialized += (_, _) => window.SetDarkTitleBar(true);
        window.Closed += (_, _) => { timer.Stop(); prepared.Snapshot.Dispose(); };
        DisplayNextFrame();
        window.Show();
    }

    private void DisplayNextFrame()
    {
        var frame = frames[frameIndex];
        var prior = previousDisposal == 3 ? previous : image.Source as BitmapSource;
        Geometry? keep = previousDisposal != 2 || prior is null ? null : new CombinedGeometry(GeometryCombineMode.Exclude,
            new RectangleGeometry(new Rect(canvasSize)), new RectangleGeometry(previousRect));
        previous = frame.Disposal != 3 ? null : keep is null ? prior : Composite(prior, keep, null, Rect.Empty);
        image.Source = Composite(prior, keep, frame.Image, frame.Rect);
        previousRect = frame.Rect;
        previousDisposal = frame.Disposal;
        if (++frameIndex == frames.Count)
        {
            frameIndex = 0;
            if (++completedLoops == loopCount || frames.Count == 1) { timer.Stop(); return; }
            previousDisposal = 2;
            previousRect = new Rect(canvasSize);
        }
        timer.Interval = TimeSpan.FromMilliseconds(frame.Delay);
        timer.Start();
    }

    private BitmapSource Composite(BitmapSource? previousFrame, Geometry? keep, BitmapSource? frame, Rect rect)
    {
        var layer = new DrawingVisual();
        using (var drawing = layer.RenderOpen())
        {
            if (previousFrame is not null)
            {
                if (keep is not null) drawing.PushClip(keep);
                drawing.DrawImage(previousFrame, new Rect(canvasSize));
                if (keep is not null) drawing.Pop();
            }
            if (frame is not null) drawing.DrawImage(frame, rect);
        }
        var bitmap = new RenderTargetBitmap((int)canvasSize.Width, (int)canvasSize.Height, 96, 96, PixelFormats.Pbgra32);
        bitmap.Render(layer);
        bitmap.Freeze();
        return bitmap;
    }

    private static object? ReadQuery(BitmapMetadata? metadata, string path)
    {
        try { return metadata?.GetQuery(path); }
        catch (Exception error) when (error is NotSupportedException or ArgumentException) { return null; }
    }

    private static int Query(BitmapMetadata? metadata, string path, int fallback) => ReadQuery(metadata, path) switch
    {
        byte value => value, ushort value => value, int value => value, _ => fallback
    };
}
