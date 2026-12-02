using System.Runtime.InteropServices;
using Vortice.Direct3D11;
using Vortice.DXGI;
using Vortice.MediaFoundation;
using static Vortice.MediaFoundation.MediaFactory;

namespace Winshot;

/// <summary>Media Foundation encoder with a host-clock origin shared by video, audio and telemetry.</summary>
public sealed class MP4WriterSession : IDisposable
{
    private readonly object _gate = new();
    private readonly RecordingMediaFoundation _media = new();
    private readonly IMFSinkWriter _writer;
    private readonly IMFDXGIDeviceManager? _manager;
    private RecordingVideoProcessor? _processor;
    private ID3D11Texture2D? _gpuFrame;
    /// <summary>Set when GPU-converted NV12 frames feed the software encoder (hardware encoder disallowed).</summary>
    private ID3D11Device? _readbackDevice;
    private ID3D11Texture2D? _staging;
    private readonly int _width, _height, _video, _system = -1, _mic = -1;
    private readonly long _interval;
    private readonly OfflineAudioTrack[] _offlineAudio;
    private readonly string _url;
    private readonly RecordingFrameDuration _cadence;
    private readonly Action<Exception>? _onFailure;
    private readonly Action<double>? _onSessionStart;
    private readonly RecordingAudioQueue _systemPreroll = new(), _micPreroll = new();
    private byte[]? _frame;
    private long? _origin, _pauseAt, _stopAt;
    private long _offset, _lastVideo = -1, _systemEnd, _micEnd;
    private long _pauseBoundary, _lastSourceVideo = -1;
    private long? _startupDeadline;
    private bool _disposed, _finished, _hasMic;
    private Exception? _failure;
    private System.Runtime.ExceptionServices.ExceptionDispatchInfo? _finishFailure;
    public int FrameCount { get; private set; }

    public static MP4WriterSession Make(string url, int width, int height, int fps,
        bool recordSystemAudio = false, bool recordMicAudio = false, Action<Exception>? onFailure = null,
        Action<double>? onSessionStart = null, ID3D11Device? device = null, VideoQuality quality = VideoQuality.Medium,
        bool useHostOrigin = true, int? bitrate = null, VideoCodec codec = VideoCodec.H264,
        RecordingFrameDuration? cadence = null, bool fragmented = false, IReadOnlyList<int>? offlineAudioChannels = null,
        int rotationDegrees = 0) =>
        new(url, width, height, fps, recordSystemAudio, recordMicAudio, onFailure, onSessionStart, device, quality,
            useHostOrigin, bitrate, codec, cadence, fragmented, offlineAudioChannels, rotationDegrees);

    private MP4WriterSession(string url, int width, int height, int fps, bool system, bool mic,
        Action<Exception>? onFailure, Action<double>? onSessionStart, ID3D11Device? device,
        VideoQuality quality, bool useHostOrigin, int? bitrate, VideoCodec codec, RecordingFrameDuration? cadence, bool fragmented, IReadOnlyList<int>? offlineAudioChannels,
        int rotationDegrees)
    {
        _url = url;
        _offlineAudio = (offlineAudioChannels ?? []).Select(channels => new OfflineAudioTrack(channels)).ToArray();
        if (_offlineAudio.Any(track => track.Channels is not (1 or 2)) || (useHostOrigin && _offlineAudio.Length != 0))
        {
            _media.Dispose();
            throw new ArgumentException(L("The recording's audio tracks or mix volumes are invalid."));
        }
        _width = width;
        _height = height;
        var duration = _cadence = cadence ?? new RecordingFrameDuration(1, fps);
        _interval = VideoFrameCadence.IsUsable(duration) ? SampleBufferTiming.Ticks(duration.Seconds) : 0;
        _onFailure = onFailure;
        _onSessionStart = onSessionStart;
        _origin = useHostOrigin ? null : 0;
        if (width < 2 || height < 2 || (width & 1) != 0 || (height & 1) != 0 || _interval <= 0)
        {
            _media.Dispose();
            throw new ArgumentException(L("The recording area or frame rate is invalid. Select an area on the current display and try again."));
        }

        try
        {
            if (device is not null)
            {
                try
                {
                    // Drivers whose hardware encoder crashes the process get the software encoder; frames are
                    // still converted to NV12 on the GPU and read back (HardwareEncoderPolicy).
                    bool hardware = HardwareEncoderPolicy.AllowsHardwareEncoding(device);
                    if (hardware) _manager = CreateManager(device);
                    (_writer, _video, _system, _mic) = CreateWriter(url, width, height, fps, system, mic, quality, bitrate, codec, duration, _manager, fragmented, _offlineAudio, rotationDegrees);
                    try
                    {
                        _processor = new RecordingVideoProcessor(device, width, height, fps);
                        if (!hardware) _readbackDevice = device;
                    }
                    catch (Exception ex) { Log.Debug($"D3D11 video processing unavailable: {ex.Message}"); }
                    return;
                }
                catch (Exception ex)
                {
                    Log.Warn($"Hardware recording encoder unavailable: {ex.Message}");
                    _manager?.Dispose();
                    _manager = null;
                }
            }
            (_writer, _video, _system, _mic) = CreateWriter(url, width, height, fps, system, mic, quality, bitrate, codec, duration, null, fragmented, _offlineAudio, rotationDegrees);
        }
        catch
        {
            _media.Dispose();
            throw;
        }
    }

