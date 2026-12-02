using System.Runtime.InteropServices;
using SharpGen.Runtime;
using Vortice.Direct3D;
using Vortice.Direct3D11;
using Vortice.DXGI;
using Vortice.MediaFoundation;
using static Vortice.MediaFoundation.MediaFactory;
using static Vortice.MediaFoundation.MediaTypeAttributeKeys;

namespace Winshot;

public sealed record PreparedVideoSource(VideoSourceSnapshot Snapshot, Size? PixelSize, double Duration, long FileSize,
    VideoExportEncodingPlan.Source? EncodingSource, int AudioTrackCount)
{
    public string Asset => Snapshot.MediaURL;
    public double FrameDuration => EncodingSource?.EffectiveFrameDuration ?? 1d / 30;

    public static Task<PreparedVideoSource> Load(VideoSourceSnapshot snapshot, CancellationToken cancellationToken = default)
    {
        var retained = snapshot.Retain();
        return Task.Run(() =>
        {
            using (retained)
            {
                cancellationToken.ThrowIfCancellationRequested();
                long size = new FileInfo(retained.MediaURL).Length;
                if (Path.GetExtension(retained.MediaURL).Equals(".gif", StringComparison.OrdinalIgnoreCase))
                    return new PreparedVideoSource(snapshot, null, 0, size, null, 0);
                var metadata = StudioMedia.ReadMetadata(retained.MediaURL, cancellationToken);
                return new PreparedVideoSource(snapshot, metadata.Size, metadata.Duration, size, metadata.Source, metadata.AudioStreams.Length);
            }
        });
    }

    public static Task<BitmapSource?> Thumbnail(VideoSourceSnapshot snapshot, double time, Size maximumSize,
        CancellationToken cancellationToken = default)
    {
        if (!double.IsFinite(time) || !(maximumSize.Width > 0 && maximumSize.Height > 0))
            return Task.FromResult<BitmapSource?>(null);
        var retained = snapshot.Retain();
        return Task.Run<BitmapSource?>(() =>
        {
            using (retained)
            {
                cancellationToken.ThrowIfCancellationRequested();
                using var reader = new StudioFrameReader(retained.MediaURL);
                var frame = reader.Frame(time, cancellationToken);
                double scale = Math.Min(1, Math.Min(maximumSize.Width / frame.PixelWidth, maximumSize.Height / frame.PixelHeight));
                if (scale >= 1) return frame;
                var thumbnail = new TransformedBitmap(frame, new ScaleTransform(scale, scale));
                thumbnail.Freeze();
                return thumbnail;
            }
        });
    }

    public static Task<float[]> WaveformPeaks(VideoSourceSnapshot snapshot, double duration, int buckets,
        CancellationToken cancellationToken = default)
    {
        if (!double.IsFinite(duration) || duration <= 0 || buckets <= 0)
            return Task.FromResult(Array.Empty<float>());
        var retained = snapshot.Retain();
        return Task.Run(() =>
        {
            using (retained)
            {
                cancellationToken.ThrowIfCancellationRequested();
                var streams = StudioMedia.ReadMetadata(retained.MediaURL, cancellationToken, inspectCadence: false).AudioStreams;
                if (streams.Length == 0) return Array.Empty<float>();
                var peaks = new float[buckets];
                foreach (int index in streams)
                {
                    using var reader = new StudioAudioReader(retained.MediaURL, index);
                    reader.AddWaveformPeaks(peaks, duration, cancellationToken);
                }
                return peaks;
            }
        });
    }
}

internal static class StudioMedia
{
    public const long TicksPerSecond = 10_000_000;
    private static readonly Lazy<bool> Started = new(() => { MFStartup().CheckError(); return true; });
    private static readonly Guid PresentationDuration = new("6c990d33-bb8e-477a-8598-0d5d96fcd88a");
    public static void Startup() => _ = Started.Value;
    public static long Ticks(double seconds) => (long)Math.Round(seconds * TicksPerSecond, MidpointRounding.AwayFromZero);
    public static ulong Pack(uint a, uint b) => ((ulong)a << 32) | b;
    public static (uint High, uint Low) Unpack(ulong value) => ((uint)(value >> 32), (uint)value);
    public static uint GetUInt(IMFAttributes attributes, Guid key) => attributes.GetUInt32(key, out uint value).Success ? value : 0;

    public sealed record Metadata(Size Size, Size RawSize, Matrix Orientation, double Duration,
        VideoExportEncodingPlan.Source Source, int[] AudioStreams);

