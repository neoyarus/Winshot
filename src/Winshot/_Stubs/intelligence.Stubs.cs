namespace Winshot;

// STUB(model)
public sealed class Annotation
{
    public Annotation(AnnotationTool tool, Point startPoint, Point endPoint, Color color, double strokeWidth) { }
    public Guid? GroupID { get; set; }
    public RectFillStyle RectFillStyle { get; set; }
    public BitmapSource? SourceImage { get; set; }
    public Rect SourceImageBounds { get; set; }
    public CensorMode CensorMode { get; set; }
    public string? Text { get; set; }
    public double FontSize { get; set; }
    public void BakePixelate() { }
}

// STUB(app)
public sealed partial class AppController
{
    public void ReturnFocusIfNeeded() { }
}

// STUB(settings)
public static class EditorCommandShortcutManager
{
    public enum Action { Undo, Redo }
    public static Action? ActionFor(KeyEventArgs e) => null;
}

#if !OFFLINE
// STUB(services)
public static class FilenameFormatter
{
    public static string DefaultImageFilename(string? windowTitle = null, int? index = null, string fileExtension = "png") => "Screenshot.png";
}

// STUB(services)
public sealed class MediaExportCancellation
{
    public void BeginPublication() { }
}

// STUB(services)
public sealed class MediaExportCoordinator
{
    public sealed class Job;
    public static MediaExportCoordinator Shared { get; } = new();
    public Job Start(string title, string status, Func<MediaExportCancellation, Action<double>, Task> operation,
        Action<Exception?> completion) => throw new NotImplementedException();
}
#endif
