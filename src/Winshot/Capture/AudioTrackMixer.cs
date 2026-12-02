using System.Runtime.InteropServices;
using Vortice.MediaFoundation;
using static Vortice.MediaFoundation.MediaFactory;

namespace Winshot;

public static class AudioTrackMixer
{
    public static Task<int> TrackCount(string source) => Task.Run(() =>
    {
        using var reader = new RecordingMediaReader(source);
        return reader.AudioStreams.Count;
    });

    public static Task Export(string source, string destination, IReadOnlyList<float> volumes,
        CancellationToken cancellation = default, Action<double>? progress = null) =>
        Export(source, destination, volumes, cancellation.ThrowIfCancellationRequested, null, cancellation, progress);

    public static Task Export(string source, string destination, IReadOnlyList<float> volumes,
        MediaExportCancellation cancellation, Action<double>? progress = null) =>
        Export(source, destination, volumes, cancellation.Check, cancellation.BeginPublication, default, progress);

    private static Task Export(string source, string destination, IReadOnlyList<float> volumes, Action check,
        Action? beforePublish, CancellationToken token, Action<double>? progress)
    {
        float[] snapshot = volumes.ToArray();
        return Task.Run(() =>
        {
            if (Path.GetFullPath(source).Equals(Path.GetFullPath(destination), StringComparison.OrdinalIgnoreCase))
                throw new ArgumentException(L("An audio mix must be saved separately from the original recording."));
            if (snapshot.Length < 2 || snapshot.Any(v => !float.IsFinite(v) || v is < 0 or > 1))
                throw InvalidTracks();
            check();

            RecordingMediaOutput.Publish(destination, ".mp4", token,
                staging => Mix(source, staging, snapshot, check, token, progress), overwrite: false,
                beforePublish: beforePublish);
            progress?.Invoke(1);
        });
    }

    private static void Mix(string source, string staging, float[] volumes, Action check, CancellationToken token,
        Action<double>? progress)
    {
        using var video = new RecordingMediaReader(source);
        if (video.Duration <= 0 || video.AudioStreams.Count != volumes.Length) throw InvalidTracks();
        video.SelectVideo(compressed: true);

        using var videoType = video.NativeType(RecordingMediaReader.Video);
        using var output = MP4WriterSession.AudioType(AudioFormatGuids.Aac);
        using var input = MP4WriterSession.AudioType(AudioFormatGuids.Pcm);
        using var settings = MFCreateAttributes(2);
        settings.Set(SinkWriterAttributeKeys.DisableThrottling, 1u);
        using (var writer = MFCreateSinkWriterFromURL(staging, null, settings))
        {
            int videoIndex = writer.AddStream(videoType);
            writer.SetInputMediaType(videoIndex, videoType, null);
            int audioIndex = writer.AddStream(output);
            writer.SetInputMediaType(audioIndex, input, null);
            writer.BeginWriting();

            var tracks = new List<Track>(volumes.Length);
            try
            {
                float divisor = Math.Max(1, volumes.Sum());
                var inputs = video.AudioStreams.OrderBy(video.AudioChannels).ToArray();
                for (int i = 0; i < volumes.Length; i++)
                    tracks.Add(new Track(source, inputs[i], volumes[i] / divisor));

                using var first = video.Read(RecordingMediaReader.Video, token);
                if (first is null) throw new InvalidDataException(L("No video frames were captured."));
                writer.WriteSample(videoIndex, first);
                long audioAt = 0;
                int lastPercent = -1;
                while (video.Read(RecordingMediaReader.Video, token) is { } frame)
                {
                    using (frame)
                    {
                        check();
                        DrainAudio(frame.SampleTime);
                        writer.WriteSample(videoIndex, frame);
                        int percent = (int)Math.Clamp(frame.SampleTime * 100d / video.Duration, 0, 99);
                        if (percent != lastPercent) { lastPercent = percent; progress?.Invoke(percent / 100d); }
                    }
                }
                DrainAudio(video.Duration);
                check();
                writer.Finalize();

                void DrainAudio(long through)
                {
                    long endFrame = Math.Min(video.Duration, through) * 48000 / TimeSpan.TicksPerSecond;
                    while (audioAt < endFrame)
                    {
                        check();
                        int count = (int)Math.Min(RecordingAudioSilence.MaximumFrames, endFrame - audioAt);
                        var mixed = new float[count * 2];
                        foreach (var track in tracks) track.MixInto(mixed, audioAt, token);
                        long startTicks = Ticks(audioAt);
                        long endTicks = Ticks(audioAt + count);
                        WritePcm(writer, audioIndex, mixed, startTicks, endTicks - startTicks);
                        audioAt += count;
                    }
                }
            }
            finally { foreach (var track in tracks) track.Dispose(); }
        }

        VideoFrameCadence.WriteDeclaredDuration(staging, video.Cadence);
        VideoFrameCadence.OptimizeForStreaming(staging, check);
    }

    private static InvalidDataException InvalidTracks() =>
        new(L("The recording's audio tracks or mix volumes are invalid."));

    private static long Ticks(long frames) => frames * TimeSpan.TicksPerSecond / 48000;

    private static unsafe void WritePcm(IMFSinkWriter writer, int index, float[] pcm, long time, long duration)
    {
        using var buffer = MFCreateMemoryBuffer(pcm.Length * sizeof(short));
        buffer.Lock(out var data, out _, out _);
        try
        {
            var samples = new Span<short>((void*)data, pcm.Length);
            for (int i = 0; i < samples.Length; i++)
                samples[i] = (short)Math.Clamp(MathF.Round(pcm[i]), short.MinValue, short.MaxValue);
        }
        finally { buffer.Unlock(); }
        buffer.CurrentLength = pcm.Length * sizeof(short);
        using var sample = MFCreateSample();
        sample.AddBuffer(buffer);
        sample.SampleTime = time;
        sample.SampleDuration = duration;
        writer.WriteSample(index, sample);
    }

    private sealed class Track : IDisposable
    {
        private readonly RecordingMediaReader _reader;
        private readonly int _index;
        private readonly float _gain;
        private readonly int _channels;
        private RecordingAudioSample? _current;
        private bool _eof;

        public Track(string path, int index, float gain)
        {
            _index = index;
            _gain = gain;
            _reader = new RecordingMediaReader(path);
            try { _channels = _reader.SelectAudio(index); }
            catch { _reader.Dispose(); throw; }
        }

        public void MixInto(Span<float> output, long start, CancellationToken token)
        {
            if (_gain == 0 || _eof) return;
            long end = start + output.Length / 2;
            while (true)
            {
                _current ??= _reader.ReadAudio(_index, token, _channels);
                if (_current is not { } packet) { _eof = true; return; }
                long packetStart = (long)Math.Round(packet.PresentationTime * (48000d / TimeSpan.TicksPerSecond));
                if (packetStart >= end) return;
                long packetEnd = packetStart + packet.FrameCount;
                long intersectionStart = Math.Max(start, packetStart), intersectionEnd = Math.Min(end, packetEnd);
                var data = MemoryMarshal.Cast<byte, short>(packet.Data);
                for (long frame = intersectionStart; frame < intersectionEnd; frame++)
                {
                    int source = (int)(frame - packetStart) * _channels, target = (int)(frame - start) * 2;
                    output[target] += data[source] * _gain;
                    output[target + 1] += data[source + _channels - 1] * _gain;
                }
                if (packetEnd > end) return;
                _current = null;
            }
        }

        public void Dispose() => _reader.Dispose();
    }
}
