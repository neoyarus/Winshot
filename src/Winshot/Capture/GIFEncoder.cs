using System.Text;

namespace Winshot;

/// <summary>Streaming GIF89a writer with local palettes, changed rectangles and centisecond holds.</summary>
public sealed class GIFEncoder : IDisposable
{
    private readonly object _gate = new();
    private readonly string _url;
    private readonly Action<Stream, byte[]> _write;
    private FileStream? _file;
    private byte[]? _pixels, _pending;
    private int _width, _height;
    private long _tick = -1, _pendingTick;
    private double _lastTime;
    private bool _complete;

    public GIFEncoder(string url, Action<Stream, byte[]>? writeData = null)
    {
        _url = url;
        _write = writeData ?? ((stream, data) => stream.Write(data));
        _file = new FileStream(url, FileMode.CreateNew, FileAccess.Write, FileShare.None);
    }

    public void AddFrame(BitmapSource image, double at)
    {
        var bitmap = image.Format == PixelFormats.Bgra32 ? image : new FormatConvertedBitmap(image, PixelFormats.Bgra32, null, 0);
        int stride = checked(bitmap.PixelWidth * 4);
        var data = new byte[checked(stride * bitmap.PixelHeight)];
        bitmap.CopyPixels(data, stride, 0);
        AddFrame(data, bitmap.PixelWidth, bitmap.PixelHeight, stride, at);
    }

    public void AddFrame(ReadOnlySpan<byte> bgra, int width, int height, int stride, double at)
    {
        lock (_gate)
        {
            try
            {
                EnsureOpen();
                long tick = Tick(at);
                if (tick <= _tick || (_tick < 0 && tick != 0)) throw InvalidTime();
                if (width is < 1 or > ushort.MaxValue || height is < 1 or > ushort.MaxValue ||
                    (long)width * height > 64 * 1024 * 1024 ||
                    (_pending is not null && (width != _width || height != _height)) ||
                    !RecordingSampleValidation.IsCompleteFrame(width, height, stride, bgra.Length))
                    throw new InvalidDataException(L("The recording contains an unsupported GIF frame."));

                _width = width;
                _height = height;
                var region = CopyAndCompare(bgra, stride);
                if (!region.IsEmpty)
                {
                    var packet = Encode(region);
                    if (_pending is null) WriteHeader();
                    else WritePending(tick - _pendingTick);
                    _pending = packet;
                    _pendingTick = tick;
                }
                _tick = tick;
                _lastTime = at;
            }
            catch { Abort(); throw; }
        }
    }

    public void Finish(double at)
    {
        lock (_gate)
        {
            if (_complete) return;
            try
            {
                EnsureOpen();
                if (_pending is null) throw new InvalidDataException(L("No frames were read from the recording."));
                long tick = Tick(at);
                if (at <= _lastTime) throw InvalidTime();
                WritePending(Math.Max(tick, _tick + 1) - _pendingTick);
                _write(_file!, [0x3b]);
                _file!.Flush(true);
                _file.Dispose();
                _file = null;
                _pixels = _pending = null;
                _complete = true;
            }
            catch { Abort(); throw; }
        }
    }

    private Int32Rect CopyAndCompare(ReadOnlySpan<byte> bgra, int stride)
    {
        int rowBytes = _width * 4;
        bool first = _pixels is null;
        _pixels ??= new byte[checked(rowBytes * _height)];
        int left = _width, right = -1, top = _height, bottom = -1;
        for (int y = 0; y < _height; y++)
        {
            var row = bgra.Slice(y * stride, rowBytes);
            var previous = _pixels.AsSpan(y * rowBytes, rowBytes);
            if (!first && !row.SequenceEqual(previous))
            {
                for (int x = 0; x < rowBytes; x += 4)
                {
                    if (row.Slice(x, 3).SequenceEqual(previous.Slice(x, 3))) continue;
                    left = Math.Min(left, x / 4);
                    right = Math.Max(right, x / 4);
                    top = Math.Min(top, y);
                    bottom = y;
                }
            }
            row.CopyTo(previous);
        }
        if (first) return new Int32Rect(0, 0, _width, _height);
        return right < 0 ? Int32Rect.Empty : new Int32Rect(left, top, right - left + 1, bottom - top + 1);
    }

