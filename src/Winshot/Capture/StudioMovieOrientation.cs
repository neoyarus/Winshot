using System.Buffers.Binary;

namespace Winshot;

/// <summary>Reads the ISO BMFF display matrix, including reflections omitted by MF_MT_VIDEO_ROTATION.</summary>
internal static class StudioMovieOrientation
{
    private const uint Movie = 0x6D6F6F76; // moov
    private const uint Track = 0x7472616B; // trak
    private const uint TrackHeader = 0x746B6864; // tkhd
    private const uint Media = 0x6D646961; // mdia
    private const uint Handler = 0x68646C72; // hdlr
    private const uint Video = 0x76696465; // vide

    internal readonly record struct Box(uint Kind, long Start, long Payload, long End);

    public static Matrix? Read(string path)
    {
        if (Path.GetExtension(path).ToLowerInvariant() is not (".mp4" or ".mov" or ".m4v" or ".3gp")) return null;
        using var input = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
        foreach (var movie in Boxes(input, 0, input.Length).Where(b => b.Kind == Movie))
        foreach (var track in Boxes(input, movie.Payload, movie.End).Where(b => b.Kind == Track))
        {
            var fields = Boxes(input, track.Payload, track.End).ToArray();
            var media = fields.FirstOrDefault(b => b.Kind == Media);
            var header = fields.FirstOrDefault(b => b.Kind == TrackHeader);
            if (media == default || header == default || !IsVideo(input, media)) continue;
            return ReadMatrix(input, header, out _);
        }
        return null;
    }

    internal static IEnumerable<Box> Boxes(Stream input, long from, long end)
    {
        var bytes = new byte[8];
        for (long offset = from; end - offset >= 8;)
        {
            input.Position = offset;
            input.ReadExactly(bytes);
            ulong size = BinaryPrimitives.ReadUInt32BigEndian(bytes);
            uint kind = BinaryPrimitives.ReadUInt32BigEndian(bytes.AsSpan(4));
            int header = 8;
            if (size == 1)
            {
                if (end - offset < 16) yield break;
                input.ReadExactly(bytes);
                size = BinaryPrimitives.ReadUInt64BigEndian(bytes);
                header = 16;
            }
            else if (size == 0) size = (ulong)(end - offset);
            if (size < (ulong)header || size > (ulong)(end - offset)) yield break;
            yield return new Box(kind, offset, offset + header, offset + (long)size);
            offset += (long)size;
        }
    }

    private static bool IsVideo(Stream input, Box media)
    {
        foreach (var handler in Boxes(input, media.Payload, media.End))
        {
            if (handler.Kind != Handler || handler.End - handler.Payload < 12) continue;
            Span<byte> bytes = stackalloc byte[4];
            input.Position = handler.Payload + 8;
            input.ReadExactly(bytes);
            return BinaryPrimitives.ReadUInt32BigEndian(bytes) == Video;
        }
        return false;
    }

    internal static Matrix? ReadMatrix(Stream input, Box header, out long offset)
    {
        offset = 0;
        input.Position = header.Payload;
        int version = input.ReadByte();
        if (version is not (0 or 1)) return null;
        offset = header.Payload + (version == 0 ? 40 : 52);
        if (header.End - offset < 36) return null;
        Span<byte> bytes = stackalloc byte[36];
        input.Position = offset;
        input.ReadExactly(bytes);
        static int At(ReadOnlySpan<byte> data, int index) => BinaryPrimitives.ReadInt32BigEndian(data[(index * 4)..]);
        if (At(bytes, 2) != 0 || At(bytes, 5) != 0 || At(bytes, 8) != 0x40000000) return null;
        const double fixedPoint = 65536;
        var matrix = new Matrix(At(bytes, 0) / fixedPoint, At(bytes, 1) / fixedPoint,
            At(bytes, 3) / fixedPoint, At(bytes, 4) / fixedPoint, At(bytes, 6) / fixedPoint, At(bytes, 7) / fixedPoint);
        // Standard display rotations/reflections can be applied without interpolation.
        bool orthogonal = (matrix.M12 == 0 && matrix.M21 == 0 && matrix.M11 != 0 && matrix.M22 != 0) ||
            (matrix.M11 == 0 && matrix.M22 == 0 && matrix.M12 != 0 && matrix.M21 != 0);
        return orthogonal ? matrix : null;
    }
}
