using System.Net;
using System.Net.Http;

namespace Winshot.Tests.Intelligence;

public sealed class OcrAndTranslationTests
{
    [Fact]
    public void OcrGeometryUsesWordUnionsAndUtf16Offsets()
    {
        const string text = "🧾 left user@example.com done";
        var left = new Rect(10, 4, 12, 6);
        var email = new Rect(24, 4, 90, 6);
        var line = new OCRTextObservation(text, new Rect(1, 4, 140, 6),
            [new("left", 3, left), new("user@example.com", 8, email), new("done", 25, new Rect(118, 4, 23, 6))]);
        Assert.Equal(email, line.BoundingBoxFor(10..20));
        Assert.Equal(Rect.Union(left, email), line.BoundingBoxFor(3..24));
        Assert.Null(line.BoundingBoxFor(7..8));
        Assert.Null(line.BoundingBoxFor(0..2));
    }

    [Fact]
    public void QrFallbackAndWebUrlAllowlistMatchReference()
    {
        QRCodePayload[] codes = [new("https://example.com/path"), new("personal note"), new("file:///a"), new("javascript:alert(1)")];
        Assert.Equal(codes[0].Value, codes[0].Url?.AbsoluteUri);
        Assert.All(codes.Skip(1), code => Assert.Null(code.Url));
        Assert.Equal("detected text\n", new OCRScanResult("detected text\n", codes).CopyText);
        Assert.Equal(string.Join('\n', codes.Select(code => code.Value)), new OCRScanResult("  ", codes).CopyText);
    }

    [Fact]
    public void LanguageSelectionKeepsTheUsersScriptFirst()
    {
        string[] supported = ["en-US", "zh-Hans", "zh-Hant", "pt-BR", "pt-PT"];
        Assert.Equal(new[] { "zh-Hant", "pt-PT", "en-US" },
            VisionOCR.RecognitionLanguages(["zh_TW", "pt-PT", "zz", "zh-TW"], supported));
        Assert.Empty(VisionOCR.RecognitionLanguages(["en"], supported));
        Assert.Equal(new[] { "zh-Hans", "en-US" }, VisionOCR.RecognitionLanguages(["zh-CN"], supported));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task EmptyOrFailedPrimaryAttemptUsesOnlyOneFallback(bool fail)
    {
        var attempts = new List<bool>();
        var session = new OCRRecognitionSession(TimeSpan.FromSeconds(2), (fast, _) =>
        {
            attempts.Add(fast);
            if (!fast && fail) throw new InvalidOperationException();
            return Task.FromResult<IReadOnlyList<OCRTextObservation>>(fast ? [new("fallback", new Rect(0, 0, 10, 10))] : []);
        });
        Assert.Equal("fallback", Assert.Single(await session.RunAsync()).Text);
        Assert.Equal(new[] { false, true }, attempts);
    }

    [Fact]
    public async Task TimeoutCancelsAttemptWithoutWaitingForLateResult()
    {
        var late = new TaskCompletionSource<IReadOnlyList<OCRTextObservation>>(TaskCreationOptions.RunContinuationsAsynchronously);
        var cancelled = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var session = new OCRRecognitionSession(TimeSpan.FromMilliseconds(75), (fast, token) =>
        {
            if (fast) return Task.FromResult<IReadOnlyList<OCRTextObservation>>([new("fast", Rect.Empty)]);
            token.Register(() => cancelled.TrySetResult());
            return late.Task;
        });
        var result = await session.RunAsync();
        await cancelled.Task.WaitAsync(TimeSpan.FromSeconds(2));
        late.SetResult([new("late", Rect.Empty)]);
        Assert.Equal("fast", Assert.Single(result).Text);
    }

    [Fact]
    public async Task TwoStalledAttemptsReturnTimeout()
    {
        var late = new TaskCompletionSource<IReadOnlyList<OCRTextObservation>>(TaskCreationOptions.RunContinuationsAsynchronously);
        var session = new OCRRecognitionSession(TimeSpan.FromMilliseconds(40), (_, _) => late.Task);
        await Assert.ThrowsAsync<TimeoutException>(() => session.RunAsync());
        late.SetResult([]);
    }

    [Fact]
    public async Task GoogleTranslationPreservesWhitespaceAndJoinsSegments()
    {
        using var session = new HttpClient(new LocalHttpFixture(async (request, _, _) =>
        {
            Assert.Equal("/translate_a/single", request.RequestUri!.AbsolutePath);
            Assert.Equal("Mozilla/5.0", request.Headers.UserAgent.ToString());
            var query = System.Web.HttpUtility.ParseQueryString(request.RequestUri.Query);
            Assert.Equal("gtx", query["client"]);
            Assert.Equal("auto", query["sl"]);
            Assert.Equal("fr", query["tl"]);
            Assert.Equal("t", query["dt"]);
            Assert.Equal("Hello & goodbye", query["q"]);
            return await Task.FromResult(LocalHttpFixture.Reply(HttpStatusCode.OK, """[[["Bonjour ","Hello"],["et au revoir","goodbye"]],null,"en"]"""));
        }));
        var result = await TranslationService.TranslateBatchAsync(["   ", "\tHello & goodbye "], "fr", session: session);
        Assert.Equal(new[] { "   ", "Bonjour et au revoir" }, result);
    }
}
