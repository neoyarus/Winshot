using System.Windows.Controls;

namespace Winshot;

public sealed partial class AppController
{
    public void ReturnFocusIfNeeded() { } // STUB(app)
    public void ReapplySettingsAfterImport() { } // STUB(app)
}

// STUB(overlay)
public partial class OverlayView
{
    public static void ResetRememberedTool() { }
}

// STUB(toolbar)
public static class MacControls
{
    public static Button Button(object? content, Action<Button>? clicked = null, bool bordered = true)
    {
        var button = new Button
        {
            Content = content, Height = 22, Padding = new Thickness(8, 0, 8, 0),
            Background = bordered ? null : Brushes.Transparent,
            BorderThickness = new Thickness(bordered ? 1 : 0),
        };
        if (clicked != null) button.Click += (_, _) => clicked(button);
        return button;
    }

    public static CheckBox Checkbox(string title, bool isOn, Action<bool>? changed = null, bool useSwitch = false)
    {
        var control = new CheckBox { Content = title, IsChecked = isOn };
        if (changed != null) control.Click += (_, _) => changed(control.IsChecked == true);
        return control;
    }

    public static ComboBox PopUpButton(IReadOnlyList<string> items, int selected, Action<int>? changed = null)
    {
        var control = new ComboBox { ItemsSource = items, SelectedIndex = selected };
        if (changed != null)
            control.SelectionChanged += (_, _) => { if (control.SelectedIndex >= 0) changed(control.SelectedIndex); };
        return control;
    }

    public static TextBox TextField(string text = "", string? placeholder = null, double width = double.NaN) =>
        new() { Text = text, Tag = placeholder, Width = width, MinHeight = 21, VerticalContentAlignment = VerticalAlignment.Center };

    public static Slider Slider(double value, double min, double max, Action<double>? changed = null, double width = double.NaN)
    {
        var control = new Slider { Minimum = min, Maximum = max, Value = value, Width = width };
        if (changed != null) control.ValueChanged += (_, e) => changed(e.NewValue);
        return control;
    }
}

// STUB(model)
public static class PresetColorPalette
{
    public const int MaxCount = 24;
    public static IReadOnlyList<Color> Colors => [];
    public static void Save(IEnumerable<Color> colors) { }
    public static void Reset() { }
}

// STUB(services)
public static class BuildVariant
{
#if OFFLINE
    public static string DisplayName => L("macshot Offline");
#else
    public static string DisplayName => AppInfo.Name;
#endif
}

// STUB(services)
public static class ImageEncoder
{
    public enum Format { Png, Jpeg, Heic, Webp, Avif }
    public static Format CurrentFormat => Format.Png;
    public static IReadOnlyList<Format> AvailableFormats => [Format.Png, Format.Jpeg, Format.Webp];
    public static string FileExtension => "png";
    public static double Quality => .85;
}

// STUB(services)
public static class ImageEncoderFormatExtensions
{
    extension(ImageEncoder.Format format)
    {
        public bool HasQuality => format != ImageEncoder.Format.Png;
        public string DisplayName => format.ToString().ToUpperInvariant();
    }
}

// STUB(services)
public static partial class FilenameFormatter
{
    public const string DefaultTemplate = "Screenshot {date} at {time}";
    public const string DefaultRecordingTemplate = "Recording {date} at {time}";
    public const string UserDefaultsKey = "filenameTemplate";
    public const string RecordingUserDefaultsKey = "recordingFilenameTemplate";

    public static List<string> FormatRelativePath(string template, string? noAppTemplate = null,
        string? windowTitle = null, string? appName = null, int? index = null, DateTimeOffset? date = null,
        string fallback = DefaultTemplate) => [template];
}

// STUB(services)
public sealed class ScreenshotHistory
{
    public static ScreenshotHistory Shared { get; } = new();
    public void PruneToMax() { }
    public void ApplyHistoryOrderPreference(bool persist = false) { }
}

// STUB(services)
public static class SettingsPortability
{
    public sealed record ExportResult(byte[] Data, IReadOnlyList<string> SkippedLargeKeys, int KeyCount);
    public sealed record ImportResult(int AppliedCount, IReadOnlyList<string> SkippedKeys, string? SourceAppVersion);
    public static string SuggestedExportFilename() => "winshot-settings.json";
    public static ExportResult ExportData() => throw new NotImplementedException();
    public static ImportResult ImportData(byte[] data) => throw new NotImplementedException();
}

#if !OFFLINE
// STUB(intelligence)
public static class IntelligenceUploadSecrets
{
    public const string ImgbbApiKey = "imgbbAPIKey";
    public const string S3AccessKeyId = "s3AccessKeyID";
    public const string S3SecretAccessKey = "s3SecretAccessKey";
    public static string? Get(string key) => null;
    public static void Set(string key, string? value) { }
}

// STUB(intelligence)
public sealed class GoogleDriveUploader
{
    public static GoogleDriveUploader Shared { get; } = new();
    public bool IsSignedIn => false;
    public string? UserEmail => null;
    public void SignIn(Window? window, Action<bool> completion) => completion(false);
    public void SignOut() { }
    public void FetchUserEmail(string? accessToken = null, Action? completion = null) => completion?.Invoke();
}

// STUB(intelligence)
public sealed class S3Uploader
{
    public static S3Uploader Shared { get; } = new();
    public bool IsConfigured => false;
    public sealed class Config
    {
        public static string ExpandDatePlaceholders(string template, DateTimeOffset? date = null,
            TimeZoneInfo? timeZone = null) => template;
    }

    public void Upload(byte[] data, string filename, string contentType, Action<string?, Exception?> completion,
        Action<double>? progress = null) => completion(null, new NotImplementedException());
}
#endif