    private static IMFDXGIDeviceManager CreateManager(ID3D11Device device)
    {
        var manager = MFCreateDXGIDeviceManager();
        try { manager.ResetDevice(device).CheckError(); return manager; }
        catch { manager.Dispose(); throw; }
    }

    private static (IMFSinkWriter Writer, int Video, int System, int Mic) CreateWriter(string url, int width,
        int height, int fps, bool system, bool mic, VideoQuality quality, int? bitrate, VideoCodec codec,
        RecordingFrameDuration cadence, IMFDXGIDeviceManager? manager, bool fragmented, OfflineAudioTrack[] offlineAudio, int rotationDegrees)
    {
        using var attributes = MFCreateAttributes(9);
        if (fragmented)
        {
            attributes.Set(TranscodeAttributeKeys.TranscodeContainertype, TranscodeContainerTypeGuids.Fmpeg4);
            attributes.Set(new Guid("a30b570c-8efd-45e8-94fe-27c84b5bdff6"), 10UL * TimeSpan.TicksPerSecond);
        }
        attributes.Set(SinkWriterAttributeKeys.LowLatency, 1u);
        attributes.Set(SinkWriterAttributeKeys.ReadwriteEnableHardwareTransforms, manager is null ? 0u : 1u);
        attributes.Set(SinkWriterAttributeKeys.DisableThrottling, 1u);
        if (manager is not null)
        {
            attributes.Set(SinkWriterAttributeKeys.D3DManager, manager);
            attributes.Set(SinkWriterAttributeKeys.ReadwriteD3DOptional, 1u);
        }

        var writer = MFCreateSinkWriterFromURL(url, null, attributes);
        try
        {
            using var output = VideoType(width, height, cadence, codec == VideoCodec.Hevc ? VideoFormatGuids.Hevc : VideoFormatGuids.H264);
            if (rotationDegrees is 90 or 180 or 270) output.Set(MediaTypeAttributeKeys.VideoRotation, (uint)rotationDegrees);
            output.Set(MediaTypeAttributeKeys.AvgBitrate, (uint)(bitrate ?? VideoEncodingSettings.Bitrate(width, height, fps, codec, quality)));
            if (codec == VideoCodec.H264)
                output.Set(MediaTypeAttributeKeys.Mpeg2Profile, quality.H264Profile());
            int video = writer.AddStream(output);
            using var input = VideoType(width, height, cadence, VideoFormatGuids.NV12);
            input.Set(MediaTypeAttributeKeys.DefaultStride, (uint)width);
            using var encoder = MFCreateAttributes(3);
            encoder.Set(new Guid("95f31b26-95a4-41aa-9303-246a7fc6eef1"), (uint)Math.Max(fps, 1));
            encoder.Set(new Guid("8d390aac-dc5c-4200-b57f-814d04babab2"), 0u);
            if (codec == VideoCodec.H264)
                encoder.Set(new Guid("ee6cad62-d305-4248-a50e-e1b255f7caf8"), 1u);
            writer.SetInputMediaType(video, input, encoder);
            // The MP4 stores the microphone first so it is the main audio track.
            int micStream = mic ? AddAudio(writer, 1) : -1;
            int systemStream = system ? AddAudio(writer, 2) : -1;
            foreach (var track in offlineAudio)
                track.Index = AddAudio(writer, track.Channels, highBitrate: false);
            writer.BeginWriting();
            return (writer, video, systemStream, micStream);
        }
        catch { writer.Dispose(); throw; }
    }

