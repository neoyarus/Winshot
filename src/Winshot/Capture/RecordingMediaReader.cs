using System.Runtime.InteropServices;
using Vortice.MediaFoundation;
using static Vortice.MediaFoundation.MediaFactory;

namespace Winshot;

public readonly record struct RecordingVideoFrame(BitmapSource Image, long PresentationTime, long Duration);

/// <summary>Worker-owned Media Foundation source reader. Only the requested tracks are decoded.</summary>
internal sealed class RecordingMediaReader : IDisposable
{
    private readonly RecordingMediaFoundation _media = new();
    private readonly IMFSourceReader _reader;
    internal const int Video = (int)SourceReaderIndex.FirstVideoStream;
    internal const int Audio = (int)SourceReaderIndex.FirstAudioStream;
    internal int Width { get; private set; }
    internal int Height { get; private set; }
    internal int Stride { get; private set; }
    internal long Duration { get; }
    internal RecordingFrameDuration Cadence { get; }
    internal int Rotation { get; }
    private readonly double _nominalRate;
    private readonly RecordingFrameDuration? _declaredCadence;
    internal IReadOnlyList<int> AudioStreams { get; }

    internal RecordingMediaReader(string url)
    {
        try
        {
            using var settings = MFCreateAttributes(2);
            settings.Set(SourceReaderAttributeKeys.EnableAdvancedVideoProcessing, 1u);
            _reader = MFCreateSourceReaderFromURL(url, settings);
            _reader.SetStreamSelection(SourceReaderIndex.AllStreams, false);
            long reportedDuration = 0;
            try { reportedDuration = System.Convert.ToInt64(_reader.GetPresentationAttribute(SourceReaderIndex.MediaSource, PresentationDescriptionAttributeKeys.Duration).Value); }
            catch (SharpGen.Runtime.SharpGenException ex) when ((uint)ex.HResult == 0xC00D36E6u) { }
            // MF may report one track or only the first completed fragment.
            Duration = Math.Max(reportedDuration, VideoFrameCadence.ReadMovieDuration(url));
            if (Duration <= 0) Duration = MeasureRecoveryDuration(url);
            var streams = new List<int>();
            for (int i = 0; i < 128; i++)
            {
                try
                {
                    using var type = _reader.GetNativeMediaType(i, 0);
                    if (type.GetGUID(MediaTypeAttributeKeys.MajorType) == MediaTypeGuids.Audio) streams.Add(i);
                }
                catch (SharpGen.Runtime.SharpGenException ex) when ((uint)ex.HResult == 0xC00D36B3u) { break; }
            }
            AudioStreams = streams;

            using var video = _reader.GetNativeMediaType(Video, 0);
            var size = video.GetUInt64(MediaTypeAttributeKeys.FrameSize);
            Width = (int)(size >> 32);
            Height = (int)size;
            try { Rotation = (int)video.GetUInt32(MediaTypeAttributeKeys.VideoRotation); }
            catch (SharpGen.Runtime.SharpGenException) { Rotation = 0; }
            try
            {
                var rate = video.GetUInt64(MediaTypeAttributeKeys.FrameRate);
                _nominalRate = (uint)rate > 0 ? (rate >> 32) / (double)(uint)rate : double.NaN;
            }
            catch (SharpGen.Runtime.SharpGenException) { _nominalRate = double.NaN; }
            _declaredCadence = VideoFrameCadence.ReadDeclaredDuration(url);
            Cadence = _declaredCadence ?? VideoFrameCadence.Duration(default, _nominalRate);
        }
        catch
        {
            _reader?.Dispose();
            _media.Dispose();
            throw;
        }
    }

    private static long MeasureRecoveryDuration(string url)
    {
        using var reader = MFCreateSourceReaderFromURL(url, null);
        reader.SetStreamSelection(SourceReaderIndex.AllStreams, false);
        reader.SetStreamSelection(SourceReaderIndex.FirstVideoStream, true);
        long end = 0;
        while (true)
        {
            using var sample = reader.ReadSample(SourceReaderIndex.FirstVideoStream, SourceReaderControlFlag.None,
                out _, out var flags, out _);
            if ((flags & (SourceReaderFlag.Error | SourceReaderFlag.EndOfStream)) != 0) return end;
            if (sample is not null)
                end = Math.Max(end, sample.SampleTime + SampleDuration(sample, 0));
        }
    }

    internal RecordingFrameDuration InspectCadence(CancellationToken token)
    {
        if (_declaredCadence.HasValue || Duration <= 0) return _declaredCadence ?? Cadence;
        SelectVideo(compressed: true);
        var visited = new HashSet<long>();
        var intervals = new List<RecordingFrameDuration>();
        for (int region = 0; region < 9; region++)
        {
            token.ThrowIfCancellationRequested();
            long position = (long)(Duration * (region / 8d));
            if (region == 8) position = Math.Max(0, position - TimeSpan.TicksPerSecond * 4);
            try { Seek(position); }
            catch (SharpGen.Runtime.SharpGenException) { continue; }
            var times = new List<long>(129);
            for (int index = 0; index < 129; index++)
            {
                using var sample = Read(Video, token);
                if (sample is null) break;
                times.Add(sample.SampleTime);
            }
            times.Sort();
            for (int i = 0; i + 1 < times.Count; i++)
                if (times[i + 1] > times[i] && visited.Add(times[i]))
                    intervals.Add(new RecordingFrameDuration(times[i + 1] - times[i], (int)TimeSpan.TicksPerSecond));
        }
        Seek(0);
        return VideoFrameCadence.RepresentativeDuration(intervals, default, _nominalRate);
    }

