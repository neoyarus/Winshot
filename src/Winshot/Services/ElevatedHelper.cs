using System.ComponentModel;
using System.Diagnostics;
using System.IO.Pipes;
using System.Net.Http;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Threading.Channels;
using static Winshot.ElevatedProtocol;

namespace Winshot;

/// <summary>
/// Winshot's side of Settings → General → Run as administrator (see <see cref="ElevatedProtocol"/>). Turning it on
/// runs Winshot-Elevated.exe --install through one UAC prompt; from then on Winshot creates a pipe at launch, starts
/// the helper's scheduled task (no prompt) and sends it the signed release manifest for this version. While it is
/// connected, <see cref="LowLevelHotkeys"/> hands its shortcuts over, and the recording overlays, Studio's click data
/// and scroll capture also receive the input that goes to administrator windows. Everything falls back to Winshot's
/// own hooks when the helper isn't there.
/// </summary>
internal static class ElevatedHelper
{
    public const string SettingKey = "runAsAdministrator";

    private enum Outcome { Disconnected, Refused, Replaced }

    private static readonly object Gate = new();
    private static readonly List<(KeyStream Mode, Action<uint, byte[]> Handler)> KeySubscribers = [];
    private static readonly List<Action<uint, byte[]>> MouseSubscribers = [];
    private static CancellationTokenSource? _session;
    private static Channel<byte[]>? _writes;
    private static volatile bool _connected;
    private static (KeyStream Keys, bool Mouse) _sentStreams;
    private static bool? _supported;

    public static bool IsConnected => _connected;

    /// <summary>Only an administrator account running Winshot with normal rights (UAC's split token) can use it: on a
    /// standard account the task couldn't run as administrator, and an elevated Winshot doesn't need it.</summary>
    public static bool IsSupported => _supported ??= TokenIsLimitedAdministrator();

    public static bool IsEnabled => Defaults.Bool(SettingKey);

    private static string UserSid => WindowsIdentity.GetCurrent().User?.Value ?? "";
    private static int SessionId => Process.GetCurrentProcess().SessionId;
    private static string ManifestCachePath => Path.Combine(AppPaths.DataDirectory, UpdateComponents.ManifestAssetName);
    private static string BundledHelperPath => Path.Combine(AppPaths.InstallDirectory, HelperFileName);

    public static void StartIfEnabled()
    {
        if (IsEnabled && IsSupported) _ = StartAsync();
    }

    /// <summary>Installs the helper when needed (one UAC prompt), then starts it. False when the user declined the
    /// prompt or it couldn't be installed; the caller unchecks the option.</summary>
    public static async Task<bool> EnableAsync()
    {
        if (!IsSupported) return false;
        try
        {
            string manifest = await EnsureManifestAsync();
            if (!await Task.Run(IsInstalled) && !await InstallAsync(manifest)) return false;
            Defaults.Set(SettingKey, true);
            _ = StartAsync();
            return true;
        }
        catch (Exception ex)
        {
            Log.Error("Run as administrator couldn't be turned on", ex);
            return false;
        }
    }

    /// <summary>Stops using the helper. Its files and task stay until Winshot is uninstalled.</summary>
    public static void Disable()
    {
        Defaults.Set(SettingKey, false);
        Stop();
    }

    public static void Stop()
    {
        lock (Gate)
        {
            _session?.Cancel();
            _session = null;
        }
    }

    // MARK: - Requests from the rest of Winshot

    public static void SendHotkeys(IReadOnlyList<(int Id, uint Key, uint Modifiers)> hotkeys)
    {
        var packet = new Packet(Message.SetHotkeys).Int(Math.Min(hotkeys.Count, MaxHotkeys));
        foreach (var (id, key, modifiers) in hotkeys.Take(MaxHotkeys)) packet.Int(id).Int((int)key).Int((int)modifiers);
        Send(packet.ToArray());
    }

    public static void SuspendHotkeys(bool suspended) => Send(new Packet(Message.SuspendHotkeys).Bool(suspended).ToArray());

    /// <summary>Key presses that go to administrator windows, as KBDLLHOOKSTRUCT bytes, on the helper's reader thread.</summary>
    public static IDisposable SubscribeKeys(KeyStream mode, Action<uint, byte[]> handler)
    {
        var entry = (mode, handler);
        lock (Gate) KeySubscribers.Add(entry);
        SyncStreams();
        return new Subscription(() =>
        {
            lock (Gate) KeySubscribers.Remove(entry);
            SyncStreams();
        });
    }

    /// <summary>Mouse buttons and wheel turns over administrator windows, as MSLLHOOKSTRUCT bytes.</summary>
    public static IDisposable SubscribeMouse(Action<uint, byte[]> handler)
    {
        lock (Gate) MouseSubscribers.Add(handler);
        SyncStreams();
        return new Subscription(() =>
        {
            lock (Gate) MouseSubscribers.Remove(handler);
            SyncStreams();
        });
    }

