using System.IO.Pipes;
using System.Threading.Channels;
using static Winshot.ElevatedProtocol;

namespace Winshot.Elevated;

/// <summary>
/// <c>--serve "&lt;Winshot.exe&gt;"</c>, started by the scheduled task. Connects to the pipe Winshot created for this
/// user and session, checks that the other end is that Winshot.exe running as this user and that its files match
/// the signed release manifest it sends, then serves it until it quits. A Winshot that restarts (an update, Restart)
/// gets a few seconds to come back before the helper exits.
/// </summary>
internal static class Server
{
    private enum Outcome { Disconnected, Exit }

    public static int Run(string winshotExe)
    {
        uint self = Native.GetCurrentProcessId();
        string sid = Native.ProcessUserSid(self) ?? throw new InvalidOperationException("No user SID.");
        uint session = Native.ProcessSession(self);
        string pipe = PipeName(sid, (int)session);
        winshotExe = Path.GetFullPath(winshotExe);
        Setup.RemoveReplacedCopies();

        var deadline = DateTime.UtcNow.AddSeconds(30);
        while (DateTime.UtcNow < deadline)
        {
            // Anonymous: whoever owns the pipe can't impersonate this administrator process.
            using var stream = new NamedPipeClientStream(".", pipe, PipeDirection.InOut, PipeOptions.Asynchronous,
                System.Security.Principal.TokenImpersonationLevel.Anonymous);
            try { stream.Connect(1000); }
            catch (TimeoutException) { continue; }
            catch (IOException) { Thread.Sleep(250); continue; }

            var outcome = Serve(stream, winshotExe, sid, session).GetAwaiter().GetResult();
            if (outcome == Outcome.Exit) return 0;
            deadline = DateTime.UtcNow.AddSeconds(8);
        }
        return 0;
    }

    private static async Task<Outcome> Serve(NamedPipeClientStream stream, string winshotExe, string sid, uint session)
    {
        var writes = Channel.CreateUnbounded<byte[]>(new UnboundedChannelOptions { SingleReader = true });
        void Send(byte[] packet) => writes.Writer.TryWrite(packet);
        var writer = Task.Run(async () =>
        {
            try
            {
                await foreach (var packet in writes.Reader.ReadAllAsync())
                    await stream.WriteAsync(packet);
            }
            catch (IOException) { }
            catch (ObjectDisposedException) { }
        });

        try
        {
            uint server = Native.PipeServerProcess(stream.SafePipeHandle.DangerousGetHandle());
            // Not the expected Winshot.exe: hang up without a word.
            if (server == 0 || CheckServer(server, winshotExe, sid, session) is not null) return Outcome.Exit;
            int clientLevel = Native.ProcessIntegrity(server);

            using var helloTimeout = new CancellationTokenSource(TimeSpan.FromSeconds(15));
            var hello = await ReadAsync(stream, helloTimeout.Token);
            if (hello is null || hello.Type != Message.Hello) return Outcome.Disconnected;
            hello.Int();
            IReadOnlyDictionary<string, SignedFile> files = new Dictionary<string, SignedFile>();
            string? refusal;
            try
            {
                (_, files) = ReadSignedManifest(hello.Text(), UpdateVerification.TrustedPublicKeys);
                refusal = VerifyInstalledFiles(files, Path.GetDirectoryName(winshotExe)!, VerifiedWinshotFiles);
            }
            catch (Exception ex) when (ex is InvalidDataException or System.Text.Json.JsonException or KeyNotFoundException or InvalidOperationException)
            {
                refusal = $"the release manifest can't be read: {ex.Message}";
            }
            // Winshot only takes its shortcuts back from its own hook once this one works.
            if (refusal is null && !Input.Start(server, clientLevel, Send))
            {
                Input.Stop();
                refusal = "the helper's keyboard hook couldn't be installed";
            }
            if (refusal is not null)
            {
                Send(new Packet(Message.Refused).Text(refusal).ToArray());
                return Outcome.Exit;
            }

            Send(new Packet(Message.Welcome).Int(ElevatedProtocol.Version).Text(Setup.OwnSha256()).ToArray());
            try
            {
                while (await ReadAsync(stream, CancellationToken.None) is { } message)
                {
                    if (Handle(message, files, winshotExe, Send)) return Outcome.Exit;
                }
            }
            finally { Input.Stop(); }
            return Outcome.Disconnected;
        }
        catch (Exception ex) when (ex is IOException or InvalidDataException or OperationCanceledException or ObjectDisposedException)
        {
            return Outcome.Disconnected;
        }
        finally
        {
            writes.Writer.TryComplete();
            await Task.WhenAny(writer, Task.Delay(2000));
        }
    }

    /// <summary>Null when the pipe's server is the expected Winshot.exe running as this user in this session.</summary>
    private static string? CheckServer(uint pid, string winshotExe, string sid, uint session)
    {
        string? path = Native.ProcessImagePath(pid);
        if (path is null || !string.Equals(Path.GetFullPath(path), winshotExe, StringComparison.OrdinalIgnoreCase))
            return $"the pipe belongs to {path ?? "an unknown program"}, not {winshotExe}";
        if (Native.ProcessUserSid(pid) != sid) return "the pipe belongs to another user";
        if (Native.ProcessSession(pid) != session) return "the pipe belongs to another session";
        return null;
    }

    /// <returns>True when the helper should exit (it replaced itself).</returns>
    private static bool Handle(Reader message, IReadOnlyDictionary<string, SignedFile> files, string winshotExe, Action<byte[]> send)
    {
        switch (message.Type)
        {
            case Message.SetHotkeys:
            {
                int count = message.Int();
                if (count is < 0 or > MaxHotkeys) throw new InvalidDataException("Too many hotkeys.");
                var hotkeys = new List<(int, uint, uint)>(count);
                for (int i = 0; i < count; i++)
                {
                    int id = message.Int();
                    uint key = (uint)message.Int(), modifiers = (uint)message.Int();
                    if (IsAllowedHotkey(key, modifiers)) hotkeys.Add((id, key, modifiers));
                }
                Input.SetHotkeys(hotkeys);
                return false;
            }
            case Message.SuspendHotkeys:
                Input.Suspend(message.Bool());
                return false;
            case Message.SetStreams:
            {
                byte keys = message.Byte();
                Input.SetStreams(keys <= (byte)KeyStream.All ? (KeyStream)keys : KeyStream.None, message.Bool());
                return false;
            }
            case Message.Wheel:
            {
                int x = message.Int(), y = message.Int();
                bool horizontal = message.Bool();
                Input.Wheel(x, y, horizontal, message.Int(), message.Int());
                return false;
            }
            case Message.Activate:
                Input.Activate((nint)message.Long());
                return false;
            case Message.MoveCursor:
            {
                int x = message.Int(), y = message.Int();
                Native.SetCursorPos(x, y);
                return false;
            }
            case Message.UpdateSelf:
            {
                var (replaced, detail) = Setup.ReplaceSelf(message.Text(), files, Path.GetDirectoryName(winshotExe)!);
                send(new Packet(Message.Updated).Bool(replaced).Text(detail).ToArray());
                return replaced;
            }
            default:
                return false;
        }
    }
}
