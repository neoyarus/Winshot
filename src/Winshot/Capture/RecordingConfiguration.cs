namespace Winshot;

public sealed class RecordingConfiguration
{
    public nint DisplayID { get; }
    public Rect SourceRect { get; }
    public int PixelWidth { get; }
    public int PixelHeight { get; }
    public int FrameRate { get; }
    public bool Microphone { get; }
    public bool SystemAudio { get; }
    public string? MicrophoneDeviceID { get; }
    public IReadOnlyList<nint> ExcludedWindows { get; }
    public string Filename { get; }
    public Rect? PointerRegion { get; set; }
    public double PointerScale { get; set; } = 1;
    public bool HidesCursor { get; set; }
    public bool OverlaysInTelemetry { get; set; }
    public nint? CameraWindowID { get; set; }
    public IReadOnlyList<nint> TelemetryWindows { get; set; } = [];

    internal RecordingConfiguration Snapshot()
    {
        var copy = (RecordingConfiguration)MemberwiseClone();
        copy.TelemetryWindows = TelemetryWindows.ToArray();
        return copy;
    }

    /// <summary>The selection and display bounds are global, top-left-origin coordinates in the same units.</summary>
    public RecordingConfiguration(nint displayID, Rect rect, Rect displayBounds, double backingScale, int frameRate,
        bool microphone, bool systemAudio, string? microphoneDeviceID, IReadOnlyList<nint> excludedWindows, string filename)
    {
        var width = rect.Width * backingScale;
        var height = rect.Height * backingScale;
        if (rect.IsEmpty || displayBounds.IsEmpty || !displayBounds.Contains(rect) ||
            !double.IsFinite(rect.Right) || !double.IsFinite(rect.Bottom) ||
            !double.IsFinite(displayBounds.Right) || !double.IsFinite(displayBounds.Bottom) ||
            !double.IsFinite(backingScale) || backingScale <= 0 || !(width >= 2 && height >= 2) ||
            width >= int.MaxValue || height >= int.MaxValue || frameRate is < 1 or > 120)
            throw new ArgumentException(L("The recording area or frame rate is invalid. Select an area on the current display and try again."));

        var local = RecordingEngine.CropRect(rect, displayBounds);
        DisplayID = displayID;
        SourceRect = new Rect(local.X * backingScale, local.Y * backingScale, width, height);
        (PixelWidth, PixelHeight) = VideoEncodingSettings.EvenDimensions(width, height);
        FrameRate = frameRate;
        Microphone = microphone;
        SystemAudio = systemAudio;
        MicrophoneDeviceID = MicrophoneDeviceSelection.PersistentDeviceID(microphoneDeviceID);
        ExcludedWindows = excludedWindows.ToArray();
        Filename = filename;
    }
}