    /// <summary>Scroll capture's wheel turns, sent by the helper so they also reach administrator windows.</summary>
    public static bool TrySendWheel(Point target, bool horizontal, int notches, int count) =>
        _connected && IsValidWheel(notches, count) && Send(new Packet(Message.Wheel).Int((int)target.X).Int((int)target.Y)
            .Bool(horizontal).Int(notches).Int(count).ToArray());

    /// <summary>Moves the pointer while an administrator window is in front, where Windows refuses SetCursorPos.</summary>
    public static bool TryMoveCursor(Point target) =>
        _connected && Send(new Packet(Message.MoveCursor).Int((int)target.X).Int((int)target.Y).ToArray());

    /// <summary>Asks the helper to bring one of Winshot's windows to the front over an administrator window.</summary>
    public static bool TryActivate(nint hwnd) => _connected && Send(new Packet(Message.Activate).Long(hwnd).ToArray());

    private static bool Send(byte[] packet)
    {
        var writes = _writes;
        return _connected && writes is not null && writes.Writer.TryWrite(packet);
    }

    /// <summary>Queued under the lock, so two threads changing subscriptions can't send their states out of order.</summary>
    private static void SyncStreams()
    {
        lock (Gate)
        {
            var keys = KeySubscribers.Count == 0 ? KeyStream.None : KeySubscribers.Max(s => s.Mode);
            (KeyStream Keys, bool Mouse) wanted = (keys, MouseSubscribers.Count > 0);
            if (!_connected || wanted == _sentStreams) return;
            _sentStreams = wanted;
            Send(new Packet(Message.SetStreams).Byte((byte)wanted.Keys).Bool(wanted.Mouse).ToArray());
        }
    }

    // MARK: - Install and connect

    private static bool IsInstalled() =>
        File.Exists(InstalledHelperPath) && RunSchTasks($"/query /tn \"{TaskName(UserSid)}\"") == 0;

    private static async Task<bool> InstallAsync(string manifestPath)
    {
        var start = new ProcessStartInfo(BundledHelperPath,
            $"--install \"{AppPaths.ExecutablePath}\" \"{manifestPath}\" {UserSid}")
        {
            UseShellExecute = true,
            Verb = "runas",
            WindowStyle = ProcessWindowStyle.Hidden,
        };
        try
        {
            using var process = Process.Start(start);
            if (process is null) return false;
            await process.WaitForExitAsync();
            if (process.ExitCode == 0) return true;
            Log.Warn($"Run as administrator: the helper couldn't be installed (exit code {process.ExitCode})");
            return false;
        }
        catch (Win32Exception ex) when (ex.NativeErrorCode == 1223) // the user declined the UAC prompt
        {
            return false;
        }
    }

    /// <summary>The signed winshot-update.json of this version (what the helper checks Winshot's files against):
    /// the copy a component update saved, else downloaded once from this version's release.</summary>
    internal static async Task<string> EnsureManifestAsync()
    {
        string path = ManifestCachePath;
        try
        {
            if (AppController.CompareReleaseVersions(ReadSignedManifest(await File.ReadAllTextAsync(path), UpdateVerification.TrustedPublicKeys).Version,
                    AppInfo.Version) == 0)
                return path;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or InvalidDataException or System.Text.Json.JsonException
                                       or KeyNotFoundException or InvalidOperationException) { }

        using var client = new HttpClient { Timeout = TimeSpan.FromSeconds(30) };
        client.DefaultRequestHeaders.UserAgent.ParseAdd("Winshot");
        string url = $"https://github.com/neoyarus/Winshot/releases/download/v{AppInfo.Version}/{UpdateComponents.ManifestAssetName}";
        SaveManifest(await client.GetStringAsync(url));
        return path;
    }

    /// <summary>Keeps a verified release manifest for the helper's checks (a component update saves the new one).</summary>
    public static void SaveManifest(string json)
    {
        ReadSignedManifest(json, UpdateVerification.TrustedPublicKeys);
        string temp = ManifestCachePath + ".tmp";
        File.WriteAllText(temp, json);
        File.Move(temp, ManifestCachePath, overwrite: true);
    }

