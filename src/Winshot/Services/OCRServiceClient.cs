namespace Winshot;

/// <summary>Bounds the wait on WinRT OCR and retries once using a cheaper image.</summary>
public sealed class OCRServiceClient
{
    public static OCRServiceClient Shared { get; } = new();

    public Task<IReadOnlyList<OCRTextObservation>> RecognizeAsync(BitmapSource cgImage,
        IReadOnlyList<string>? preferredLanguages = null, CancellationToken cancellationToken = default)
    {
        if (!cgImage.IsFrozen) cgImage = (BitmapSource)cgImage.GetCurrentValueAsFrozen();
        var languages = preferredLanguages ?? VisionOCR.UserLanguages();
        var image = cgImage;
        return new OCRRecognitionSession(TimeSpan.FromSeconds(10), (fast, token) =>
            Task.Run(() => VisionOCR.RecognizeAsync(image, languages, fast, token), token)).RunAsync(cancellationToken);
    }

    public async void Recognize(BitmapSource cgImage, bool includeCharacterBoxes,
        Action<IReadOnlyList<OCRTextObservation>, Exception?> completion)
    {
        IReadOnlyList<OCRTextObservation> lines;
        try { lines = await RecognizeAsync(cgImage).ConfigureAwait(false); }
        catch (Exception error) { completion([], error); return; }
        completion(lines, null);
    }
}

public sealed class OCRRecognitionSession(TimeSpan timeout,
    Func<bool, CancellationToken, Task<IReadOnlyList<OCRTextObservation>>> startAttempt)
{
    public async Task<IReadOnlyList<OCRTextObservation>> RunAsync(CancellationToken cancellationToken = default)
    {
        try
        {
            var lines = await AttemptAsync(false, cancellationToken).ConfigureAwait(false);
            if (lines.Any(line => !string.IsNullOrWhiteSpace(line.Text))) return lines;
        }
        catch (Exception) when (!cancellationToken.IsCancellationRequested) { }

        return await AttemptAsync(true, cancellationToken).ConfigureAwait(false);
    }

    private async Task<IReadOnlyList<OCRTextObservation>> AttemptAsync(bool fast, CancellationToken callerToken)
    {
        callerToken.ThrowIfCancellationRequested();
        var deadline = CancellationTokenSource.CreateLinkedTokenSource(callerToken);
        Task<IReadOnlyList<OCRTextObservation>>? task = null;
        try
        {
            task = startAttempt(fast, deadline.Token);
            var lines = await task.WaitAsync(timeout, callerToken).ConfigureAwait(false);
            deadline.Dispose();
            return lines;
        }
        catch (Exception error) when (error is TimeoutException or OperationCanceledException)
        {
            _ = task?.ContinueWith(failed => _ = failed.Exception, CancellationToken.None,
                TaskContinuationOptions.ExecuteSynchronously | TaskContinuationOptions.OnlyOnFaulted, TaskScheduler.Default);
            // WinRT may be slow to acknowledge cancellation. Return independently of that operation.
            _ = CancelAttemptAsync(deadline);
            if (error is TimeoutException)
                throw new TimeoutException(L("Text recognition timed out. Please try again."), error);
            throw;
        }
        catch
        {
            deadline.Dispose();
            throw;
        }
    }

    private static async Task CancelAttemptAsync(CancellationTokenSource deadline)
    {
        using (deadline)
        {
            try { await deadline.CancelAsync().ConfigureAwait(false); }
            catch (AggregateException error) { Log.Debug($"OCR cancellation failed: {error.GetType().Name}"); }
        }
    }
}
