namespace Winshot;

/// <summary>
/// Port of macshot SaveDirectoryAccess. Windows has no sandbox / security-scoped bookmarks, so the
/// bookmark half collapses to plain paths; the API shape (and the keys) stay the same.
/// </summary>
public static class SaveDirectoryAccess
{
    private const string PathKey = "saveDirectory";
    private const string RecPathKey = "recordingSaveDirectory";

    public static void Save(string directory) => Defaults.Set(PathKey, directory);

    /// <summary>The configured folder if it exists and is writable, else null.</summary>
    public static string? ResolveIfAccessible()
    {
        var p = Defaults.String(PathKey);
        return p != null && Directory.Exists(p) ? p : null;
    }

    /// <summary>Configured save folder, falling back to Pictures.</summary>
    public static string Resolve()
    {
        if (ResolveIfAccessible() is { } p) return p;
        var configured = Defaults.String(PathKey);
        if (!string.IsNullOrEmpty(configured))
        {
            try { Directory.CreateDirectory(configured); return configured; } catch { }
        }
        return PicturesDirectory;
    }

    public static string? DirectoryHint() => Defaults.String(PathKey) ?? PicturesDirectory;

    /// <summary>What Settings shows for the save folder (macshot: "~/Pictures").</summary>
    public static string DisplayPath => Defaults.String(PathKey) ?? PicturesDirectory;

    public static string PicturesDirectory
    {
        get
        {
            var p = Environment.GetFolderPath(Environment.SpecialFolder.MyPictures);
            return string.IsNullOrEmpty(p) ? Environment.GetFolderPath(Environment.SpecialFolder.UserProfile) : p;
        }
    }

    // MARK: - Recording save directory (optional, falls back to general)

    public static void SaveRecordingDirectory(string directory) => Defaults.Set(RecPathKey, directory);

    public static void ClearRecordingDirectory() => Defaults.Remove(RecPathKey);

    public static string? ResolveRecordingDirectoryIfAccessible()
    {
        var p = Defaults.String(RecPathKey);
        return p != null && Directory.Exists(p) ? p : null;
    }

    public static string? RecordingDirectoryHint() => Defaults.String(RecPathKey) ?? DirectoryHint();

    public static string RecordingDisplayPath => Defaults.String(RecPathKey) ?? L("Same as screenshots");
}

/// <summary>Port of SaveActionPreference (ImageSaveService.swift).</summary>
public enum SaveActionPreference
{
    SaveToFolder = 0,
    AskWhereToSave = 1,
}

/// <summary>Port of QuickCaptureMode (ImageSaveService.swift).</summary>
public enum QuickCaptureMode
{
    SaveToFile = 0,
    CopyImage = 1,
    SaveAndCopyImage = 2,
    DoNothing = 3,
    SaveAndCopyPath = 4,
}

public static class SavePreferenceExtensions
{
    public const string SaveActionKey = "saveAction";
    public const string QuickCaptureModeKey = "quickCaptureMode";

    public static readonly QuickCaptureMode[] QuickCaptureSettingsOrder =
    [
        QuickCaptureMode.SaveToFile, QuickCaptureMode.CopyImage, QuickCaptureMode.SaveAndCopyImage,
        QuickCaptureMode.SaveAndCopyPath, QuickCaptureMode.DoNothing,
    ];

    extension(SaveActionPreference)
    {
        public static SaveActionPreference Current
        {
            get
            {
                if (!Defaults.Has(SaveActionKey)) return SaveActionPreference.SaveToFolder;
                var raw = Defaults.Integer(SaveActionKey);
                return Enum.IsDefined(typeof(SaveActionPreference), raw) ? (SaveActionPreference)raw : SaveActionPreference.SaveToFolder;
            }
            set => Defaults.Set(SaveActionKey, (int)value);
        }
    }

    extension(SaveActionPreference p)
    {
        public string Title => p switch
        {
            SaveActionPreference.SaveToFolder => L("Save to default folder"),
            _ => L("Ask where to save"),
        };
    }

}

public static class QuickCaptureModeExtensions
{
    extension(QuickCaptureMode)
    {
        public static QuickCaptureMode Current
        {
            get
            {
                if (!Defaults.Has(SavePreferenceExtensions.QuickCaptureModeKey)) return QuickCaptureMode.CopyImage;
                var raw = Defaults.Integer(SavePreferenceExtensions.QuickCaptureModeKey);
                return Enum.IsDefined(typeof(QuickCaptureMode), raw) ? (QuickCaptureMode)raw : QuickCaptureMode.CopyImage;
            }
        }
    }

    extension(QuickCaptureMode m)
    {
        public string Title => m switch
        {
            QuickCaptureMode.SaveToFile => L("Save to file"),
            QuickCaptureMode.CopyImage => L("Copy to clipboard"),
            QuickCaptureMode.SaveAndCopyImage => L("Save + copy to clipboard"),
            QuickCaptureMode.DoNothing => L("Do nothing"),
            QuickCaptureMode.SaveAndCopyPath => string.Join(" + ", L("Save"), L("Copy Path")),
            _ => "",
        };
    }
}
