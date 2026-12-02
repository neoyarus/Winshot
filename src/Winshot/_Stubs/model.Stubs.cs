namespace Winshot;

// STUB(overlay)
public abstract record UndoEntry
{
    public sealed record Added(Annotation Annotation) : UndoEntry;
    public sealed record PropertyChange(Annotation Annotation, Annotation Snapshot) : UndoEntry;
}

// STUB(services)
public enum BeautifyMode { Window, Rounded }

// STUB(services)
public sealed class BeautifyConfig
{
    public BeautifyMode Mode { get; set; }
    public int StyleIndex { get; set; }
    public double Padding { get; set; }
    public double CornerRadius { get; set; }
    public double ShadowRadius { get; set; }
    public double BgRadius { get; set; }
    public bool IsWindowSnap { get; set; }
    public BitmapSource? CustomBackgroundImage { get; set; }
    public double BackgroundBlur { get; set; }
    public bool BackgroundEnabled { get; set; }
    public void PrepareBackgroundCache() { }
}
