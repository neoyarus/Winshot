#if !OFFLINE
using System.Collections.Concurrent;
using System.Net;
using System.Net.Http;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace Winshot.Tests.Intelligence;

public sealed class UploadRequestTests : IDisposable
{
    private const string GeneratedLink = "https://drive.google.com/file/d/generated-id/view";
    private const string CredentialsKey = IntelligenceUploadSecrets.GoogleDriveRefreshToken;
    private readonly DirectoryInfo _scratch = Directory.CreateTempSubdirectory("winshot-upload-tests-");
    private string TokensFile => Path.Combine(_scratch.FullName, "tokens.bin");

    private GoogleDriveUploader Drive(HttpClient http, bool expired = false)
    {
        var tokens = JsonSerializer.SerializeToUtf8Bytes(new
        {
            accessToken = "fixture-access",
            refreshToken = "refresh+a&b=c",
            expiry = DateTimeOffset.UtcNow.ToUnixTimeSeconds() + (expired ? -60 : 3600),
        });
        File.WriteAllBytes(TokensFile, ProtectedData.Protect(tokens, Encoding.UTF8.GetBytes(CredentialsKey), DataProtectionScope.CurrentUser));
        return new GoogleDriveUploader(http, TokensFile, TimeSpan.Zero);
    }

