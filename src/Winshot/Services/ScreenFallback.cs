namespace Winshot;

public static class ScreenFallback
{
    extension(ScreenInfo)
    {
        public static ScreenInfo? Preferred => ScreenInfo.All.FirstOrDefault();
        public static Rect PreferredVisibleFrame => ScreenInfo.Preferred?.WindowWorkArea ?? new Rect(0, 0, 1440, 900);
    }
}
