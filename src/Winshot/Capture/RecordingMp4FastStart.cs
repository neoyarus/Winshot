using System.Buffers.Binary;
using System.Buffers;

namespace Winshot;

public static partial class VideoFrameCadence
{
    internal static void OptimizeForStreaming(string url, Action checkCancellation)
    {
        const uint mediaData = 0x6d646174;
        string staged = url + ".fast-start";
        try
        {
            using (var input = new FileStream(url, FileMode.Open, FileAccess.Read, FileShare.Read))
            {
                var atoms = Atoms(input, 0, input.Length).ToArray();
                var media = atoms.FirstOrDefault(atom => atom.Type == mediaData);
                var movie = atoms.FirstOrDefault(atom => atom.Type == Moov);
                long size = movie.End - movie.Start;
                if (media.Type != mediaData || movie.Type != Moov || movie.Start < media.Start ||
                    movie.End != input.Length || size > 64 * 1024 * 1024) return;

                var index = new byte[(int)size];
                input.Position = movie.Start;
                input.ReadExactly(index);
                if (!ShiftChunkOffsets(index.AsSpan((int)(movie.Payload - movie.Start)), media.Start, movie.Start, size))
                    return;

                using var output = new FileStream(staged, FileMode.CreateNew, FileAccess.Write, FileShare.None);
                input.Position = 0;
                Copy(input, output, media.Start, checkCancellation);
                output.Write(index);
                Copy(input, output, movie.Start - media.Start, checkCancellation);
                output.Flush(true);
            }

            checkCancellation();
            AtomicFile.Publish(staged, url);
        }
        finally
        {
            try { File.Delete(staged); }
            catch (IOException ex) { Log.Warn(ex.Message); }
        }
    }

    private static void Copy(Stream input, Stream output, long bytes, Action checkCancellation)
    {
        byte[] buffer = ArrayPool<byte>.Shared.Rent(1024 * 1024);
        try
        {
            while (bytes > 0)
            {
                checkCancellation();
                int count = (int)Math.Min(bytes, buffer.Length);
                input.ReadExactly(buffer.AsSpan(0, count));
                output.Write(buffer, 0, count);
                bytes -= count;
            }
        }
        finally { ArrayPool<byte>.Shared.Return(buffer); }
    }

    private static bool ShiftChunkOffsets(Span<byte> content, long start, long end, long shift)
    {
        while (content.Length >= 8)
        {
            long size = BinaryPrimitives.ReadUInt32BigEndian(content);
            uint type = BinaryPrimitives.ReadUInt32BigEndian(content[4..]);
            int header = 8;
            if (size == 1 && content.Length >= 16)
            {
                ulong size64 = BinaryPrimitives.ReadUInt64BigEndian(content[8..]);
                if (size64 > int.MaxValue) return false;
                size = (long)size64;
                header = 16;
            }
            if (size == 0) size = content.Length;
            if (size < header || size > content.Length) return false;
            var payload = content.Slice(header, (int)size - header);
            if (type is 0x7472616b or 0x6d646961 or 0x6d696e66 or 0x7374626c) // trak / mdia / minf / stbl
            {
                if (!ShiftChunkOffsets(payload, start, end, shift)) return false;
            }
            else if (type is 0x7374636f or 0x636f3634) // stco / co64
            {
                if (payload.Length < 8) return false;
                int width = type == 0x7374636f ? 4 : 8;
                uint count = BinaryPrimitives.ReadUInt32BigEndian(payload[4..]);
                if ((long)count * width > payload.Length - 8) return false;
                for (int i = 0; i < count; i++)
                {
                    var entry = payload.Slice(8 + i * width, width);
                    ulong prior = width == 4
                        ? BinaryPrimitives.ReadUInt32BigEndian(entry)
                        : BinaryPrimitives.ReadUInt64BigEndian(entry);
                    if (prior < (ulong)start || prior >= (ulong)end) return false;
                    ulong next = prior + (ulong)shift;
                    if (width == 8) BinaryPrimitives.WriteUInt64BigEndian(entry, next);
                    else
                    {
                        if (next > uint.MaxValue) return false;
                        BinaryPrimitives.WriteUInt32BigEndian(entry, (uint)next);
                    }
                }
            }
            content = content[(int)size..];
        }
        return content.IsEmpty;
    }
}
