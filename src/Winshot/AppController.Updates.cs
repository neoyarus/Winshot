using System.Net.Http;
using System.Net.Http.Json;
using System.Text.Json.Serialization;

namespace Winshot;

public sealed partial class AppController
{
    private const string AutomaticChecksKey = "SUEnableAutomaticChecks";
    private const string LastUpdateCheckKey = "SULastCheckTime";
    private const string ReleaseApi = "https://api.github.com/repos/neoyarus/Winshot/releases";
    private static readonly TimeSpan UpdateCheckInterval = TimeSpan.FromDays(1);
    private static readonly HttpClient UpdateClient = new()
    {
        Timeout = TimeSpan.FromSeconds(20),
        DefaultRequestHeaders = { { "User-Agent", "Winshot" }, { "Accept", "application/vnd.github+json" } },
    };

    private DispatcherTimer? _updateTimer;
    private bool _checkingForUpdates;
    private bool _showUpdateCheckOutcome;

    private sealed record Release(
        [property: JsonPropertyName("tag_name")] string Tag,
        [property: JsonPropertyName("html_url")] string Url,
        [property: JsonPropertyName("prerelease")] bool Prerelease,
        [property: JsonPropertyName("draft")] bool Draft,
        [property: JsonPropertyName("published_at")] DateTimeOffset? PublishedAt);

    private void CheckForUpdates() => _ = CheckForUpdatesAsync(interactive: true);

    private void ScheduleUpdateChecks()
    {
        _updateTimer?.Stop();
        if (!Defaults.Bool(AutomaticChecksKey, true) || _quitRequested) return;
        var lastCheck = Defaults.Decode<DateTimeOffset?>(LastUpdateCheckKey);
        var now = DateTimeOffset.UtcNow;
        var remaining = lastCheck.HasValue && lastCheck <= now ? lastCheck.Value + UpdateCheckInterval - now : TimeSpan.Zero;
        _updateTimer = new DispatcherTimer(DispatcherPriority.ApplicationIdle)
        {
            Interval = remaining > TimeSpan.FromMinutes(1) ? remaining : TimeSpan.FromMinutes(1),
        };
        _updateTimer.Tick += (_, _) =>
        {
            _updateTimer.Stop();
            _ = CheckForUpdatesAsync(interactive: false);
        };
        _updateTimer.Start();
    }

    private async Task CheckForUpdatesAsync(bool interactive)
    {
        _showUpdateCheckOutcome |= interactive;
        if (_checkingForUpdates) return;
        _checkingForUpdates = true;
        try
        {
            Release? release = await FindReleaseAsync(Defaults.Bool("betaUpdatesEnabled"));
            if (_quitRequested || !_showUpdateCheckOutcome && !Defaults.Bool(AutomaticChecksKey, true)) return;
            if (release is not null && CompareReleaseVersions(release.Tag, AppInfo.Version) > 0)
            {
                var alert = new Alert
                {
                    AlertStyle = Alert.Style.Informational,
                    MessageText = L("A new version of macshot is available!"),
                    InformativeText = LF("macshot %@ is now available — you have %@. Would you like to download it now?",
                        release.Tag.TrimStart('v', 'V'), AppInfo.Version),
                };
                alert.AddButton(L("Download"));
                alert.AddButton(L("Later"));
                if (alert.RunModal() == 0) Shell.Open(release.Url);
            }
            else if (_showUpdateCheckOutcome)
            {
                Alert.Show(L("You’re up to date!"), LF("macshot %@ is currently the newest version available.", AppInfo.Version),
                    Alert.Style.Informational);
            }
        }
        catch (Exception ex)
        {
            Log.Error("Update check failed", ex);
            if (_showUpdateCheckOutcome && !_quitRequested)
                Alert.Show(L("Update Error!"), L("An error occurred while checking for updates. Please try again later."));
        }
        finally
        {
            _checkingForUpdates = false;
            _showUpdateCheckOutcome = false;
            if (!_quitRequested)
            {
                Defaults.SetJson(LastUpdateCheckKey, DateTimeOffset.UtcNow);
                ScheduleUpdateChecks();
            }
        }
    }

    private static async Task<Release?> FindReleaseAsync(bool includeBeta)
    {
        if (!includeBeta)
        {
            var latest = await UpdateClient.GetFromJsonAsync<Release>($"{ReleaseApi}/latest");
            return IsPublishedRelease(latest) ? latest : throw new InvalidDataException("Invalid latest release.");
        }

        var releases = await UpdateClient.GetFromJsonAsync<List<Release>>(ReleaseApi)
            ?? throw new InvalidDataException("Invalid release list.");
        var published = releases.Where(IsPublishedRelease).OrderByDescending(release => release.PublishedAt).ToList();
        var stable = published.FirstOrDefault(release => !release.Prerelease);
        var beta = published.FirstOrDefault(release => release.Prerelease);
        return beta is not null && (stable is null || CompareReleaseVersions(beta.Tag, stable.Tag) > 0) ? beta : stable;
    }

    private static bool IsPublishedRelease(Release? release) =>
        release is { Draft: false } && TryReadReleaseVersion(release.Tag, out _, out _) &&
        Uri.TryCreate(release.Url, UriKind.Absolute, out var url) && url.Scheme == Uri.UriSchemeHttps &&
        url.Host == "github.com" && url.AbsolutePath.StartsWith("/neoyarus/Winshot/releases/tag/", StringComparison.OrdinalIgnoreCase);

    private static bool TryReadReleaseVersion(string? value, out Version core, out string[] prerelease)
    {
        var tag = value?.Trim().TrimStart('v', 'V').Split('+', 2)[0].Split('-', 2) ?? [""];
        prerelease = tag.Length == 2 ? tag[1].Split('.') : [];
        if (Version.TryParse(tag[0], out var version))
        {
            core = new Version(version.Major, version.Minor, Math.Max(0, version.Build), Math.Max(0, version.Revision));
            return true;
        }
        core = new Version();
        return false;
    }

    internal static int CompareReleaseVersions(string left, string right)
    {
        if (!TryReadReleaseVersion(left, out var leftCore, out var leftBeta)) return -1;
        if (!TryReadReleaseVersion(right, out var rightCore, out var rightBeta)) return 1;
        int coreOrder = leftCore.CompareTo(rightCore);
        if (coreOrder != 0 || leftBeta.Length == 0 && rightBeta.Length == 0) return coreOrder;
        if (leftBeta.Length == 0) return 1;
        if (rightBeta.Length == 0) return -1;

        for (int i = 0; i < Math.Min(leftBeta.Length, rightBeta.Length); i++)
        {
            bool leftNumber = ulong.TryParse(leftBeta[i], out ulong leftValue);
            bool rightNumber = ulong.TryParse(rightBeta[i], out ulong rightValue);
            int order = (leftNumber, rightNumber) switch
            {
                (true, true) => leftValue.CompareTo(rightValue),
                (true, false) => -1,
                (false, true) => 1,
                _ => string.CompareOrdinal(leftBeta[i], rightBeta[i]),
            };
            if (order != 0) return order;
        }
        return leftBeta.Length.CompareTo(rightBeta.Length);
    }
}
