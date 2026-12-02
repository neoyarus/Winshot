using Microsoft.Win32;
using System.ComponentModel;
using System.Runtime.InteropServices;

namespace Winshot;

public static class ImageSaveService
{
    public const string CopyPathAfterSaveKey = "copyPathAfterSave";
    public static bool CopyPathAfterSave
    {
        get => Defaults.Bool(CopyPathAfterSaveKey);
        set => Defaults.Set(CopyPathAfterSaveKey, value);
    }
    public static Action<string>? OnFailure { get; set; }

    public static void ReportFailure(string message)
    {
        if (OnFailure is not { } failure) { Log.Warn(message); return; }
        if (Application.Current is not null) MainThread.Async(() => failure(message));
        else failure(message);
    }

    public static void Save(BitmapSource image, SaveActionPreference? action = null,
        string? windowTitle = null, string? appName = null, bool? panelLevel = null, Window? sheetWindow = null,
        bool activateApp = true, bool? copyPathToClipboard = null, Action<bool>? completion = null)
    {
        if ((action ?? SaveActionPreference.Current) == SaveActionPreference.AskWhereToSave)
            ShowSavePanel(image, windowTitle: windowTitle, appName: appName, panelLevel: panelLevel, sheetWindow: sheetWindow,
                activateApp: activateApp, copyPathToClipboard: copyPathToClipboard, completion: completion);
        else
            SaveToConfiguredFolder(image, windowTitle, appName, panelLevel, sheetWindow, activateApp, copyPathToClipboard, completion);
    }

    public static void SaveToConfiguredFolder(BitmapSource image, string? windowTitle = null, string? appName = null,
        bool? panelLevel = null, Window? sheetWindow = null, bool activateApp = true,
        bool? copyPathToClipboard = null, Action<bool>? completion = null)
    {
        var prepared = Prepare(image, completion);
        if (prepared is null) return;
        string filename = DefaultRelativePath(windowTitle, appName, prepared.Format);
        string? directory = SaveDirectoryAccess.ResolveIfAccessible();
        if (directory is null)
        {
            var dialog = new OpenFolderDialog { Title = L("Choose a folder"), InitialDirectory = SaveDirectoryAccess.DirectoryHint() };
            if (!ShowDialog(dialog, sheetWindow, panelLevel, activateApp)) { completion?.Invoke(false); return; }
            directory = dialog.FolderName;
            SaveDirectoryAccess.Save(directory);
        }
        WritePreparedImage(prepared, Path.Combine(directory, filename), true, directory, copyPathToClipboard, completion);
    }

    public static void ShowSavePanel(BitmapSource image, string? suggestedFilename = null, string? windowTitle = null,
        string? appName = null, bool? panelLevel = null, Window? sheetWindow = null, bool activateApp = true,
        bool? copyPathToClipboard = null, Action<bool>? completion = null)
    {
        var prepared = Prepare(image, completion);
        if (prepared is null) return;
        // Test optional encoders on the worker so the dialog can confirm the actual filename.
        if (prepared.Format is ImageEncoder.Format.Heic or ImageEncoder.Format.Avif)
            _ = PresentOptionalFormat();
        else
            Present(prepared, prepared.Format);

        async Task PresentOptionalFormat()
        {
            bool available = await Task.Run(() => ImageEncoder.IsFormatAvailable(prepared.Format));
            var format = available ? prepared.Format : ImageEncoder.Format.Png;
            Present(prepared, format);
        }

        void Present(ImageEncoder.PreparedImage snapshot, ImageEncoder.Format format)
        {
            string filename = suggestedFilename ?? Path.GetFileName(DefaultRelativePath(windowTitle, appName, format));
            if (format != snapshot.Format) filename = Path.ChangeExtension(filename, format.FileExtension);
            var dialog = new SaveFileDialog
            {
                DefaultExt = "." + format.FileExtension,
                Filter = $"{format.DisplayName}|*.{format.FileExtension}",
                FileName = filename,
                InitialDirectory = SaveDirectoryAccess.DirectoryHint(),
                AddExtension = true,
                OverwritePrompt = true
            };
            if (!ShowDialog(dialog, sheetWindow, panelLevel, activateApp)) { completion?.Invoke(false); return; }
            WritePreparedImage(snapshot, dialog.FileName, false, copyPathToClipboard: copyPathToClipboard, completion: completion,
                dialogFormat: format);
        }
    }