    public static Metadata ReadMetadata(string path, CancellationToken cancellationToken = default, bool inspectCadence = true)
    {
        Startup();
        using var reader = MFCreateSourceReaderFromURL(path, null!);
        using var video = reader.GetNativeMediaType(SourceReaderIndex.FirstVideoStream, 0);
        var (w, h) = Unpack(video.GetUInt64(FrameSize));
        var rawSize = new Size(w, h);
        var orientation = StudioMovieOrientation.Read(path) ?? Orientation(GetUInt(video, VideoRotation));
        var geometry = VideoRenderGeometry.Layout(rawSize, orientation) ??
            throw new InvalidDataException("Invalid video dimensions.");
        var (numerator, denominator) = Unpack(video.GetUInt64(FrameRate, out ulong rate).Success ? rate : 0);
        double fps = denominator > 0 ? (double)numerator / denominator : 0;
        var durationValue = reader.GetPresentationAttribute(SourceReaderIndex.MediaSource, PresentationDuration).Value;
        double duration = Convert.ToDouble(durationValue, System.Globalization.CultureInfo.InvariantCulture) / TicksPerSecond;
        if (!(duration > 0) || !double.IsFinite(duration)) throw new InvalidDataException("Invalid video duration.");
        var streams = new List<int>();
        for (int i = 0; i < 256; i++)
        {
            try
            {
                using var type = reader.GetNativeMediaType(i, 0);
                if (type.GetGUID(MajorType) == MediaTypeGuids.Audio) streams.Add(i);
            }
            catch (SharpGenException e) when (e.ResultCode.Code == unchecked((int)0xC00D36B3)) { break; }
        }
        reader.SetStreamSelection(SourceReaderIndex.AllStreams, false);
        reader.SetStreamSelection(SourceReaderIndex.FirstVideoStream, true);
        double declared = Path.GetExtension(path).ToLowerInvariant() is ".mp4" or ".mov" or ".m4v"
            ? VideoFrameCadence.ReadDeclaredDuration(path)?.Seconds ?? double.NaN : double.NaN;
        var (measured, minimum, videoEnd) = inspectCadence && !(declared is >= 0.001 and <= 1)
            ? InspectCadence(reader, duration, fps, cancellationToken) : (double.NaN, double.NaN, double.NaN);
        double cadence = declared is >= 0.001 and <= 1 ? declared : measured;
        if (double.IsFinite(videoEnd) && videoEnd > 0) duration = videoEnd;
        return new Metadata(geometry.UprightSize, rawSize, geometry.LayerTransform, duration,
            new(geometry.UprightSize, GetUInt(video, AvgBitrate), video.GetGUID(Subtype), fps,
                minimum is >= 0.001 and <= 1 ? minimum : fps > 0 ? 1 / fps : 0, cadence), streams.ToArray());
    }

    private static (double Cadence, double Minimum, double VideoEnd) InspectCadence(IMFSourceReader reader,
        double duration, double fps, CancellationToken cancellationToken)
    {
        var intervals = new List<double>();
        var visited = new HashSet<long>();
        double videoEnd = double.NaN;
        for (int batch = 0; batch < 9; batch++)
        {
            cancellationToken.ThrowIfCancellationRequested();
            bool tail = batch == 8;
            reader.SetCurrentPosition(Ticks(tail ? Math.Max(0, duration - Math.Min(1, duration / 2)) : duration * batch / 8));
            var times = new SortedSet<long>();
            long lastEnd = 0;
            int limit = tail ? 512 : 128;
            for (int i = 0; i < limit; i++)
            {
                cancellationToken.ThrowIfCancellationRequested();
                using var sample = reader.ReadSample(SourceReaderIndex.FirstVideoStream, SourceReaderControlFlag.None,
                    out _, out var flags, out long timestamp);
                if ((flags & SourceReaderFlag.EndOfStream) != 0)
                {
                    if (tail && lastEnd > 0) videoEnd = (double)lastEnd / TicksPerSecond;
                    break;
                }
                if (sample is null) continue;
                times.Add(timestamp);
                if (tail)
                {
                    try { lastEnd = Math.Max(lastEnd, timestamp + sample.SampleDuration); }
                    catch (SharpGenException) { }
                }
            }
            // Native H.264 samples can arrive in decoder order. Measure presentation order.
            long? previous = null;
            foreach (long timestamp in times)
            {
                if (previous is long earlier && visited.Add(earlier))
                    intervals.Add((double)(timestamp - earlier) / TicksPerSecond);
                previous = timestamp;
            }
        }
        double minimum = intervals.Where(t => t is >= 0.001 and <= 1).DefaultIfEmpty(double.NaN).Min();
        return (VideoExportEncodingPlan.RepresentativeDuration(intervals, fps), minimum, videoEnd);
    }

    internal static Matrix Orientation(uint rotation)
    {
        Matrix m = Matrix.Identity;
        m.Rotate(rotation % 360);
        return m;
    }