    private static async Task StartAsync()
    {
        CancellationToken token;
        lock (Gate)
        {
            _session?.Cancel();
            _session = new CancellationTokenSource();
            token = _session.Token;
        }
        try
        {
            string manifest = await File.ReadAllTextAsync(await EnsureManifestAsync(), token);
            int failures = 0;
            while (!token.IsCancellationRequested && failures < 3)
            {
                var outcome = await ConnectOnceAsync(manifest, token);
                if (outcome == Outcome.Refused) return;
                if (outcome == Outcome.Disconnected) failures++;
                if (!token.IsCancellationRequested) await Task.Delay(TimeSpan.FromSeconds(failures == 0 ? 1 : 3), token);
            }
        }
        catch (OperationCanceledException) { }
        catch (Exception ex) { Log.Error("Run as administrator: the helper stopped", ex); }
    }

    private static async Task<Outcome> ConnectOnceAsync(string manifest, CancellationToken token)
    {
        NamedPipeServerStream pipe;
        try
        {
            pipe = new NamedPipeServerStream(PipeName(UserSid, SessionId), PipeDirection.InOut, 1, PipeTransmissionMode.Byte,
                PipeOptions.Asynchronous | PipeOptions.FirstPipeInstance | PipeOptions.CurrentUserOnly);
        }
        catch (IOException ex)
        {
            Log.Warn($"Run as administrator: the helper's pipe is already in use ({ex.Message})");
            return Outcome.Refused;
        }

        await using (pipe)
        {
            if (await Task.Run(() => RunSchTasks($"/run /tn \"{TaskName(UserSid)}\""), token) != 0)
            {
                Log.Warn("Run as administrator: the helper's task couldn't be started; turn the option off and on to reinstall it");
                return Outcome.Refused;
            }
            using (var timeout = CancellationTokenSource.CreateLinkedTokenSource(token))
            {
                timeout.CancelAfter(TimeSpan.FromSeconds(20));
                try { await pipe.WaitForConnectionAsync(timeout.Token); }
                catch (OperationCanceledException) when (!token.IsCancellationRequested) { return Outcome.Disconnected; }
            }
            if (ClientPath(pipe) is not { } client || !string.Equals(client, InstalledHelperPath, StringComparison.OrdinalIgnoreCase))
            {
                Log.Warn($"Run as administrator: refused a connection from {ClientPath(pipe) ?? "an unknown program"}");
                return Outcome.Refused;
            }
            return await RunSessionAsync(pipe, manifest, token);
        }
    }

    private static async Task<Outcome> RunSessionAsync(NamedPipeServerStream pipe, string manifest, CancellationToken token)
    {
        var writes = Channel.CreateUnbounded<byte[]>(new UnboundedChannelOptions { SingleReader = true });
        var writer = Task.Run(async () =>
        {
            try
            {
                await foreach (var packet in writes.Reader.ReadAllAsync(token)) await pipe.WriteAsync(packet, token);
            }
            catch (Exception ex) when (ex is IOException or OperationCanceledException or ObjectDisposedException) { }
        });
        writes.Writer.TryWrite(new Packet(Message.Hello).Int(ElevatedProtocol.Version).Text(manifest).ToArray());

        try
        {
            using var welcomeTimeout = CancellationTokenSource.CreateLinkedTokenSource(token);
            welcomeTimeout.CancelAfter(TimeSpan.FromSeconds(30));
            var first = await ReadAsync(pipe, welcomeTimeout.Token);
            if (first?.Type == Message.Refused)
            {
                Log.Warn($"Run as administrator: the helper refused Winshot: {first.Text()}");
                return Outcome.Refused;
            }
            if (first?.Type != Message.Welcome) return Outcome.Disconnected;
            first.Int();
            string helperHash = first.Text();

            if (await NeedsNewHelperAsync(manifest, helperHash))
            {
                writes.Writer.TryWrite(new Packet(Message.UpdateSelf).Text(BundledHelperPath).ToArray());
                var reply = await ReadAsync(pipe, welcomeTimeout.Token);
                if (reply?.Type == Message.Updated)
                {
                    bool replaced = reply.Bool();
                    Log.Info($"Run as administrator: helper update: {reply.Text()}");
                    if (replaced) return Outcome.Replaced;
                }
            }

            lock (Gate)
            {
                _writes = writes;
                _sentStreams = (KeyStream.None, false);
                _connected = true;
            }
            Log.Info("Run as administrator: the helper is connected");
            LowLevelHotkeys.SetRemote(true);
            SyncStreams();

            while (await ReadAsync(pipe, token) is { } message) Dispatch(message);
            return Outcome.Disconnected;
        }
        catch (Exception ex) when (ex is IOException or InvalidDataException or OperationCanceledException or ObjectDisposedException)
        {
            return Outcome.Disconnected;
        }
        finally
        {
            bool wasConnected;
            lock (Gate)
            {
                wasConnected = _connected;
                _connected = false;
                _writes = null;
            }
            writes.Writer.TryComplete();
            if (wasConnected)
            {
                LowLevelHotkeys.SetRemote(false);
                Log.Info("Run as administrator: the helper disconnected");
            }
        }
    }

