namespace Winshot;

// STUB(model)
public class Annotation { }

// STUB(model)
public static class AnnotationSerializer
{
    public static byte[]? Encode(IEnumerable<Annotation> annotations) => throw new NotImplementedException();
    public static List<Annotation>? Decode(byte[] data, bool requireAll = false) => throw new NotImplementedException();
}

// STUB(model)
public sealed class CaptureEditState
{
    public bool HasEditableState => false;
    public byte[]? CustomBeautifyBackgroundPNG { get; set; }
    public BitmapSource? CustomBeautifyBackground => null;
}

// STUB(model)
public static class SavedCaptureValidation
{
    public const int MaximumImagePixels = 128 * 1024 * 1024;
    public const int MaximumImageBytes = 128 * 1024 * 1024;
}

// STUB(studio-engine)
public static class VideoSourceSnapshot
{
    public static int RemoveAbandonedTemporaryCopies() => 0;
}
