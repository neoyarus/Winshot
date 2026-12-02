using System.Buffers;
using System.Runtime.InteropServices;
using SharpGen.Runtime;
using Vortice.Direct3D;
using Vortice.Direct3D11;
using Vortice.DXGI;
using Vortice.MediaFoundation;
using static Vortice.MediaFoundation.MediaFactory;
using static Vortice.MediaFoundation.MediaTypeAttributeKeys;

namespace Winshot;

public static class MediaExportPump
{
    public const int AudioSampleRate = 48_000;
    public const int AudioChannels = 2;
    public const int AudioBitrate = 128_000;

    public static void Run(EffectsCompositionInstruction instruction, VideoExportEncodingPlan plan, string outputURL,
        CancellationToken cancellationToken = default, IProgress<double>? progress = null)
    {
        cancellationToken.ThrowIfCancellationRequested();
        using var compositor = new EffectsVideoCompositor(instruction);
        using var reader = instruction.Processed.IncludeAudio ? new StudioTimelineAudio(instruction.Processed) : null;
        double duration = instruction.Processed.Duration;
        long end = StudioMedia.Ticks(duration);
        long audioFrame = 0;
        long totalAudioFrames = (long)Math.Round(duration * AudioSampleRate);
        double period = instruction.FrameDuration;
        long count = (long)Math.Ceiling(duration / period - 1e-9);
        int lastPercent = -1;
        int bytesPerFrame = checked(plan.Width * plan.Height * 4);
        byte[] rgb = ArrayPool<byte>.Shared.Rent(bytesPerFrame);
        var pcm = new short[AudioSampleRate / 20 * AudioChannels];
        try
        {
            using (var writer = new StudioMp4Writer(outputURL, plan, reader?.TrackCount ?? 0, instruction.FrameDuration))
            {
                for (long i = 0; i < count; i++)
                {
                    cancellationToken.ThrowIfCancellationRequested();
                    long start = StudioMedia.Ticks(i * period);
                    long next = Math.Min(end, StudioMedia.Ticks((i + 1) * period));
                    if (next <= start) break;
                    var frame = compositor.Render(i * period, cancellationToken);
                    frame.CopyPixels(rgb, plan.Width * 4, 0);
                    writer.WriteVideo(rgb.AsSpan(0, bytesPerFrame), start, next - start);
                    if (reader is not null)
                    {
                        long scheduled = Math.Min(totalAudioFrames, next * AudioSampleRate / StudioMedia.TicksPerSecond);
                        if (i + 1 == count) scheduled = totalAudioFrames;
                        while (audioFrame < scheduled)
                        {
                            int frames = (int)Math.Min(pcm.Length / AudioChannels, scheduled - audioFrame);
                            var output = pcm.AsSpan(0, frames * AudioChannels);
                            for (int track = 0; track < reader.TrackCount; track++)
                            {
                                reader.Read(track, audioFrame, output, cancellationToken);
                                writer.WriteAudio(track, MemoryMarshal.AsBytes(output), audioFrame, frames);
                            }
                            audioFrame += frames;
                        }
                    }
                    int percent = (int)((i + 1d) / count * 99);
                    if (percent != lastPercent)
                    {
                        lastPercent = percent;
                        progress?.Report(percent / 100d);
                    }
                }
                cancellationToken.ThrowIfCancellationRequested();
                writer.Complete();
            }
            VideoFrameCadence.WriteDeclaredDuration(outputURL, StudioMp4Writer.RecordingDuration(period, plan.Fps));
            StudioMp4FastStart.Optimize(outputURL, cancellationToken);
            cancellationToken.ThrowIfCancellationRequested();
        }
        finally { ArrayPool<byte>.Shared.Return(rgb); }
    }
}

internal sealed class StudioMp4Writer : IDisposable
{
    private readonly IMFSinkWriter writer;
    private readonly int video;
    private readonly int[] audio;
    private readonly int width;
    private readonly int height;
    private readonly IMFDXGIDeviceManager? manager;
    private readonly ID3D11Device? graphics;

