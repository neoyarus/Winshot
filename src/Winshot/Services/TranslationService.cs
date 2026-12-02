using System.Net.Http;

namespace Winshot;

public enum TranslationProvider { Apple, Google }

public static class TranslationService
{
    private static readonly HttpClient Session = new();

    public static TranslationProvider Provider
    {
        get => TranslationProvider.Google;
        set => Defaults.Set("translationProvider", "google");
    }

    public static bool AppleTranslationAvailable => false;

    public static string TargetLanguage
    {
        get => Defaults.String("translateTargetLang", "en");
        set => Defaults.Set("translateTargetLang", value);
    }

    public static IReadOnlyList<(string Code, string Name)> AvailableLanguages { get; } =
    [
        ("en", "English"), ("es", "Spanish"), ("fr", "French"), ("de", "German"), ("it", "Italian"),
        ("pt", "Portuguese"), ("nl", "Dutch"), ("pl", "Polish"), ("ru", "Russian"), ("zh-CN", "Chinese (Simplified)"),
        ("zh-TW", "Chinese (Traditional)"), ("ja", "Japanese"), ("ko", "Korean"), ("ar", "Arabic"), ("tr", "Turkish"),
        ("sv", "Swedish"), ("da", "Danish"), ("fi", "Finnish"), ("nb", "Norwegian"), ("uk", "Ukrainian"), ("cs", "Czech"),
        ("ro", "Romanian"), ("hu", "Hungarian"), ("sk", "Slovak"), ("bg", "Bulgarian"), ("hr", "Croatian"),
        ("id", "Indonesian"), ("hi", "Hindi"), ("th", "Thai"), ("vi", "Vietnamese"),
    ];

    public static async Task<IReadOnlyList<string>> TranslateBatchAsync(IReadOnlyList<string> texts,
        string targetLang, CancellationToken cancellationToken = default, HttpClient? session = null) =>
        await Task.WhenAll(texts.Select(text => string.IsNullOrWhiteSpace(text) ? Task.FromResult(text) :
            TranslateOneAsync(text.Trim(), targetLang, session ?? Session, cancellationToken))).ConfigureAwait(false);

    public static async void TranslateBatch(IReadOnlyList<string> texts, string targetLang,
        Action<IReadOnlyList<string>?, Exception?> completion)
    {
        IReadOnlyList<string>? result = null;
        Exception? error = null;
        try { result = await TranslateBatchAsync(texts, targetLang).ConfigureAwait(false); }
        catch (Exception failure) { error = failure; }
        if (Application.Current != null) MainThread.Async(() => completion(result, error));
        else completion(result, error);
    }

    private static async Task<string> TranslateOneAsync(string text, string targetLang, HttpClient session, CancellationToken token)
    {
        var url = "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl=" +
            Uri.EscapeDataString(targetLang) + "&dt=t&q=" + Uri.EscapeDataString(text);
        using var request = new HttpRequestMessage(HttpMethod.Get, url);
        request.Headers.UserAgent.ParseAdd("Mozilla/5.0");
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(token);
        timeout.CancelAfter(TimeSpan.FromSeconds(10));
        using var response = await session.SendAsync(request, timeout.Token).ConfigureAwait(false);
        response.EnsureSuccessStatusCode();
        var data = await response.Content.ReadAsByteArrayAsync(timeout.Token).ConfigureAwait(false);
        if (data.Length == 0) throw new TranslationError(L("No response from translation service"));
        try
        {
            using var json = JsonDocument.Parse(data);
            var root = json.RootElement;
            if (root.ValueKind != JsonValueKind.Array || root.GetArrayLength() == 0 || root[0].ValueKind != JsonValueKind.Array)
                throw new TranslationError(L("Could not parse translation response"));
            var translated = string.Concat(root[0].EnumerateArray()
                .Where(segment => segment.ValueKind == JsonValueKind.Array && segment.GetArrayLength() > 0)
                .Select(segment => segment[0]).Where(value => value.ValueKind == JsonValueKind.String)
                .Select(value => value.GetString()));
            return translated.Length > 0 ? translated : throw new TranslationError(L("Translation returned empty result"));
        }
        catch (JsonException error) { throw new TranslationError(L("Could not parse translation response"), error); }
    }
}

public sealed class TranslationError(string message, Exception? inner = null) : Exception(message, inner);
