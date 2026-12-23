using System.Diagnostics.Eventing.Reader;
using System.Text.RegularExpressions;
using Vortice.Direct3D11;
using Vortice.DXGI;

namespace Winshot;

/// <summary>
/// Decides whether recordings and exports may use the GPU vendor's hardware H.264/HEVC Media Foundation
/// encoder. Some driver builds ship an encoder that crashes the host process: since AMD Adrenalin
/// 32.0.32029.2010, <c>amdh264enc64.dll</c> faults (access violation at a fixed offset) in roughly 3% of encode
/// sessions, independent of frame size, memory type or settings (see tools/EncoderProbe). It happens as the encoder
/// starts, while it formats a log message of its own. On such drivers the Microsoft software encoder is used instead;
/// frames are still converted on the GPU.
///
/// Besides the built-in list, Windows' own crash log is checked at launch: if Winshot ever crashed inside a
/// vendor video-encoder DLL, that driver version is blocked from then on. No UI is involved.
/// </summary>
public static partial class HardwareEncoderPolicy
{
    private const string BlocklistKey = "hardwareVideoEncoderBlocklist";
    private const string LastScanKey = "hardwareVideoEncoderCrashScan";

    /// <summary>The first AMD driver whose amdh264enc64.dll crashes (Nov 2026, access violation at +0x16dc48). The next
    /// one, 32.0.32031.5009 (Dec 2026), crashes at the same place as often, so every later driver counts as faulting
    /// too: one crash loses a recording, while the software encoder keeps up with 4K at 60 fps. When AMD fixes it,
    /// end the range at that version, once tools/EncoderProbe runs a few hundred encodes on it without a crash.</summary>
    private static readonly Version FirstFaultingAmdDriver = new(32, 0, 32029, 2010);
    private const string Amd = "1002";

    /// <summary>True when the device's adapter may use its hardware video encoder.</summary>
    public static bool AllowsHardwareEncoding(ID3D11Device device)
    {
        var identity = DriverIdentity(device);
        if (identity == null) return true;
        if (IsBlocked(identity))
        {
            Log.Info($"Hardware video encoder disabled for {identity}; using the software encoder");
            return false;
        }
        return true;
    }

    /// <summary>"vendorId:a.b.c.d" for the device's adapter (UMD driver version), or null if unavailable.</summary>
    public static string? DriverIdentity(ID3D11Device device)
    {
        try
        {
            using var dxgi = device.QueryInterface<IDXGIDevice>();
            dxgi.GetAdapter(out var adapter).CheckError();
            using (adapter)
            {
                if (!adapter.CheckInterfaceSupport(typeof(IDXGIDevice).GUID, out long version).Success) return null;
                return $"{adapter.Description.VendorId:x4}:{FormatVersion(version)}";
            }
        }
        catch { return null; }
    }

    public static string FormatVersion(long v) =>
        $"{(v >> 48) & 0xFFFF}.{(v >> 32) & 0xFFFF}.{(v >> 16) & 0xFFFF}.{v & 0xFFFF}";

    internal static bool IsBlocked(string identity)
    {
        var version = identity.Contains(':') ? identity[(identity.IndexOf(':') + 1)..] : identity;
        if (identity.StartsWith(Amd + ":", StringComparison.Ordinal) &&
            Version.TryParse(version, out var driver) && driver >= FirstFaultingAmdDriver) return true;
        var list = Defaults.StringArray(BlocklistKey) ?? [];
        return list.Any(e => string.Equals(e, identity, StringComparison.OrdinalIgnoreCase) ||
                             string.Equals(e, "*:" + version, StringComparison.OrdinalIgnoreCase));
    }

    /// <summary>
    /// Looks for Windows Error Reporting entries (Application log, event 1000) where Winshot crashed inside a
    /// vendor video-encoder DLL since the last scan, and blocks that encoder's version. Runs off the UI thread.
    /// </summary>
    public static void ScanForEncoderCrashes()
    {
        try
        {
            var since = Defaults.String(LastScanKey) is { } s && DateTime.TryParse(s, null, System.Globalization.DateTimeStyles.RoundtripKind, out var d)
                ? d : DateTime.UtcNow.AddDays(-30);
            var now = DateTime.UtcNow;
            string xpath = $"*[System[Provider[@Name='Application Error'] and (EventID=1000) and TimeCreated[@SystemTime>='{since:yyyy-MM-ddTHH:mm:ss.fffZ}']]]";
            var added = new List<string>();
            using (var reader = new EventLogReader(new EventLogQuery("Application", PathType.LogName, xpath)))
            {
                for (var record = reader.ReadEvent(); record != null; record = reader.ReadEvent())
                {
                    using (record)
                    {
                        var p = record.Properties;
                        if (p.Count < 5) continue;
                        var app = p[0].Value?.ToString() ?? "";
                        var module = p[3].Value?.ToString() ?? "";
                        var moduleVersion = p[4].Value?.ToString() ?? "";
                        if (!app.Equals("Winshot.exe", StringComparison.OrdinalIgnoreCase)) continue;
                        if (!EncoderModule().IsMatch(module) || moduleVersion.Length == 0) continue;
                        added.Add("*:" + moduleVersion);
                        Log.Warn($"Winshot crashed inside {module} {moduleVersion}; hardware video encoding is disabled for that driver version");
                    }
                }
            }
            if (added.Count > 0)
            {
                var list = Defaults.StringArray(BlocklistKey) ?? [];
                Defaults.Set(BlocklistKey, list.Concat(added).Distinct(StringComparer.OrdinalIgnoreCase).ToList());
            }
            Defaults.Set(LastScanKey, now.ToString("O"));
        }
        catch (Exception ex) { Log.Debug($"Encoder crash scan skipped: {ex.Message}"); }
    }

    /// <summary>Vendor Media Foundation encoder DLLs (AMD, NVIDIA, Intel, Qualcomm).</summary>
    [GeneratedRegex(@"^(amd(h264|hevc|h265|av1)enc|nvEncMFT|mfx_mft_(h264|h265|hevc|av1)ve|mfx_mft_enc|qcvidenc).*\.dll$", RegexOptions.IgnoreCase)]
    private static partial Regex EncoderModule();
}
