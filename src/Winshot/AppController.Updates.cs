using System.Diagnostics;
using System.Net.Http;
using System.Net.Http.Json;
using System.Text.Json.Serialization;

namespace Winshot;

/// <summary>
/// Sparkle equivalent: daily check of GitHub Releases, then download → signature check
/// (<see cref="UpdateVerification"/>) → silent install → relaunch.
/// </summary>
public sealed partial class AppController
{
    private const string AutomaticChecksKey = "SUEnableAutomaticChecks";
    private const string LastUpdateCheckKey = "SULastCheckTime";
    private const string SkippedVersionKey = "SUSkippedVersion";
    private const string ReleaseApi = "https://api.github.com/repos/neoyarus/Winshot/releases";
    private static readonly TimeSpan UpdateCheckInterval = TimeSpan.FromDays(1);
    private static readonly HttpClient UpdateClient = new()
    {
        Timeout = TimeSpan.FromSeconds(20),
        DefaultRequestHeaders = { { "User-Agent", "Winshot" }, { "Accept", "application/vnd.github+json" } },
    };
    private static readonly HttpClient DownloadClient = new() { Timeout = Timeout.InfiniteTimeSpan, DefaultRequestHeaders = { { "User-Agent", "Winshot" } } };

    private DispatcherTimer? _updateTimer;
    private bool _checkingForUpdates;
    private bool _showUpdateCheckOutcome;

    internal sealed record Release(
        [property: JsonPropertyName("tag_name")] string Tag,
        [property: JsonPropertyName("html_url")] string Url,
        [property: JsonPropertyName("prerelease")] bool Prerelease,
        [property: JsonPropertyName("draft")] bool Draft,
        [property: JsonPropertyName("published_at")] DateTimeOffset? PublishedAt,
        [property: JsonPropertyName("assets")] List<ReleaseAsset>? Assets = null,
        [property: JsonPropertyName("body")] string? Notes = null);

