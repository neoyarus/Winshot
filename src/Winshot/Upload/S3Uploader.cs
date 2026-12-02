#if !OFFLINE
using System.Globalization;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text;

namespace Winshot;

public sealed class S3Uploader(HttpClient? session = null, S3Uploader.Config? config = null)
{
    private static readonly HttpClient DefaultSession = UploadTransport.CreateSession(600);
    private readonly HttpClient _session = session ?? DefaultSession;
    public static S3Uploader Shared { get; } = new();

    public sealed record Config(string Endpoint, string Region, string Bucket, string AccessKeyID,
        string SecretAccessKey, string PublicURLBase, string PathPrefix, bool PublicRead)
    {
        public bool IsValid => Endpoint.Length > 0 && Bucket.Length > 0 &&
            AccessKeyID.Length > 0 && SecretAccessKey.Length > 0;
        public string EffectiveRegion => string.IsNullOrWhiteSpace(Region) ? "auto" : Region.Trim();

        public string ResolvedPathPrefix(DateTimeOffset? date = null, TimeZoneInfo? timeZone = null) =>
            ExpandDatePlaceholders(PathPrefix, date, timeZone);

        public static string ExpandDatePlaceholders(string template, DateTimeOffset? date = null, TimeZoneInfo? timeZone = null)
        {
            var local = TimeZoneInfo.ConvertTime(date ?? DateTimeOffset.Now, timeZone ?? TimeZoneInfo.Local);
            return template.Replace("{year}", local.ToString("yyyy", CultureInfo.InvariantCulture), StringComparison.Ordinal)
                .Replace("{month}", local.ToString("MM", CultureInfo.InvariantCulture), StringComparison.Ordinal)
                .Replace("{day}", local.ToString("dd", CultureInfo.InvariantCulture), StringComparison.Ordinal);
        }
    }

    public Config Configuration => config ?? new Config(
        Defaults.String("s3Endpoint", ""), Defaults.String("s3Region", "auto"), Defaults.String("s3Bucket", ""),
        IntelligenceUploadSecrets.Get(IntelligenceUploadSecrets.S3AccessKeyId) ?? "",
        IntelligenceUploadSecrets.Get(IntelligenceUploadSecrets.S3SecretAccessKey) ?? "",
        Defaults.String("s3PublicURLBase", ""), Defaults.String("s3PathPrefix", ""), Defaults.Bool("s3PublicRead"));

    public bool IsConfigured => Configuration.IsValid;

    public void UploadImage(BitmapSource image, Action<string?, Exception?> completion, Action<double>? progress = null) =>
        Upload(new UploadPayload.Image(image), FilenameFormatter.DefaultImageFilename(fileExtension: "png"), "image/png", completion, progress);

    public void UploadVideo(string url, Action<string?, Exception?> completion, Action<double>? progress = null)
    {
        var type = Path.GetExtension(url).ToLowerInvariant() switch
        {
            ".gif" => "image/gif",
            ".mp4" => "video/mp4",
            ".mov" => "video/quicktime",
            ".webm" => "video/webm",
            _ => "application/octet-stream",
        };
        Upload(new UploadPayload.File(url), Path.GetFileName(url), type, completion, progress);
    }

    public void Upload(byte[] data, string filename, string contentType, Action<string?, Exception?> completion,
        Action<double>? progress = null) => Upload(new UploadPayload.Data(data), filename, contentType, completion, progress);

    public void Upload(UploadPayload payload, string filename, string contentType, Action<string?, Exception?> completion,
        Action<double>? progress = null)
    {
        var configuration = Configuration;
        if (!configuration.IsValid) { completion(null, new S3Error(L("S3 not configured. Check Settings."))); return; }
        var snapshot = payload.Snapshot();
        UploadJob.Start(filename, () => UploadCoreAsync(configuration, snapshot, filename, contentType, progress, default), completion);
    }

    public Task<string> UploadAsync(UploadPayload payload, string filename, string contentType,
        Action<double>? progress = null, CancellationToken cancellationToken = default) =>
        UploadCoreAsync(Configuration, payload.Snapshot(), filename, contentType, progress, cancellationToken);

