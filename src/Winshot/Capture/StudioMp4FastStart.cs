using System.Buffers;
using System.Buffers.Binary;

namespace Winshot;

/// <summary>Moves the flat Media Foundation MP4's movie index before its media data.</summary>
internal static class StudioMp4FastStart
{
    private const uint Movie = 0x6D6F6F76; // moov
    private const uint MediaData = 0x6D646174; // mdat
    private const uint MovieFragment = 0x6D6F6F66; // moof
    private const uint Track = 0x7472616B; // trak
    private const uint Media = 0x6D646961; // mdia
    private const uint MediaInfo = 0x6D696E66; // minf
    private const uint SampleTable = 0x7374626C; // stbl
    private const uint ChunkOffsets = 0x7374636F; // stco
    private const uint LargeChunkOffsets = 0x636F3634; // co64

    public static void Optimize(string path, CancellationToken cancellation)
    {
        string staged = path + $".{Guid.NewGuid():N}.faststart";
        try
        {
            using (var input = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read, 1024 * 1024))
            {
                var boxes = StudioMovieOrientation.Boxes(input, 0, input.Length).ToArray();
                var movies = boxes.Where(b => b.Kind == Movie).ToArray();
                var media = boxes.Where(b => b.Kind == MediaData).ToArray();
                if (movies.Length != 1 || media.Length != 1 || boxes.Any(b => b.Kind == MovieFragment)) return;
                var movie = movies[0];
                var mdat = media[0];
                long length = movie.End - movie.Start;
                if (movie.Start < mdat.End || length > 64 * 1024 * 1024) return;
                var index = new byte[(int)length];
                input.Position = movie.Start;
                input.ReadExactly(index);
                using var memory = new MemoryStream(index);
                if (!MoveChunkOffsets(memory, index, movie.Payload - movie.Start, index.Length, mdat, length)) return;
                cancellation.ThrowIfCancellationRequested();
                using var output = new FileStream(staged, FileMode.CreateNew, FileAccess.Write, FileShare.None, 1024 * 1024);
                byte[] buffer = ArrayPool<byte>.Shared.Rent(1024 * 1024);
                try
                {
                    Copy(input, output, 0, mdat.Start, buffer, cancellation);
                    output.Write(index);
                    Copy(input, output, mdat.Start, movie.Start, buffer, cancellation);
                    Copy(input, output, movie.End, input.Length, buffer, cancellation);
                    output.Flush(flushToDisk: true);
                }
                finally { ArrayPool<byte>.Shared.Return(buffer); }
            }
            cancellation.ThrowIfCancellationRequested();
            AtomicFile.Publish(staged, path);
        }
        finally
        {
            try { File.Delete(staged); }
            catch (IOException e) { Log.Debug(e.Message); }
            catch (UnauthorizedAccessException e) { Log.Debug(e.Message); }
        }
    }

    private static bool MoveChunkOffsets(MemoryStream input, byte[] index, long from, long end,
        StudioMovieOrientation.Box media, long delta)
    {
        foreach (var box in StudioMovieOrientation.Boxes(input, from, end))
        {
            if (box.Kind is Track or Media or MediaInfo or SampleTable)
            {
                if (!MoveChunkOffsets(input, index, box.Payload, box.End, media, delta)) return false;
                continue;
            }
            if (box.Kind is not (ChunkOffsets or LargeChunkOffsets)) continue;
            int width = box.Kind == ChunkOffsets ? 4 : 8;
            if (box.End - box.Payload < 8) return false;
            int start = (int)box.Payload;
            uint count = BinaryPrimitives.ReadUInt32BigEndian(index.AsSpan(start + 4));
            if (count > (box.End - box.Payload - 8) / width) return false;
            for (int i = 0; i < count; i++)
            {
                Span<byte> entry = index.AsSpan(start + 8 + i * width, width);
                var offset = width == 4 ? BinaryPrimitives.ReadUInt32BigEndian(entry) :
                    BinaryPrimitives.ReadUInt64BigEndian(entry);
                if (offset < (ulong)media.Payload || offset >= (ulong)media.End) return false;
                ulong next = offset + (ulong)delta;
                if (width == 8) BinaryPrimitives.WriteUInt64BigEndian(entry, next);
                else if (next <= uint.MaxValue) BinaryPrimitives.WriteUInt32BigEndian(entry, (uint)next);
                else return false;
            }
        }
        return true;
    }

    private static void Copy(FileStream input, FileStream output, long start, long end, byte[] buffer, CancellationToken cancellation)
    {
        input.Position = start;
        while (input.Position < end)
        {
            cancellation.ThrowIfCancellationRequested();
            int count = (int)Math.Min(end - input.Position, buffer.Length);
            input.ReadExactly(buffer.AsSpan(0, count));
            output.Write(buffer, 0, count);
        }
    }
}