    public static IMFSample Sample(ReadOnlySpan<byte> bytes, long time, long duration)
    {
        using var buffer = MFCreateMemoryBuffer(bytes.Length);
        buffer.Lock(out var data, out _, out _);
        try { CopyToPointer(bytes, data); }
        finally { buffer.Unlock(); }
        buffer.CurrentLength = bytes.Length;
        var sample = MFCreateSample();
        try
        {
            sample.SampleTime = time;
            sample.SampleDuration = duration;
            sample.AddBuffer(buffer);
            return sample;
        }
        catch { sample.Dispose(); throw; }
    }

    private static unsafe void CopyToPointer(ReadOnlySpan<byte> bytes, IntPtr data) =>
        bytes.CopyTo(new Span<byte>((void*)data, bytes.Length));

    public static byte[] Bytes(IMFSample sample)
    {
        using var buffer = sample.ConvertToContiguousBuffer();
        buffer.Lock(out var address, out _, out int length);
        try
        {
            var data = new byte[length];
            Marshal.Copy(address, data, 0, length);
            return data;
        }
        finally { buffer.Unlock(); }
    }

    public static IMFMediaType AudioType(Guid subtype, uint rate, uint channels)
    {
        var type = MFCreateMediaType();
        type.Set(MajorType, MediaTypeGuids.Audio).CheckError();
        type.Set(Subtype, subtype).CheckError();
        type.Set(AudioSamplesPerSecond, rate).CheckError();
        type.Set(AudioNumChannels, channels).CheckError();
        type.Set(AudioBitsPerSample, 16u).CheckError();
        bool pcm = subtype == AudioFormatGuids.Pcm;
        type.Set(AudioBlockAlignment, pcm ? 2 * channels : 1u).CheckError();
        type.Set(AudioAvgBytesPerSecond, pcm ? rate * channels * 2 : 16_000u).CheckError();
        return type;
    }
}

internal sealed class StudioFrameReader : IDisposable
{
    private readonly string path;
    private IMFSourceReader reader;
    private ID3D11Device? device;
    private IMFDXGIDeviceManager? manager;
    private readonly List<(long Start, BitmapSource Image)> frames = [];
    private int width;
    private int height;
    private int stride;
    private Matrix orientation;
    private long position = -1;
    private bool ended;

    public StudioFrameReader(string path)
    {
        this.path = path;
        StudioMedia.Startup();
        try
        {
            device = D3D11.D3D11CreateDevice(DriverType.Hardware, DeviceCreationFlags.BgraSupport | DeviceCreationFlags.VideoSupport);
            using (var multithread = device.ImmediateContext.QueryInterfaceOrNull<ID3D11Multithread>())
                multithread?.SetMultithreadProtected(true);
            manager = MFCreateDXGIDeviceManager();
            manager.ResetDevice(device).CheckError();
            reader = Open(path, manager);
        }
        catch (SharpGenException)
        {
            manager?.Dispose();
            manager = null;
            device?.Dispose();
            device = null;
            reader = Open(path, null);
        }

        try { ReadFormat(); }
        catch { Dispose(); throw; }
    }

    private void ReadFormat()
    {
        using var type = reader.GetCurrentMediaType(SourceReaderIndex.FirstVideoStream);
        using var native = reader.GetNativeMediaType(SourceReaderIndex.FirstVideoStream, 0);
        var (w, h) = StudioMedia.Unpack(type.GetUInt64(FrameSize));
        width = checked((int)w);
        height = checked((int)h);
        if (width is < 1 or > 16384 || height is < 1 or > 16384) throw new InvalidDataException("Invalid decoded frame size.");
        stride = unchecked((int)StudioMedia.GetUInt(type, DefaultStride));
        if (stride == 0) stride = -width * 4;
        orientation = StudioMovieOrientation.Read(path) ?? StudioMedia.Orientation(StudioMedia.GetUInt(native, VideoRotation));
    }

    private static IMFSourceReader Open(string path, IMFDXGIDeviceManager? manager)
    {
        using var attributes = MFCreateAttributes(4);
        if (manager is not null)
        {
            attributes.Set(SourceReaderAttributeKeys.D3DManager, manager).CheckError();
            attributes.Set(SinkWriterAttributeKeys.ReadwriteEnableHardwareTransforms, true).CheckError();
            attributes.Set(SinkWriterAttributeKeys.ReadwriteD3DOptional, true).CheckError();
            attributes.Set(SourceReaderAttributeKeys.EnableAdvancedVideoProcessing, true).CheckError();
        }
        else
        {
            attributes.Set(SourceReaderAttributeKeys.EnableVideoProcessing, true).CheckError();
        }
        var reader = MFCreateSourceReaderFromURL(path, attributes);
        try
        {
            reader.SetStreamSelection(SourceReaderIndex.AllStreams, false);
            reader.SetStreamSelection(SourceReaderIndex.FirstVideoStream, true);
            using var type = MFCreateMediaType();
            type.Set(MajorType, MediaTypeGuids.Video).CheckError();
            type.Set(Subtype, VideoFormatGuids.Rgb32).CheckError();
            reader.SetCurrentMediaType(SourceReaderIndex.FirstVideoStream, type);
            return reader;
        }
        catch { reader.Dispose(); throw; }
    }

