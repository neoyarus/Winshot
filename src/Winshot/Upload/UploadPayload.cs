#if !OFFLINE
using System.Buffers;
using System.Security.Cryptography;
using System.Text;

namespace Winshot;

public abstract record UploadPayload
{
    public sealed record Data(byte[] Bytes) : UploadPayload;
    public sealed record File(string Url) : UploadPayload;
    public sealed record Image(BitmapSource Pixels) : UploadPayload;
    public const int ChunkSize = 1 << 20;

    public long? ByteCount => this switch
    {
        Data data => data.Bytes.LongLength,
        File file => System.IO.File.Exists(file.Url) ? new FileInfo(file.Url).Length : null,
        _ => null,
    };

    /// <summary>Use each chunk before returning from the callback. File chunks reuse the same buffer.</summary>
    public void ForEachChunk(Action<ReadOnlyMemory<byte>> consume)
    {
        switch (this)
        {
            case Image image:
                new Data(BitmapUtil.EncodePng(image.Pixels)).ForEachChunk(consume);
                break;
            case Data data:
                for (int offset = 0; offset < data.Bytes.Length;)
                {
                    int count = Math.Min(data.Bytes.Length - offset, ChunkSize);
                    consume(data.Bytes.AsMemory(offset, count));
                    offset += count;
                }
                break;
            case File file:
                using (var source = new FileStream(file.Url, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete,
                    bufferSize: 1, FileOptions.SequentialScan))
                {
                    var buffer = ArrayPool<byte>.Shared.Rent(ChunkSize);
                    try
                    {
                        int count;
                        while ((count = source.Read(buffer, 0, ChunkSize)) != 0)
                            consume(buffer.AsMemory(0, count));
                    }
                    finally { ArrayPool<byte>.Shared.Return(buffer); }
                }
                break;
        }
    }

    public string Sha256Hex()
    {
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        ForEachChunk(chunk => hash.AppendData(chunk.Span));
        return Convert.ToHexStringLower(hash.GetHashAndReset());
    }

    public string Write(string destination)
    {
        MultipartBodyWriter.Write(destination, ForEachChunk);
        return destination;
    }

    internal UploadPayload Snapshot() => this switch
    {
        Data data => new Data((byte[])data.Bytes.Clone()),
        Image { Pixels.IsFrozen: false } image => new Image((BitmapSource)image.Pixels.GetCurrentValueAsFrozen()),
        _ => this,
    };
}

public static class MultipartBodyWriter
{
    public static void Write(string destination, Action<Action<ReadOnlyMemory<byte>>> build)
    {
        bool created = false;
        try
        {
            using var stream = new FileStream(destination, FileMode.Create, FileAccess.Write, FileShare.None, 64 * 1024);
            created = true;
            build(chunk => stream.Write(chunk.Span));
        }
        catch
        {
            if (created) Delete(destination);
            throw;
        }
    }

    public static void WriteRelatedBody(byte[] metadata, string mimeType, string boundary,
        UploadPayload payload, string destination)
    {
        if (mimeType.Contains('\r') || mimeType.Contains('\n'))
            throw new ArgumentException("Invalid MIME type.", nameof(mimeType));
        Write(destination, append =>
        {
            append(Encoding.UTF8.GetBytes($"--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n"));
            append(metadata);
            append(Encoding.UTF8.GetBytes($"\r\n--{boundary}\r\nContent-Type: {mimeType}\r\n\r\n"));
            payload.ForEachChunk(append);
            append(Encoding.UTF8.GetBytes($"\r\n--{boundary}--\r\n"));
        });
    }

    internal static void Delete(string path)
    {
        try { File.Delete(path); }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
    }
}
#endif