    private static IMFMediaType VideoType(int width, int height, RecordingFrameDuration cadence, Guid subtype)
    {
        using var type = MFCreateMediaType();
        type.Set(MediaTypeAttributeKeys.MajorType, MediaTypeGuids.Video);
        type.Set(MediaTypeAttributeKeys.Subtype, subtype);
        type.Set(MediaTypeAttributeKeys.FrameSize, Pack((uint)width, (uint)height));
        type.Set(MediaTypeAttributeKeys.FrameRate, Pack((uint)cadence.Timescale, (uint)cadence.Value));
        type.Set(MediaTypeAttributeKeys.PixelAspectRatio, Pack(1, 1));
        type.Set(MediaTypeAttributeKeys.InterlaceMode, 2u);
        type.Set(MediaTypeAttributeKeys.VideoPrimaries, 2u);
        type.Set(MediaTypeAttributeKeys.TransferFunction, 5u);
        type.Set(MediaTypeAttributeKeys.YuvMatrix, 1u);
        type.Set(MediaTypeAttributeKeys.VideoNominalRange, 2u);
        return type.QueryInterface<IMFMediaType>();
    }

    private static ulong Pack(uint high, uint low) => (ulong)high << 32 | low;

    internal static IMFMediaType AudioType(Guid subtype, int channels = 2, bool highBitrate = true)
    {
        var type = MFCreateMediaType();
        type.Set(MediaTypeAttributeKeys.MajorType, MediaTypeGuids.Audio);
        type.Set(MediaTypeAttributeKeys.Subtype, subtype);
        type.Set(MediaTypeAttributeKeys.AudioNumChannels, (uint)channels);
        type.Set(MediaTypeAttributeKeys.AudioSamplesPerSecond, 48000u);
        type.Set(MediaTypeAttributeKeys.AudioBitsPerSample, 16u);
        bool pcm = subtype == AudioFormatGuids.Pcm;
        type.Set(MediaTypeAttributeKeys.AudioAvgBytesPerSecond, pcm ? (uint)(96000 * channels) : channels == 1 || !highBitrate ? 16000u : 24000u);
        type.Set(MediaTypeAttributeKeys.AudioBlockAlignment, pcm ? (uint)(2 * channels) : 1u);
        if (!pcm)
        {
            type.Set(MediaTypeAttributeKeys.AacPayloadType, 0u);
            type.Set(MediaTypeAttributeKeys.AacAudioProfileLevelIndication, 0x29u);
        }
        return type;
    }

    private static int AddAudio(IMFSinkWriter writer, int channels, bool highBitrate = true)
    {
        using var output = AudioType(AudioFormatGuids.Aac, channels, highBitrate);
        using var input = AudioType(AudioFormatGuids.Pcm, channels);
        int stream = writer.AddStream(output);
        writer.SetInputMediaType(stream, input, null);
        return stream;
    }

    public void CaptureDidStart()
    {
        lock (_gate) _startupDeadline = SampleBufferTiming.Ticks(RecordingClock.Now + 10);
    }

    internal bool AcceptsGpuFrames => _processor is not null;
    private bool HasPendingVideo => _gpuFrame is not null || _frame is not null;

    public bool HandleFrame(ReadOnlySpan<byte> bgra, int stride, long presentationTime)
    {
        lock (_gate)
        {
            if (!CanAccept || !RecordingSampleValidation.IsCompleteFrame(_width, _height, stride, bgra.Length)) return false;
            try
            {
                if (BeginFrame(presentationTime) is not long time) return false;
                _frame ??= new byte[checked(_width * _height * 3 / 2)];
                ConvertToNv12(bgra, stride, _frame, _width, _height);
                _gpuFrame?.Dispose();
                _gpuFrame = null;
                _lastVideo = time;
                MaintainSparseAudio(time);
                return true;
            }
            catch (Exception ex) { Fail(ex); return false; }
        }
    }

    // Return false only when the GPU converter is unavailable and the caller
    // should retry this frame through the CPU path.
    internal bool HandleGpuFrame(ID3D11Texture2D texture, long presentationTime)
    {
        lock (_gate)
        {
            if (_processor is null) return false;
            if (!CanAccept || presentationTime < _pauseBoundary) return true;

            ID3D11Texture2D converted;
            try { converted = _processor.Convert(texture); }
            catch (Exception ex)
            {
                Log.Warn($"Using CPU video conversion: {ex.Message}");
                _processor.Dispose();
                _processor = null;
                return false;
            }

            try
            {
                if (BeginFrame(presentationTime) is not long time) return true;
                _gpuFrame?.Dispose();
                _gpuFrame = converted;
                _lastVideo = time;
                MaintainSparseAudio(time);
                return true;
            }
            catch (Exception ex) { Fail(ex); return true; }
            finally
            {
                if (!ReferenceEquals(_gpuFrame, converted)) converted.Dispose();
            }
        }
    }

