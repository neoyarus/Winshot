namespace Winshot;

public static class VideoTranscoder
{
    public const int AudioBitrate = 128000;

    public sealed record Request(string Asset, string OutputURL, long Start, long Duration,
        int Width, int Height, VideoQuality Quality = VideoQuality.Medium, VideoCodec Codec = VideoCodec.H264,
        int? Bitrate = null, RecordingFrameDuration? SourceFrameDuration = null,
        Func<CancellationToken, IEnumerable<RecordingVideoFrame>>? Composition = null,
        IReadOnlyList<int>? AudioTracks = null)
    {
        public Request Writing(string url) => this with { OutputURL = url };
    }

    public static Task Export(Request request, Action<double>? progress = null, CancellationToken cancellation = default) =>
        Task.Run(() =>
        {
            if (request.Start < 0 || request.Duration <= 0 || request.Start > long.MaxValue - request.Duration ||
                Path.GetFullPath(request.Asset).Equals(Path.GetFullPath(request.OutputURL), StringComparison.OrdinalIgnoreCase))
                throw new ArgumentException(L("The recording could not be read completely."));

            RecordingMediaOutput.Publish(request.OutputURL, ".mp4", cancellation, staging => Write(request, staging, progress, cancellation));
            progress?.Invoke(1);
        }, cancellation);

    private static void Write(Request request, string staging, Action<double>? progress, CancellationToken token)
    {
        using var reader = new RecordingMediaReader(request.Asset);
        var cadence = request.SourceFrameDuration ?? reader.Cadence;
        if (!VideoFrameCadence.IsUsable(cadence)) cadence = new RecordingFrameDuration(1, 30);
        var audio = request.AudioTracks ?? reader.AudioStreams;
        var (width, height) = VideoEncodingSettings.EvenDimensions(
            request.Width > 0 ? request.Width : reader.Width,
            request.Height > 0 ? request.Height : reader.Height);
        int fps = SafeNumerics.FrameRate(1 / cadence.Seconds);
        Exception? failure = null;
        using var writer = MP4WriterSession.Make(staging, width, height, fps, audio.Count > 0,
            audio.Count > 1, onFailure: error => failure = error, quality: request.Quality, useHostOrigin: false,
            bitrate: request.Bitrate, codec: request.Codec, cadence: cadence);
        long end = request.Start + request.Duration;
        using var first = audio.Count > 0 ? OpenAudio(request.Asset, audio[0], request.Start, 2) : null;
        using var second = audio.Count > 1 ? OpenAudio(request.Asset, audio[1], request.Start, 1) : null;
        if (audio.Count > 2) throw new ArgumentException(L("The recording's audio tracks or mix volumes are invalid."));
        RecordingAudioSample? pendingFirst = null, pendingSecond = null;
        int lastPercent = -1;
        var frames = request.Composition?.Invoke(token) ?? SourceFrames(reader, request.Start, end, token);
        foreach (var frame in frames)
        {
            token.ThrowIfCancellationRequested();
            long time = frame.PresentationTime;
            if (time < 0) continue;
            if (time >= request.Duration) break;
            var bitmap = RecordingMediaReader.Scale(frame.Image, width, height);
            writer.HandleFrame(RecordingMediaReader.Pixels(bitmap), width * 4, time);
            DrainAudio(first, audio.Count > 0 ? audio[0] : 0, ref pendingFirst, request.Start + time, writer.HandleSystemAudioSample);
            DrainAudio(second, audio.Count > 1 ? audio[1] : 0, ref pendingSecond, request.Start + time, writer.HandleMicSample);
            if (failure is not null) throw failure;
            int percent = (int)(99d * time / request.Duration);
            if (percent != lastPercent) { progress?.Invoke(percent / 100d); lastPercent = percent; }
        }
        DrainAudio(first, audio.Count > 0 ? audio[0] : 0, ref pendingFirst, end, writer.HandleSystemAudioSample);
        DrainAudio(second, audio.Count > 1 ? audio[1] : 0, ref pendingSecond, end, writer.HandleMicSample);
        if (failure is not null) throw failure;
        writer.RequestStop(request.Duration);
        writer.FinishWriting();

        void DrainAudio(RecordingMediaReader? source, int stream, ref RecordingAudioSample? pending,
            long progressTime, Action<RecordingAudioSample> append)
        {
            if (source is null) return;
            while ((pending ??= source.ReadAudio(stream, token, append == writer.HandleMicSample ? 1 : 2)) is { } buffer && buffer.PresentationTime < progressTime)
            {
                pending = null;
                if (RecordingSampleValidation.Audio(buffer, request.Start, end) is { } trimmed)
                    append(trimmed with { PresentationTime = trimmed.PresentationTime - request.Start });
            }
        }
    }

    private static RecordingMediaReader OpenAudio(string asset, int stream, long start, int channels)
    {
        var reader = new RecordingMediaReader(asset);
        try
        {
            reader.SelectAudio(stream, channels);
            if (start > 0) reader.Seek(start);
            return reader;
        }
        catch { reader.Dispose(); throw; }
    }

    private static IEnumerable<RecordingVideoFrame> SourceFrames(RecordingMediaReader reader, long start, long end,
        CancellationToken cancellation)
    {
        reader.SelectVideo(compressed: false);
        if (start > 0) reader.Seek(start);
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
}