    public static string DefaultRelativePath(string? windowTitle = null, string? appName = null,
        ImageEncoder.Format? format = null) =>
        Path.Combine(FilenameFormatter.FormatRelativePath(
            Defaults.String(FilenameFormatter.UserDefaultsKey, FilenameFormatter.DefaultTemplate),
            Defaults.String(FilenameFormatter.NoAppUserDefaultsKey), windowTitle, appName).ToArray()) +
        "." + (format ?? ImageEncoder.CurrentFormat).FileExtension;

    public static string DefaultRecordingRelativePath(string? windowTitle = null, string? appName = null, string fileExtension = "mp4") =>
        Path.Combine(FilenameFormatter.FormatRelativePath(
            Defaults.String(FilenameFormatter.RecordingUserDefaultsKey, FilenameFormatter.DefaultRecordingTemplate),
            Defaults.String(FilenameFormatter.RecordingNoAppUserDefaultsKey), windowTitle, appName,
            fallback: FilenameFormatter.DefaultRecordingTemplate).ToArray()) + "." + fileExtension.TrimStart('.');

    public static string RecordingDirectory() =>
        SaveDirectoryAccess.ResolveRecordingDirectoryIfAccessible() ?? SaveDirectoryAccess.ResolveIfAccessible() ?? AppPaths.RecordingsDirectory;

    private static bool ShowDialog(CommonDialog dialog, Window? owner, bool? panelLevel, bool activateApp)
    {
        if (owner is not { IsVisible: true } && panelLevel == true && Application.Current is { } app)
            owner = app.Windows.OfType<Window>().FirstOrDefault(window => window.IsVisible && window.Topmost && window.IsActive)
                ?? app.Windows.OfType<Window>().FirstOrDefault(window => window.IsVisible && window.Topmost);
        if (activateApp) owner?.Activate();
        return (owner is { IsVisible: true } ? dialog.ShowDialog(owner) : dialog.ShowDialog()) == true;
    }

    private static ImageEncoder.PreparedImage? Prepare(BitmapSource image, Action<bool>? completion)
    {
        try { return new ImageEncoder.PreparedImage(image); }
        catch (Exception ex)
        {
            Log.Error("Could not snapshot the screenshot", ex);
            ReportFailure(L("Could not encode the screenshot."));
            completion?.Invoke(false);
            return null;
        }
    }

    public static void WriteImageForTesting(BitmapSource image, string directory, string filename,
        bool? copyPathToClipboard = null, Action<bool>? completion = null)
    {
        var prepared = Prepare(image, completion);
        if (prepared is not null)
            WritePreparedImage(prepared, Path.Combine(directory, filename), true, copyPathToClipboard: copyPathToClipboard, completion: completion);
    }

    public static MediaExportCoordinator.Job WritePreparedImage(ImageEncoder.PreparedImage prepared, string url,
        bool chooseAvailableName, string? subfoldersBelow = null, bool? copyPathToClipboard = null,
        Action<bool>? completion = null, ImageEncoder.Format? dialogFormat = null)
    {
        bool copyPath = copyPathToClipboard ?? CopyPathAfterSave;
        return MediaExportCoordinator.Shared.Start(Path.GetFileName(url), L("Saving..."), async (cancellation, _) =>
        {
            var (savedPath, fellBack) = await MediaExportIO.Perform(() =>
            {
                cancellation.Check();
                BitmapSource pixels = prepared.PixelsForEncoding();
                var format = dialogFormat ?? prepared.Format;
                var data = format == prepared.Format
                    ? prepared.Encode(pixels)
                    : ImageEncoder.EncodePixels(pixels, format, prepared.Quality, prepared.EmbedSrgbProfile);
                bool fallback = format != prepared.Format || (data is null &&
                    (prepared.Format is ImageEncoder.Format.Heic or ImageEncoder.Format.Avif));
                string path = url;
                bool unique = chooseAvailableName;
                if (fallback && format != ImageEncoder.Format.Png)
                {
                    data = ImageEncoder.EncodePixels(pixels, ImageEncoder.Format.Png, embedSrgbProfile: prepared.EmbedSrgbProfile);
                    path = Path.ChangeExtension(url, ".png");
                    unique = true; // A different filename has never been confirmed by the user.
                }
                if (data is null) throw new IOException(L("Could not encode the screenshot."));
                if (unique) CreateSubfolders(path, subfoldersBelow);
                using var transaction = new AtomicMediaSave(path);
                File.WriteAllBytes(transaction.StagingURL, data);
                if (!unique)
                {
                    transaction.Commit(beforePublish: cancellation.BeginPublication);
                    return (path, fallback);
                }
                return (WriteWithoutOverwriting(transaction, cancellation.BeginPublication), fallback);
            });

            if (fellBack) ReportFailure(L("Could not encode the screenshot."));
            if (copyPath)
            {
                try { await CopyFilePathToClipboard(savedPath); }
                catch (Exception ex) { Log.Error("Could not copy the saved screenshot path", ex); }
            }
        }, error =>
        {
            if (error is not null) ReportFailure(LF("Could not save the screenshot: %@", error.Message));
            completion?.Invoke(error is null);
        });
    }