    private long? BeginFrame(long presentationTime)
    {
        if (presentationTime < _pauseBoundary) return null;
        if (_origin is null)
        {
            _origin = presentationTime;
            _onSessionStart?.Invoke(TimeSpan.FromTicks(presentationTime).TotalSeconds);
            DrainPreroll(_systemPreroll, false);
            DrainPreroll(_micPreroll, true);
        }
        long time = MediaTime(presentationTime);
        if (time <= _lastSourceVideo) return null;
        _lastSourceVideo = time;
        if (_lastVideo >= 0) time = Math.Max(time, _lastVideo + 167);
        if (HasPendingVideo) WriteVideo(time - _lastVideo);
        return time;
    }

    public bool HandleHeartbeat(long atSourceTime)
    {
        lock (_gate)
        {
            if (!CanAccept) return false;
            if (!HasPendingVideo)
            {
                if (_startupDeadline is long deadline && atSourceTime >= deadline)
                    Fail(new InvalidOperationException(L("No video frames were captured.")));
                return false;
            }
            var time = MediaTime(atSourceTime);
            // Keep the MP4 sample length bounded during still desktop intervals.
            if (time - _lastVideo < TimeSpan.TicksPerSecond) return false;
            try
            {
                WriteVideo(time - _lastVideo);
                _lastVideo = time;
                MaintainSparseAudio(time);
                return true;
            }
            catch (Exception ex) { Fail(ex); return false; }
        }
    }

    internal void HandleOfflineAudioSample(int index, RecordingAudioSample source)
    {
        lock (_gate)
        {
            if (!CanAccept || !RecordingSampleValidation.IsValidAudio(source)) return;
            var track = _offlineAudio[index];
            if (source.Channels != track.Channels || source.SampleRate != 48000)
            {
                Fail(new InvalidDataException(L("The recording audio format changed unexpectedly.")));
                return;
            }
            try
            {
                if (source.PresentationTime + 1 == track.End) source = source with { PresentationTime = track.End };
                if (RecordingSampleValidation.Audio(source, track.End) is not { } audio) return;
                if (audio.PresentationTime - track.End > 2000)
                    _writer.SendStreamTick(track.Index, audio.PresentationTime);
                WriteBytes(track.Index, audio.Data, audio.PresentationTime, audio.Duration);
                track.End = audio.End;
            }
            catch (Exception ex) { Fail(ex); }
        }
    }

    public void HandleSystemAudioSample(RecordingAudioSample sample) => HandleAudio(sample, false);
    public void HandleMicSample(RecordingAudioSample sample) => HandleAudio(sample, true);

    private void HandleAudio(RecordingAudioSample sample, bool mic)
    {
        lock (_gate)
        {
            if (!CanAccept || (mic ? _mic : _system) < 0 || !RecordingSampleValidation.IsValidAudio(sample)) return;
            if (sample.SampleRate != 48000 || sample.Channels != (mic ? 1 : 2))
            {
                Fail(new InvalidDataException(L("The recording audio format changed unexpectedly.")));
                return;
            }
            try
            {
                if (_origin is null)
                {
                    var queue = mic ? _micPreroll : _systemPreroll;
                    queue.Append(sample);
                    while (queue.BufferedSeconds > 5) queue.RemoveFirst();
                }
                else
                {
                    WriteAudio(sample, mic);
                    if (mic) MaintainSparseAudio(_micEnd);
                }
            }
            catch (Exception ex) { Fail(ex); }
        }
    }

    private void DrainPreroll(RecordingAudioQueue queue, bool mic)
    {
        while (queue.RemoveFirst() is { } sample) WriteAudio(sample, mic);
    }

    private void WriteAudio(RecordingAudioSample source, bool mic)
    {
        ref long boundary = ref (mic ? ref _micEnd : ref _systemEnd);
        long start = Math.Max(_origin!.Value + _offset + boundary, _pauseBoundary);
        if (source.PresentationTime + 1 == start) source = source with { PresentationTime = start };
        if (RecordingSampleValidation.Audio(source, start) is not { } sample) return;
        long time = MediaTime(sample.PresentationTime);
        int stream = mic ? _mic : _system;
        if (time - boundary > 2000) _writer.SendStreamTick(stream, time);
        WriteBytes(stream, sample.Data, time, sample.Duration);
        boundary = time + sample.Duration;
        _hasMic |= mic;
    }

