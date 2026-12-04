using System.Buffers.Binary;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using static Winshot.ElevatedProtocol;

namespace Winshot.Tests.App;

public class ElevatedProtocolTests
{
    [Fact]
    public async Task PacketsRoundTripBackToBackUntilCleanEndOfStream()
    {
        const string text = "Здымак – 日本語 📷";
        const long windowHandle = 0x1_2345_6789;
        using var stream = new MemoryStream();
        stream.Write(new Packet(Message.Hello).Int(ElevatedProtocol.Version).Text(text).ToArray());
        stream.Write(new Packet(Message.SetStreams).Byte((byte)KeyStream.All).Bool(true).ToArray());
        stream.Write(new Packet(Message.Activate).Long(windowHandle).ToArray());
        stream.Write(new Packet(Message.Updated).Bool(false).Text("").ToArray());
        stream.Position = 0;

        var hello = Assert.IsType<Reader>(await ReadAsync(stream, CancellationToken.None));
        Assert.Equal(Message.Hello, hello.Type);
        Assert.Equal(ElevatedProtocol.Version, hello.Int());
        Assert.Equal(text, hello.Text());

        var streams = Assert.IsType<Reader>(await ReadAsync(stream, CancellationToken.None));
        Assert.Equal(Message.SetStreams, streams.Type);
        Assert.Equal((byte)KeyStream.All, streams.Byte());
        Assert.True(streams.Bool());

        var activate = Assert.IsType<Reader>(await ReadAsync(stream, CancellationToken.None));
        Assert.Equal(Message.Activate, activate.Type);
        Assert.Equal(windowHandle, activate.Long());

        var updated = Assert.IsType<Reader>(await ReadAsync(stream, CancellationToken.None));
        Assert.Equal(Message.Updated, updated.Type);
        Assert.False(updated.Bool());
        Assert.Equal("", updated.Text());

        Assert.Null(await ReadAsync(stream, CancellationToken.None));
    }

    [Theory]
    [InlineData(0)]
    [InlineData(-1)]
    [InlineData(MaxMessageBytes + 1)]
    public async Task ReadAsyncRejectsInvalidMessageLengths(int length)
    {
        byte[] header = new byte[sizeof(int)];
        BinaryPrimitives.WriteInt32LittleEndian(header, length);
        using var stream = new MemoryStream(header);

        await Assert.ThrowsAsync<InvalidDataException>(() => ReadAsync(stream, CancellationToken.None));
    }

    [Theory]
    [InlineData(sizeof(int) - 1)]
    [InlineData(sizeof(int))]
    [InlineData(sizeof(int) + 1)]
    public async Task ReadAsyncThrowsWhenTheHeaderOrBodyIsTruncated(int bytesAvailable)
    {
        byte[] packet = new Packet(Message.Hotkey).Int(42).ToArray();
        using var stream = new MemoryStream(packet, 0, bytesAvailable, writable: false);

        await Assert.ThrowsAsync<EndOfStreamException>(() => ReadAsync(stream, CancellationToken.None));
    }

    [Fact]
    public void ReaderRejectsFieldsPastTheEndOfTheBody()
    {
        var reader = new Reader([(byte)Message.Note]);

        Assert.Throws<InvalidDataException>(() => reader.Int());
        Assert.Throws<InvalidDataException>(() => reader.Long());
        Assert.Throws<InvalidDataException>(() => reader.Bool());
        Assert.Throws<InvalidDataException>(() => reader.Byte());
        Assert.Throws<InvalidDataException>(() => reader.Text());
    }

    [Theory]
    [InlineData(-1)]
    [InlineData(2)]
    [InlineData(int.MaxValue)]
    public void ReaderRejectsInvalidTextLengths(int declaredLength)
    {
        byte[] body = [(byte)Message.Note, 0, 0, 0, 0, (byte)'a'];
        BinaryPrimitives.WriteInt32LittleEndian(body.AsSpan(1), declaredLength);
        var reader = new Reader(body);

        Assert.Throws<InvalidDataException>(() => reader.Text());
    }

    [Theory]
    [InlineData(0x41u, ModControl)]
    [InlineData(0x41u, ModControl | ModShift)]
    [InlineData(0x41u, ModAlt)]
    [InlineData(0x41u, ModAlt | ModShift)]
    [InlineData(0x41u, ModWin)]
    [InlineData(0x41u, ModWin | ModShift)]
    [InlineData(0x41u, ModControl | ModAlt | ModWin | ModShift)]
    public void IsAllowedHotkeyAcceptsControlAltAndWinChords(uint key, uint modifiers) =>
        Assert.True(IsAllowedHotkey(key, modifiers));

    [Fact]
    public void IsAllowedHotkeyAcceptsBarePrintScreenAndFunctionKeys()
    {
        Assert.True(IsAllowedHotkey(0x2C, 0));
        for (uint key = 0x70; key <= 0x87; key++)
            Assert.True(IsAllowedHotkey(key, 0), $"Function key 0x{key:X2} should be allowed.");
    }

    [Theory]
    [InlineData(0x41u, 0u)]
    [InlineData(0x41u, ModShift)]
    [InlineData(0x6Fu, 0u)]
    [InlineData(0x88u, 0u)]
    [InlineData(0x10u, ModControl)]
    [InlineData(0x11u, ModControl)]
    [InlineData(0x12u, ModControl)]
    [InlineData(0x5Bu, ModControl)]
    [InlineData(0x5Cu, ModControl)]
    [InlineData(0xA0u, ModControl)]
    [InlineData(0xA1u, ModControl)]
    [InlineData(0xA2u, ModControl)]
    [InlineData(0xA3u, ModControl)]
    [InlineData(0xA4u, ModControl)]
    [InlineData(0xA5u, ModControl)]
    [InlineData(0u, ModControl)]
    [InlineData(0xFFu, ModControl)]
    [InlineData(0x41u, ModControl | 0x10u)]
    [InlineData(0x2Cu, 0x4000u)]
    public void IsAllowedHotkeyRejectsUnsupportedKeysAndModifiers(uint key, uint modifiers) =>
        Assert.False(IsAllowedHotkey(key, modifiers));

