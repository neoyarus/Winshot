namespace Winshot;

public static class SafeNumerics
{
    public const int MaxFrameRate = 1000;
    public static int Int(double value, int fallback = 0) => double.IsFinite(value)
        ? (int)Math.Clamp(Math.Round(value, MidpointRounding.AwayFromZero), int.MinValue, int.MaxValue) : fallback;
    public static int FrameRate(double nominal, int fallback = 30)
    {
        int rate = Int(nominal, fallback);
        return rate is > 0 and <= MaxFrameRate ? rate : fallback;
    }
    public static double Seconds(double time, double fallback = 0) => double.IsFinite(time) ? time : fallback;
}