    internal IMFMediaType NativeType(int stream) => _reader.GetNativeMediaType(stream, 0);

    internal uint AudioChannels(int stream)
    {
        using var type = NativeType(stream);
        return type.GetUInt32(MediaTypeAttributeKeys.AudioNumChannels);
    }

    internal void SelectVideo(bool compressed)
    {
        _reader.SetStreamSelection(Video, true);
        if (compressed) return;
        using var type = MFCreateMediaType();
        type.Set(MediaTypeAttributeKeys.MajorType, MediaTypeGuids.Video);
        type.Set(MediaTypeAttributeKeys.Subtype, VideoFormatGuids.Rgb32);
        _reader.SetCurrentMediaType(Video, type);
        using var actual = _reader.GetCurrentMediaType(Video);
        var size = actual.GetUInt64(MediaTypeAttributeKeys.FrameSize);
        Width = (int)(size >> 32);
        Height = (int)size;
        try { Stride = unchecked((int)actual.GetUInt32(MediaTypeAttributeKeys.DefaultStride)); }
        catch (SharpGen.Runtime.SharpGenException) { Stride = -Width * 4; }
    }

    internal int SelectAudio(int index, int? forceChannels = null)
    {
        _reader.SetStreamSelection(index, true);
        using var native = _reader.GetNativeMediaType(index, 0);
        int channels = forceChannels ?? (native.GetUInt32(MediaTypeAttributeKeys.AudioNumChannels) == 1 ? 1 : 2);
        using var type = MP4WriterSession.AudioType(AudioFormatGuids.Pcm, channels);
        _reader.SetCurrentMediaType(index, type);
        return channels;
    }

    internal void Seek(long time) => _reader.SetCurrentPosition(time);

    internal IMFSample? Read(int stream, CancellationToken cancellation = default)
    {
        while (true)
        {
            cancellation.ThrowIfCancellationRequested();
            var sample = _reader.ReadSample(stream, SourceReaderControlFlag.None, out _, out var flags, out _);
            if ((flags & SourceReaderFlag.Error) != 0)
            {
                sample?.Dispose();
                throw new InvalidDataException(L("The recording could not be read completely."));
            }
            if (sample is not null) return sample;
            if ((flags & SourceReaderFlag.EndOfStream) != 0) return null;
        }
    }

    internal unsafe RecordingVideoFrame? ReadVideo(CancellationToken cancellation = default)
    {
        using var sample = Read(Video, cancellation);
        if (sample is null) return null;
        using var buffer = sample.ConvertToContiguousBuffer();
        int pitch = Math.Abs(Stride);
        int stride = Width * 4;
        var pixels = new byte[checked(stride * Height)];
        buffer.Lock(out var ptr, out _, out int length);
        try
        {
            if (pitch < stride || (long)pitch * (Height - 1) + stride > length)
                throw new InvalidDataException(L("The recording contains an unsupported GIF frame."));
            for (int y = 0; y < Height; y++)
            {
                int row = Stride < 0 ? Height - y - 1 : y;
                new ReadOnlySpan<byte>((byte*)ptr + row * pitch, stride).CopyTo(pixels.AsSpan(y * stride, stride));
            }
        }
        finally { buffer.Unlock(); }
        var bitmap = BitmapSource.Create(Width, Height, 96, 96, PixelFormats.Bgr32, null, pixels, stride);
        bitmap.Freeze();
        return new RecordingVideoFrame(bitmap, sample.SampleTime, SampleDuration(sample, 0));
    }

    internal RecordingAudioSample? ReadAudio(int stream, CancellationToken cancellation, int channels = 2)
    {
        using var sample = Read(stream, cancellation);
        if (sample is null) return null;
        using var buffer = sample.ConvertToContiguousBuffer();
        buffer.Lock(out var ptr, out _, out int length);
        try
        {
            var bytes = new byte[length];
            Marshal.Copy(ptr, bytes, 0, length);
            return new RecordingAudioSample(bytes, Math.Max(0, sample.SampleTime), 48000, channels);
        }
        finally { buffer.Unlock(); }
    }

    internal static long SampleDuration(IMFSample sample, long fallback)
    {
        try { return sample.SampleDuration; }
        catch (SharpGen.Runtime.SharpGenException) { return fallback; }
    }

    internal static BitmapSource Scale(BitmapSource source, int width, int height)
    {
        if (source.PixelWidth == width && source.PixelHeight == height) return source;
        var result = new TransformedBitmap(source, new ScaleTransform(width / (double)source.PixelWidth, height / (double)source.PixelHeight));
        result.Freeze();
        return result;
    }

    internal static byte[] Pixels(BitmapSource source)
    {
        if (source.Format != PixelFormats.Bgra32 && source.Format != PixelFormats.Bgr32)
            source = new FormatConvertedBitmap(source, PixelFormats.Bgra32, null, 0);
        var pixels = new byte[checked(source.PixelWidth * source.PixelHeight * 4)];
        source.CopyPixels(pixels, source.PixelWidth * 4, 0);
        return pixels;
    }

    public void Dispose()
    {
        _reader.Dispose();
        _media.Dispose();
    }
}
