#if !OFFLINE
using System.Buffers;
using System.Net;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text;

namespace Winshot;

/// <summary>A request owns a private snapshot of its bytes until the final attempt ends.</summary>
public sealed class PreparedUploadBody : IDisposable
{
    public string Url { get; } = Path.Combine(AppPaths.TempDirectory, $"winshot_upload_{Guid.NewGuid():N}.tmp");
    public long ByteCount { get; }
    public string Sha256 { get; } = "";

    public PreparedUploadBody(UploadPayload payload)
    {
        using var digest = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        long count = 0;
        MultipartBodyWriter.Write(Url, append => payload.ForEachChunk(chunk =>
        {
            append(chunk);
            digest.AppendData(chunk.Span);
            count += chunk.Length;
        }));
        ByteCount = count;
        Sha256 = Convert.ToHexStringLower(digest.GetHashAndReset());
    }

    public PreparedUploadBody(PreparedUploadBody relatedTo, byte[] metadata, string mimeType, string boundary)
    {
        MultipartBodyWriter.WriteRelatedBody(metadata, mimeType, boundary, new UploadPayload.File(relatedTo.Url), Url);
        ByteCount = Measure();
    }

    public PreparedUploadBody(PreparedUploadBody formImage, string boundary)
    {
        MultipartBodyWriter.Write(Url, append =>
        {
            append(Encoding.UTF8.GetBytes(
                $"--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"Screenshot.png\"\r\nContent-Type: image/png\r\n\r\n"));
            new UploadPayload.File(formImage.Url).ForEachChunk(append);
            append(Encoding.UTF8.GetBytes($"\r\n--{boundary}--\r\n"));
        });
        ByteCount = Measure();
    }

    private long Measure()
    {
        try { return new FileInfo(Url).Length; }
        catch { Dispose(); throw; }
    }

    public void Dispose() => MultipartBodyWriter.Delete(Url);
}

public static class UploadJob
{
    public static MediaExportCoordinator.Job Start<T>(string filename, Func<Task<T>> operation, Action<T?, Exception?> completion)
    {
        T? value = default;
        return MainThread.Sync(() => MediaExportCoordinator.Shared.Start(filename, L("Upload"), async (cancellation, _) =>
        {
            // Uploads have no Cancel affordance. A remote publication may outlive its window.
            cancellation.BeginPublication();
            value = await operation();
        }, error => completion(error == null ? value : default, error)));
    }
}

public static class UploadTransport
{
    internal static HttpClient CreateSession(int timeoutSeconds) => new(new SocketsHttpHandler { AllowAutoRedirect = false })
    {
        Timeout = TimeSpan.FromSeconds(timeoutSeconds),
    };

    public static byte[] FormBody(IEnumerable<KeyValuePair<string, string>> values) =>
        Encoding.UTF8.GetBytes(string.Join("&", values.OrderBy(pair => pair.Key, StringComparer.Ordinal)
            .Select(pair => Uri.EscapeDataString(pair.Key) + "=" + Uri.EscapeDataString(pair.Value))));

    public static async Task<HttpResponseMessage> UploadAsync(HttpClient session, HttpRequestMessage request,
        PreparedUploadBody body, string contentType, Action<double>? progress, CancellationToken cancellationToken = default)
    {
        using var delivery = new ProgressDelivery(progress);
        request.Content = new FileContent(body, delivery);
        request.Content.Headers.ContentType = MediaTypeHeaderValue.Parse(contentType);
        request.Content.Headers.ContentLength = body.ByteCount;
        return await session.SendAsync(request, cancellationToken).ConfigureAwait(false);
    }

    private sealed class ProgressDelivery(Action<double>? callback) : IDisposable
    {
        private int _active = 1;

        public void Report(double value)
        {
            if (callback == null) return;
            void Deliver()
            {
                if (Volatile.Read(ref _active) != 0) callback(value);
            }
            if (Application.Current == null || MainThread.IsMain) Deliver();
            else MainThread.Async(Deliver);
        }

        public void Dispose() => Interlocked.Exchange(ref _active, 0);
    }

    private sealed class FileContent(PreparedUploadBody body, ProgressDelivery progress) : HttpContent
    {
        protected override bool TryComputeLength(out long length)
        {
            length = body.ByteCount;
            return true;
        }

        protected override Task SerializeToStreamAsync(Stream stream, TransportContext? context) =>
            SerializeToStreamAsync(stream, context, CancellationToken.None);

        protected override async Task SerializeToStreamAsync(Stream stream, TransportContext? context, CancellationToken token)
        {
            await using var source = new FileStream(body.Url, FileMode.Open, FileAccess.Read, FileShare.Read,
                bufferSize: 1, FileOptions.Asynchronous | FileOptions.SequentialScan);
            var buffer = ArrayPool<byte>.Shared.Rent(UploadPayload.ChunkSize);
            try
            {
                long sent = 0;
                int count;
                while ((count = await source.ReadAsync(buffer.AsMemory(0, UploadPayload.ChunkSize), token).ConfigureAwait(false)) > 0)
                {
                    await stream.WriteAsync(buffer.AsMemory(0, count), token).ConfigureAwait(false);
                    sent += count;
                    progress.Report((double)sent / body.ByteCount);
                }
            }
            finally { ArrayPool<byte>.Shared.Return(buffer); }
        }
    }
}
#endif
