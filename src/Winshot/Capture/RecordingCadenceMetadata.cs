using System.Buffers.Binary;
using System.Text;

namespace Winshot;

public static partial class VideoFrameCadence
{
    // QuickTime's software user-data atom carries the same value as the Mac writer.
    private const uint Moov = 0x6d6f6f76, Udta = 0x75647461, Software = 0xa9737772;

    public static RecordingFrameDuration? ReadDeclaredDuration(string url)
    {
        using var file = File.OpenRead(url);
        foreach (var movie in Atoms(file, 0, file.Length))
        {
            if (movie.Type != Moov) continue;
            foreach (var user in Atoms(file, movie.Payload, movie.End))
            {
                if (user.Type != Udta) continue;
                foreach (var item in Atoms(file, user.Payload, user.End))
                {
                    int length = (int)Math.Min(100L, item.End - item.Payload);
                    if (item.Type != Software || length is < 4 or >= 100) continue;
                    byte[] value = new byte[length];
                    file.Position = item.Payload;
                    file.ReadExactly(value);
                    int size = BinaryPrimitives.ReadUInt16BigEndian(value);
                    if (size > length - 4) continue;
                    if (DeclaredDuration([Encoding.UTF8.GetString(value, 4, size)]) is { } cadence) return cadence;
                }
            }
        }
        return null;
    }

    internal static void WriteDeclaredDuration(string url, RecordingFrameDuration duration)
    {
        if (Metadata(duration) is not { } text) return;
        using var file = new FileStream(url, FileMode.Open, FileAccess.ReadWrite, FileShare.Read);
        var movie = Atoms(file, 0, file.Length).FirstOrDefault(atom => atom.Type == Moov && atom.End == file.Length);
        if (movie.Type != Moov) return;
        var value = Encoding.UTF8.GetBytes(text);
        var entry = new byte[20 + value.Length];
        BinaryPrimitives.WriteUInt32BigEndian(entry, (uint)entry.Length);
        BinaryPrimitives.WriteUInt32BigEndian(entry.AsSpan(4), Udta);
        BinaryPrimitives.WriteUInt32BigEndian(entry.AsSpan(8), (uint)entry.Length - 8);
        BinaryPrimitives.WriteUInt32BigEndian(entry.AsSpan(12), Software);
        BinaryPrimitives.WriteUInt16BigEndian(entry.AsSpan(16), (ushort)value.Length);
        value.CopyTo(entry, 20);
        if (movie.Payload - movie.Start != 8 || movie.End - movie.Start + entry.Length > uint.MaxValue) return;

        try
        {
            file.Position = movie.End;
            file.Write(entry);
            file.Flush(true);
            SetSize(movie.End - movie.Start + entry.Length);
        }
        catch
        {
            file.SetLength(movie.End);
            SetSize(movie.End - movie.Start);
            throw;
        }

        void SetSize(long size)
        {
            Span<byte> bytes = stackalloc byte[4];
            BinaryPrimitives.WriteUInt32BigEndian(bytes, (uint)size);
            file.Position = movie.Start;
            file.Write(bytes);
            file.Flush(true);
        }
    }

    private readonly record struct Atom(uint Type, long Start, long Payload, long End);

    private static IEnumerable<Atom> Atoms(FileStream file, long start, long end)
    {
        var header = new byte[8];
        while (start <= end - 8)
        {
            file.Position = start;
            file.ReadExactly(header);
            ulong size = BinaryPrimitives.ReadUInt32BigEndian(header);
            uint type = BinaryPrimitives.ReadUInt32BigEndian(header.AsSpan(4));
            int headerSize = 8;
            if (size == 0) size = (ulong)(end - start);
            else if (size == 1)
            {
                if (start > end - 16) yield break;
                file.ReadExactly(header);
                size = BinaryPrimitives.ReadUInt64BigEndian(header);
                headerSize = 16;
            }
            if (size < (uint)headerSize || size > (ulong)(end - start)) yield break;
            long next = start + (long)size;
            yield return new Atom(type, start, start + headerSize, next);
            start = next;
        }
    }
}
