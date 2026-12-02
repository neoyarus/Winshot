#if !OFFLINE
using System.Net;
using System.Net.Http;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace Winshot.Tests.Intelligence;

[Collection(ServicesDefaultsCollection.Name)]
public sealed class DriveFolderNameTests : IDisposable
{
    private readonly ServicesTestDefaults _defaults = new();
    private readonly DirectoryInfo _scratch = Directory.CreateTempSubdirectory("winshot-drive-folder-tests-");

    public void Dispose()
    {
        _defaults.Dispose();
        _scratch.Delete(recursive: true);
    }

    [Theory]
    [InlineData(null, "winshot")]
    [InlineData("   ", "winshot")]
    [InlineData(" Shots ", "Shots")]
    public async Task UploadsGoToTheConfiguredFolderOrLowercaseWinshot(string? configured, string expected)
    {
        if (configured != null) Defaults.Set("gdriveFolderName", configured);
        string? searched = null, created = null;
        using var http = new HttpClient(new LocalHttpFixture((request, body, _) =>
        {
            string reply;
            switch (request.RequestUri!.AbsolutePath)
            {
                case "/drive/v3/files" when request.Method == HttpMethod.Get:
                    searched = Uri.UnescapeDataString(request.RequestUri.Query);
                    reply = """{"files":[]}""";
                    break;
                case "/drive/v3/files":
                    created = JsonDocument.Parse(body).RootElement.GetProperty("name").GetString();
                    reply = """{"id":"folder-id"}""";
                    break;
                case "/drive/v3/files/generateIds":
                    reply = """{"ids":["file-id"]}""";
                    break;
                case "/upload/drive/v3/files":
                    reply = """{"id":"file-id"}""";
                    break;
                default:
                    throw new InvalidOperationException(request.RequestUri.AbsolutePath);
            }
            return Task.FromResult(LocalHttpFixture.Reply(HttpStatusCode.OK, reply));
        }));

        await Drive(http).UploadAsync(new UploadPayload.Data(Encoding.UTF8.GetBytes("png")), "shot.png", "image/png");

        Assert.Contains($"name='{expected}'", searched);
        Assert.Equal(expected, created);
    }

    private GoogleDriveUploader Drive(HttpClient http)
    {
        string tokensFile = Path.Combine(_scratch.FullName, "tokens.bin");
        var tokens = JsonSerializer.SerializeToUtf8Bytes(new
        {
            accessToken = "fixture-access",
            refreshToken = "fixture-refresh",
            expiry = DateTimeOffset.UtcNow.ToUnixTimeSeconds() + 3600,
        });
        File.WriteAllBytes(tokensFile, ProtectedData.Protect(tokens,
            Encoding.UTF8.GetBytes(IntelligenceUploadSecrets.GoogleDriveRefreshToken), DataProtectionScope.CurrentUser));
        return new GoogleDriveUploader(http, tokensFile, TimeSpan.Zero);
    }
}
#endif