    internal sealed record ReleaseAsset(
        [property: JsonPropertyName("name")] string Name,
        [property: JsonPropertyName("browser_download_url")] string DownloadUrl,
        [property: JsonPropertyName("size")] long Size);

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
            if (release is not null && ShouldOffer(release.Tag, AppInfo.Version, Defaults.String(SkippedVersionKey, ""), _showUpdateCheckOutcome))
            {
                OfferUpdate(release);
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

    private void OfferUpdate(Release release)
    {
        string version = release.Tag.TrimStart('v', 'V');
        var (installer, signature) = SignedInstaller(release);
        bool installable = installer is not null && signature is not null;
        switch (UpdateAlertController.Run(version, AppInfo.Version, release.Notes, installable))
        {
            case UpdateAlertChoice.Skip:
                Defaults.Set(SkippedVersionKey, version);
                return;
            case UpdateAlertChoice.RemindLater:
                return;
        }
        if (!installable)
        {
            Shell.Open(release.Url);
            return;
        }
        var manifest = SignedManifestAsset(release);
        if (manifest is not null && TryComponentUpdate(version, manifest, installer!.Size)) return;
        DownloadAndInstall(version, installer!, signature!);
    }

    internal static ReleaseAsset? SignedManifestAsset(Release release) =>
        release.Assets?.FirstOrDefault(a => string.Equals(a.Name, UpdateComponents.ManifestAssetName, StringComparison.OrdinalIgnoreCase) &&
            IsGitHubDownload(a.DownloadUrl));

    /// <summary>
    /// Downloads only the parts of the release that differ from this install (<see cref="UpdateComponents"/>), then
    /// quits and lets Winshot-Apply.exe copy them in, showing the same progress window and relaunching like Setup.
    /// Returns false to use the full installer instead: an install from before component updates, a folder this user
    /// can't write, parts adding up to the installer's size, or any failure.
    /// </summary>
    private bool TryComponentUpdate(string version, ReleaseAsset manifestAsset, long installerSize)
    {
        string installDirectory = Path.TrimEndingDirectorySeparator(AppPaths.InstallDirectory);
        if (!File.Exists(Path.Combine(installDirectory, UpdateComponents.FileListName)) || !IsWritableDirectory(installDirectory))
            return false;

        var folder = Path.Combine(AppPaths.TempDirectory, "Updates", version);
        TryDelete(folder);
        string? applier = null;
        var (outcome, error) = ProgressTaskDialog.Run(L("Downloading update…"), $"{PlatformText.AppName} {version}",
            async (progress, token) =>
            {
                string json = await DownloadClient.GetStringAsync(manifestAsset.DownloadUrl, token);
                var manifest = UpdateComponents.ReadSigned(json, UpdateVerification.TrustedPublicKeys);
                UpdateComponents.Validate(manifest, IsGitHubDownload);
                if (CompareReleaseVersions(manifest.Version, version) != 0)
                    throw new InvalidDataException($"The update manifest is for {manifest.Version}, not {version}.");
                // The updated Winshot shows this to the Run as administrator helper, which checks its files against it.
                try { ElevatedHelper.SaveManifest(json); }
                catch (Exception ex) { Log.Warn($"Couldn't keep the update manifest: {ex.Message}"); }
                var plan = await Task.Run(() => UpdateComponents.Plan(manifest, installDirectory, token), token);
                Log.Info($"Update {version}: {plan.Files.Count} changed file(s) in {string.Join(", ", plan.Components.Select(c => c.Name))} " +
                    $"({plan.DownloadSize:N0} bytes), {plan.Removals.Count} removed");
                if (plan.DownloadSize >= installerSize) return;
                applier = await UpdateComponents.StageAsync(manifest, plan, installDirectory, folder, OpenDownloadAsync, progress, token);
            });

        if (outcome == ProgressTaskDialog.Outcome.Cancelled)
        {
            TryDelete(folder);
            return true;
        }
        if (outcome == ProgressTaskDialog.Outcome.Failed || applier is null)
        {
            if (error is not null) Log.Error("Component update failed; downloading the full installer", error);
            TryDelete(folder);
            return false;
        }

        RequestQuit(beforeShutdown: () =>
        {
            Process.Start(new ProcessStartInfo(applier, ApplierArguments(Path.Combine(AppPaths.LogsDirectory, "update-install.log"),
                installDirectory, version)) { UseShellExecute = false });
        });
        return true;
    }

    private static async Task<Stream> OpenDownloadAsync(string url, CancellationToken token)
    {
        var response = await DownloadClient.GetAsync(url, HttpCompletionOption.ResponseHeadersRead, token);
        try
        {
            response.EnsureSuccessStatusCode();
            return await response.Content.ReadAsStreamAsync(token);
        }
        catch
        {
            response.Dispose();
            throw;
        }
    }

    private static bool IsWritableDirectory(string directory)
    {
        var probe = Path.Combine(directory, $".winshot-update-{Guid.NewGuid():N}.tmp");
        try
        {
            File.WriteAllBytes(probe, []);
            File.Delete(probe);
            return true;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }

    /// <summary>Winshot-Apply.exe takes Setup's arguments plus the install folder and the version it installs.</summary>
    internal static string ApplierArguments(string logPath, string installDirectory, string version) =>
        $"{InstallerArguments(logPath)} \"/DIR={Path.TrimEndingDirectorySeparator(installDirectory)}\" \"/VERSION={version}\"";

    /// <summary>The release's installer and its detached signature, matched by name (Winshot-Setup-*.exe + .sig).</summary>
    internal static (ReleaseAsset? Installer, ReleaseAsset? Signature) SignedInstaller(Release release)
    {
        var assets = release.Assets ?? [];
        var installer = assets.FirstOrDefault(a =>
            a.Name.StartsWith("Winshot-Setup-", StringComparison.OrdinalIgnoreCase) &&
            a.Name.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) && IsGitHubDownload(a.DownloadUrl));
        var signature = installer is null ? null : assets.FirstOrDefault(a =>
            string.Equals(a.Name, installer.Name + ".sig", StringComparison.OrdinalIgnoreCase) && IsGitHubDownload(a.DownloadUrl));
        return (installer, signature);
    }

    private static bool IsGitHubDownload(string url) => UpdateComponents.IsReleaseDownload(url);

    private void DownloadAndInstall(string version, ReleaseAsset installer, ReleaseAsset signature)
    {
        var folder = Path.Combine(AppPaths.TempDirectory, "Updates", version);
        var installerPath = Path.Combine(folder, Path.GetFileName(installer.Name));
        string? signatureText = null;

        var (outcome, error) = ProgressTaskDialog.Run(L("Downloading update…"), $"{PlatformText.AppName} {version}",
            async (progress, token) =>
            {
                Directory.CreateDirectory(folder);
                signatureText = await DownloadClient.GetStringAsync(signature.DownloadUrl, token);
                using var response = await DownloadClient.GetAsync(installer.DownloadUrl, HttpCompletionOption.ResponseHeadersRead, token);
                response.EnsureSuccessStatusCode();
                long total = response.Content.Headers.ContentLength ?? installer.Size;
                await using var source = await response.Content.ReadAsStreamAsync(token);
                await using (var target = File.Create(installerPath))
                {
                    var buffer = new byte[1 << 16];
                    long done = 0;
                    int read;
                    while ((read = await source.ReadAsync(buffer, token)) > 0)
                    {
                        await target.WriteAsync(buffer.AsMemory(0, read), token);
                        done += read;
                        if (total > 0) progress.Report((double)done / total);
                    }
                }
                token.ThrowIfCancellationRequested();
            });

        if (outcome != ProgressTaskDialog.Outcome.Completed)
        {
            TryDelete(folder);
            if (outcome == ProgressTaskDialog.Outcome.Failed)
            {
                Log.Error("Update download failed", error);
                Alert.Show(L("Update Error!"), L("An error occurred while downloading the update. Please try again later."));
            }
            return;
        }

        if (signatureText is null || !UpdateVerification.Verify(installerPath, signatureText))
        {
            Log.Error($"Update {version} failed signature verification; not installing");
            TryDelete(folder);
            Alert.Show(L("Update Error!"), L("The update is improperly signed and could not be validated. Please try again later."),
                Alert.Style.Critical);
            return;
        }

        // The installer waits for this instance to exit, installs over the current install showing only its progress
        // window (Sparkle's "Installing update…"), logs to Logs\update-install.log, and relaunches Winshot
        // (/RELAUNCH=1, handled in installer/Winshot.iss).
        RequestQuit(beforeShutdown: () =>
        {
            Process.Start(new ProcessStartInfo(installerPath, InstallerArguments(Path.Combine(AppPaths.LogsDirectory, "update-install.log")))
                { UseShellExecute = false });
        });
    }

    internal static string InstallerArguments(string logPath) =>
        $"/SILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER /RELAUNCH=1 \"/LOG={logPath}\"";

    private static void TryDelete(string folder)
    {
        try { if (Directory.Exists(folder)) Directory.Delete(folder, recursive: true); } catch { }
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

    /// <summary>
    /// Whether a check offers <paramref name="release"/>: when it's newer than this copy, and, for a scheduled check,
    /// isn't the version the person chose to skip. Checking by hand shows a skipped version again, as Sparkle does.
    /// </summary>
    internal static bool ShouldOffer(string release, string installed, string skipped, bool checkedByHand) =>
        CompareReleaseVersions(release, installed) > 0 &&
        (checkedByHand || skipped.Length == 0 || CompareReleaseVersions(release, skipped) != 0);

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