    private static string RequestPath(HttpRequestMessage request) => request.RequestUri!.AbsolutePath;
    private static string ReadTokens(string path) =>
        Encoding.UTF8.GetString(ProtectedData.Unprotect(File.ReadAllBytes(path), Encoding.UTF8.GetBytes(CredentialsKey), DataProtectionScope.CurrentUser));
    private static HttpResponseMessage Success(string body) => LocalHttpFixture.Reply(HttpStatusCode.OK, body);
    private static HttpClient Http(Func<HttpRequestMessage, byte[], HttpResponseMessage> reply) =>
        new(new LocalHttpFixture((request, body, _) => Task.FromResult(reply(request, body))));
    private static UploadPayload.Data Bytes(string input) => new(Encoding.UTF8.GetBytes(input));

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task S3SignsTheExactEscapedProxyPathAndBody(bool publicRead)
    {
        byte[] data = "owned bytes"u8.ToArray();
        const string path = "/proxy%20path/shots/folder%2Bname//./a%2Bb%25%3F.mp4";
        var config = new S3Uploader.Config("https://upload.example:9443/proxy path", "us-east-1", "shots",
            "fixture-key", "fixture-secret", "https://cdn.example", "folder+name//.", publicRead);
        using var http = Http((request, body) =>
        {
            Assert.Equal(data, body);
            Assert.Equal(HttpMethod.Put, request.Method);
            Assert.Equal("https://upload.example:9443" + path, request.RequestUri!.AbsoluteUri);
            Assert.Equal("upload.example:9443", request.Headers.Host);
            var digest = Convert.ToHexStringLower(SHA256.HashData(data));
            Assert.Equal(digest, request.Headers.GetValues("X-Amz-Content-Sha256").Single());
            var date = request.Headers.GetValues("X-Amz-Date").Single();
            var signed = new SortedDictionary<string, string>(StringComparer.Ordinal)
            {
                ["host"] = request.Headers.Host!,
                ["content-type"] = request.Content!.Headers.ContentType!.ToString(),
                ["x-amz-content-sha256"] = digest,
                ["x-amz-date"] = date,
            };
            if (publicRead) signed["x-amz-acl"] = Assert.Single(request.Headers.GetValues("x-amz-acl"));
            else Assert.False(request.Headers.Contains("x-amz-acl"));
            var headers = string.Join(';', signed.Keys);
            var canonical = "PUT\n" + path + "\n\n" + string.Concat(signed.Select(pair => pair.Key + ":" + pair.Value + "\n")) +
                "\n" + headers + "\n" + digest;
            var scope = date[..8] + "/us-east-1/s3/aws4_request";
            var signatureKey = Encoding.UTF8.GetBytes("AWS4fixture-secret");
            foreach (var token in scope.Split('/')) signatureKey = HMACSHA256.HashData(signatureKey, Encoding.UTF8.GetBytes(token));
            var stringToSign = $"AWS4-HMAC-SHA256\n{date}\n{scope}\n" +
                Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(canonical)));
            var signature = Convert.ToHexStringLower(HMACSHA256.HashData(signatureKey, Encoding.UTF8.GetBytes(stringToSign)));
            Assert.Equal($"AWS4-HMAC-SHA256 Credential=fixture-key/{scope}, SignedHeaders={headers}, Signature={signature}",
                Assert.Single(request.Headers.GetValues("Authorization")));
            Assert.Equal(data.LongLength, request.Content.Headers.ContentLength);
            return Success("");
        });
        var uploader = new S3Uploader(http, config);
        Assert.Equal("https://cdn.example/folder%2Bname//./a%2Bb%25%3F.mp4",
            await uploader.UploadAsync(new UploadPayload.Data(data), "a+b%?.mp4", "video/mp4;charset=utf-8"));
    }

    [Fact]
    public async Task S3DatePrefixIsIdenticalInRequestAndPublicLink()
    {
        foreach (string suffix in new[] { "", "/" })
        {
            string? received = null;
            using var http = Http((request, _) =>
            {
                received = request.RequestUri!.AbsolutePath;
                Assert.Matches(@"^/shots/folder%2Bname/\d{4}/\d{2}/\d{2}/clip\.mp4$", received);
                return Success("");
            });
            var config = new S3Uploader.Config("https://upload.example", "", "shots", "fixture-key", "fixture-secret",
                "https://cdn.example/", "folder+name/{year}/{month}/{day}" + suffix, false);
            string url = await new S3Uploader(http, config).UploadAsync(Bytes("date"), "clip.mp4", "video/mp4");
            Assert.Equal("https://cdn.example" + received!["/shots".Length..], url);
        }
    }

    [Fact]
    public async Task S3HttpClientSendsTheLiteralObjectPathOnTheWire()
    {
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;
        var config = new S3Uploader.Config($"http://127.0.0.1:{port}/proxy", "auto", "shots",
            "fixture-key", "fixture-secret", "", "a//.", false);
        using var http = new HttpClient(new SocketsHttpHandler { UseProxy = false });
        var upload = new S3Uploader(http, config).UploadAsync(Bytes("fixture-bytes"), "b+c%?.png", "image/png",
            cancellationToken: timeout.Token);
        using var received = await listener.AcceptTcpClientAsync(timeout.Token);
        using var stream = received.GetStream();
        using var reader = new StreamReader(stream, Encoding.ASCII, leaveOpen: true);
        Assert.Equal("PUT /proxy/shots/a//./b%2Bc%25%3F.png HTTP/1.1", await reader.ReadLineAsync(timeout.Token));
        var headers = new List<string>();
        while (await reader.ReadLineAsync(timeout.Token) is { Length: > 0 } header) headers.Add(header);
        Assert.Contains(headers, header => header.Equals("Content-Length: 13", StringComparison.OrdinalIgnoreCase));
        var body = new char[13];
        Assert.Equal(body.Length, await reader.ReadBlockAsync(body, timeout.Token));
        Assert.Equal("fixture-bytes", new string(body));
        await stream.WriteAsync("HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"u8.ToArray(), timeout.Token);
        Assert.Equal($"http://127.0.0.1:{port}/proxy/shots/a//./b%2Bc%25%3F.png", await upload);
    }

    [Fact]
    public async Task DriveRetryKeepsOwnedBytesAndPreGeneratedIdAfterSourceDeletion()
    {
        string path = Path.Combine(_scratch.FullName, "source.mp4");
        File.WriteAllText(path, "original video bytes");
        var attempts = new List<byte[]>();
        using var http = Http((request, body) =>
        {
            switch (RequestPath(request))
            {
                case "/drive/v3/files": return Success("""{"files":[{"id":"folder-id"}]}""");
                case "/drive/v3/files/generateIds": return Success("""{"ids":["generated-id"]}""");
                case "/upload/drive/v3/files":
                    attempts.Add(body);
                    var text = Encoding.UTF8.GetString(body);
                    Assert.Contains("original video bytes", text);
                    Assert.Contains("generated-id", text);
                    if (attempts.Count == 1)
                    {
                        File.Delete(path);
                        throw new HttpRequestException("fixture lost response");
                    }
                    return LocalHttpFixture.Reply(HttpStatusCode.Conflict);
                default: throw new InvalidOperationException(RequestPath(request));
            }
        });
        Assert.Equal(GeneratedLink, await Drive(http).UploadAsync(new UploadPayload.File(path), "clip.mp4", "video/mp4"));
        Assert.Equal(2, attempts.Count);
        Assert.Equal(attempts[0], attempts[1]);
    }

    [Fact]
    public async Task DriveRefreshFormEscapesReservedCharactersAndRejectsA401Response()
    {
        using var http = Http((request, body) =>
        {
            Assert.Equal("/token", RequestPath(request));
            Assert.Contains("refresh_token=refresh%2Ba%26b%3Dc", Encoding.UTF8.GetString(body));
            Assert.Equal("application/x-www-form-urlencoded", request.Content!.Headers.ContentType!.MediaType);
            return LocalHttpFixture.Reply(HttpStatusCode.Unauthorized, """{"access_token":"must-not-be-saved"}""");
        });
        var uploader = Drive(http, expired: true);
        await Assert.ThrowsAsync<InvalidOperationException>(() => uploader.UploadAsync(Bytes("video"), "clip.mp4", "video/mp4"));
        Assert.DoesNotContain("must-not-be-saved", ReadTokens(TokensFile));
    }

    [Fact]
    public async Task DriveRefreshesARejectedUploadTokenAndResendsTheSameBody()
    {
        var attempts = new List<byte[]>();
        int refresh = 0;
        using var http = Http((request, body) =>
        {
            switch (RequestPath(request))
            {
                case "/token": refresh++; return Success("""{"access_token":"renewed-token","expires_in":3600}""");
                case "/drive/v3/files": return Success("""{"files":[{"id":"folder-id"}]}""");
                case "/drive/v3/files/generateIds": return Success("""{"ids":["generated-id"]}""");
                case "/upload/drive/v3/files":
                    attempts.Add(body);
                    Assert.Equal(attempts.Count == 1 ? "fixture-access" : "renewed-token", request.Headers.Authorization?.Parameter);
                    return attempts.Count == 1 ? LocalHttpFixture.Reply(HttpStatusCode.Unauthorized) : Success("""{"id":"generated-id"}""");
                default: throw new InvalidOperationException(RequestPath(request));
            }
        });
        Assert.Equal(GeneratedLink, await Drive(http).UploadAsync(Bytes("same bytes"), "clip.mp4", "video/mp4"));
        Assert.Equal(1, refresh);
        Assert.Equal(2, attempts.Count);
        Assert.Equal(attempts[0], attempts[1]);
        Assert.DoesNotContain("renewed-token", Encoding.UTF8.GetString(File.ReadAllBytes(TokensFile)));
        Assert.Contains("renewed-token", ReadTokens(TokensFile));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task SigningOutDuringFolderLookupOrRefreshPreventsStaleContinuation(bool expired)
    {
        var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var unblock = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var returned = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        int requests = 0;
        using var http = new HttpClient(new LocalHttpFixture(async (request, _, _) =>
        {
            Interlocked.Increment(ref requests);
            Assert.Equal(expired ? "/token" : "/drive/v3/files", RequestPath(request));
            entered.SetResult();
            await unblock.Task;
            returned.SetResult();
            return Success(expired ? """{"access_token":"obsolete-access","expires_in":3600}""" :
                """{"files":[{"id":"old-account-folder"}]}""");
        }));
        var uploader = Drive(http, expired);
        var upload = uploader.UploadAsync(Bytes("video"), "clip.mp4", "video/mp4");
        await entered.Task.WaitAsync(TimeSpan.FromSeconds(2));
        uploader.SignOut();
        unblock.SetResult();
        await returned.Task.WaitAsync(TimeSpan.FromSeconds(2));
        await Assert.ThrowsAnyAsync<Exception>(() => upload);
        Assert.False(uploader.IsSignedIn);
        Assert.False(File.Exists(TokensFile));
        Assert.Equal(1, requests);
    }

    [Fact]
    public async Task ConcurrentDriveJobsShareOneFolderButKeepTheirOwnBodiesAndProgress()
    {
        int searches = 0, creates = 0, ids = 0;
        var received = new ConcurrentDictionary<string, string>();
        using var http = Http((request, body) =>
        {
            switch (RequestPath(request))
            {
                case "/drive/v3/files/generateIds":
                    return Success(JsonSerializer.Serialize(new { ids = new[] { $"id-{Interlocked.Increment(ref ids)}" } }));
                case "/drive/v3/files":
                    if (request.Method == HttpMethod.Post)
                    {
                        Interlocked.Increment(ref creates);
                        return Success("""{"id":"folder-id"}""");
                    }
                    Interlocked.Increment(ref searches);
                    return Success("""{"files":[]}""");
                case "/upload/drive/v3/files":
                    var boundary = request.Content!.Headers.ContentType!.Parameters.Single().Value;
                    var content = Encoding.UTF8.GetString(body);
                    int start = content.IndexOf("\r\n\r\n", StringComparison.Ordinal) + 4;
                    int end = content.IndexOf("\r\n--" + boundary, start, StringComparison.Ordinal);
                    using (var metadata = JsonDocument.Parse(content[start..end]))
                    {
                        var root = metadata.RootElement;
                        var name = root.GetProperty("name").GetString()!;
                        var id = root.GetProperty("id").GetString()!;
                        Assert.Equal("folder-id", root.GetProperty("parents")[0].GetString());
                        Assert.Contains(name == "first.mp4" ? "first bytes" : "second bytes", content);
                        received[name] = id;
                        return Success(JsonSerializer.Serialize(new { id }));
                    }
                default: throw new InvalidOperationException(RequestPath(request));
            }
        });
        var uploader = Drive(http);
        var firstProgress = new List<double>();
        var secondProgress = new List<double>();
        var first = uploader.UploadAsync(Bytes("first bytes" + new string('a', UploadPayload.ChunkSize)), "first.mp4", "video/mp4", firstProgress.Add);
        var second = uploader.UploadAsync(Bytes("second bytes"), "second.mp4", "video/mp4", secondProgress.Add);
        var links = await Task.WhenAll(first, second);
        Assert.Equal(1, searches);
        Assert.Equal(1, creates);
        Assert.Equal(2, links.Distinct().Count());
        Assert.Equal(2, received.Count);
        Assert.Equal(2, firstProgress.Count);
        Assert.Equal(1, firstProgress[^1]);
        Assert.Equal(1, Assert.Single(secondProgress));
    }

    [Fact]
    public async Task ImgbbUsesBinaryPngMultipart()
    {
        var image = BitmapUtil.Empty(31, 19);
        using var http = Http((request, body) =>
        {
            Assert.Equal(HttpMethod.Post, request.Method);
            Assert.Equal("fixture-key", System.Web.HttpUtility.ParseQueryString(request.RequestUri!.Query)["key"]);
            var boundary = request.Content!.Headers.ContentType!.Parameters.Single().Value;
            int start = body.AsSpan().IndexOf("\r\n\r\n"u8) + 4;
            int end = body.AsSpan().IndexOf(Encoding.UTF8.GetBytes($"\r\n--{boundary}--"));
            Assert.Equal("image/png", Encoding.UTF8.GetString(body[..start]).Split("Content-Type: ")[1].Trim());
            var decoded = BitmapUtil.LoadFromBytes(body[start..end]);
            Assert.Equal(31, decoded.PixelWidth);
            Assert.Equal(19, decoded.PixelHeight);
            return Success("""{"success":true,"data":{"url":"https://image.example/a.png","delete_url":"https://image.example/delete"}}""");
        });
        var result = await ImageUploader.UploadAsync(image, http, "fixture-key");
        Assert.Equal("https://image.example/a.png", result.Link);
        Assert.Equal("https://image.example/delete", result.DeleteURL);
    }

    [Fact]
    public async Task DriveLoopbackChecksStateAndExchangesMatchingPkceVerifier()
    {
        var browser = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
        var tokenRequest = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
        using var http = Http((request, body) =>
        {
            if (RequestPath(request) == "/token")
            {
                tokenRequest.SetResult(Encoding.UTF8.GetString(body));
                return Success("""{"access_token":"fixture-access","refresh_token":"private","expires_in":3600}""");
            }
            Assert.Equal("/oauth2/v2/userinfo", RequestPath(request));
            return Success("""{"email":"fixture@example.org"}""");
        });
        var uploader = new GoogleDriveUploader(http, TokensFile, TimeSpan.Zero, clientID: "fixture-desktop-client");
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var signIn = uploader.SignInAsync(timeout.Token, url => browser.SetResult(url));
        var auth = System.Web.HttpUtility.ParseQueryString(new Uri(await browser.Task.WaitAsync(timeout.Token)).Query);
        Assert.Equal("fixture-desktop-client", auth["client_id"]);
        Assert.Equal("S256", auth["code_challenge_method"]);
        Assert.Equal("https://www.googleapis.com/auth/drive.file email", auth["scope"]);
        var redirect = new Uri(auth["redirect_uri"]!);
        Assert.Equal("127.0.0.1", redirect.Host);
        Assert.Equal("/", redirect.AbsolutePath);
        using var local = new HttpClient(new SocketsHttpHandler { UseProxy = false });
        using var bad = await local.GetAsync(new Uri(redirect, "?code=wrong&state=invalid"), timeout.Token);
        Assert.Equal(HttpStatusCode.BadRequest, bad.StatusCode);
        using var good = await local.GetAsync(new Uri(redirect, $"?code=fixture%2Bcode&state={auth["state"]}"), timeout.Token);
        Assert.Equal(HttpStatusCode.OK, good.StatusCode);
        Assert.True(await signIn);
        var form = System.Web.HttpUtility.ParseQueryString(await tokenRequest.Task.WaitAsync(timeout.Token));
        Assert.Equal("fixture+code", form["code"]);
        Assert.Equal(redirect.AbsoluteUri, form["redirect_uri"]);
        var challenge = Convert.ToBase64String(SHA256.HashData(Encoding.UTF8.GetBytes(form["code_verifier"]!)))
            .TrimEnd('=').Replace('+', '-').Replace('/', '_');
        Assert.Equal(auth["code_challenge"], challenge);
        Assert.True(uploader.IsSignedIn);
        Assert.Contains("private", ReadTokens(TokensFile));
    }

    public void Dispose() => _scratch.Delete(recursive: true);
}
#endif
