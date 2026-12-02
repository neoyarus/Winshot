using System.Security.Cryptography;
using System.Text;

namespace Winshot;

[Flags]
public enum VideoEditChange
{
    Timing = 1, Render = 2, Segments = 4, Selection = 8, History = 16,
    All = Timing | Render | Segments | Selection | History
}

public abstract record VideoSelection(Guid Id)
{
    public sealed record Zoom(Guid Id) : VideoSelection(Id);
    public sealed record Censor(Guid Id) : VideoSelection(Id);
    public sealed record Text(Guid Id) : VideoSelection(Id);
    public sealed record Cut(Guid Id) : VideoSelection(Id);
    public sealed record Speed(Guid Id) : VideoSelection(Id);
    public sealed record Freeze(Guid Id) : VideoSelection(Id);
    public sealed record Caption(Guid Id) : VideoSelection(Id);
}

/// <summary>Owns the project and serializes edits on the UI thread.</summary>
public sealed class VideoEditorDocument : IDisposable
{
    private static readonly TaskFactory SaveQueue = new(
        new ConcurrentExclusiveSchedulerPair().ExclusiveScheduler);
    private readonly List<byte[]> undoStack = [];
    private readonly List<byte[]> redoStack = [];
    private readonly Dictionary<Guid, Action<VideoEditChange>> observers = [];
    private readonly byte[] initialState;
    private readonly string? projectUrl;
    private readonly Dispatcher dispatcher = Dispatcher.CurrentDispatcher;
    private byte[] savedState;
    private byte[]? gestureBase;
    private int gestureDepth;
    private DispatcherTimer? autosave;
    private Task pendingSave = Task.CompletedTask;
    private byte[]? queuedState;
    private (double Smoothing, CursorTrack Track)? trackCache;
    private CancellationTokenSource? trackWorker;
    private double? pendingSmoothing;
    private bool disposed;

    public VideoSourceSnapshot Source { get; }
    public string Asset => Source.MediaURL;
    public double Duration { get; }
    public Size ContentSize { get; }
    public double FrameDuration { get; }
    public VideoExportEncodingPlan.Source? EncodingSource { get; }
    public int AudioTrackCount { get; }
    public long FileSize { get; }
    public CursorRecording? Recording { get; }
    public string? CameraUrl { get; }
    public CameraPlacementTrack? CameraPlacement { get; }
    public string? ProjectDirectory { get; }
    public VideoProject Project { get; private set; }
    public VideoSelection? Selection { get; private set; }
    public ulong Revision { get; private set; }
    public bool CursorIsEditable => Recording is { IsEmpty: false, Header.CursorHiddenInVideo: true };
    public bool OverlaysAreEditable => Recording?.Header.OverlaysInTelemetry == true;
    public bool HasPointerData => Recording is { IsEmpty: false };
    public bool HasKeystrokes => Recording?.Keys.Count > 0;
    public bool CanUndo => undoStack.Count > 0;
    public bool CanRedo => redoStack.Count > 0;
    public bool IsDirty => !Project.Encoded().AsSpan().SequenceEqual(Volatile.Read(ref savedState));

    public VideoEditorDocument(PreparedVideoSource prepared) : this(prepared, null, null, null, null, persist: true) { }

    internal VideoEditorDocument(PreparedVideoSource prepared, VideoProject? project,
        CursorRecording? recording, string? cameraUrl, CameraPlacementTrack? cameraPlacement, bool persist = false)
    {
        Source = prepared.Snapshot;
        Duration = prepared.Duration;
        ContentSize = prepared.PixelSize ?? new Size(1920, 1080);
        FrameDuration = prepared.FrameDuration;
        EncodingSource = prepared.EncodingSource;
        AudioTrackCount = prepared.AudioTrackCount;
        FileSize = prepared.FileSize;
        bool sessionOwned = persist && RecordingSessionStore.Owns(Source.OriginalURL);
        if (persist)
        {
            ProjectDirectory = sessionOwned ? Path.GetDirectoryName(Source.OriginalURL) : ExternalProjectDirectory(Source.OriginalURL);
            projectUrl = ProjectDirectory is { } directory
                ? Path.Combine(directory, Path.GetFileNameWithoutExtension(Source.OriginalURL) + ".project.json") : null;
        }
        Recording = recording;
        CameraUrl = cameraUrl;
        CameraPlacement = cameraPlacement;
        if (sessionOwned && ProjectDirectory is { } sessionDirectory)
        {
            Recording = CursorRecording.Load(Path.Combine(sessionDirectory, CursorTelemetry.Filename));
            var camera = Path.Combine(sessionDirectory, VideoCameraRecorder.Filename);
            if (File.Exists(camera))
            {
                CameraUrl = camera;
                CameraPlacement = CameraPlacementTrack.Load(Path.Combine(sessionDirectory, CameraPlacementTrack.Filename));
            }
        }

        var saved = project ?? ReadProject(projectUrl);
        if (saved is not null && Math.Abs(saved.SourceDuration - Duration) < 0.05)
        {
            saved.SourceDuration = Duration;
            saved.SanitizeSegments();
            Project = saved;
        }
        else
        {
            var remembered = sessionOwned ? VideoLook.Remembered() : null;
            var look = remembered ?? (sessionOwned ? VideoLook.RecordingDefault : new VideoLook());
            if (sessionOwned && remembered is null) look.Frame.Background.GradientID = VideoGradientCatalog.DefaultID;
            look.Camera.FollowsRecording = CameraPlacement is not null;
            Project = new VideoProject(Duration, look);
        }
        initialState = savedState = Project.Encoded();
        if (persist && Application.Current is { } application) application.Exit += ApplicationExit;
    }

