namespace Winshot;

public static class RecordingAudioSilence
{
    public const int MaximumFrames = 4800;
    public static long? Target(long boundary, long progress, bool hasQueuedAudio, bool siblingStalled) =>
        !hasQueuedAudio && siblingStalled && boundary >= 0 && progress - boundary > 2_000_000
            ? progress - 1_000_000 : null;

    public static RecordingAudioSample? Buffer(long from, long to, int sampleRate = 48000, int channels = 2)
    {
        if (from < 0 || to <= from || sampleRate is < 1 or > 192000 || channels is < 1 or > 32) return null;
        int frames = (int)Math.Min(MaximumFrames, Math.Floor((to - from) * (double)sampleRate / TimeSpan.TicksPerSecond));
        return frames > 0 ? new RecordingAudioSample(new byte[frames * channels * sizeof(short)], from, sampleRate, channels) : null;
    }
}