    [Theory]
    [InlineData(-20, 1)]
    [InlineData(-20, 50)]
    [InlineData(-1, 25)]
    [InlineData(1, 25)]
    [InlineData(20, 1)]
    [InlineData(20, 50)]
    public void IsValidWheelAcceptsNotchesAndCountsInRange(int notches, int count) =>
        Assert.True(IsValidWheel(notches, count));

    [Theory]
    [InlineData(-21, 1)]
    [InlineData(21, 1)]
    [InlineData(0, 1)]
    [InlineData(1, 0)]
    [InlineData(-1, 51)]
    public void IsValidWheelRejectsZeroNotchesAndOutOfRangeValues(int notches, int count) =>
        Assert.False(IsValidWheel(notches, count));

    [Fact]
    public void ReadSignedManifestVerifiesSignatureAndNormalizesFileKeysAndHashes()
    {
        const string version = "2.0.0";
        var launcher = Entry("Winshot.exe", "launcher");
        var model = Entry(@"Resources\Models\m.onnx", "model");
        string manifest = CreateManifest(version, launcher, model);
        using var key = ECDsa.Create(ECCurve.NamedCurves.nistP256);
        using var otherKey = ECDsa.Create(ECCurve.NamedCurves.nistP256);
        string publicKey = Convert.ToBase64String(key.ExportSubjectPublicKeyInfo());
        string signature = Sign(manifest, key);
        string envelope = Envelope(manifest, signature);

        var actual = ReadSignedManifest(envelope, [publicKey]);
        Assert.Equal(version, actual.Version);
        Assert.Equal(2, actual.Files.Count);
        Assert.Equal(launcher, actual.Files["winshot.exe"]);
        Assert.Equal(model, actual.Files["resources/models/M.ONNX"]);
        Assert.Contains("Resources/Models/m.onnx", actual.Files.Keys);

        string modified = Envelope(CreateManifest("2.0.1", launcher, model), signature);
        Assert.Throws<InvalidDataException>(() => ReadSignedManifest(modified, [publicKey]));

        string signedByOtherKey = Envelope(manifest, Sign(manifest, otherKey));
        Assert.Throws<InvalidDataException>(() => ReadSignedManifest(signedByOtherKey, [publicKey]));

        string oversized = envelope.PadRight(MaxMessageBytes + 1);
        Assert.Throws<InvalidDataException>(() => ReadSignedManifest(oversized, [publicKey]));
    }

    [Fact]
    public void VerifyInstalledFilesReportsMissingOrModifiedFiles()
    {
        var install = Directory.CreateTempSubdirectory("winshot-elevated-protocol-tests-");
        try
        {
            var launcher = Entry("Winshot.exe", "launcher");
            var app = Entry("Winshot.dll", "app");
            string appPath = Path.Combine(install.FullName, app.Path);
            File.WriteAllText(Path.Combine(install.FullName, launcher.Path), "launcher");
            File.WriteAllText(appPath, "app");
            var files = new Dictionary<string, SignedFile> { [launcher.Path] = launcher, [app.Path] = app };

            Assert.Null(VerifyInstalledFiles(files, install.FullName, VerifiedWinshotFiles));

            files[app.Path] = app with { Size = app.Size + 1 };
            Assert.Contains("Winshot.dll doesn't match", VerifyInstalledFiles(files, install.FullName, VerifiedWinshotFiles));
            files[app.Path] = app;

            File.WriteAllText(appPath, "bad");
            Assert.Contains("Winshot.dll doesn't match", VerifyInstalledFiles(files, install.FullName, VerifiedWinshotFiles));

            File.Delete(appPath);
            Assert.Contains("Winshot.dll can't be read", VerifyInstalledFiles(files, install.FullName, VerifiedWinshotFiles));

            files.Remove(launcher.Path);
            Assert.Contains("Winshot.exe isn't in the release manifest", VerifyInstalledFiles(files, install.FullName, [launcher.Path]));
        }
        finally
        {
            install.Delete(recursive: true);
        }
    }

    [Fact]
    public void PipeAndTaskNamesIncludeTheUserSidAndThePipeIncludesTheSession()
    {
        const string sid = "S-1-5-21-123456789-234567890-345678901-1001";

        Assert.Equal($"Winshot.Elevated.{sid}.42", PipeName(sid, 42));
        Assert.Equal($@"\Winshot\Run as administrator {sid}", TaskName(sid));
    }

    private static SignedFile Entry(string path, string contents)
    {
        byte[] bytes = Encoding.UTF8.GetBytes(contents);
        return new SignedFile(path, bytes.LongLength, Convert.ToHexStringLower(SHA256.HashData(bytes)));
    }

    private static string CreateManifest(string version, params SignedFile[] files) =>
        JsonSerializer.Serialize(new
        {
            version,
            files = files.Select(file => new { path = file.Path, size = file.Size, sha256 = file.Sha256.ToUpperInvariant() }),
        });

    private static string Sign(string manifest, ECDsa key) =>
        Convert.ToBase64String(key.SignData(Encoding.UTF8.GetBytes(manifest), HashAlgorithmName.SHA256,
            DSASignatureFormat.IeeeP1363FixedFieldConcatenation));

    private static string Envelope(string manifest, string signature) => JsonSerializer.Serialize(new { manifest, signature });
}