    public static void CreateSubfolders(string url, string? below)
    {
        if (below is null) return;
        string parent = Path.GetDirectoryName(Path.GetFullPath(url))!;
        string root = Path.GetFullPath(below);
        string relative = Path.GetRelativePath(root, parent);
        if (relative is "." or ".." || relative.StartsWith($"..{Path.DirectorySeparatorChar}") || Path.IsPathRooted(relative)) return;
        if (!Directory.Exists(root)) return;
        foreach (string part in relative.Split(Path.DirectorySeparatorChar))
        {
            root = Path.Combine(root, part);
            if (!ServicesNative.CreateDirectory(root, IntPtr.Zero))
            {
                int error = Marshal.GetLastPInvokeError();
                if (error != 183 || !Directory.Exists(root)) throw new Win32Exception(error);
            }
            if ((File.GetAttributes(root) & FileAttributes.ReparsePoint) != 0)
                throw new IOException("A screenshot template folder is a reparse point.");
        }
    }

    private static string WriteWithoutOverwriting(AtomicMediaSave transaction, Action beforePublish)
    {
        string destination = transaction.DestinationURL;
        string directory = Path.GetDirectoryName(destination)!;
        string extension = Path.GetExtension(destination);
        string stem = Path.GetFileNameWithoutExtension(destination);
        string candidate = destination;
        for (int i = 2; ; i++)
        {
            try
            {
                transaction.CommitTo(candidate, false, beforePublish);
                return candidate;
            }
            catch (IOException ex) when ((ex.HResult & 0xffff) is 80 or 183 || Directory.Exists(candidate))
            {
                beforePublish = static () => { }; // The first publish attempt already won the cancellation race.
                string next = i < 1000 ? $"{stem} ({i})" : $"{stem} {Guid.NewGuid()}";
                candidate = Path.Combine(directory, next + extension);
            }
        }
    }

    public static Task CopyFilePathToClipboard(string url)
    {
        var data = new DataObject();
        data.SetText(Path.GetFullPath(url));
        return ImageEncoder.SetClipboard(data);
    }
}

internal static partial class ServicesNative
{
    [LibraryImport("kernel32.dll", EntryPoint = "CreateDirectoryW", SetLastError = true, StringMarshalling = StringMarshalling.Utf16)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool CreateDirectory(string path, IntPtr securityAttributes);
}

public static class ServicesQuickCaptureModeExtensions
{
    extension(QuickCaptureMode mode)
    {
        public bool ShouldCopyImage => mode is QuickCaptureMode.CopyImage or QuickCaptureMode.SaveAndCopyImage;
        public bool ShouldSave => mode is QuickCaptureMode.SaveToFile or QuickCaptureMode.SaveAndCopyImage or QuickCaptureMode.SaveAndCopyPath;
        public bool? CopyPathOverride => mode == QuickCaptureMode.SaveAndCopyPath ? true : null;
        public (bool CopyImage, bool Save, bool? CopyPath) ScrollCaptureDelivery(bool copyRequested) =>
            copyRequested ? (true, mode.ShouldSave, mode.ShouldSave ? false : null) : (mode.ShouldCopyImage, mode.ShouldSave, mode.CopyPathOverride);
    }
}