    private void MaintainSparseAudio(long progress)
    {
        if (_system < 0 || RecordingAudioSilence.Target(_systemEnd, progress, !_systemPreroll.IsEmpty,
                _origin.HasValue) is not long target) return;
        // Sink Writer stream ticks represent large discontinuities without allocating an entire gap.
        long start = Math.Max(_systemEnd, target - 1_000_000);
        if (start > _systemEnd) _writer.SendStreamTick(_system, start);
        if (RecordingAudioSilence.Buffer(start, target) is not { } buffer) return;
        WriteBytes(_system, buffer.Data, start, buffer.Duration);
        _systemEnd = buffer.End;
    }

    public void Pause(long atSourceTime)
    {
        lock (_gate)
            if (CanAccept) _pauseAt = atSourceTime;
    }

    public void Resume(double addingPausedDuration)
    {
        lock (_gate)
        {
            if (_pauseAt is not long pause || _stopAt.HasValue || !double.IsFinite(addingPausedDuration)) return;
            long duration = SampleBufferTiming.Ticks(Math.Max(0, addingPausedDuration));
            if (_origin.HasValue) _offset += duration;
            _pauseBoundary = pause + duration;
            _pauseAt = null;
        }
    }

    public void RequestStop(long atSourceTime)
    {
        lock (_gate) _stopAt ??= _pauseAt ?? atSourceTime;
    }

    public Task Finish() => Task.Run(FinishWriting);

    internal void FinishWriting()
    {
        lock (_gate)
        {
            if (_finished) return;
            _finishFailure?.Throw();
            if (_disposed) throw new ObjectDisposedException(nameof(MP4WriterSession));
            try
            {
                if (!HasPendingVideo)
                    throw _failure ?? new InvalidOperationException(L("No video frames were captured."));
                var end = _stopAt is long stop ? MediaTime(stop) : _lastVideo + _interval;
                end = Math.Max(end, Math.Max(_systemEnd, _micEnd));
                end = Math.Max(end, _lastVideo + 1);
                WriteVideo(end - _lastVideo);
                if (_system >= 0) MaintainSparseAudio(end);
                if (_mic >= 0 && !_hasMic) _writer.SendStreamTick(_mic, 0);
                foreach (var track in _offlineAudio)
                    if (track.End == 0) _writer.SendStreamTick(track.Index, 0);
                _writer.Finalize();
                _finished = true;
            }
            catch (Exception ex)
            {
                _finishFailure = System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(ex);
                throw;
            }
            finally { Dispose(); }
            try { VideoFrameCadence.WriteDeclaredDuration(_url, _cadence); }
            catch (IOException ex) { Log.Warn($"Could not write recording cadence: {ex.Message}"); }
        }
    }

    private bool CanAccept => !_disposed && !_stopAt.HasValue && !_pauseAt.HasValue && _failure is null;
    private long MediaTime(long hostTime) => hostTime - _origin.GetValueOrDefault() - _offset;

    private void Fail(Exception error)
    {
        if (_failure is not null) return;
        _failure = error;
        _onFailure?.Invoke(error);
    }

    private void WriteVideo(long duration)
    {
        // Bound a single sample even when the clock jumps between heartbeats.
        const long maximum = 60 * TimeSpan.TicksPerSecond;
        long time = _lastVideo;
        while (duration > 0)
        {
            long slice = Math.Min(duration, maximum);
            if (_gpuFrame is not { } texture) WriteBytes(_video, _frame!, time, slice);
            else if (_readbackDevice is not null)
            {
                ReadBackNv12(texture);
                WriteBytes(_video, _frame!, time, slice);
            }
            else
            {
                using var buffer = MFCreateDXGISurfaceBuffer(typeof(ID3D11Texture2D).GUID, texture, 0, false);
                buffer.CurrentLength = checked(_width * _height * 3 / 2);
                WriteSample(_video, buffer, time, slice);
            }
            FrameCount++;
            time += slice;
            duration -= slice;
        }
    }

