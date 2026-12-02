namespace Winshot;

public enum VideoQuality { Low, Medium, High }
public enum VideoCodec { H264, Hevc }
public enum VideoContainer { Mp4, Mov }

public static class VideoEncodingSettings
{
    public static VideoCodec PreferredCodec(VideoContainer container) => VideoCodec.H264;
    public static string PathExtension(this VideoContainer container) => container == VideoContainer.Mov ? "mov" : "mp4";
    public static string DisplayName(this VideoQuality quality) => quality switch
    {
        VideoQuality.Low => L("Low"), VideoQuality.High => L("High"), _ => L("Medium")
    };

    public static double BitsPerPixelPerFrame(this VideoQuality quality) => quality switch
    {
        VideoQuality.Low => .12, VideoQuality.High => .40, _ => .22
    };

    public static int MinBitrate(this VideoQuality quality) => quality switch
    {
        VideoQuality.Low => 1_000_000, VideoQuality.High => 10_000_000, _ => 4_000_000
    };

    public static int MaxBitrate(this VideoQuality quality) => quality switch
    {
        VideoQuality.Low => 12_000_000, VideoQuality.High => 80_000_000, _ => 30_000_000
    };

    public static uint H264Profile(this VideoQuality quality) => quality == VideoQuality.Low ? 77u : 100u;

    public static int Bitrate(int width, int height, int fps, VideoCodec codec, VideoQuality quality)
    {
        double factor = quality.BitsPerPixelPerFrame();
        int min = quality.MinBitrate(), max = quality.MaxBitrate();
        if (width <= 0 || height <= 0 || fps <= 0) return min;
        double pixels = (double)width * height;
        double taper = pixels > 3840 * 2160 ? .80 : pixels > 1920 * 1080 ? .92 : 1;
        return SafeNumerics.Int(Math.Clamp(pixels * fps * factor * taper * (codec == VideoCodec.Hevc ? .88 : 1), min, max));
    }

    public static (int Width, int Height) EvenDimensions(double width, double height) =>
        (Math.Max(SafeNumerics.Int(width) / 2 * 2, 2), Math.Max(SafeNumerics.Int(height) / 2 * 2, 2));
}