    private static void Dispatch(Reader message)
    {
        switch (message.Type)
        {
            case Message.Hotkey:
                LowLevelHotkeys.FireRemote(message.Int());
                break;
            case Message.Key:
            {
                uint msg = (uint)message.Int();
                var data = new byte[24]; // KBDLLHOOKSTRUCT: vkCode, scanCode, flags, time, dwExtraInfo
                for (int offset = 0; offset < 16; offset += 4) BitConverter.TryWriteBytes(data.AsSpan(offset), message.Int());
                Action<uint, byte[]>[] handlers;
                uint vk = BitConverter.ToUInt32(data, 0);
                lock (Gate) handlers = KeySubscribers.Where(s => s.Mode == KeyStream.All || vk == 0x1B).Select(s => s.Handler).ToArray();
                foreach (var handler in handlers) Invoke(handler, msg, data);
                break;
            }
            case Message.Mouse:
            {
                uint msg = (uint)message.Int();
                var data = new byte[32]; // MSLLHOOKSTRUCT: pt.x, pt.y, mouseData, flags, time, (padding), dwExtraInfo
                for (int offset = 0; offset < 20; offset += 4) BitConverter.TryWriteBytes(data.AsSpan(offset), message.Int());
                Action<uint, byte[]>[] handlers;
                lock (Gate) handlers = [.. MouseSubscribers];
                foreach (var handler in handlers) Invoke(handler, msg, data);
                break;
            }
            case Message.Note:
                Log.Info($"Run as administrator: {message.Text()}");
                break;
        }
    }

    private static void Invoke(Action<uint, byte[]> handler, uint message, byte[] data)
    {
        try { handler(message, data); }
        catch (Exception ex) { Log.Error("Run as administrator: an input handler failed", ex); }
    }

    /// <summary>True when the running helper isn't the one this release ships and Winshot's copy is.</summary>
    private static async Task<bool> NeedsNewHelperAsync(string manifest, string helperHash)
    {
        try
        {
            var (_, files) = ReadSignedManifest(manifest, UpdateVerification.TrustedPublicKeys);
            if (!files.TryGetValue(HelperFileName, out var expected) || expected.Sha256 == helperHash) return false;
            return await Task.Run(() => VerifyInstalledFiles(files, AppPaths.InstallDirectory, [HelperFileName]) is null);
        }
        catch (Exception ex) when (ex is InvalidDataException or System.Text.Json.JsonException or KeyNotFoundException or InvalidOperationException)
        {
            return false;
        }
    }

    private static int RunSchTasks(string arguments)
    {
        using var process = Process.Start(new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "schtasks.exe"), arguments)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        });
        if (process is null) return -1;
        process.StandardOutput.ReadToEnd();
        process.StandardError.ReadToEnd();
        process.WaitForExit();
        return process.ExitCode;
    }

    private static string? ClientPath(NamedPipeServerStream pipe)
    {
        if (!GetNamedPipeClientProcessId(pipe.SafePipeHandle.DangerousGetHandle(), out uint pid)) return null;
        nint process = OpenProcess(0x1000 /* PROCESS_QUERY_LIMITED_INFORMATION */, false, pid);
        if (process == 0) return null;
        try
        {
            var buffer = new char[32768];
            uint size = (uint)buffer.Length;
            return QueryFullProcessImageName(process, 0, buffer, ref size) ? new string(buffer, 0, (int)size) : null;
        }
        finally { CloseHandle(process); }
    }

    private static bool TokenIsLimitedAdministrator()
    {
        try
        {
            using var identity = WindowsIdentity.GetCurrent();
            var buffer = Marshal.AllocHGlobal(4);
            try
            {
                return GetTokenInformation(identity.Token, 18 /* TokenElevationType */, buffer, 4, out _) &&
                    Marshal.ReadInt32(buffer) == 3; // TokenElevationTypeLimited
            }
            finally { Marshal.FreeHGlobal(buffer); }
        }
        catch (Exception ex)
        {
            Log.Warn($"Run as administrator: couldn't read the account type: {ex.Message}");
            return false;
        }
    }

    private sealed class Subscription(Action dispose) : IDisposable
    {
        private Action? _dispose = dispose;
        public void Dispose() => Interlocked.Exchange(ref _dispose, null)?.Invoke();
    }

    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool GetNamedPipeClientProcessId(nint pipe, out uint pid);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern nint OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll")] private static extern bool CloseHandle(nint handle);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool QueryFullProcessImageName(nint process, uint flags, [Out] char[] name, ref uint size);
    [DllImport("advapi32.dll", SetLastError = true)]
    private static extern bool GetTokenInformation(nint token, int cls, nint info, int length, out int returned);
}
