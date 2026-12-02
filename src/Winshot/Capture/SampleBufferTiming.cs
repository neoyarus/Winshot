namespace Winshot;

public readonly record struct RecordingSampleTiming(long PresentationTime, long Duration, long? DecodeTime = null);

public static class SampleBufferTiming
{
    public const long TicksPerSecond = TimeSpan.TicksPerSecond;
    public static long Ticks(double seconds) => checked((long)Math.Round(seconds * TicksPerSecond, MidpointRounding.AwayFromZero));
    public static RecordingSampleTiming Shifted(RecordingSampleTiming sample, long offset) =>
        sample with { PresentationTime = checked(sample.PresentationTime + offset), DecodeTime = checked(sample.DecodeTime + offset) };
    public static RecordingSampleTiming Retimed(RecordingSampleTiming sample, long presentationTime) =>
        Shifted(sample, checked(presentationTime - sample.PresentationTime));
}
