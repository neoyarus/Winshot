#if !OFFLINE
using System.Net.Http;

namespace Winshot;

public readonly record struct ImageUploadResult(string Link, string DeleteURL);

public static class ImageUploader
{
    // Public application key shipped by macshot. A personal key in Settings takes precedence.
    private const string DefaultAPIKey = "c2c63d156c6baa11136a464dcd22a404";
    private static readonly HttpClient Session = UploadTransport.CreateSession(60);

    public static string ApiKey =>
        IntelligenceUploadSecrets.Get(IntelligenceUploadSecrets.ImgbbApiKey) is { Length: > 0 } key ? key : DefaultAPIKey;

    public static void Upload(BitmapSource image, Action<ImageUploadResult?, Exception?> completion,
        HttpClient? session = null, string? key = null)
    {
        var snapshot = (UploadPayload.Image)new UploadPayload.Image(image).Snapshot();
        UploadJob.Start<ImageUploadResult?>("Screenshot.png",
            async () => await UploadAsync(snapshot.Pixels, session, key ?? ApiKey), completion);
    }

    public static async Task<ImageUploadResult> UploadAsync(BitmapSource image, HttpClient? session = null,
        string? key = null, CancellationToken cancellationToken = default)
    {
        var payload = new UploadPayload.Image(image).Snapshot();
        string boundary = Guid.NewGuid().ToString();
        using var body = await Task.Run(() =>
        {
            using var png = new PreparedUploadBody(payload);
            return new PreparedUploadBody(png, boundary);
        }, cancellationToken).ConfigureAwait(false);
        var url = "https://api.imgbb.com/1/upload?key=" + Uri.EscapeDataString((key ?? ApiKey).Trim());
        using var request = new HttpRequestMessage(HttpMethod.Post, url);
        using var response = await UploadTransport.UploadAsync(session ?? Session, request, body,
            $"multipart/form-data; boundary={boundary}", null, cancellationToken).ConfigureAwait(false);
        var data = await response.Content.ReadAsByteArrayAsync(cancellationToken).ConfigureAwait(false);
        JsonObject? json;
        try { json = JsonNode.Parse(data) as JsonObject; }
        catch (JsonException) { json = null; }
        if (response.IsSuccessStatusCode && json?["success"] is JsonValue success &&
            success.TryGetValue<bool>(out bool ok) && ok && json["data"] is JsonObject result &&
            result["url"] is JsonValue link && link.TryGetValue<string>(out var urlValue) &&
            result["delete_url"] is JsonValue deletion && deletion.TryGetValue<string>(out var deleteUrl))
            return new ImageUploadResult(urlValue, deleteUrl);
        var message = json?["error"] is JsonObject error && error["message"] is JsonValue value &&
            value.TryGetValue<string>(out var detail) ? detail : LF("imgbb returned HTTP %d or an unreadable response", (int)response.StatusCode);
        throw new InvalidOperationException(message);
    }
}
#endif
