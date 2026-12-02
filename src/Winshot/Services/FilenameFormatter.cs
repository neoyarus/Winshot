using System.Globalization;
using System.Text.RegularExpressions;

namespace Winshot;

public static partial class FilenameFormatter
{
    public const string DefaultTemplate = "Screenshot {date} at {time}";
    public const string UserDefaultsKey = "filenameTemplate";
    public const string DefaultRecordingTemplate = "Recording {date} at {time}";
    public const string RecordingUserDefaultsKey = "recordingFilenameTemplate";
    public const string NoAppUserDefaultsKey = "filenameTemplateNoApp";
    public const string RecordingNoAppUserDefaultsKey = "recordingFilenameTemplateNoApp";

    public static string Format(string template, string? windowTitle = null, string? appName = null,
        int? index = null, DateTimeOffset? date = null, string fallback = DefaultTemplate)
    {
        var now = date ?? DateTimeOffset.Now;
        string effective = string.IsNullOrWhiteSpace(template) ? fallback : template;
        string result = FilenameSanitizer.Sanitize(Render(effective, windowTitle, appName, index, now));
        if (result.Length != 0) return result;
        return effective == fallback ? "Untitled" : Format(fallback, windowTitle, appName, index, now, fallback);
    }

    public static List<string> FormatRelativePath(string template, string? noAppTemplate = null,
        string? windowTitle = null, string? appName = null, int? index = null,
        DateTimeOffset? date = null, string fallback = DefaultTemplate)
    {
        string effective = string.IsNullOrWhiteSpace(template) ? fallback : template;
        if (string.IsNullOrWhiteSpace(appName) && effective.Contains("{app}", StringComparison.Ordinal) &&
            !string.IsNullOrWhiteSpace(noAppTemplate))
            effective = noAppTemplate.Trim();
        var now = date ?? DateTimeOffset.Now;
        var components = effective.Split('/', StringSplitOptions.RemoveEmptyEntries)
            .Select(piece => FilenameSanitizer.Sanitize(Render(piece, windowTitle, appName, index, now)))
            .Where(piece => piece.Length > 0).ToList();
        return components.Count > 0 ? components : [Format(fallback, windowTitle, appName, index, now, fallback)];
    }

    public static string? AppNameForTemplate(string? name) =>
        name?.Trim() is { Length: > 0 } trimmed && !trimmed.Equals(AppInfo.Name, StringComparison.OrdinalIgnoreCase) ? trimmed : null;

    public static string DefaultImageFilename(string? windowTitle = null, int? index = null, string? fileExtension = null) =>
        Format(Defaults.String(UserDefaultsKey, DefaultTemplate), windowTitle, index: index) + "." + (fileExtension ?? ImageEncoder.FileExtension);

    private static string Render(string template, string? windowTitle, string? appName, int? index, DateTimeOffset date)
    {
        const string alphabet = "0123456789abcdefghijklmnopqrstuvwxyz";
        var local = date.ToLocalTime();
        string Part(string format) => local.ToString(format, CultureInfo.InvariantCulture);
        return Tokens().Replace(template, match => match.Value switch
        {
            "{date}" => Part("yyyy-MM-dd"),
            "{time}" => Part("HH-mm-ss"),
            "{timestamp}" => Part("yyyy-MM-dd_HH-mm-ss"),
            "{unix}" => ((long)(date - DateTimeOffset.UnixEpoch).TotalSeconds).ToString(CultureInfo.InvariantCulture),
            "{window}" => windowTitle?.Trim() ?? "",
            "{app}" => appName?.Trim() ?? "",
            "{index}" => index?.ToString(CultureInfo.InvariantCulture) ?? "",
            "{yyyy}" or "{MM}" or "{dd}" or "{HH}" or "{mm}" or "{ss}" => Part(match.Value[1..^1]),
            "{ms}" => Part("fff"),
            "{random}" => string.Create(8, alphabet, static (chars, letters) =>
            {
                for (int i = 0; i < chars.Length; i++) chars[i] = letters[Random.Shared.Next(letters.Length)];
            }),
            _ => match.Value
        });
    }

    [GeneratedRegex(@"\{[^}]*\}")]
    private static partial Regex Tokens();
}
