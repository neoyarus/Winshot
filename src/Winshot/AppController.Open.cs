using Microsoft.Win32;
using SkiaSharp;
using System.Runtime.InteropServices;

namespace Winshot;

public sealed partial class AppController
{
    private const string ImageFilter = "*.png;*.jpg;*.jpeg;*.tiff;*.tif;*.bmp;*.gif;*.heic;*.heif;*.webp;*.icns;*.ico;*.jxr;*.wdp";
    private const string VideoFilter = "*.mp4;*.mov;*.m4v;*.avi;*.wmv;*.mkv;*.webm;*.mpeg;*.mpg;*.gif";
    private static readonly HashSet<string> ImageExtensions = Extensions(ImageFilter);
    private static readonly HashSet<string> VideoExtensions = Extensions(VideoFilter);

    private static HashSet<string> Extensions(string filter) =>
        new(filter.Split(';').Select(part => part[1..]), StringComparer.OrdinalIgnoreCase);

    internal static string PrepareForwardedArgument(string argument)
    {
        if (argument.StartsWith("--", StringComparison.Ordinal) || string.IsNullOrWhiteSpace(argument)) return argument;
        if (!Path.IsPathRooted(argument) && Uri.TryCreate(argument, UriKind.Absolute, out _)) return argument;
        try { return Path.GetFullPath(argument); }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException)
        {
            return argument;
        }
    }

    internal static (string? Action, string? Argument) ParseURLSchemeAction(string raw)
    {
        if (!Uri.TryCreate(raw, UriKind.Absolute, out var url) ||
            !url.Scheme.Equals("winshot", StringComparison.OrdinalIgnoreCase) || url.Host.Length == 0)
            return (null, null);

        string? key = url.Host switch
        {
            "ocr-translate" => "target",
            "open" => "file",
            "edit" => "id",
            _ => null,
        };
        if (key is null) return (url.Host, null);

        foreach (string item in url.Query.TrimStart('?').Split('&'))
        {
            int equals = item.IndexOf('=');
            if (equals < 0 || Uri.UnescapeDataString(item[..equals]) != key) continue;
            string argument = Uri.UnescapeDataString(item[(equals + 1)..]);
            if (key == "target") argument = argument.Trim();
            return (url.Host, argument.Length != 0 ? argument : null);
        }
        return (url.Host, null);
    }

    private async void HandleOpenArguments(string[] args)
    {
        foreach (var arg in args)
        {
            try
            {
                if (arg.Equals("--reopen", StringComparison.Ordinal))
                {
                    if (Defaults.Bool("hideMenuBarIcon"))
                    {
                        Defaults.Set("hideMenuBarIcon", false);
                        SetMenuBarIconVisible(true);
                    }
                    OpenSettings();
                    continue;
                }
                if (arg.StartsWith("winshot:", StringComparison.OrdinalIgnoreCase))
                {
                    if (Defaults.Bool("urlSchemeEnabled", true)) await HandleURLSchemeAction(arg);
                    continue;
                }

                string path = arg;
                if (arg.StartsWith("file:", StringComparison.OrdinalIgnoreCase) &&
                    Uri.TryCreate(arg, UriKind.Absolute, out var file) && file.IsFile)
                    path = file.LocalPath;

                if (MacshotProjectFile.IsProjectURL(path)) await OpenProjectFile(path);
                else if (ImageExtensions.Contains(Path.GetExtension(path))) await OpenImageFile(path);
                else if (VideoExtensions.Contains(Path.GetExtension(path))) OpenVideoFile(path);
            }
            catch (Exception ex) { ShowProjectOpenFailure(arg, ex); }
        }
    }

    private async Task HandleURLSchemeAction(string url)
    {
        var (action, argument) = ParseURLSchemeAction(url);
        switch (action)
        {
            case "capture": CaptureScreen(); break;
            case "capture-fullscreen": CaptureFullScreen(); break;
            case "capture-last": CaptureLastArea(); break;
            case "quick-capture": QuickCapture(); break;
            case "ocr": CaptureOCR(); break;
            case "ocr-translate": StartCapture(CaptureMode.Translate, argument); break;
            case "record": RecordArea(); break;
            case "record-fullscreen": RecordFullScreen(); break;
            case "scroll-capture": ScrollCapture(); break;
            case "history": ShowHistoryOverlay(); break;
            case "settings": OpenSettings(); break;
            case "stop-recording": StopRecording(); break;
            case "open" when argument is not null:
                if (MacshotProjectFile.IsProjectURL(argument)) await OpenProjectFile(argument);
                else await OpenImageFile(argument);
                break;
            case "edit" when argument is not null: OpenHistoryEntryInEditor(argument); break;
        }
    }

    private async void OpenImageFromMenu()
    {
        var panel = new OpenFileDialog
        {
            Title = L("Choose an image or macshot project to open in the editor"),
            Multiselect = true,
            Filter = $"{L("Open Image...")}|*.{MacshotProjectFile.FileExtension};{ImageFilter}",
        };
        if (panel.ShowDialog() != true) return;
        foreach (string path in panel.FileNames)
        {
            if (MacshotProjectFile.IsProjectURL(path)) await OpenProjectFile(path);
            else await OpenImageFile(path);
        }
    }

    private void OpenVideoFromMenu()
    {
        var panel = new OpenFileDialog
        {
            Title = L("Choose a video to open in macshot editor"),
            Multiselect = true,
            Filter = $"{L("Open Video...")}|{VideoFilter}",
        };
        if (panel.ShowDialog() != true) return;
        foreach (string path in panel.FileNames) OpenVideoFile(path);
    }

    private void OpenVideoFile(string path)
    {
        try { VideoEditorWindowController.Open(path, deleteOnClose: false); }
        catch (Exception ex) { ShowProjectOpenFailure(path, ex); }
    }

    private async Task OpenProjectFile(string path)
    {
        try
        {
            path = Path.GetFullPath(path);
            if (DetachedEditorWindowController.FocusEditor(path)) return;
            var decoded = await Task.Run(() => MacshotProjectFile.Decode(path));
            if (DetachedEditorWindowController.FocusEditor(path)) return;

            switch (MacshotProjectFile.ContentsOf(decoded))
            {
                case MacshotProjectFile.Contents.Editable(var rawImage, var annotations, var editState):
                    DetachedEditorWindowController.Open(rawImage, annotations: annotations, editState: editState, projectURL: path);
                    AppNative.SHAddToRecentDocs(3, path); // SHARD_PATHW
                    break;
                case MacshotProjectFile.Contents.Flattened(var image):
                    DetachedEditorWindowController.Open(image, disableBeautify: true);
                    ShowFailureToast(L("Some annotations in this project could not be restored, so it opened flattened. The original file is unchanged."));
                    break;
            }
        }
        catch (Exception ex) { ShowProjectOpenFailure(path, ex); }
    }

    private static void ShowProjectOpenFailure(string path, Exception error) =>
        Alert.Show(LF("Could not open “%@”", Path.GetFileName(path)), error.Message);

    private async Task OpenImageFile(string path)
    {
        try
        {
            var image = await Task.Run(() => LoadImageFile(path));
            DetachedEditorWindowController.Open(image);
        }
        catch (Exception ex) { ShowProjectOpenFailure(path, ex); }
    }

    private static BitmapSource LoadImageFile(string path)
    {
        try { return BitmapUtil.Load(path); }
        catch (NotSupportedException) when (Path.GetExtension(path).Equals(".webp", StringComparison.OrdinalIgnoreCase))
        {
            using var bitmap = SKBitmap.Decode(path) ?? throw new InvalidDataException();
            using var image = SKImage.FromBitmap(bitmap);
            using var png = image.Encode(SKEncodedImageFormat.Png, 100);
            return BitmapUtil.LoadFromBytes(png.ToArray());
        }
    }

    private void OpenImageFromClipboard()
    {
        try
        {
            if (Clipboard.GetDataObject() is { } item)
            {
                var formats = new[] { ImageEncoder.PngClipboardFormat, ImageEncoder.DibV5ClipboardFormat,
                    DataFormats.Bitmap, "TIFF", "JPEG", "JFIF", "HEIC", "HEIF", "GIF", "WebP", "AVIF", DataFormats.FileDrop };
                foreach (var format in formats)
                {
                    if (item.GetData(format, autoConvert: false) is not { } value) continue;
                    var imageData = new DataObject();
                    imageData.SetData(format, value, autoConvert: false);
                    if (ClipboardPinService.Image(imageData) is not ClipboardPinResult.Image(var image)) continue;
                    DetachedEditorWindowController.Open(image);
                    return;
                }
            }
            if (Clipboard.GetImage() is { PixelWidth: > 0, PixelHeight: > 0 } bitmap)
            {
                bitmap.Freeze();
                DetachedEditorWindowController.Open(bitmap);
                return;
            }
        }
        catch (ExternalException ex) { Log.Error("Reading clipboard image failed", ex); }
        Alert.Show(L("No Image on Clipboard"), L("Copy an image to the clipboard first, then try again."), Alert.Style.Informational);
    }

    private async void PinFromClipboard()
    {
        try
        {
            if (await ClipboardPinService.FromClipboard() is ClipboardPinResult.Image(var image))
            {
                ShowPin(image);
                return;
            }
        }
        catch (ExternalException ex) { Log.Error("Reading clipboard content failed", ex); }
        Alert.Show(L("No Image or Text on Clipboard"), L("Copy an image or text to the clipboard first, then try again."), Alert.Style.Informational);
    }

    private void ShowRecordingsInFinder()
    {
        try { Shell.Open(AppPaths.Ensure(RecordingSessionStore.RootURL)); }
        catch (Exception ex) { ShowFailureToast(ex.Message); }
    }
}

internal static partial class AppNative
{
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    internal static extern void SHAddToRecentDocs(uint flags, string path);
}