    private byte[] Encode(Int32Rect region)
    {
        const int bins = 1 << 15;
        var histogram = new PaletteTotals[bins];
        for (int y = region.Y; y < region.Y + region.Height; y++)
        {
            int pixel = (y * _width + region.X) * 4;
            for (int x = 0; x < region.Width; x++, pixel += 4)
            {
                int b = _pixels![pixel], g = _pixels[pixel + 1], r = _pixels[pixel + 2];
                ref var color = ref histogram[ColorBin(r, g, b)];
                color.Count++;
                color.Red += r;
                color.Green += g;
                color.Blue += b;
            }
        }

        var root = new PaletteNode();
        var levels = new List<PaletteNode>[6];
        for (int i = 0; i < levels.Length; i++) levels[i] = [];
        int leaves = 0;
        for (int bin = 0; bin < histogram.Length; bin++)
        {
            ref var color = ref histogram[bin];
            if (color.Count == 0) continue;
            int r = (bin >> 10) << 3, g = (bin >> 5 & 31) << 3, b = (bin & 31) << 3;
            var node = root;
            for (int depth = 0; depth < levels.Length; depth++)
            {
                node.Count += color.Count;
                node.Red += color.Red;
                node.Green += color.Green;
                node.Blue += color.Blue;
                if (depth == levels.Length - 1) break;
                int branch = Branch(r, g, b, depth);
                node.Children ??= new PaletteNode[8];
                if (node.Children[branch] is null)
                {
                    var child = new PaletteNode();
                    node.Children[branch] = child;
                    levels[depth].Add(child);
                    if (depth == levels.Length - 2) leaves++;
                }
                node = node.Children[branch];
            }
        }

        // Collapse the least-used branches at each depth first.
        levels[^1].Add(root);
        for (int depth = levels.Length - 3; depth >= -1 && leaves > 256; depth--)
        {
            var nodes = depth < 0 ? levels[^1] : levels[depth];
            foreach (var node in nodes.OrderBy(n => n.Count))
            {
                if (leaves <= 256) break;
                if (node.Children is not { } children) continue;
                leaves -= children.Count(c => c is not null) - 1;
                node.Children = null;
            }
        }

        var palette = new List<byte>(768);
        AddColors(root, palette);
        int bits = 1;
        while ((1 << bits) < palette.Count / 3) bits++;
        using var output = new MemoryStream();
        using var writer = new BinaryWriter(output, Encoding.ASCII, leaveOpen: true);
        writer.Write((byte)0x2c);
        writer.Write((ushort)region.X);
        writer.Write((ushort)region.Y);
        writer.Write((ushort)region.Width);
        writer.Write((ushort)region.Height);
        writer.Write((byte)(0x80 | (bits - 1)));
        writer.Write(palette.ToArray());
        for (int i = palette.Count; i < 3 * (1 << bits); i++) writer.Write((byte)0);

        var lookup = new byte[bins];
        for (int bin = 0; bin < histogram.Length; bin++)
        {
            if (histogram[bin].Count == 0) continue;
            int r = (bin >> 10) << 3, g = (bin >> 5 & 31) << 3, b = (bin & 31) << 3;
            var node = root;
            for (int depth = 0; node.Children is { } children; depth++)
                node = children[Branch(r, g, b, depth)];
            lookup[bin] = (byte)node.Index;
        }

        var lzw = new Lzw(writer, Math.Max(2, bits));
        for (int y = region.Y; y < region.Y + region.Height; y++)
        {
            int pixel = (y * _width + region.X) * 4;
            for (int x = 0; x < region.Width; x++, pixel += 4)
                lzw.Add(lookup[ColorBin(_pixels![pixel + 2], _pixels[pixel + 1], _pixels[pixel])]);
        }
        lzw.Finish();
        return output.ToArray();
    }

    private static int ColorBin(int r, int g, int b) => (r >> 3) << 10 | (g >> 3) << 5 | b >> 3;

    private static int Branch(int r, int g, int b, int depth)
    {
        int shift = 7 - depth;
        return ((r >> shift & 1) << 2) | ((g >> shift & 1) << 1) | (b >> shift & 1);
    }

