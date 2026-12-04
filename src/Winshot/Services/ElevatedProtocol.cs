using System.Buffers.Binary;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace Winshot;

/// <summary>
/// "Run as administrator": Windows hides input aimed at apps running as administrator (Task Manager, an admin
/// terminal) from programs that aren't, so Winshot's keyboard hook, PrtScn, keystroke and click overlays and scroll
/// capture stop working over them. Winshot-Elevated.exe runs as administrator through a scheduled task the user
/// approved once, watches input for Winshot and sends it back; Winshot itself keeps running with normal rights.
///
/// Winshot creates the pipe (<see cref="PipeName"/>); the helper connects, checks that the server is Winshot.exe from
/// the folder its task names, and that Winshot.exe and Winshot.dll match the signed release manifest Winshot sends
/// (<see cref="VerifyInstalledFiles"/>), and refuses otherwise. The helper never does anything as administrator on
/// Winshot's behalf beyond moving the pointer, turning the wheel and focusing Winshot's own windows, so a tampered
/// Winshot can't use it to gain administrator rights. Shared with src/Winshot.Elevated (NativeAOT): no reflection, no Winshot types.
/// A helper ignores messages it doesn't know, so newer requests only need an older helper to be replaced.
///
/// Messages are length-prefixed: int32 length (little endian) of what follows, a <see cref="Message"/> byte, fields.
/// Hello, Welcome, Refused, UpdateSelf and Updated must never change, so any Winshot can update any helper.
/// </summary>
internal static class ElevatedProtocol
{
    public const int Version = 1;
    public const string HelperFileName = "Winshot-Elevated.exe";
    public const int MaxMessageBytes = 4 << 20;
    public const int MaxHotkeys = 64;
    /// <summary>Marks input the helper sends itself, so its own hooks ignore it.</summary>
    public const long InjectedMarker = 0x57534832; // "WSH2"

    public static string PipeName(string userSid, int sessionId) => $"Winshot.Elevated.{userSid}.{sessionId}";

    public static string TaskName(string userSid) => $@"\Winshot\Run as administrator {userSid}";