    public StudioMp4Writer(string path, VideoExportEncodingPlan plan, int audioTrackCount, double frameDuration = double.NaN)
    {
        width = plan.Width;
        height = plan.Height;
        StudioMedia.Startup();
        // Some hardware transforms reject a particular format or frame size.
        // The AMD driver checked below can fault the process before returning an HRESULT.
        try
        {
            graphics = D3D11.D3D11CreateDevice(DriverType.Hardware,
                DeviceCreationFlags.BgraSupport | DeviceCreationFlags.VideoSupport);
            if (HasFaultingEncoder(graphics))
            {
                graphics.Dispose();
                graphics = null;
            }
            else
            {
                using var multithread = graphics.ImmediateContext.QueryInterfaceOrNull<ID3D11Multithread>();
                multithread?.SetMultithreadProtected(true);
                manager = MFCreateDXGIDeviceManager();
                manager.ResetDevice(graphics).CheckError();
                (writer, video, audio) = Open(path, plan, audioTrackCount, frameDuration, manager);
                return;
            }
        }
        catch (SharpGenException)
        {
            manager?.Dispose();
            graphics?.Dispose();
            manager = null;
            graphics = null;
            File.Delete(path);
        }
        (writer, video, audio) = Open(path, plan, audioTrackCount, frameDuration, null);
    }

    private static bool HasFaultingEncoder(ID3D11Device device)
    {
        using var dxgi = device.QueryInterface<IDXGIDevice>();
        dxgi.GetAdapter(out var adapter).CheckError();
        using (adapter)
        {
            // amdh264enc64.dll 32.0.32029.2010 intermittently faults when finalizing Studio's MP4s.
            const long affectedVersion = (32L << 48) | (32029L << 16) | 2010;
            return adapter.Description.VendorId == 0x1002 &&
                adapter.CheckInterfaceSupport(typeof(IDXGIDevice).GUID, out long version).Success &&
                version == affectedVersion;
        }
    }

    private static (IMFSinkWriter Writer, int Video, int[] Audio) Open(string path, VideoExportEncodingPlan plan,
        int audioTrackCount, double frameDuration, IMFDXGIDeviceManager? manager)
    {
        using var attributes = MFCreateAttributes(6);
        attributes.Set(SinkWriterAttributeKeys.ReadwriteEnableHardwareTransforms, manager is not null).CheckError();
        if (manager is not null) attributes.Set(SinkWriterAttributeKeys.D3DManager, manager).CheckError();
        attributes.Set(SinkWriterAttributeKeys.DisableThrottling, true).CheckError();
        attributes.Set(SinkWriterAttributeKeys.LowLatency, true).CheckError();
        var writer = MFCreateSinkWriterFromURL(path, null!, attributes);
        try
        {
            using var output = VideoType(VideoFormatGuids.H264, plan, frameDuration);
            output.Set(AvgBitrate, (uint)plan.VideoBitrate).CheckError();
            output.Set(Mpeg2Profile, plan.Quality == VideoQuality.Low ? 77u : 100u).CheckError();
            int video = writer.AddStream(output);
            using var input = VideoType(VideoFormatGuids.NV12, plan, frameDuration);
            input.Set(DefaultStride, (uint)plan.Width).CheckError();
            using var encoder = MFCreateAttributes(3);
            encoder.Set(new Guid("95f31b26-95a4-41aa-9303-246a7fc6eef1"), (uint)plan.Fps).CheckError(); // GOP size
            encoder.Set(new Guid("8d390aac-dc5c-4200-b57f-814d04babab2"), 0u).CheckError(); // B-picture count
            encoder.Set(new Guid("ee6cad62-d305-4248-a50e-e1b255f7caf8"), 1u).CheckError(); // CABAC entropy coding
            writer.SetInputMediaType(video, input, encoder);
            var tracks = new int[audioTrackCount];
            for (int i = 0; i < tracks.Length; i++)
            {
                using var aac = StudioMedia.AudioType(AudioFormatGuids.Aac, MediaExportPump.AudioSampleRate, MediaExportPump.AudioChannels);
                using var pcm = StudioMedia.AudioType(AudioFormatGuids.Pcm, MediaExportPump.AudioSampleRate, MediaExportPump.AudioChannels);
                tracks[i] = writer.AddStream(aac);
                writer.SetInputMediaType(tracks[i], pcm, null!);
            }
            writer.BeginWriting();
            return (writer, video, tracks);
        }
        catch { writer.Dispose(); throw; }
    }

