namespace Winshot;

public sealed record RecordingAudioSample(byte[] Data, long PresentationTime, int SampleRate = 48000, int Channels = 2)
{
    public int FrameSize => checked(Channels * sizeof(short));
    public int FrameCount => Data.Length / FrameSize;
    public long Duration => (long)FrameCount * TimeSpan.TicksPerSecond / SampleRate;
    public long End => PresentationTime + Duration;
}

public static class RecordingSampleValidation
{
    public static bool IsCompleteFrame(int width, int height, int stride, int bytes) =>
        width > 0 && height > 0 && stride >= (long)width * 4 && (long)(height - 1) * stride + (long)width * 4 <= bytes;

    public static bool IsValidAudio(RecordingAudioSample sample) =>
        sample.SampleRate is >= 1 and <= 192000 && sample.Channels is >= 1 and <= 32 &&
        sample.PresentationTime >= 0 && sample.Data.Length > 0 && sample.Data.Length % sample.FrameSize == 0 &&
        sample.Duration <= long.MaxValue - sample.PresentationTime;

    public static RecordingAudioSample? Audio(RecordingAudioSample sample, long startingAt, long endingAt = long.MaxValue)
    {
        if (!IsValidAudio(sample) || startingAt >= sample.End || endingAt <= sample.PresentationTime || startingAt >= endingAt)
            return null;
        if (startingAt <= sample.PresentationTime && endingAt >= sample.End) return sample;
        int skip = (int)Math.Ceiling(Math.Max(0, startingAt - sample.PresentationTime) * (double)sample.SampleRate / TimeSpan.TicksPerSecond);
        int end = endingAt >= sample.End ? sample.FrameCount :
            (int)Math.Floor((endingAt - sample.PresentationTime) * (double)sample.SampleRate / TimeSpan.TicksPerSecond);
        if (skip >= end) return null;
        return sample with
        {
            Data = sample.Data.AsSpan(skip * sample.FrameSize, (end - skip) * sample.FrameSize).ToArray(),
            PresentationTime = sample.PresentationTime + (long)skip * TimeSpan.TicksPerSecond / sample.SampleRate,
        };
    }

    public static RecordingAudioSample OwnedCopy(RecordingAudioSample sample) => sample with { Data = (byte[])sample.Data.Clone() };
    public static string Describe(RecordingAudioSample sample) => $"{sample.SampleRate} Hz, {sample.Channels} channels, {sample.FrameCount} frames at {sample.PresentationTime}";
    public static TimeSpan? FrameDuration(RecordingAudioSample sample) => IsValidAudio(sample)
        ? TimeSpan.FromSeconds(1.0 / sample.SampleRate) : null;
}

public sealed class RecordingAudioQueue
{
    private readonly Queue<RecordingAudioSample> _samples = new();
    private long _duration;

    public int Count => _samples.Count;
    public bool IsEmpty => _samples.Count == 0;
    public RecordingAudioSample? First => _samples.TryPeek(out var sample) ? sample : null;
    public double BufferedSeconds => TimeSpan.FromTicks(_duration).TotalSeconds;

    public bool Append(RecordingAudioSample sample)
    {
        if (!RecordingSampleValidation.IsValidAudio(sample)) return false;
        _samples.Enqueue(sample);
        _duration += sample.Duration;
        return true;
    }

    public RecordingAudioSample? RemoveFirst()
    {
        if (!_samples.TryDequeue(out var sample)) return null;
        _duration -= sample.Duration;
        return sample;
    }

    public void RemoveAll()
    {
        _samples.Clear();
        _duration = 0;
    }
}
