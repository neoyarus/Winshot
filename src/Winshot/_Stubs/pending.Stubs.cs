using System.Windows.Controls;

namespace Winshot;

// STUB(recording)
public sealed class RecordingEngine
{
    public Action<int>? OnProgress { get; set; }
    public Action<string?, Exception?>? OnCompletion { get; set; }
    public Action<bool>? OnPauseChanged { get; set; }
    public Action<CursorTelemetryRecorder>? OnTelemetryStarted { get; set; }
    public Action? OnCameraFinished { get; set; }
    public VideoCameraRecorder? CameraRecorder { get; set; }

    public void StartRecording(Rect rect, ScreenInfo screen, int? fpsOverride = null, List<IntPtr>? excludeWindowNumbers = null,
        bool editablePointer = false, IntPtr? cameraWindowID = null, string? appName = null) =>
        OnCompletion?.Invoke(null, new NotImplementedException());
    public void StopRecording() { }
    public void PauseRecording() { }
    public void ResumeRecording() { }
}

// STUB(recording)
public sealed class CursorTelemetryRecorder
{
    public void RecordKey(bool down, ushort keyCode, uint modifiers, string? characters) { }
}

// STUB(recording)
public sealed class RecordingHUDPanel : Window
{
    public bool UserHasDragged => false;
    public Action? OnStopRecording { get; set; }
    public Action? OnPauseRecording { get; set; }
    public Action? OnResumeRecording { get; set; }
    public void SetPaused(bool paused) { }
    public void Update(int elapsedSeconds) { }
    public void PositionOnScreen(Rect relativeTo, ScreenInfo screen) { }
}

// STUB(recording)
public sealed class SelectionBorderOverlay : Window
{
    public SelectionBorderOverlay(ScreenInfo screen) { }
    public void SetSelectionRect(Rect rect) { }
}

// STUB(recording)
public sealed class MouseHighlightOverlay : Window
{
    public MouseHighlightOverlay(ScreenInfo screen) { }
    public void StartMonitoring() { }
    public void StopMonitoring() { }
}

// STUB(recording)
public sealed class KeystrokeOverlay : Window
{
    public KeystrokeOverlay(ScreenInfo screen) { }
    public Action<ushort, uint, string>? OnKey { get; set; }
    public void SetRecordingRect(Rect rect) { }
    public void StartMonitoring() { }
    public void StopMonitoring() { }
}

// STUB(recording)
public enum WebcamShape { Circle, RoundedRect }

// STUB(recording)
public enum WebcamPosition { BottomRight, BottomLeft, TopRight, TopLeft }

// STUB(recording)
public static class WebcamSizeExtensions
{
    public const double MinPoints = 80, MaxPoints = 480;
    public static double SavedPoints => 0;
    public static void Save(double points) { }
}

// STUB(recording)
public static class WebcamPlacement
{
    public static WebcamPosition SavedPosition => WebcamPosition.BottomRight;
    public static Point? SavedFreeCenter => null;
}

// STUB(recording)
public sealed class WebcamOverlay : Window
{
    public static IReadOnlyList<(string LocalizedName, string UniqueID)> AvailableCameras => [];
    public WebcamOverlay(ScreenInfo screen) { }
    public Action<Rect>? OnFrameChanged { get; set; }
    public Action<Exception>? OnPreviewFailure { get; set; }
    public void Configure(WebcamPosition position, double size, WebcamShape shape, Rect recordingRect, Point? freeCenter = null) { }
    public void StartPreview(string? deviceUID) { }
    public void StopPreview() { }
    public void SetDraggable(bool draggable) { }
    public bool StartFrameTap(Action<BitmapSource, double> handler) => false;
    public void StopFrameTap() { }
}

// STUB(recording)
public sealed class VideoCameraRecorder
{
    public void Append(BitmapSource sample, double hostTime) { }
    public void RecordPlacement(Rect frame, Rect bounds, double? hostTime = null) { }
}

// STUB(recording)
public static class RecordingSessionStore
{
    public static string RootURL => AppPaths.RecordingsDirectory;
}

// STUB(recording)
public sealed class AudioMergeController
{
    public void Show(string url, Action<string> completion) => completion(url);
}

// STUB(recording)
public static class MicrophoneDeviceSelection
{
    public static void RepairLegacyPreference() { }
}

// STUB(recording)
public static class RecordingGIFConverter
{
    public static Task Convert(string source, string output, int fps, double scale, CancellationToken cancellation = default,
        Action<double>? progress = null) =>
        Task.FromException(new NotImplementedException());
}

// STUB(studio-engine)
public sealed class VideoExportSettings
{
    public const string GifFPSKey = "gifExportFPS";
    public enum Format { Gif }
}

// STUB(studio-engine)
public static class VideoSourceSnapshot
{
    public static int RemoveAbandonedTemporaryCopies() => 0;
}

// STUB(studio-ui)
public static class VideoEditorWindowController
{
    public static void Open(string url, bool deleteOnClose = true, VideoExportSettings.Format? exportFormat = null) { }
}