    private static IMFMediaType VideoType(Guid subtype, VideoExportEncodingPlan plan, double frameDuration)
    {
        var type = MFCreateMediaType();
        try
        {
            type.Set(MajorType, MediaTypeGuids.Video).CheckError();
            type.Set(Subtype, subtype).CheckError();
            type.Set(FrameSize, StudioMedia.Pack((uint)plan.Width, (uint)plan.Height)).CheckError();
            var duration = RecordingDuration(frameDuration, plan.Fps);
            type.Set(FrameRate, StudioMedia.Pack((uint)duration.Timescale, (uint)duration.Value)).CheckError();
            type.Set(PixelAspectRatio, StudioMedia.Pack(1, 1)).CheckError();
            type.Set(InterlaceMode, 2u).CheckError(); // progressive
            type.Set(YuvMatrix, 1u).CheckError(); // BT.709
            type.Set(VideoNominalRange, 2u).CheckError(); // studio range, 16–235
            return type;
        }
        catch { type.Dispose(); throw; }
    }

    public void WriteVideo(ReadOnlySpan<byte> bytes, long time, long duration)
    {
        int length = checked(width * height * 3 / 2);
        byte[] rented = ArrayPool<byte>.Shared.Rent(length);
        try
        {
            var nv12 = rented.AsSpan(0, length);
            ConvertToNv12(bytes, nv12, width, height);
            using var sample = StudioMedia.Sample(nv12, time, duration);
            writer.WriteSample(video, sample);
        }
        finally { ArrayPool<byte>.Shared.Return(rented); }
    }

    // Average each 2×2 chroma group while using the luma plane at full size.
    private static void ConvertToNv12(ReadOnlySpan<byte> bgr, Span<byte> nv12, int width, int height)
    {
        int pitch = width * 4;
        int chroma = width * height;
        for (int y = 0; y < height; y += 2)
        for (int x = 0; x < width; x += 2)
        {
            int first = y * pitch + x * 4;
            int top = y * width + x;
            int b0 = bgr[first], g0 = bgr[first + 1], r0 = bgr[first + 2];
            int b1 = bgr[first + 4], g1 = bgr[first + 5], r1 = bgr[first + 6];
            int next = first + pitch;
            int b2 = bgr[next], g2 = bgr[next + 1], r2 = bgr[next + 2];
            int b3 = bgr[next + 4], g3 = bgr[next + 5], r3 = bgr[next + 6];
            nv12[top] = Luma(r0, g0, b0);
            nv12[top + 1] = Luma(r1, g1, b1);
            nv12[top + width] = Luma(r2, g2, b2);
            nv12[top + width + 1] = Luma(r3, g3, b3);

            int red = (r0 + r1 + r2 + r3 + 2) >> 2;
            int green = (g0 + g1 + g2 + g3 + 2) >> 2;
            int blue = (b0 + b1 + b2 + b3 + 2) >> 2;
            int pixel = chroma + y / 2 * width + x;
            nv12[pixel] = (byte)Math.Clamp(128 + ((-26 * red - 87 * green + 112 * blue + 128) >> 8), 16, 240);
            nv12[pixel + 1] = (byte)Math.Clamp(128 + ((112 * red - 102 * green - 10 * blue + 128) >> 8), 16, 240);
        }

        static byte Luma(int red, int green, int blue) => (byte)(16 + ((47 * red + 157 * green + 16 * blue + 128) >> 8));
    }

