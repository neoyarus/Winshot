#if !OFFLINE
using System.Security.Cryptography;
using System.Text;

namespace Winshot.Tests.Intelligence;

public sealed class UploadPayloadTests : IDisposable
{
    private readonly DirectoryInfo _scratch = Directory.CreateTempSubdirectory("winshot-payload-tests-");

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void DataAndFilesStreamTheSameBytesInBoundedChunks(bool file)
    {
        var bytes = new byte[3 * UploadPayload.ChunkSize + 19];
        new Random(17).NextBytes(bytes);
        var path = Path.Combine(_scratch.FullName, "capture.mp4");
        File.WriteAllBytes(path, bytes);
        UploadPayload payload = file ? new UploadPayload.File(path) : new UploadPayload.Data(bytes);
        using var streamed = new MemoryStream();
        payload.ForEachChunk(chunk =>
        {
            Assert.InRange(chunk.Length, 1, UploadPayload.ChunkSize);
            streamed.Write(chunk.Span);
        });
        Assert.Equal(bytes.LongLength, payload.ByteCount);
        Assert.Equal(bytes, streamed.ToArray());
        Assert.Equal(Convert.ToHexStringLower(SHA256.HashData(bytes)), payload.Sha256Hex());
        var destination = Path.Combine(_scratch.FullName, "copy.mp4");
        Assert.Equal(destination, payload.Write(destination));
        Assert.Equal(bytes, File.ReadAllBytes(destination));
    }

    [Fact]
    public void EmptyAndMissingPayloadsBehaveDifferently()
    {
        var empty = new UploadPayload.Data([]);
        empty.ForEachChunk(_ => Assert.Fail("Empty payload yielded bytes."));
        Assert.Equal("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", empty.Sha256Hex());
        var missing = new UploadPayload.File(Path.Combine(_scratch.FullName, "missing"));
        Assert.Null(missing.ByteCount);
        Assert.Throws<FileNotFoundException>(() => missing.Sha256Hex());
    }

    [Fact]
    public void InlineAndStreamedMultipartHaveTheSameSizeAndWireFormat()
    {
        var destination = Path.Combine(_scratch.FullName, "related");
        File.WriteAllText(destination, "previous content");
        var metadata = """{"name":"clip.mp4"}"""u8.ToArray();
        byte[] bytes = [0, 1, 2, 3, 255];
        MultipartBodyWriter.WriteRelatedBody(metadata, "video/mp4", "fixture", new UploadPayload.Data(bytes), destination);
        var expected = Encoding.UTF8.GetBytes("--fixture\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n")
            .Concat(metadata).Concat(Encoding.UTF8.GetBytes("\r\n--fixture\r\nContent-Type: video/mp4\r\n\r\n"))
            .Concat(bytes).Concat(Encoding.UTF8.GetBytes("\r\n--fixture--\r\n")).ToArray();
        Assert.Equal(expected, File.ReadAllBytes(destination));

        using var source = new PreparedUploadBody(new UploadPayload.Data(bytes));
        using var prepared = new PreparedUploadBody(source, metadata, "video/mp4", "fixture");
        Assert.Equal(expected.LongLength, prepared.ByteCount);
        Assert.Equal(expected, File.ReadAllBytes(prepared.Url));
    }

    [Fact]
    public void FailedBuildDeletesPartialFile()
    {
        var path = Path.Combine(_scratch.FullName, "partial");
        Assert.Throws<IOException>(() => MultipartBodyWriter.Write(path, append =>
        {
            append(new byte[4096]);
            throw new IOException("fixture failure");
        }));
        Assert.False(File.Exists(path));
    }

    [Fact]
    public void PreparedBodyOutlivesSourceChangesAndDeletesItsTemporaryFile()
    {
        var source = Path.Combine(_scratch.FullName, "source.mp4");
        byte[] bytes = new byte[3 * UploadPayload.ChunkSize + 19];
        new Random(29).NextBytes(bytes);
        File.WriteAllBytes(source, bytes);
        string path;
        using (var prepared = new PreparedUploadBody(new UploadPayload.File(source)))
        {
            path = prepared.Url;
            File.WriteAllText(source, "replacement");
            File.Delete(source);
            Assert.Equal(bytes, File.ReadAllBytes(path));
            Assert.Equal(bytes.LongLength, prepared.ByteCount);
            Assert.Equal(Convert.ToHexStringLower(SHA256.HashData(bytes)), prepared.Sha256);
        }
        Assert.False(File.Exists(path));
    }

    public void Dispose() => _scratch.Delete(recursive: true);
}

public sealed class UploadConfigurationTests
{
    private static readonly S3Uploader.Config Valid = new("https://fixture.invalid", "us-east-1", "test",
        "fixture-key", "fixture-secret", "", "", false);

    [Fact]
    public void AllRequiredFieldsMustBeSetAndEmptyRegionFallsBack()
    {
        Assert.True(Valid.IsValid);
        foreach (var settings in new[] { Valid with { Endpoint = "" }, Valid with { Bucket = "" },
                     Valid with { AccessKeyID = "" }, Valid with { SecretAccessKey = "" } })
            Assert.False(settings.IsValid);
        Assert.Equal("auto", (Valid with { Region = "  " }).EffectiveRegion);
        Assert.Equal("eu-west-2", (Valid with { Region = " eu-west-2 " }).EffectiveRegion);
    }

    [Fact]
    public void DateExpansionUsesLocalGregorianCalendarAndPreservesOtherPlaceholders()
    {
        var west = TimeZoneInfo.CreateCustomTimeZone("fixture", TimeSpan.FromHours(-2), "fixture", "fixture");
        var instant = new DateTimeOffset(2024, 3, 1, 1, 0, 0, TimeSpan.Zero);
        Assert.Equal("root//2024/02/29/{unknown}/", S3Uploader.Config.ExpandDatePlaceholders(
            "root//{year}/{month}/{day}/{unknown}/", instant, west));
        Assert.Equal("2023/12/31", S3Uploader.Config.ExpandDatePlaceholders(
            "{year}/{month}/{day}", new DateTimeOffset(2024, 1, 1, 0, 0, 0, TimeSpan.Zero), west));
        Assert.Equal("  /literal// ", S3Uploader.Config.ExpandDatePlaceholders("  /literal// ", instant, west));
    }
}
#endif
