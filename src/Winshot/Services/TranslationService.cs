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

    // Google's free endpoint answers bursts of requests with 429 (Too Many Requests); macOS caps them at six at a time,
    // .NET doesn't. So lines go together in as few requests as fit (Google keeps line breaks), one request at a time.
    // A reply whose lines don't match goes again line by line, a few at a time, and a 429 is retried after a pause.
    private const int MaxRequestLength = 6000;   // the escaped text, which goes in the URL
    private const int MaxParallel = 3, MaxAttempts = 4;
    internal static TimeSpan RetryDelay { get; set; } = TimeSpan.FromSeconds(1);

    public static async Task<IReadOnlyList<string>> TranslateBatchAsync(IReadOnlyList<string> texts,
        string targetLang, CancellationToken cancellationToken = default, HttpClient? session = null)
    {
        session ??= Session;
        var results = texts.ToArray();
        // Each text on one line, so a joined request splits back into the same texts.
        string Clean(int index) => texts[index].ReplaceLineEndings(" ").Trim();
        var pending = Enumerable.Range(0, texts.Count).Where(i => !string.IsNullOrWhiteSpace(texts[i])).ToList();
        foreach (var chunk in Chunks(pending, i => Uri.EscapeDataString(Clean(i)).Length + 3))
        {
            if (chunk.Count > 1)
            {
                var joined = await TranslateOneAsync(string.Join("\n", chunk.Select(Clean)), targetLang, session, cancellationToken).ConfigureAwait(false);
                var lines = joined.ReplaceLineEndings("\n").TrimEnd('\n').Split('\n');
                if (lines.Length == chunk.Count)
                {
                    for (int k = 0; k < chunk.Count; k++) results[chunk[k]] = lines[k].Trim();
                    continue;
                }
            }
            using var gate = new SemaphoreSlim(MaxParallel);
            await Task.WhenAll(chunk.Select(async i =>
            {
                await gate.WaitAsync(cancellationToken).ConfigureAwait(false);
                try { results[i] = await TranslateOneAsync(Clean(i), targetLang, session, cancellationToken).ConfigureAwait(false); }
                finally { gate.Release(); }
            })).ConfigureAwait(false);
        }
        return results;
    }

    /// <summary>Consecutive runs of <paramref name="items"/> whose lengths add up to at most a request's worth.</summary>
    private static IEnumerable<List<int>> Chunks(List<int> items, Func<int, int> length)
    {
        var chunk = new List<int>();
        int total = 0;
        foreach (int item in items)
        {
            int size = length(item);
            if (chunk.Count > 0 && total + size > MaxRequestLength)
            {
                yield return chunk;
                chunk = [];
                total = 0;
            }
            chunk.Add(item);
            total += size;
        }
        if (chunk.Count > 0) yield return chunk;
    }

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
        for (int attempt = 1; ; attempt++)
        {
            using var request = new HttpRequestMessage(HttpMethod.Get, url);
            request.Headers.UserAgent.ParseAdd("Mozilla/5.0");
            request.Headers.Accept.ParseAdd("*/*");
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(token);
            timeout.CancelAfter(TimeSpan.FromSeconds(10));
            using var response = await session.SendAsync(request, timeout.Token).ConfigureAwait(false);
            if (response.StatusCode is System.Net.HttpStatusCode.TooManyRequests or System.Net.HttpStatusCode.ServiceUnavailable
                && attempt < MaxAttempts)
            {
                var wait = response.Headers.RetryAfter?.Delta ?? RetryDelay * (1 << (attempt - 1));   // 1, 2, 4 s
                await Task.Delay(wait < TimeSpan.FromSeconds(10) ? wait : TimeSpan.FromSeconds(10), token).ConfigureAwait(false);
                continue;
            }
            response.EnsureSuccessStatusCode();
            return Parse(await response.Content.ReadAsByteArrayAsync(timeout.Token).ConfigureAwait(false));
        }
    }

    private static string Parse(byte[] data)
    {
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