    /// <summary>Copies a GPU NV12 frame into <see cref="_frame"/> for the software encoder.</summary>
    private unsafe void ReadBackNv12(ID3D11Texture2D texture)
    {
        var device = _readbackDevice!;
        _staging ??= device.CreateTexture2D(new Texture2DDescription(Vortice.DXGI.Format.NV12, (uint)_width, (uint)_height, 1, 1,
            BindFlags.None, ResourceUsage.Staging, CpuAccessFlags.Read));
        var context = device.ImmediateContext;
        context.CopyResource(_staging, texture);
        var map = context.Map(_staging, 0, MapMode.Read, Vortice.Direct3D11.MapFlags.None);
        try
        {
            _frame ??= new byte[checked(_width * _height * 3 / 2)];
            byte* source = (byte*)map.DataPointer;
            int pitch = (int)map.RowPitch;
            fixed (byte* destination = _frame)
            {
                for (int y = 0; y < _height; y++)
                    Buffer.MemoryCopy(source + (long)y * pitch, destination + (long)y * _width, _width, _width);
                // NV12: the interleaved UV plane follows the Y plane at RowPitch × Height.
                byte* uv = source + (long)pitch * _height;
                byte* uvDestination = destination + (long)_width * _height;
                for (int y = 0; y < _height / 2; y++)
                    Buffer.MemoryCopy(uv + (long)y * pitch, uvDestination + (long)y * _width, _width, _width);
            }
        }
        finally { context.Unmap(_staging, 0); }
    }

    private unsafe void WriteBytes(int stream, byte[] data, long time, long duration)
    {
        using var buffer = MFCreateMemoryBuffer(data.Length);
        buffer.Lock(out var bytes, out _, out _);
        try { data.AsSpan().CopyTo(new Span<byte>((void*)bytes, data.Length)); }
        finally { buffer.Unlock(); }
        buffer.CurrentLength = data.Length;
        WriteSample(stream, buffer, time, duration);
    }

    private void WriteSample(int stream, IMFMediaBuffer buffer, long time, long duration)
    {
        using var sample = MFCreateSample();
        sample.SampleTime = time;
        sample.SampleDuration = duration;
        sample.AddBuffer(buffer);
        _writer.WriteSample(stream, sample);
    }

    /// <summary>Converts top-down BGRA to limited-range BT.709 NV12.</summary>
    private static void ConvertToNv12(ReadOnlySpan<byte> bgra, int stride, Span<byte> yuv, int width, int height)
    {
        int uvOffset = width * height;
        for (int y = 0; y < height; y += 2)
        {
            var row = bgra.Slice(y * stride, width * 4);
            var next = bgra.Slice((y + 1) * stride, width * 4);
            for (int x = 0; x < width; x += 2)
            {
                int pixel = x * 4;
                yuv[y * width + x] = Luma(row, pixel);
                yuv[y * width + x + 1] = Luma(row, pixel + 4);
                yuv[(y + 1) * width + x] = Luma(next, pixel);
                yuv[(y + 1) * width + x + 1] = Luma(next, pixel + 4);
                int b = row[pixel] + row[pixel + 4] + next[pixel] + next[pixel + 4];
                int g = row[pixel + 1] + row[pixel + 5] + next[pixel + 1] + next[pixel + 5];
                int r = row[pixel + 2] + row[pixel + 6] + next[pixel + 2] + next[pixel + 6];
                int uv = uvOffset + (y / 2) * width + x;
                yuv[uv] = (byte)(128 + ((112 * b - 87 * g - 25 * r + 512) >> 10));
                yuv[uv + 1] = (byte)(128 + ((112 * r - 102 * g - 10 * b + 512) >> 10));
            }
        }
    }

    private static byte Luma(ReadOnlySpan<byte> row, int p) =>
        (byte)(16 + ((16 * row[p] + 157 * row[p + 1] + 47 * row[p + 2] + 128) >> 8));

    private sealed class OfflineAudioTrack(int channels)
    {
        public int Channels { get; } = channels;
        public int Index;
        public long End;
    }

    public void Dispose()
    {
        lock (_gate)
        {
            if (_disposed) return;
            _disposed = true;
            _writer.Dispose();
            _manager?.Dispose();
            _gpuFrame?.Dispose();
            _staging?.Dispose();
            _staging = null;
            _processor?.Dispose();
            _media.Dispose();
            _frame = null;
            _systemPreroll.RemoveAll();
            _micPreroll.RemoveAll();
        }
    }
}

internal sealed class RecordingMediaFoundation : IDisposable
{
    internal RecordingMediaFoundation() => MFStartup().CheckError();
    public void Dispose() => MFShutdown().CheckError();
}