    private void ApplicationExit(object sender, ExitEventArgs args) => SaveNow(synchronously: true);

    private static string ExternalProjectDirectory(string path)
    {
        var fullPath = Path.GetFullPath(path).ToUpperInvariant();
        var digest = SHA256.HashData(Encoding.UTF8.GetBytes(fullPath));
        return Path.Combine(AppPaths.VideoProjectsDirectory, Convert.ToHexStringLower(digest.AsSpan(0, 12)));
    }

    private static VideoProject? ReadProject(string? path)
    {
        if (path is null || !File.Exists(path)) return null;
        try { return VideoProject.Decode(File.ReadAllBytes(path)); }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            Log.Warn(error.Message);
            return null;
        }
    }

    public Guid Observe(Action<VideoEditChange> handler)
    {
        var id = Guid.NewGuid();
        observers.Add(id, handler);
        return id;
    }

    public void RemoveObserver(Guid id) => observers.Remove(id);

    private void Notify(VideoEditChange change)
    {
        if ((change & (VideoEditChange.Render | VideoEditChange.Timing | VideoEditChange.Segments)) != 0) Revision++;
        foreach (var handler in observers.Values.ToArray()) handler(change);
    }

    public void Edit(VideoEditChange change, Action<VideoProject> body)
    {
        var before = gestureDepth == 0 ? Project.Encoded() : null;
        body(Project);
        if (before is not null && !before.AsSpan().SequenceEqual(Project.Encoded())) PushUndo(before);
        if (Selection is { } selected && !Contains(selected))
        {
            Selection = null;
            change |= VideoEditChange.Selection;
        }
        Notify(change | VideoEditChange.History);
        ScheduleAutosave();
    }

    public void BeginGesture()
    {
        if (gestureDepth++ == 0) gestureBase = Project.Encoded();
    }

    public void EndGesture()
    {
        if (gestureDepth == 0 || --gestureDepth != 0) return;
        var before = gestureBase!;
        gestureBase = null;
        if (!before.AsSpan().SequenceEqual(Project.Encoded())) PushUndo(before);
        Notify(VideoEditChange.History);
    }

    private void PushUndo(byte[] previous)
    {
        undoStack.Add(previous);
        if (undoStack.Count > 200) undoStack.RemoveAt(0);
        redoStack.Clear();
    }

    public void Undo() => Restore(undoStack, redoStack);
    public void Redo() => Restore(redoStack, undoStack);

    private void Restore(List<byte[]> source, List<byte[]> target)
    {
        if (gestureDepth != 0 || source.Count == 0 || VideoProject.Decode(source[^1]) is not { } restored) return;
        target.Add(Project.Encoded());
        source.RemoveAt(source.Count - 1);
        Project = restored;
        if (Selection is { } selection && !Contains(selection)) Selection = null;
        Notify(VideoEditChange.All);
        ScheduleAutosave();
    }

    public void Select(VideoSelection? selection)
    {
        if (selection is not null && !Contains(selection)) selection = null;
        if (Selection == selection) return;
        Selection = selection;
        Notify(VideoEditChange.Selection);
    }

    private bool Contains(VideoSelection value) => value switch
    {
        VideoSelection.Zoom => Project.Zooms.Exists(x => x.Id == value.Id),
        VideoSelection.Censor => Project.Censors.Exists(x => x.Id == value.Id),
        VideoSelection.Text => Project.Texts.Exists(x => x.Id == value.Id),
        VideoSelection.Cut => Project.Cuts.Exists(x => x.Id == value.Id),
        VideoSelection.Speed => Project.Speeds.Exists(x => x.Id == value.Id),
        VideoSelection.Freeze => Project.Freezes.Exists(x => x.Id == value.Id),
        VideoSelection.Caption => Project.Captions.Exists(x => x.Id == value.Id),
        _ => false
    };

    public void DeleteSelection()
    {
        if (Selection is not { } selection) return;
        Edit(VideoEditChange.Segments | VideoEditChange.Render | VideoEditChange.Timing, project =>
        {
            switch (selection)
            {
                case VideoSelection.Zoom: project.Zooms.RemoveAll(x => x.Id == selection.Id); break;
                case VideoSelection.Censor: project.Censors.RemoveAll(x => x.Id == selection.Id); break;
                case VideoSelection.Text: project.Texts.RemoveAll(x => x.Id == selection.Id); break;
                case VideoSelection.Cut: project.Cuts.RemoveAll(x => x.Id == selection.Id); break;
                case VideoSelection.Speed: project.Speeds.RemoveAll(x => x.Id == selection.Id); break;
                case VideoSelection.Freeze: project.Freezes.RemoveAll(x => x.Id == selection.Id); break;
                case VideoSelection.Caption: project.Captions.RemoveAll(x => x.Id == selection.Id); break;
            }
        });
    }

    public void RememberLook()
    {
        if (projectUrl is not null && RecordingSessionStore.Owns(Source.OriginalURL)) Project.Look.Remember();
    }

    public CursorTrack? CursorTrack(Action onReady)
    {
        if (Recording is not { IsEmpty: false } recording) return null;
        var smoothing = Project.Look.Cursor.Smoothing;
        if (trackCache is { } cached && cached.Smoothing == smoothing)
        {
            if (pendingSmoothing != smoothing) trackWorker?.Cancel();
            return cached.Track;
        }
        if (recording.Times.Count < 200_000) return CursorTrackForExport();
        if (pendingSmoothing != smoothing || trackWorker?.IsCancellationRequested != false)
        {
            trackWorker?.Cancel();
            var request = new CancellationTokenSource();
            trackWorker = request;
            pendingSmoothing = smoothing;
            _ = BuildTrackAsync(recording, smoothing, request, onReady);
        }
        return trackCache?.Track;
    }

    private async Task BuildTrackAsync(CursorRecording recording, double smoothing, CancellationTokenSource request, Action onReady)
    {
        try
        {
            var track = await Task.Run(() => CursorMotion.BuildTrack(recording, smoothing, request.Token));
            if (!request.IsCancellationRequested && track is not null && ReferenceEquals(trackWorker, request))
            {
                trackCache = (smoothing, track);
                onReady();
            }
        }
        catch (OperationCanceledException) { }
        catch (Exception error) { Log.Error("Could not prepare the cursor track", error); }
        finally
        {
            if (ReferenceEquals(trackWorker, request)) { pendingSmoothing = null; trackWorker = null; }
            request.Dispose();
        }
    }

    public CursorTrack? CursorTrackForExport()
    {
        if (Recording is not { IsEmpty: false } recording) return null;
        var smoothing = Project.Look.Cursor.Smoothing;
        if (trackCache is { } cached && cached.Smoothing == smoothing) return cached.Track;
        var track = CursorMotion.BuildTrack(recording, smoothing);
        if (track is not null) trackCache = (smoothing, track);
        return track;
    }

    private void ScheduleAutosave()
    {
        if (projectUrl is null) return;
        autosave?.Stop();
        autosave ??= new DispatcherTimer(TimeSpan.FromSeconds(1.2), DispatcherPriority.Background,
            (_, _) => SaveNow(), dispatcher);
        autosave.Start();
    }

    public void SaveNow(bool synchronously = false)
    {
        autosave?.Stop();
        if (projectUrl is not { } path) return;
        if (synchronously) pendingSave.GetAwaiter().GetResult();
        var state = Project.Encoded();
        var effective = !pendingSave.IsCompleted && queuedState is not null ? queuedState : Volatile.Read(ref savedState);
        bool exists = File.Exists(path);
        if (state.AsSpan().SequenceEqual(effective) && (exists || state.AsSpan().SequenceEqual(initialState) || !pendingSave.IsCompleted)) return;
        if (!exists && pendingSave.IsCompleted && state.AsSpan().SequenceEqual(initialState)) return;
        queuedState = state;
        pendingSave = SaveQueue.StartNew(() =>
        {
            try
            {
                AtomicFile.WriteAllBytes(path, state);
                Volatile.Write(ref savedState, state);
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            {
                Log.Error("Could not save the video project", error);
            }
        });
        if (synchronously) pendingSave.GetAwaiter().GetResult();
    }

    public async Task<string?> ImportBackgroundImage(string path)
    {
        if (ProjectDirectory is not { } directory) return null;
        var extension = Path.GetExtension(path).ToLowerInvariant();
        var name = $"background-{Guid.NewGuid():N}"[..19] + (extension.Length == 0 ? ".png" : extension);
        try
        {
            await Task.Run(() =>
            {
                Directory.CreateDirectory(directory);
                File.Copy(path, Path.Combine(directory, name));
            });
            return name;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            Log.Error("Could not import the background image", error);
            return null;
        }
    }

    public void Dispose()
    {
        if (disposed) return;
        disposed = true;
        if (Application.Current is { } application) application.Exit -= ApplicationExit;
        trackWorker?.Cancel();
        SaveNow(synchronously: true);
        observers.Clear();
        Source.Dispose();
    }
}