    private static void AddColors(PaletteNode node, List<byte> palette)
    {
        if (node.Children is { } children)
        {
            foreach (var child in children)
                if (child is not null) AddColors(child, palette);
            return;
        }
        node.Index = palette.Count / 3;
        palette.Add((byte)(node.Red / node.Count));
        palette.Add((byte)(node.Green / node.Count));
        palette.Add((byte)(node.Blue / node.Count));
    }

    private struct PaletteTotals
    {
        public long Red, Green, Blue;
        public int Count;
    }

    private sealed class PaletteNode
    {
        public PaletteNode[]? Children;
        public long Red, Green, Blue;
        public int Count, Index;
    }

    private void WriteHeader()
    {
        using var header = new MemoryStream();
        using var w = new BinaryWriter(header);
        w.Write("GIF89a"u8);
        w.Write((ushort)_width);
        w.Write((ushort)_height);
        w.Write(new byte[] { 0x70, 0, 0, 0x21, 0xff, 11 });
        w.Write("NETSCAPE2.0"u8);
        w.Write(new byte[] { 3, 1, 0, 0, 0 });
        _write(_file!, header.ToArray());
    }

    private void WritePending(long ticks)
    {
        while (ticks > 0)
        {
            var delay = (ushort)Math.Min(ticks, ushort.MaxValue);
            _write(_file!, [0x21, 0xf9, 4, 4, (byte)delay, (byte)(delay >> 8), 0, 0]);
            _write(_file!, _pending!);
            ticks -= delay;
        }
    }

    private static long Tick(double time)
    {
        if (!double.IsFinite(time) || time is < 0 or >= 9_000_000_000) throw InvalidTime();
        return (long)Math.Round(time * 100, MidpointRounding.AwayFromZero);
    }

    private static InvalidDataException InvalidTime() => new(L("The recording contains invalid GIF frame timing."));

    private void EnsureOpen()
    {
        if (_file is null) throw new InvalidOperationException(L("The GIF encoder is no longer accepting frames."));
    }

    private void Abort()
    {
        if (_file is null) return;
        try { _file.Dispose(); }
        catch (IOException ex) { Log.Warn(ex.Message); }
        _file = null;
        _pixels = _pending = null;
        try { File.Delete(_url); }
        catch (IOException ex) { Log.Warn(ex.Message); }
    }

    public void Dispose()
    {
        lock (_gate) Abort();
    }

    private sealed class Lzw
    {
        private readonly BinaryWriter _writer;
        private readonly int _minWidth, _clear;
        private readonly Dictionary<int, int> _codes = new(4096);
        private readonly byte[] _block = new byte[255];
        private int _width, _nextCode, _prefix = -1, _bitCount, _used;
        private uint _bits;

        public Lzw(BinaryWriter writer, int minWidth)
        {
            _writer = writer;
            _minWidth = minWidth;
            _clear = 1 << minWidth;
            _writer.Write((byte)minWidth);
            Reset();
            Emit(_clear);
        }

        public void Add(int index)
        {
            if (_prefix < 0) { _prefix = index; return; }
            int key = (_prefix << 8) | index;
            if (_codes.TryGetValue(key, out int code)) { _prefix = code; return; }
            Emit(_prefix);
            if (_nextCode < 4096)
            {
                _codes[key] = _nextCode++;
                if (_nextCode > 1 << _width) _width++;
            }
            else
            {
                Emit(_clear);
                Reset();
            }
            _prefix = index;
        }

        private void Reset()
        {
            _codes.Clear();
            _width = _minWidth + 1;
            _nextCode = _clear + 2;
        }

        private void Emit(int code)
        {
            _bits |= (uint)code << _bitCount;
            _bitCount += _width;
            while (_bitCount >= 8)
            {
                Append((byte)_bits);
                _bits >>= 8;
                _bitCount -= 8;
            }
        }

        private void Append(byte value)
        {
            _block[_used++] = value;
            if (_used == _block.Length) Flush();
        }

        private void Flush()
        {
            if (_used == 0) return;
            _writer.Write((byte)_used);
            _writer.Write(_block, 0, _used);
            _used = 0;
        }

        public void Finish()
        {
            Emit(_prefix);
            if (_nextCode == 1 << _width && _width < 12) _width++;
            Emit(_clear + 1);
            if (_bitCount != 0) Append((byte)_bits);
            Flush();
            _writer.Write((byte)0);
        }
    }
}
