using System.Buffers.Binary;
using System.Text;

namespace Winshot;

public static partial class VideoFrameCadence
{
    // QuickTime's software user-data item carries the Mac writer's value.
    private const uint Moov = 0x6d6f6f76, Udta = 0x75647461, Software = 0xa9737772, Mfra = 0x6d667261;

    public static RecordingFrameDuration? ReadDeclaredDuration(string url)
    {
        using var file = new FileStream(url, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
        foreach (var atom in Atoms(file, 0, file.Length))
        {
            if (atom.Type == Udta && ReadUserData(file, atom) is { } fragmentCadence) return fragmentCadence;
            if (atom.Type != Moov) continue;
            foreach (var user in Atoms(file, atom.Payload, atom.End))
                if (user.Type == Udta && ReadUserData(file, user) is { } cadence) return cadence;
        }
        return null;
    }

    internal static long ReadMovieDuration(string url)
    {
        using var file = new FileStream(url, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
        foreach (var movie in Atoms(file, 0, file.Length))
        {
            if (movie.Type != Moov) continue;
            foreach (var header in Atoms(file, movie.Payload, movie.End))
            {
                if (header.Type != 0x6d766864 || header.End - header.Payload < 20) continue;
                file.Position = header.Payload;
                int version = file.ReadByte();
                if (version is not (0 or 1)) return 0;
                int prefix = version == 1 ? 20 : 12;
                int length = version == 1 ? 12 : 8;
                if (header.End - header.Payload < prefix + length) return 0;
                file.Position = header.Payload + prefix;
                var data = new byte[length];
                file.ReadExactly(data);
                uint scale = BinaryPrimitives.ReadUInt32BigEndian(data);
                ulong duration = version == 1
                    ? BinaryPrimitives.ReadUInt64BigEndian(data.AsSpan(4))
                    : BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan(4));
                if (scale == 0 || duration == uint.MaxValue || duration == ulong.MaxValue) return 0;
                double ticks = duration * (double)TimeSpan.TicksPerSecond / scale;
                return ticks < long.MaxValue ? (long)Math.Round(ticks) : 0;
            }
        }
        return 0;
    }

    private static RecordingFrameDuration? ReadUserData(FileStream file, Atom user)
    {
        foreach (var item in Atoms(file, user.Payload, user.End))
        {
            long length = item.End - item.Payload;
            if (item.Type != Software || length is < 4 or > 100) continue;
            byte[] value = new byte[(int)length];
            file.Position = item.Payload;
            file.ReadExactly(value);
            int size = BinaryPrimitives.ReadUInt16BigEndian(value);
            if (size > length - 4) continue;
            if (DeclaredDuration([Encoding.UTF8.GetString(value, 4, size)]) is { } cadence) return cadence;
        }
        return null;
    }

    internal static void WriteDeclaredDuration(string url, RecordingFrameDuration duration)
    {
        if (Metadata(duration) is not { } text) return;
        using var file = new FileStream(url, FileMode.Open, FileAccess.ReadWrite, FileShare.Read);
        long originalLength = file.Length;
        var tail = Atoms(file, 0, originalLength).LastOrDefault();
        if (tail.Type == 0 || tail.End != originalLength) return;
        var value = Encoding.UTF8.GetBytes(text);
        var entry = new byte[20 + value.Length];
        BinaryPrimitives.WriteUInt32BigEndian(entry, (uint)entry.Length);
        BinaryPrimitives.WriteUInt32BigEndian(entry.AsSpan(4), Udta);
        BinaryPrimitives.WriteUInt32BigEndian(entry.AsSpan(8), (uint)entry.Length - 8);
        BinaryPrimitives.WriteUInt32BigEndian(entry.AsSpan(12), Software);
        BinaryPrimitives.WriteUInt16BigEndian(entry.AsSpan(16), (ushort)value.Length);
        value.CopyTo(entry, 20);

        // A tail moov can grow in place. For fast-start or fragmented MP4s,
        // keep every audio/video offset intact by writing an outer udta box.
        bool growMovie = tail.Type == Moov && tail.Payload - tail.Start == 8 &&
            originalLength - tail.Start + entry.Length <= uint.MaxValue;
        long writeAt = originalLength;
        byte[] footer = [];
        if (tail.Type == Mfra)
        {
            // The fragment random-access index remains at EOF, with its
            // absolute offsets still pointing to the original fragments.
            long length = tail.End - tail.Start;
            if (length > 8 * 1024 * 1024) return;
            writeAt = tail.Start;
            footer = new byte[(int)length];
            file.Position = writeAt;
            file.ReadExactly(footer);
        }

        try
        {
            file.Position = writeAt;
            file.Write(entry);
            file.Write(footer);
            file.Flush(true);
            if (growMovie) SetMovieSize(originalLength - tail.Start + entry.Length);
        }
        catch
        {
            file.Position = writeAt;
            file.Write(footer);
            file.SetLength(originalLength);
            if (growMovie) SetMovieSize(originalLength - tail.Start);
            throw;
        }

        void SetMovieSize(long size)
        {
            Span<byte> bytes = stackalloc byte[4];
            BinaryPrimitives.WriteUInt32BigEndian(bytes, (uint)size);
            file.Position = tail.Start;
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