    private async Task<string> UploadCoreAsync(Config configuration, UploadPayload payload, string filename,
        string contentType, Action<double>? progress, CancellationToken cancellationToken)
    {
        if (!configuration.IsValid) throw new S3Error(L("S3 not configured. Check Settings."));
        if (!Uri.TryCreate(configuration.Endpoint, UriKind.Absolute, out var endpoint) || endpoint.Scheme is not ("http" or "https") ||
            endpoint.Host.Length == 0 || endpoint.UserInfo.Length != 0 || endpoint.Query.Length != 0 || endpoint.Fragment.Length != 0)
            throw new S3Error(L("Invalid S3 endpoint URL"));

        var prefix = configuration.ResolvedPathPrefix();
        if (prefix.Length != 0 && !prefix.EndsWith('/')) prefix += "/";
        var key = prefix + filename.Replace(' ', '_');
        var basePath = Uri.UnescapeDataString(endpoint.AbsolutePath).Trim('/');
        var path = UriEncode((basePath.Length == 0 ? "" : "/" + basePath) + "/" + configuration.Bucket + "/" + key);
        var host = endpoint.Authority;
        // S3 signs literal escaped object paths. A normal Uri would collapse
        // repeated slashes with dot segments and normalize some escaping.
        var url = new Uri($"{endpoint.Scheme}://{host}{path}",
            new UriCreationOptions { DangerousDisablePathAndQueryCanonicalization = true });
        contentType = MediaTypeHeaderValue.Parse(contentType).ToString();
        using var body = await Task.Run(() => new PreparedUploadBody(payload), cancellationToken).ConfigureAwait(false);
        using var request = new HttpRequestMessage(HttpMethod.Put, url);
        request.Headers.Host = host;
        SignRequest(request, path, contentType, body.Sha256, DateTimeOffset.UtcNow, configuration);
        using var response = await UploadTransport.UploadAsync(_session, request, body, contentType, progress, cancellationToken).ConfigureAwait(false);
        if (!response.IsSuccessStatusCode)
        {
            var xml = await response.Content.ReadAsStringAsync(cancellationToken).ConfigureAwait(false);
            int start = xml.IndexOf("<Message>", StringComparison.Ordinal);
            int end = start < 0 ? -1 : xml.IndexOf("</Message>", start, StringComparison.Ordinal);
            var message = end >= 0 ? xml[(start + "<Message>".Length)..end] : $"HTTP {(int)response.StatusCode}";
            throw new S3Error(LF("S3 error (%d): %@", (int)response.StatusCode, message));
        }

        if (configuration.PublicURLBase.Length == 0) return url.AbsoluteUri;
        return configuration.PublicURLBase + (configuration.PublicURLBase.EndsWith('/') ? "" : "/") + UriEncode(key);
    }

    private static string UriEncode(string value) => string.Join("/", value.Split('/').Select(Uri.EscapeDataString));

    private static void SignRequest(HttpRequestMessage request, string path, string contentType, string hash,
        DateTimeOffset date, Config configuration)
    {
        var stamp = date.ToString("yyyyMMdd", CultureInfo.InvariantCulture);
        var amzDate = date.ToString("yyyyMMdd'T'HHmmss'Z'", CultureInfo.InvariantCulture);
        var headers = new SortedDictionary<string, string>(StringComparer.Ordinal)
        {
            ["content-type"] = contentType.Trim(),
            ["host"] = request.Headers.Host!,
            ["x-amz-content-sha256"] = hash,
            ["x-amz-date"] = amzDate,
        };
        if (configuration.PublicRead) headers["x-amz-acl"] = "public-read";
        foreach (var header in headers.Where(header => header.Key.StartsWith("x-amz-", StringComparison.Ordinal)))
            request.Headers.Add(header.Key, header.Value);
        var names = string.Join(";", headers.Keys);
        var canonicalHeaders = string.Concat(headers.Select(header => $"{header.Key}:{header.Value}\n"));
        var canonical = $"{request.Method}\n{path}\n\n{canonicalHeaders}\n{names}\n{hash}";
        var canonicalHash = Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(canonical)));
        var scope = $"{stamp}/{configuration.EffectiveRegion}/s3/aws4_request";
        var signed = $"AWS4-HMAC-SHA256\n{amzDate}\n{scope}\n{canonicalHash}";
        byte[] Hmac(byte[] key, string value) => HMACSHA256.HashData(key, Encoding.UTF8.GetBytes(value));
        var dateKey = Hmac(Encoding.UTF8.GetBytes("AWS4" + configuration.SecretAccessKey), stamp);
        var regionKey = Hmac(dateKey, configuration.EffectiveRegion);
        var serviceKey = Hmac(regionKey, "s3");
        var signingKey = Hmac(serviceKey, "aws4_request");
        var signature = Convert.ToHexStringLower(Hmac(signingKey, signed));
        request.Headers.TryAddWithoutValidation("Authorization",
            $"AWS4-HMAC-SHA256 Credential={configuration.AccessKeyID}/{scope}, SignedHeaders={names}, Signature={signature}");
    }

    public sealed class S3Error(string message) : Exception(message);
}
#endif