    public void WriteAudio(int track, ReadOnlySpan<byte> bytes, long frame, int frames)
    {
        long start = StudioMedia.Ticks((double)frame / MediaExportPump.AudioSampleRate);
        long end = StudioMedia.Ticks((double)(frame + frames) / MediaExportPump.AudioSampleRate);
        using var sample = StudioMedia.Sample(bytes, start, end - start);
        writer.WriteSample(audio[track], sample);
    }

    public void Complete() => writer.Finalize();
    internal static RecordingFrameDuration RecordingDuration(double period, int nominal)
    {
        int[] fractional = [24_000, 30_000, 60_000, 120_000];
        foreach (int rate in fractional)
            if (Math.Abs(period - 1001d / rate) < 0.00000005) return new RecordingFrameDuration(1001, rate);
        if (period is not (>= 0.001 and <= 1) || Math.Abs(period * nominal - 1) < 0.00000005)
            return new RecordingFrameDuration(1, nominal);
        long value = StudioMedia.Ticks(period), scale = StudioMedia.TicksPerSecond;
        long a = value, b = scale;
        while (b != 0) (a, b) = (b, a % b);
        return new RecordingFrameDuration(value / a, (int)(scale / a));
    }

    public void Dispose()
    {
        writer.Dispose();
        manager?.Dispose();
        graphics?.Dispose();
    }
}

/// <summary>Streaming PCM mapped to the same piece table as the video. A freeze emits silence.</summary>
internal sealed class StudioTimelineAudio : IDisposable
{
    private readonly VideoTimelineMapping mapping;
    private readonly double duration;
    private readonly StudioAudioReader[] tracks;
    private const int SampleRate = MediaExportPump.AudioSampleRate;
    private const int Channels = MediaExportPump.AudioChannels;

    public StudioTimelineAudio(VideoCompositionBuilder.Result processed)
    {
        mapping = processed.TimeMap;
        duration = processed.Duration;
        int[] streams = StudioMedia.ReadMetadata(processed.Source.Asset, inspectCadence: false).AudioStreams;
        var opened = new List<StudioAudioReader>();
        try
        {
            foreach (int stream in streams) opened.Add(new StudioAudioReader(processed.Source.Asset, stream));
            tracks = opened.ToArray();
        }
        catch
        {
            foreach (var reader in opened) reader.Dispose();
            throw;
        }
    }

    public int TrackCount => tracks.Length;
    public void Read(int track, long startFrame, Span<short> output, CancellationToken cancellationToken)
    {
        var reader = tracks[track];
        var entry = mapping.EntryAt((double)startFrame / SampleRate);
        for (int i = 0; i < output.Length / Channels; i++)
        {
            if ((i & 255) == 0) cancellationToken.ThrowIfCancellationRequested();
            double time = (double)(startFrame + i) / SampleRate;
            if (time >= entry.CompEnd) entry = mapping.EntryAt(time);
            int index = i * Channels;
            if (entry.Factor == 0 || time >= duration)
            {
                output[index] = output[index + 1] = 0;
                continue;
            }
            double source = entry.SourceStart + (time - entry.CompStart) * entry.Factor;
            (output[index], output[index + 1]) = reader.Sample(source, cancellationToken);
        }
    }

    public void Dispose()
    {
        foreach (var track in tracks) track.Dispose();
    }
}

internal sealed class StudioAudioReader : IDisposable
{
    private const long TicksPerSecond = StudioMedia.TicksPerSecond;
    private readonly IMFSourceReader reader;
    private readonly int stream;
    private readonly int sampleRate;
    private readonly int channels;
    private short[] samples = [];
    private long chunkStart = long.MaxValue;
    private long position = -1;
    private bool ended;