    public static string HelperDirectory =>
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "Winshot");

    public static string InstalledHelperPath => Path.Combine(HelperDirectory, HelperFileName);

    public enum Message : byte
    {
        // Winshot → helper
        Hello = 1,          // int protocol version, string signed release manifest (winshot-update.json)
        SetHotkeys = 2,     // int count, then per hotkey: int id, int virtual key, int modifiers (Alt 1, Ctrl 2, Shift 4, Win 8)
        SuspendHotkeys = 3, // bool (while Settings records a shortcut)
        SetStreams = 4,     // byte KeyStream, bool mouse buttons and wheel
        Wheel = 5,          // int x, int y (physical pixels), bool horizontal, int notches, int count
        Activate = 6,       // long window handle (must belong to Winshot)
        UpdateSelf = 7,     // string path of the new Winshot-Elevated.exe in Winshot's folder
        MoveCursor = 8,     // int x, int y (physical pixels): scroll capture parks the pointer off the content
        // helper → Winshot
        Welcome = 64,       // int protocol version, string SHA-256 (hex) of the running helper
        Refused = 65,       // string reason
        Hotkey = 66,        // int id
        Key = 67,           // int message, int virtual key, int scan code, int flags, int time
        Mouse = 68,         // int message, int x, int y, int mouse data, int flags, int time
        Updated = 69,       // bool replaced, string detail
        Note = 70,          // string, for Winshot's log
    }

    /// <summary>Which key presses in administrator windows Winshot wants: none, only Esc (scroll capture's cancel),
    /// or all of them (the keystroke overlay while recording).</summary>
    public enum KeyStream : byte { None = 0, Escape = 1, All = 2 }

    public const uint ModAlt = 1, ModControl = 2, ModShift = 4, ModWin = 8;

    /// <summary>Shortcuts the helper will claim: a key with Ctrl, Alt or Win, or one that works alone (PrtScn, F1-F24).
    /// Shift-only chords stay with Winshot's own hook, so the helper can't be turned into a reader of typed text.</summary>
    public static bool IsAllowedHotkey(uint virtualKey, uint modifiers) =>
        virtualKey is > 0 and < 0xFF &&
        virtualKey is not (0x10 or 0x11 or 0x12 or 0x5B or 0x5C or >= 0xA0 and <= 0xA5) &&
        (modifiers & ~(ModAlt | ModControl | ModShift | ModWin)) == 0 &&
        ((modifiers & (ModAlt | ModControl | ModWin)) != 0 || virtualKey == 0x2C || virtualKey is >= 0x70 and <= 0x87);

    public static bool IsValidWheel(int notches, int count) => notches is >= -20 and <= 20 && notches != 0 && count is >= 1 and <= 50;

    // MARK: - Release manifest checks

    /// <summary>A file the signed release manifest lists.</summary>
    public readonly record struct SignedFile(string Path, long Size, string Sha256);

    /// <summary>
    /// Reads a signed winshot-update.json envelope ({manifest, signature}) and returns its version and files, or
    /// throws when the signature doesn't verify against <paramref name="publicKeys"/>. JsonDocument only (NativeAOT).
    /// </summary>
    public static (string Version, IReadOnlyDictionary<string, SignedFile> Files) ReadSignedManifest(string envelope, IEnumerable<string> publicKeys)
    {
        if (envelope.Length > MaxMessageBytes) throw new InvalidDataException("The release manifest is too large.");
        string manifest, signature;
        using (var outer = JsonDocument.Parse(envelope))
        {
            manifest = outer.RootElement.GetProperty("manifest").GetString() ?? "";
            signature = outer.RootElement.GetProperty("signature").GetString() ?? "";
        }
        if (!UpdateVerification.VerifyData(Encoding.UTF8.GetBytes(manifest), signature, publicKeys))
            throw new InvalidDataException("The release manifest's signature doesn't verify.");

        using var document = JsonDocument.Parse(manifest);
        var root = document.RootElement;
        string version = root.GetProperty("version").GetString() ?? "";
        var files = new Dictionary<string, SignedFile>(StringComparer.OrdinalIgnoreCase);
        foreach (var file in root.GetProperty("files").EnumerateArray())
        {
            string path = file.GetProperty("path").GetString() ?? "";
            files[path.Replace('\\', '/')] = new SignedFile(path, file.GetProperty("size").GetInt64(),
                (file.GetProperty("sha256").GetString() ?? "").ToLowerInvariant());
        }
        return (version, files);
    }

    /// <summary>The names whose bytes decide what Winshot does: the launcher and the app's code.</summary>
    public static readonly string[] VerifiedWinshotFiles = ["Winshot.exe", "Winshot.dll"];

    /// <summary>Null when every one of <paramref name="names"/> in <paramref name="directory"/> matches the manifest,
    /// else the reason it doesn't.</summary>
    public static string? VerifyInstalledFiles(IReadOnlyDictionary<string, SignedFile> files, string directory, IEnumerable<string> names)
    {
        foreach (string name in names)
        {
            if (!files.TryGetValue(name, out var expected)) return $"{name} isn't in the release manifest";
            string path = Path.Combine(directory, name);
            byte[] bytes;
            try { bytes = ReadSmallFile(path, 512L << 20); }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { return $"{name} can't be read: {ex.Message}"; }
            if (bytes.LongLength != expected.Size || Sha256Hex(bytes) != expected.Sha256) return $"{name} doesn't match the release manifest";
        }
        return null;
    }

    public static string Sha256Hex(ReadOnlySpan<byte> bytes) => Convert.ToHexStringLower(SHA256.HashData(bytes));

    /// <summary>Reads a whole file into memory (so what is checked is exactly what is used) up to a size limit.</summary>
    public static byte[] ReadSmallFile(string path, long maxBytes)
    {
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
        if (stream.Length > maxBytes) throw new IOException($"{Path.GetFileName(path)} is too large.");
        var bytes = new byte[stream.Length];
        stream.ReadExactly(bytes);
        return bytes;
    }

    // MARK: - Framing

    public sealed class Packet
    {
        private readonly MemoryStream _stream = new();

        public Packet(Message type)
        {
            _stream.Write([0, 0, 0, 0]);
            _stream.WriteByte((byte)type);
        }

        public Packet Int(int value)
        {
            Span<byte> bytes = stackalloc byte[4];
            BinaryPrimitives.WriteInt32LittleEndian(bytes, value);
            _stream.Write(bytes);
            return this;
        }

        public Packet Long(long value)
        {
            Span<byte> bytes = stackalloc byte[8];
            BinaryPrimitives.WriteInt64LittleEndian(bytes, value);
            _stream.Write(bytes);
            return this;
        }

        public Packet Bool(bool value) => Byte(value ? (byte)1 : (byte)0);

        public Packet Byte(byte value)
        {
            _stream.WriteByte(value);
            return this;
        }

        public Packet Text(string value)
        {
            byte[] bytes = Encoding.UTF8.GetBytes(value);
            Int(bytes.Length);
            _stream.Write(bytes);
            return this;
        }

        public byte[] ToArray()
        {
            byte[] bytes = _stream.ToArray();
            BinaryPrimitives.WriteInt32LittleEndian(bytes, bytes.Length - 4);
            return bytes;
        }
    }

    public sealed class Reader(byte[] body)
    {
        private int _position = 1;

        public Message Type => (Message)body[0];

        private ReadOnlySpan<byte> Take(int count)
        {
            if (count < 0 || count > body.Length - _position) throw new InvalidDataException("Truncated message.");
            var span = body.AsSpan(_position, count);
            _position += count;
            return span;
        }

        public int Int() => BinaryPrimitives.ReadInt32LittleEndian(Take(4));
        public long Long() => BinaryPrimitives.ReadInt64LittleEndian(Take(8));
        public bool Bool() => Take(1)[0] != 0;
        public byte Byte() => Take(1)[0];
        public string Text() => Encoding.UTF8.GetString(Take(Int()));
    }

    /// <summary>Reads the next message, or null at the end of the stream.</summary>
    public static async Task<Reader?> ReadAsync(Stream stream, CancellationToken token)
    {
        var header = new byte[4];
        if (!await ReadExactlyAsync(stream, header, token)) return null;
        int length = BinaryPrimitives.ReadInt32LittleEndian(header);
        if (length < 1 || length > MaxMessageBytes) throw new InvalidDataException($"Bad message length {length}.");
        var body = new byte[length];
        if (!await ReadExactlyAsync(stream, body, token)) throw new EndOfStreamException("The other side closed the connection mid-message.");
        return new Reader(body);
    }

    private static async Task<bool> ReadExactlyAsync(Stream stream, byte[] buffer, CancellationToken token)
    {
        int done = 0;
        while (done < buffer.Length)
        {
            int read = await stream.ReadAsync(buffer.AsMemory(done), token);
            if (read == 0)
            {
                if (done == 0) return false;
                throw new EndOfStreamException("The other side closed the connection mid-message.");
            }
            done += read;
        }
        return true;
    }
}