    public BitmapSource Frame(double time, CancellationToken cancellationToken = default)
    {
        if (!double.IsFinite(time)) throw new ArgumentOutOfRangeException(nameof(time));
        try { return DecodeFrame(time, cancellationToken); }
        catch (Exception e) when (device is not null && e is SharpGenException or InvalidDataException)
        {
            // A negotiated hardware transform can return no RGB frames, for example with
            // unsupported dimensions or profiles. Retry the read through the software MFT.
            var replacement = Open(path, null);
            reader.Dispose();
            manager?.Dispose();
            device.Dispose();
            reader = replacement;
            manager = null;
            device = null;
            frames.Clear();
            position = -1;
            ended = false;
            ReadFormat();
            return DecodeFrame(time, cancellationToken);
        }
    }

    private BitmapSource DecodeFrame(double time, CancellationToken cancellationToken)
    {
        long target = StudioMedia.Ticks(Math.Max(0, time));
        if (frames.Count > 0 && target >= frames[0].Start &&
            (target <= frames[^1].Start || ended)) return FindFrame(target);
        if (position < 0 || target < position || target - position > StudioMedia.TicksPerSecond)
            Seek(target);
        ReadThrough(target, cancellationToken);
        if (frames.Count == 0 && target > 0)
        {
            // An endpoint can seek directly to EOS. Start just before it and recover its last frame.
            Seek(Math.Max(0, target - StudioMedia.TicksPerSecond / 4));
            ReadThrough(target, cancellationToken);
        }
        if (frames.Count == 0) throw new InvalidDataException("No video frames could be decoded.");
        return FindFrame(target);
    }

    private void Seek(long target)
    {
        reader.SetCurrentPosition(target);
        frames.Clear();
        position = target;
        ended = false;
    }

    private void ReadThrough(long target, CancellationToken cancellationToken)
    {
        int capacity = Math.Clamp(64 * 1024 * 1024 / checked(width * height * 4), 2, 6);
        while (!ended)
        {
            cancellationToken.ThrowIfCancellationRequested();
            using var sample = reader.ReadSample(SourceReaderIndex.FirstVideoStream, SourceReaderControlFlag.None,
                out _, out var flags, out long timestamp);
            ended = (flags & SourceReaderFlag.EndOfStream) != 0;
            if (sample is null) continue;
            position = timestamp;
            frames.Add((timestamp, CopyFrame(sample)));
            if (frames.Count > capacity) frames.RemoveAt(0);
            if (timestamp >= target) return;
        }
    }

    private BitmapSource FindFrame(long target)
    {
        for (int i = frames.Count - 1; i >= 0; i--)
            if (frames[i].Start <= target) return frames[i].Image;
        return frames[0].Image;
    }

    private BitmapSource CopyFrame(IMFSample sample)
    {
        using var buffer = sample.GetBufferByIndex(0);
        using var plane = buffer.QueryInterfaceOrNull<IMF2DBuffer>();
        int rowBytes = width * 4;
        var bytes = new byte[checked(rowBytes * height)];
        if (plane is not null)
        {
            plane.Lock2D(out var data, out int pitch);
            try
            {
                for (int y = 0; y < height; y++)
                    Marshal.Copy(data + y * pitch, bytes, y * rowBytes, rowBytes);
            }
            finally { plane.Unlock2D(); }
        }
        else
        {
            buffer.Lock(out var data, out _, out int size);
            try
            {
                int pitch = Math.Abs(stride);
                if (pitch < rowBytes || (long)pitch * (height - 1) + rowBytes > size)
                    throw new InvalidDataException("The RGB frame is incomplete.");
                for (int y = 0; y < height; y++)
                    Marshal.Copy(data + (stride < 0 ? height - 1 - y : y) * pitch, bytes, y * rowBytes, rowBytes);
            }
            finally { buffer.Unlock(); }
        }
        var bitmap = BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgr32, null, bytes, rowBytes);
        bitmap.Freeze();
        if (orientation.IsIdentity) return bitmap;
        var matrix = orientation;
        matrix.OffsetX = matrix.OffsetY = 0;
        var transformed = new TransformedBitmap(bitmap, new MatrixTransform(matrix));
        transformed.Freeze();
        return transformed;
    }

    public void Dispose()
    {
        reader.Dispose();
        manager?.Dispose();
        device?.Dispose();
    }
}