    public StudioAudioReader(string path, int stream)
    {
        this.stream = stream;
        StudioMedia.Startup();
        reader = MFCreateSourceReaderFromURL(path, null!);
        try
        {
            reader.SetStreamSelection(SourceReaderIndex.AllStreams, false);
            reader.SetStreamSelection(stream, true);
            using var native = reader.GetNativeMediaType(stream, 0);
            uint rate = native.GetUInt32(AudioSamplesPerSecond), count = native.GetUInt32(AudioNumChannels);
            using var pcm = StudioMedia.AudioType(AudioFormatGuids.Pcm, rate, count);
            reader.SetCurrentMediaType(stream, pcm);
            using var current = reader.GetCurrentMediaType(stream);
            sampleRate = checked((int)current.GetUInt32(AudioSamplesPerSecond));
            channels = checked((int)current.GetUInt32(AudioNumChannels));
            if (sampleRate is < 1000 or > 768000 || channels is < 1 or > 64)
                throw new InvalidDataException("Invalid audio stream format.");
        }
        catch { reader.Dispose(); throw; }
    }

    public (short Left, short Right) Sample(double time, CancellationToken cancellationToken)
    {
        long target = (long)Math.Floor(time * sampleRate + 1e-7);
        if (position < 0 || target < position || target - position > sampleRate)
        {
            reader.SetCurrentPosition(StudioMedia.Ticks(Math.Max(0, time)));
            ended = false;
            samples = [];
            chunkStart = long.MaxValue;
        }
        position = target;
        while (!ended && (samples.Length == 0 || target >= chunkStart + samples.Length / channels))
        {
            cancellationToken.ThrowIfCancellationRequested();
            using var sample = reader.ReadSample(stream, SourceReaderControlFlag.None, out _, out var flags, out long ticks);
            ended = (flags & SourceReaderFlag.EndOfStream) != 0;
            if (sample is null) continue;
            chunkStart = (long)Math.Round((double)ticks * sampleRate / TicksPerSecond);
            samples = MemoryMarshal.Cast<byte, short>(StudioMedia.Bytes(sample)).ToArray();
        }
        long frame = target - chunkStart;
        if (frame < 0 || frame >= samples.Length / channels) return default;
        int index = (int)frame * channels;
        if (channels == 1) return (samples[index], samples[index]);
        int left = samples[index], right = samples[index + 1];
        if (channels > 2)
        {
            // Preserve the two front channels while folding center/surround energy into stereo.
            left += (int)(samples[index + 2] * 0.707);
            right += (int)(samples[index + 2] * 0.707);
            for (int i = 4; i < channels; i++)
            {
                if ((i & 1) == 0) left += samples[index + i] / 2;
                else right += samples[index + i] / 2;
            }
        }
        return ((short)Math.Clamp(left, short.MinValue, short.MaxValue), (short)Math.Clamp(right, short.MinValue, short.MaxValue));
    }

    public void AddWaveformPeaks(float[] peaks, double duration, CancellationToken cancellationToken)
    {
        reader.SetCurrentPosition(0);
        while (true)
        {
            cancellationToken.ThrowIfCancellationRequested();
            using var sample = reader.ReadSample(stream, SourceReaderControlFlag.None, out _, out var flags, out long ticks);
            if ((flags & SourceReaderFlag.EndOfStream) != 0) return;
            if (sample is null) continue;
            var pcm = MemoryMarshal.Cast<byte, short>(StudioMedia.Bytes(sample));
            double start = (double)ticks / TicksPerSecond;
            double bucketSeconds = duration / peaks.Length;
            for (int frame = 0; frame < pcm.Length / channels; frame++)
            {
                int bucket = (int)Math.Floor((start + (double)frame / sampleRate) / bucketSeconds);
                if (bucket < 0 || bucket >= peaks.Length) continue;
                for (int channel = 0; channel < channels; channel++)
                    peaks[bucket] = Math.Max(peaks[bucket], Math.Abs(pcm[frame * channels + channel] / 32768f));
            }
        }
    }

    public void Dispose() => reader.Dispose();
}
