namespace Winshot;

public static class VideoTranscoder
{
    public const int AudioBitrate = 128000;

    /// <summary>Audio from a prepared timeline, expressed at 48 kHz with timestamps relative to the export.</summary>
    public sealed record AudioInput(int Channels, Func<CancellationToken, IEnumerable<RecordingAudioSample>> Samples);

    public sealed record Request(string Asset, string OutputURL, long Start, long Duration,
        int Width, int Height, VideoQuality Quality = VideoQuality.Medium, VideoCodec Codec = VideoCodec.H264,
        int? Bitrate = null, RecordingFrameDuration? SourceFrameDuration = null,
        Func<CancellationToken, IEnumerable<RecordingVideoFrame>>? Composition = null,
        IReadOnlyList<int>? AudioTracks = null, IReadOnlyList<AudioInput>? AudioComposition = null,
        int? OutputRotation = null, IDisposable? SourceLease = null)
    {
        public Request Writing(string url) => this with { OutputURL = url };
    }

    public static Task Export(Request request, Action<double>? progress = null, CancellationToken cancellation = default) =>
        Export(request, progress, cancellation, cancellation.ThrowIfCancellationRequested, null);

    public static Task Export(Request request, MediaExportCancellation cancellation, Action<double>? progress = null) =>
        Export(request, progress, default, cancellation.Check, cancellation.BeginPublication);

    private static Task Export(Request request, Action<double>? progress, CancellationToken token, Action check, Action? publish) =>
        Task.Run(() =>
        {
            using var lease = request.SourceLease;
            check();
            if (request.Start < 0 || request.Duration <= 0 || request.Start > long.MaxValue - request.Duration ||
                Path.GetFullPath(request.Asset).Equals(Path.GetFullPath(request.OutputURL), StringComparison.OrdinalIgnoreCase))
                throw new ArgumentException(L("The recording could not be read completely."));

            RecordingMediaOutput.Publish(request.OutputURL, ".mp4", token,
                staging => Write(request, staging, progress, token, check), beforePublish: publish);
            progress?.Invoke(1);
        });

    private static void Write(Request request, string staging, Action<double>? progress, CancellationToken token, Action check)
    {
        using var reader = new RecordingMediaReader(request.Asset);
        var cadence = request.SourceFrameDuration ?? reader.InspectCadence(token);
        if (!VideoFrameCadence.IsUsable(cadence)) cadence = new RecordingFrameDuration(1, 30);
        long end = request.Start + request.Duration;
        var audio = request.AudioComposition ?? (request.AudioTracks ?? reader.AudioStreams).Select(index =>
        {
            int channels = reader.AudioChannels(index) == 1 ? 1 : 2;
            return new AudioInput(channels, cancellation => SourceAudio(request.Asset, index, channels, request.Start, end, cancellation));
        }).ToArray();
        var (width, height) = VideoEncodingSettings.EvenDimensions(
            request.Width > 0 ? request.Width : reader.Width,
            request.Height > 0 ? request.Height : reader.Height);
        int fps = SafeNumerics.FrameRate(1 / cadence.Seconds);
        Exception? failure = null;
        using var writer = MP4WriterSession.Make(staging, width, height, fps, onFailure: error => failure = error,
            quality: request.Quality, useHostOrigin: false, bitrate: request.Bitrate, codec: request.Codec,
            cadence: cadence, offlineAudioChannels: audio.Select(track => track.Channels).ToArray(),
            rotationDegrees: request.OutputRotation ?? (request.Composition is null ? reader.Rotation : 0));
        var tracks = new List<AudioPump>(audio.Count);
        try
        {
            foreach (var track in audio) tracks.Add(new AudioPump(track.Samples(token).GetEnumerator()));
            int lastPercent = -1;
            var frames = request.Composition?.Invoke(token) ?? SourceFrames(reader, request.Start, end, token);
            foreach (var frame in frames)
            {
                check();
                long time = frame.PresentationTime;
                if (time < 0) continue;
                if (time >= request.Duration) break;
                var bitmap = RecordingMediaReader.Scale(frame.Image, width, height);
                writer.HandleFrame(RecordingMediaReader.Pixels(bitmap), width * 4, time);
                DrainAudio(time);
                if (failure is not null) throw failure;
                int percent = (int)(99d * time / request.Duration);
                if (percent != lastPercent) { progress?.Invoke(percent / 100d); lastPercent = percent; }
            }

            DrainAudio(request.Duration);
            if (failure is not null) throw failure;
            writer.RequestStop(request.Duration);
            writer.FinishWriting();
            VideoFrameCadence.OptimizeForStreaming(staging, check);
        }
        finally { foreach (var track in tracks) track.Dispose(); }

        void DrainAudio(long through)
        {
            for (int index = 0; index < tracks.Count; index++)
            {
                var track = tracks[index];
                while (track.Next() is { } packet && packet.PresentationTime < through)
                {
                    check();
                    track.Read();
                    if (RecordingSampleValidation.Audio(packet, 0, request.Duration) is { } audioPacket)
                        writer.HandleOfflineAudioSample(index, audioPacket);
                }
            }
        }
    }

    private static IEnumerable<RecordingAudioSample> SourceAudio(string asset, int stream, int channels, long start,
        long end, CancellationToken cancellation)
    {
        using var reader = new RecordingMediaReader(asset);
        reader.SelectAudio(stream, channels);
        if (start > 0) reader.Seek(start);
        while (reader.ReadAudio(stream, cancellation, channels) is { } audio && audio.PresentationTime < end)
        {
            if (RecordingSampleValidation.Audio(audio, start, end) is { } trimmed)
                yield return trimmed with { PresentationTime = trimmed.PresentationTime - start };
        }
    }

    private static IEnumerable<RecordingVideoFrame> SourceFrames(RecordingMediaReader reader, long start, long end,
        CancellationToken cancellation)
    {
        reader.SelectVideo(compressed: false);
        reader.Seek(start);
        RecordingVideoFrame? before = null;
        while (reader.ReadVideo(cancellation) is { } frame)
        {
            if (frame.PresentationTime < start)
            {
                before = frame;
                continue;
            }
            if (frame.PresentationTime > start && before is { } initial)
                yield return initial with { PresentationTime = 0 };
            before = null;
            if (frame.PresentationTime >= end) yield break;
            yield return frame with { PresentationTime = frame.PresentationTime - start };
        }
        if (before is { } tail) yield return tail with { PresentationTime = 0 };
    }

    private sealed class AudioPump(IEnumerator<RecordingAudioSample> source) : IDisposable
    {
        private RecordingAudioSample? _pending;
        private bool _finished;

        internal RecordingAudioSample? Next()
        {
            if (_finished || _pending is not null) return _pending;
            if (source.MoveNext()) _pending = source.Current;
            else _finished = true;
            return _pending;
        }

        internal void Read() => _pending = null;
        public void Dispose() => source.Dispose();
    }
}
