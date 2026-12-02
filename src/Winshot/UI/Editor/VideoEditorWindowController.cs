using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using Microsoft.Win32;
using static Winshot.VideoEditChange;

namespace Winshot;

public sealed partial class VideoEditorWindowController : VideoTimelineDelegate
{
    private const string FrameAutosaveKey = "NSWindow Frame macshot.videoEditor";
    private static readonly HashSet<VideoEditorWindowController> ActiveControllers = [];
    private const VideoEditChange AppearanceChange = Render | Segments;
    private const VideoEditChange TimingChange = Timing | AppearanceChange;

    private VideoStageToolbar stageToolbar = null!;
    private VideoTransportBar transport = null!;
    private ScrollViewer timelineScroll = null!;
    private VideoTimelineGutter gutter = null!;
    private Guid observer;
    private bool wasPlayingBeforeScrub;
    private DispatcherTimer? statusTimer;
    private CancellationTokenSource? captionTask;
    private MediaExportCoordinator.Job? preparationJob;

    public VideoEditorWindow? Window { get; private set; }
    public VideoEditorDocument EditorDocument { get; private set; } = null!;
    public VideoEditorPlayback Playback { get; private set; } = null!;
    public VideoEditorExporter Exporter { get; private set; } = null!;
    public VideoEditorTopBar TopBar { get; private set; } = null!;
    public VideoInspectorView Inspector { get; private set; } = null!;
    public VideoStageView Stage { get; private set; } = null!;
    public VideoTimelineView TimelineView { get; private set; } = null!;

    private VideoEditorWindowController() { }

    public static void Open(string videoPath, bool deleteOnClose = true, VideoExportFormat? exportFormat = null) =>
        MainThread.Sync(() =>
        {
            var fullPath = Path.GetFullPath(videoPath);
            var controller = new VideoEditorWindowController();
            if (exportFormat is { } format) controller.ExportSettings = controller.ExportSettings with { Format = format };
            ActiveControllers.Add(controller);
            controller.Prepare(fullPath, deleteOnClose);
        });

    private void Prepare(string path, bool deleteOnClose)
    {
        PreparedVideoSource? prepared = null;
        preparationJob = MediaExportCoordinator.Shared.Start(Path.GetFileName(path), L("Preparing video..."),
            async (cancellation, progress) =>
            {
                using var bridge = new StudioMediaCancellation(cancellation);
                var source = await Task.Run(() => VideoSourceSnapshot.Prepare(path, deleteOnClose,
                    cancellationToken: bridge.Token, progress: new StudioProgress(progress)), bridge.Token);
                try
                {
                    prepared = await PreparedVideoSource.Load(source, bridge.Token);
                    cancellation.BeginPublication();
                }
                catch { source.Dispose(); prepared = null; throw; }
            },
            error => MainThread.Sync(() =>
            {
                preparationJob = null;
                try
                {
                    if (error is not null) throw error;
                    if (prepared is null) throw new IOException(L("Could not open the video"));
                    Show(prepared);
                }
                catch (OperationCanceledException) { ActiveControllers.Remove(this); }
                catch (Exception failure)
                {
                    ActiveControllers.Remove(this);
                    prepared?.Snapshot.Dispose();
                    new Alert { MessageText = L("Could not open the video"), InformativeText = failure.Message }.RunModal();
                }
            }));
        MediaExportProgressController.Show(preparationJob);
    }

    private void Show(PreparedVideoSource prepared)
    {
        if (string.Equals(Path.GetExtension(prepared.Snapshot.MediaURL), ".gif", StringComparison.OrdinalIgnoreCase))
        {
            GIFPreviewController.Show(prepared);
            ActiveControllers.Remove(this);
            return;
        }

        EditorDocument = new VideoEditorDocument(prepared);
        var screen = ScreenInfo.FromGlobalPixel(ScreenInfo.CursorGlobalPixel);
        var work = screen.LocalWorkArea;
        var width = Math.Min(work.Width * .9, Math.Max(1100, work.Width * .84));
        var height = Math.Min(work.Height * .92, Math.Max(720, work.Height * .86));
        Window = NewWindow(Path.GetFileNameWithoutExtension(prepared.Snapshot.OriginalURL), width, height);
        var content = BuildInterface(null);
        Window.Content = content;
        TopBar.CaptionButtons.Attach(Window, TopBar, content);
        Window.SourceInitialized += (_, _) =>
        {
            Window.SetDarkTitleBar(true);
            var bounds = DefaultPixelBounds(screen, width, height);
            if (Defaults.Decode<int[]>(FrameAutosaveKey) is { Length: 4 } rect && rect[2] > 0 && rect[3] > 0)
            {
                var saved = new Rect(rect[0], rect[1], rect[2], rect[3]);
                if (ScreenInfo.All.Any(display => Rect.Intersect(saved,
                    new Rect(display.PixelWorkArea.X, display.PixelWorkArea.Y, display.PixelWorkArea.Width, display.PixelWorkArea.Height)) is
                    { IsEmpty: false, Width: > 100, Height: > 64 }))
                    bounds = new Int32Rect(rect[0], rect[1], rect[2], rect[3]);
            }
            Window.SetPixelBounds(bounds);
        };
        Window.Loaded += (_, _) => TimelineView.Focus();
        Window.Closing += (_, _) =>
        {
            if (Window.WindowState == WindowState.Normal)
            {
                var rect = Window.PixelBounds;
                Defaults.SetJson(FrameAutosaveKey, new[] { rect.X, rect.Y, rect.Width, rect.Height });
            }
        };
        Window.Closed += (_, _) => TearDown();
        Window.Show();
        Window.MakeKeyAndOrderFront();
    }

    private VideoEditorWindow NewWindow(string title, double width, double height) => new(this)
    {
        Width = width, Height = height, MinWidth = 980, MinHeight = 640,
        Background = VideoEditorStyle.Window.ToBrush(), Title = title, ResizeMode = ResizeMode.CanResize
    };

    private static Int32Rect DefaultPixelBounds(ScreenInfo screen, double width, double height)
    {
        var work = screen.LocalWorkArea;
        var rect = screen.LocalToGlobalPixel(new Rect(work.X + (work.Width - width) / 2, work.Y + (work.Height - height) / 2, width, height));
        return new Int32Rect((int)rect.X, (int)rect.Y, (int)rect.Width, (int)rect.Height);
    }

    private Grid BuildInterface(Func<IReadOnlyList<BeautifyStyle>>? fixtureGradients)
    {
        Playback = new VideoEditorPlayback(EditorDocument);
        Exporter = new VideoEditorExporter(Playback.Planner);
        TopBar = new VideoEditorTopBar(this);
        Inspector = fixtureGradients is null ? new VideoInspectorView(EditorDocument) : new VideoInspectorView(EditorDocument, fixtureGradients);
        Inspector.Controller = this;
        stageToolbar = new VideoStageToolbar(this);
        Stage = new VideoStageView(EditorDocument, Playback);
        transport = new VideoTransportBar(this);
        TimelineView = new VideoTimelineView(EditorDocument, loadMedia: fixtureGradients is null) { Delegate = this };
        timelineScroll = new ScrollViewer
        {
            Content = TimelineView, CanContentScroll = false, HorizontalScrollBarVisibility = ScrollBarVisibility.Hidden,
            VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, PanningMode = PanningMode.Both,
            Background = VideoEditorStyle.Panel.ToBrush(), Focusable = false
        };
        TimelineView.Scroll = timelineScroll;
        gutter = new VideoTimelineGutter { Timeline = TimelineView };
        timelineScroll.ScrollChanged += (_, change) =>
        {
            if (change.ViewportWidth > 0) TimelineView.FitWidth = change.ViewportWidth;
            if (change.HorizontalChange != 0 || change.ViewportWidthChange != 0) TimelineView.InvalidateVisual();
            gutter.InvalidateVisual();
        };
        TimelineView.OnLayoutChange = gutter.InvalidateVisual;

        var root = new Grid { Background = VideoEditorStyle.Window.ToBrush(), ClipToBounds = true };
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(VideoEditorTopBar.BarHeight) });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star), MinHeight = 264 });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(50) });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(230), MinHeight = 180 });
        var workspace = new Grid();
        workspace.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(VideoInspectorView.RailWidth + VideoInspectorView.PanelWidth) });
        workspace.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1) });
        workspace.ColumnDefinitions.Add(new ColumnDefinition());
        workspace.Children.Add(Inspector);
        var divider = new Border { Background = VideoEditorStyle.Separator.ToBrush() };
        Grid.SetColumn(divider, 1);
        workspace.Children.Add(divider);
        var preview = new DockPanel();
        DockPanel.SetDock(stageToolbar, Dock.Top);
        preview.Children.Add(stageToolbar);
        preview.Children.Add(Stage);
        Grid.SetColumn(preview, 2);
        workspace.Children.Add(preview);
        var tracks = new DockPanel { Background = VideoEditorStyle.Panel.ToBrush() };
        tracks.Children.Add(gutter);
        tracks.Children.Add(timelineScroll);
        foreach (var (element, row) in new (UIElement, int)[] { (TopBar, 0), (workspace, 1), (transport, 2), (tracks, 3) })
        {
            Grid.SetRow(element, row);
            root.Children.Add(element);
        }
        root.SizeChanged += (_, _) =>
        {
            var height = Math.Clamp(root.ActualHeight - 366, 180, 230);
            if (Math.Abs(root.RowDefinitions[3].Height.Value - height) > .01)
                root.RowDefinitions[3].Height = new GridLength(height);
        };
        Playback.OnFrame = Stage.SetFrame;
        Playback.OnTime = t => MainThread.Sync(() => TimeChanged(t));
        Playback.OnPlayStateChange = playing => MainThread.Sync(() =>
        {
            transport.SetPlaying(playing);
            Stage.IsPlaying = playing;
        });
        Playback.OnError = message => MainThread.Sync(() => ShowStatus(message, isError: true));
        observer = EditorDocument.Observe(DocumentChanged);
        TopBar.TitleLabel.Text = Path.GetFileNameWithoutExtension(EditorDocument.Source.OriginalURL);
        RefreshChrome();
        TimeChanged(0);
        return root;
    }

    private void DocumentChanged(VideoEditChange change)
    {
        if ((change & (History | Render | Timing)) != 0) RefreshChrome();
        if ((change & (Render | Timing | Segments)) != 0 && SavedRevision != EditorDocument.Revision) SavedUrl = null;
    }

    private void RefreshChrome()
    {
        TopBar.UndoButton.IsEnabled = EditorDocument.CanUndo;
        TopBar.RedoButton.IsEnabled = EditorDocument.CanRedo;
        transport.SetMuted(EditorDocument.Project.Muted);
        transport.DurationLabel.Text = "/ " + VideoTransportBar.Format(VideoRenderPlanner.OutputDuration(EditorDocument.Project));
        stageToolbar.SetAspect(EditorDocument.Project.Look.Frame.Aspect);
        stageToolbar.CropButton.Title = Stage.IsCropping ? L("Done") : L("Crop");
        stageToolbar.CropButton.Fill = Stage.IsCropping ? VideoEditorStyle.Accent : VideoEditorStyle.Control;
        stageToolbar.CropButton.TextColor = Stage.IsCropping ? Colors.White : VideoEditorStyle.TextPrimary;
        stageToolbar.ResetCropButton.Visibility = Stage.IsCropping ? Visibility.Visible : Visibility.Collapsed;
        transport.AutoZoomButton.Visibility = EditorDocument.HasPointerData ? Visibility.Visible : Visibility.Collapsed;
        var bytes = FormatBytes(EditorDocument.FileSize);
        TopBar.SubtitleLabel.Text = Exporter.NativeCanvasSize(EditorDocument.Project) is { } size ? $"{size.Width:F0}×{size.Height:F0}  ·  {bytes}" : bytes;
    }

    internal static string FormatBytes(long size)
    {
        if (size >= 1_000_000_000) return $"{size / 1e9:0.#} GB";
        if (size >= 1_000_000) return $"{size / 1e6:0.#} MB";
        if (size >= 1_000) return $"{size / 1e3:0.#} KB";
        return $"{size} B";
    }

    private void TimeChanged(double t)
    {
        transport.TimeLabel.Text = VideoTransportBar.Format(Playback.OutputTime(t));
        TimelineView.UpdatePlayhead(t);
        if (Playback.IsPlaying) TimelineView.RevealPlayhead(t);
    }

    private void TearDown()
    {
        captionTask?.Cancel();
        statusTimer?.Stop();
        Stage.TearDown();
        Inspector.TearDown();
        TimelineView.TearDown();
        EditorDocument.RemoveObserver(observer);
        Playback.TearDown();
        EditorDocument.Dispose();
        Window = null;
        ActiveControllers.Remove(this);
    }

    public void UndoAction() { Stage.Overlay.EndTextEditing(commit: true); EditorDocument.Undo(); }
    public void RedoAction() { Stage.Overlay.EndTextEditing(commit: true); EditorDocument.Redo(); }
    public void TogglePlayAction() => Playback.TogglePlay();
    public void ToggleMuteAction() => EditorDocument.Edit(Render, p => p.Muted = !p.Muted);

    private IEnumerable<double> EditBoundaries()
    {
        yield return EditorDocument.Project.TrimStart;
        yield return EditorDocument.Project.TrimEnd;
        foreach (var item in TimelineView.Items)
        {
            if (item.Selection is VideoSelection.Caption) continue;
            yield return item.Start;
            if (!item.IsPoint) yield return item.End;
        }
    }

    public void PreviousEditAction()
    {
        var now = Playback.CurrentSourceTime;
        Playback.Pause();
        Playback.Seek(EditBoundaries().Where(t => t < now - .02).DefaultIfEmpty(EditorDocument.Project.TrimStart).Max());
    }

    public void NextEditAction()
    {
        var now = Playback.CurrentSourceTime;
        Playback.Pause();
        Playback.Seek(EditBoundaries().Where(t => t > now + .02).DefaultIfEmpty(EditorDocument.Project.TrimEnd).Min());
    }

    public void TimelineZoomIn() => TimelineView.Zoom(1.6, TimelineView.X(Playback.CurrentSourceTime));
    public void TimelineZoomOut() => TimelineView.Zoom(1 / 1.6, TimelineView.X(Playback.CurrentSourceTime));

    public void TimelineFit()
    {
        TimelineView.PointsPerSecond = 0;
        timelineScroll.ScrollToHome();
    }

    public void AspectChanged(VideoAspectRatio aspect)
    {
        EditorDocument.Edit(Render, p => p.Look.Frame.Aspect = aspect);
        EditorDocument.RememberLook();
    }

    public void ToggleCrop()
    {
        Stage.IsCropping = !Stage.IsCropping;
        if (Stage.IsCropping) EditorDocument.Select(null);
        RefreshChrome();
    }

    public void ResetCrop() => EditorDocument.Edit(Render, p => p.Crop = new Rect(0, 0, 1, 1));

    public void ShowAddMenu(FrameworkElement sender)
    {
        var menu = new List<NativeMenuItem> { new(L("Zoom"), () => AddZoom(Playback.CurrentSourceTime), "plus.magnifyingglass") };
        if (EditorDocument.HasPointerData) menu.Add(new(L("Auto Zoom"), AutoZoom, "wand.and.stars"));
        menu.AddRange([
            NativeMenuItem.Separator(),
            new(L("Cut"), () => AddCut(Playback.CurrentSourceTime), "scissors"),
            new(L("Speed"), () => AddSpeed(Playback.CurrentSourceTime), "gauge.with.dots.needle.67percent"),
            new(L("Freeze Frame"), () => AddFreeze(Playback.CurrentSourceTime), "snowflake"),
            NativeMenuItem.Separator(),
            new(L("Text"), () => AddText(Playback.CurrentSourceTime), "textformat"),
            new(L("Blur"), () => AddCensor(Playback.CurrentSourceTime), "eye.slash")
        ]);
        VideoEditorStyle.ShowMenu(sender, menu);
    }

    public void AddItem(VideoTimelineView.Lane lane, double time)
    {
        switch (lane)
        {
            case VideoTimelineView.Lane.Zoom: AddZoom(time); break;
            case VideoTimelineView.Lane.Edits: AddCut(time); break;
            case VideoTimelineView.Lane.Overlays: AddText(time); break;
        }
    }

    private (double Start, double End)? Place(double time, double length, IEnumerable<(double Start, double End)> occupied)
    {
        double before = 0, after = EditorDocument.Duration;
        foreach (var range in occupied)
        {
            if (range.Start <= time && time < range.End) return null;
            if (range.End <= time) before = Math.Max(before, range.End);
            if (range.Start > time) after = Math.Min(after, range.Start);
        }
        var room = after - before;
        if (room < .3) return null;
        var duration = Math.Min(length, room);
        var start = Math.Clamp(time - .25, before, Math.Max(before, after - duration));
        return (start, start + duration);
    }

    private void AddZoom(double time)
    {
        var project = EditorDocument.Project;
        if (project.Zooms.Find(z => z.StartTime <= time && time < z.EndTime) is { } existing)
        {
            EditorDocument.Select(new VideoSelection.Zoom(existing.Id));
            return;
        }
        if (Place(time, 3.5, project.Zooms.Select(z => (z.StartTime, z.EndTime))) is not { } range)
        {
            ShowStatus(L("Not enough room here"), isError: true);
            return;
        }
        var raw = EditorDocument.Recording?.RawPosition(time) ?? new Point(.5, .5);
        var center = new Point(Math.Clamp(raw.X, 0, 1), Math.Clamp(raw.Y, 0, 1));
        var transition = VideoInspectorView.TransitionDuration(project.Look.Zoom.Transition);
        var zoom = new VideoZoomSegment(range.Start, range.End, project.Look.Zoom.DefaultLevel, center,
            transition, transition * .85, followsCursor: EditorDocument.HasPointerData);
        EditorDocument.Edit(AppearanceChange, p => p.Zooms.Add(zoom));
        EditorDocument.Select(new VideoSelection.Zoom(zoom.Id));
    }

    private void AddCut(double time)
    {
        var project = EditorDocument.Project;
        var start = Math.Min(Math.Max(project.TrimStart, time - .5), Math.Max(project.TrimStart, project.TrimEnd - 1));
        var end = Math.Min(project.TrimEnd, start + 1);
        if (end - start < VideoCutSegment.MinDuration) return;
        var cut = new VideoCutSegment(start, end);
        EditorDocument.Edit(TimingChange, p => p.Cuts.Add(cut));
        EditorDocument.Select(new VideoSelection.Cut(cut.Id));
    }

    private void AddSpeed(double time)
    {
        if (Place(time, 3, EditorDocument.Project.Speeds.Select(s => (s.StartTime, s.EndTime))) is not { } range)
        {
            ShowStatus(L("Not enough room here"), isError: true);
            return;
        }
        var speed = new VideoSpeedSegment(range.Start, range.End, 2);
        EditorDocument.Edit(TimingChange, p => p.Speeds.Add(speed));
        EditorDocument.Select(new VideoSelection.Speed(speed.Id));
    }

    private void AddFreeze(double time)
    {
        var duration = EditorDocument.Duration;
        var position = duration < .002 ? duration / 2 : Math.Clamp(time, .001, duration - .001);
        if (EditorDocument.Project.Freezes.Find(f => Math.Abs(f.AtTime - position) < .01) is { } existing)
        {
            EditorDocument.Select(new VideoSelection.Freeze(existing.Id));
            return;
        }
        var freeze = new VideoFreezeSegment(position);
        EditorDocument.Edit(TimingChange, p => p.Freezes.Add(freeze));
        EditorDocument.Select(new VideoSelection.Freeze(freeze.Id));
    }

    private double OverlayStart(double time) => Math.Clamp(time, 0, Math.Max(0, EditorDocument.Duration - 3));

    private void AddText(double time)
    {
        var start = OverlayStart(time);
        var text = VideoTextSegment.WithLastUsedStyle(start, Math.Min(EditorDocument.Duration, start + 3));
        text.Text = L("Title");
        EditorDocument.Edit(AppearanceChange, p => p.Texts.Add(text));
        EditorDocument.Select(new VideoSelection.Text(text.Id));
        Playback.Pause();
        Playback.Seek(Math.Min(EditorDocument.Duration, start + .3));
    }

    private void AddCensor(double time)
    {
        var start = OverlayStart(time);
        var censor = new VideoCensorSegment(start, Math.Min(EditorDocument.Duration, start + 3), style: VideoCensorStyle.Blur);
        EditorDocument.Edit(AppearanceChange, p => p.Censors.Add(censor));
        EditorDocument.Select(new VideoSelection.Censor(censor.Id));
        Playback.Pause();
        Playback.Seek(Math.Min(EditorDocument.Duration, start + .3));
    }

    public void AutoZoom()
    {
        if (EditorDocument.Recording is not { } recording) return;
        var project = EditorDocument.Project;
        var avoiding = project.Zooms.Where(z => !z.IsAutomatic).Select(z => (z.StartTime, z.EndTime)).ToArray();
        var track = EditorDocument.CursorTrack(() => { });
        var suggestions = AutoZoomPlanner.Suggestions(recording, track, (project.TrimStart, project.TrimEnd),
            project.Look.Zoom.DefaultLevel, avoiding);
        if (suggestions.Count == 0)
        {
            ShowStatus(L("No clicks or typing found to zoom into"), isError: true);
            return;
        }
        var transition = VideoInspectorView.TransitionDuration(project.Look.Zoom.Transition);
        EditorDocument.Edit(AppearanceChange, p =>
        {
            p.Zooms.RemoveAll(z => z.IsAutomatic);
            p.Zooms.AddRange(suggestions.Select(s => new VideoZoomSegment(s.Start, s.End, s.Level, s.Center,
                transition, transition * .85, followsCursor: true, isAutomatic: true)));
        });
        ShowStatus(LF("Added %d zooms", suggestions.Count));
    }

    public IList<NativeMenuItem> Menu(VideoSelection selection)
    {
        List<NativeMenuItem> menu = [];
        var id = selection.Id;
        switch (selection)
        {
            case VideoSelection.Zoom:
                foreach (var level in new[] { 1.25, 1.5, 1.8, 2.2, 3 })
                    menu.Add(new($"{level:G2}×", () => EditorDocument.Edit(AppearanceChange, p =>
                    {
                        if (p.Zooms.Find(z => z.Id == id) is { } z) z.ZoomLevel = level;
                    })));
                if (EditorDocument.HasPointerData && EditorDocument.Project.Zooms.Find(z => z.Id == id) is { } zoom)
                {
                    menu.Add(NativeMenuItem.Separator());
                    menu.Add(new(zoom.FollowsCursor ? L("Hold Focus") : L("Follow Pointer"), () => EditorDocument.Edit(AppearanceChange, p =>
                    {
                        if (p.Zooms.Find(z => z.Id == id) is not { } z) return;
                        z.FollowsCursor = !z.FollowsCursor;
                        z.IsAutomatic = false;
                    }), zoom.FollowsCursor ? "scope" : "cursorarrow.motionlines"));
                }
                break;
            case VideoSelection.Speed:
                foreach (var factor in VideoSpeedSegment.PresetFactors)
                    menu.Add(new(VideoTimelineView.SpeedLabel(factor), () => EditorDocument.Edit(TimingChange, p =>
                    {
                        if (p.Speeds.Find(s => s.Id == id) is { } speed) speed.SpeedFactor = factor;
                    })));
                break;
            case VideoSelection.Freeze:
                foreach (var duration in VideoFreezeSegment.PresetDurations)
                    menu.Add(new($"{duration:G2}s", () => EditorDocument.Edit(TimingChange, p =>
                    {
                        if (p.Freezes.Find(f => f.Id == id) is { } freeze) freeze.HoldDuration = duration;
                    })));
                break;
            case VideoSelection.Censor:
                foreach (var style in new[] { VideoCensorStyle.Blur, VideoCensorStyle.Pixelate, VideoCensorStyle.Solid })
                    menu.Add(new(VideoTimelineView.CensorLabel(style), () => EditorDocument.Edit(AppearanceChange, p =>
                    {
                        if (p.Censors.Find(c => c.Id == id) is { } censor) censor.Style = style;
                    })));
                break;
            case VideoSelection.Text:
                menu.Add(new(L("Edit Text"), () => EditText(id), "character.cursor.ibeam"));
                break;
        }
        if (menu.Count > 0) menu.Add(NativeMenuItem.Separator());
        menu.Add(new(L("Delete"), EditorDocument.DeleteSelection, "trash"));
        return menu;
    }

    private void EditText(Guid id)
    {
        if (EditorDocument.Project.Texts.Find(t => t.Id == id) is not { } text) return;
        EditorDocument.Select(new VideoSelection.Text(id));
        Playback.Pause();
        if (Playback.CurrentSourceTime < text.StartTime || Playback.CurrentSourceTime > text.EndTime)
            Playback.Seek((text.StartTime + text.EndTime) / 2);
        MainThread.Async(() => Stage.Overlay.BeginTextEditing(id));
    }

    public bool HandleKeyDown(KeyEventArgs args)
    {
        if (Keyboard.FocusedElement is TextBoxBase || ForeignTextEditing.IsActive(Window)) return false;
        var mods = Keyboard.Modifiers;
        if (HandleKeyEquivalent(args)) return true;
        bool shift = mods.HasFlag(ModifierKeys.Shift);
        switch (args.Key)
        {
            case Key.Space when mods == ModifierKeys.None: Playback.TogglePlay(); return true;
            case Key.Left: if (shift) SeekBy(-1); else Playback.Step(-1); return true;
            case Key.Right: if (shift) SeekBy(1); else Playback.Step(1); return true;
            case Key.Home: Playback.Seek(EditorDocument.Project.TrimStart); return true;
            case Key.End: Playback.Seek(EditorDocument.Project.TrimEnd); return true;
            case Key.Delete or Key.Back when EditorDocument.Selection is not null: EditorDocument.DeleteSelection(); return true;
            case Key.Escape when ActiveExportJob is { } job: job.Cancel(); return true;
            case Key.Escape when Stage.IsCropping: ToggleCrop(); return true;
            case Key.Escape when EditorDocument.Selection is not null: EditorDocument.Select(null); return true;
            case Key.Add or Key.OemPlus when mods is ModifierKeys.None or ModifierKeys.Shift: TimelineZoomIn(); return true;
            case Key.Subtract or Key.OemMinus when mods == ModifierKeys.None: TimelineZoomOut(); return true;
        }
        if (mods != ModifierKeys.None) return false;
        var time = Playback.CurrentSourceTime;
        switch (args.Key)
        {
            case Key.I: SetTrim(true); return true;
            case Key.O: SetTrim(false); return true;
            case Key.Z: AddZoom(time); return true;
            case Key.C: AddCut(time); return true;
            case Key.T: AddText(time); return true;
            case Key.K: Playback.Pause(); return true;
            case Key.L: Playback.Play(); return true;
            case Key.J: Playback.Step(-(int)Math.Max(1, 1 / EditorDocument.FrameDuration)); return true;
            default: return false;
        }
    }

    public bool HandleKeyEquivalent(KeyEventArgs args)
    {
        if (Keyboard.FocusedElement is TextBoxBase || ForeignTextEditing.IsActive(Window)) return false;
        var mods = Keyboard.Modifiers;
        switch (EditorCommandShortcutManager.ActionFor(args))
        {
            case EditorCommandShortcutManager.Action.Undo: UndoAction(); return true;
            case EditorCommandShortcutManager.Action.Redo: RedoAction(); return true;
        }
        if (args.Key == Key.S && mods == (ModifierKeys.Control | ModifierKeys.Shift)) { SaveVideoAs(); return true; }
        if (mods != ModifierKeys.Control) return false;
        switch (args.Key)
        {
            case Key.S: SaveVideo(); return true;
            case Key.C: CopyAction(); return true;
            case Key.E: ShowExportPanel(TopBar.ExportButton); return true;
            default: return false;
        }
    }

    private void SeekBy(double seconds)
    {
        Playback.Pause();
        Playback.Seek(Math.Clamp(Playback.CurrentSourceTime + seconds, EditorDocument.Project.TrimStart, EditorDocument.Project.TrimEnd));
    }

    private void SetTrim(bool start)
    {
        var position = Playback.CurrentSourceTime;
        var minimum = Math.Min(.1, EditorDocument.Duration);
        EditorDocument.Edit(Render | Timing, p =>
        {
            if (start) p.TrimStart = Math.Max(0, Math.Min(position, p.TrimEnd - minimum));
            else p.TrimEnd = Math.Min(EditorDocument.Duration, Math.Max(position, p.TrimStart + minimum));
        });
    }

    public void ShowStatus(string message, bool isError = false, bool persist = false)
    {
        if (TopBar is null) return;
        TopBar.StatusLabel.Text = message;
        TopBar.StatusLabel.Foreground = (isError ? ColorExtensions.RGBA(1, .5, .5) : VideoEditorStyle.TextSecondary).ToBrush();
        statusTimer?.Stop();
        if (!persist) statusTimer = MainThread.AsyncAfter(isError ? 6 : 3.5, () => TopBar.StatusLabel.Text = "");
    }

    public async void GenerateCaptions()
    {
        captionTask?.Cancel();
        var request = new CancellationTokenSource();
        captionTask = request;
        ShowStatus(L("Transcribing…"), persist: true);
        var maxWords = EditorDocument.Project.Look.Captions.MaxWords;
        try
        {
            using var source = EditorDocument.Source.Retain();
            var words = await VideoCaptionTranscriber.Transcribe(source.MediaURL, source, request.Token);
            if (request.IsCancellationRequested) return;
            var captions = CaptionTimeline.Segments(words, maxWords);
            if (captions.Count == 0) { ShowStatus(L("No speech was recognized"), isError: true); return; }
            EditorDocument.Edit(AppearanceChange, p =>
            {
                p.Captions.Clear();
                p.Captions.AddRange(captions);
                p.Look.Captions.Show = true;
            });
            ShowStatus(LF("Added %d captions", captions.Count));
        }
        catch (OperationCanceledException) { }
        catch (Exception error) { if (!request.IsCancellationRequested) ShowStatus(error.Message, isError: true); }
        finally
        {
            if (ReferenceEquals(captionTask, request)) captionTask = null;
            request.Dispose();
        }
    }

    public async void ExportSubtitles()
    {
        if (Window is null) return;
        var panel = new SaveFileDialog
        {
            FileName = Path.GetFileNameWithoutExtension(EditorDocument.Source.OriginalURL) + ".srt",
            DefaultExt = ".srt", Filter = $"{L("Export Subtitles (.srt)…")}|*.srt",
            InitialDirectory = SaveDirectoryAccess.RecordingDirectoryHint()
        };
        if (panel.ShowDialog(Window) != true) return;
        var text = VideoEditorExporter.CaptionsSrt(EditorDocument.Project);
        try
        {
            await Task.Run(() => AtomicFile.WriteAllText(panel.FileName, text));
            ShowStatus(LF("Saved to %@", Path.GetFileName(panel.FileName)));
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            ShowStatus($"{L("Save failed")}: {error.Message}", isError: true);
        }
    }

    public void Timeline(VideoTimelineView timeline, double sourceTime) => Playback.Seek(sourceTime);

    public void TimelineDidBeginScrub(VideoTimelineView timeline)
    {
        wasPlayingBeforeScrub = Playback.IsPlaying;
        Playback.Pause();
    }

    public void TimelineDidEndScrub(VideoTimelineView timeline)
    {
        if (wasPlayingBeforeScrub) Playback.Play();
    }

    public void Timeline(VideoTimelineView timeline, VideoTimelineView.Lane kind, double time) => AddItem(kind, time);
    public void TimelineDidRequestTextEdit(VideoTimelineView timeline, Guid id) => EditText(id);
    public double TimelineCurrentTime(VideoTimelineView timeline) => Playback.CurrentSourceTime;
}

public sealed class VideoEditorWindow(VideoEditorWindowController editor) : Window
{
    protected override void OnPreviewKeyDown(KeyEventArgs e)
    {
        if (!e.Handled) e.Handled = editor.HandleKeyDown(e);
        base.OnPreviewKeyDown(e);
    }
}


public sealed partial class VideoEditorWindowController
{
    [SelfTestCheck("studio.ui")]
    public static string RenderStudio(string outDir)
    {
        const double width = 1680, height = 1080, duration = 16.43;
        var pixels = new Size(1556, 942);
        var folder = Directory.CreateTempSubdirectory("winshot-studio-fixture-");
        var input = Path.Combine(folder.FullName, "Recording 2026-11-01 at 21-37-52.mp4");
        File.WriteAllBytes(input, [0]);
        using var source = VideoSourceSnapshot.Prepare(input, workspaceRoot: folder.FullName);
        var prepared = new PreparedVideoSource(source.Retain(), pixels, duration, 31_400_000, null, 1);
        var look = new VideoLook();
        look.Frame.Enabled = true;
        look.Frame.Background.GradientID = VideoGradientCatalog.IdForStyleIndex(8);
        look.Camera.FollowsRecording = true;
        var project = new VideoProject(duration, look);
        project.Zooms.Add(new VideoZoomSegment(1, 2.7, 1.5, new Point(.55, .4), isAutomatic: true));
        project.Zooms.Add(new VideoZoomSegment(10.77, 14.28, 1.8, new Point(.4, .5)));
        project.Cuts.Add(new VideoCutSegment(2.87, 3.87));
        project.Speeds.Add(new VideoSpeedSegment(7, 8.5, 2));
        project.Freezes.Add(new VideoFreezeSegment(14.55, .7));
        project.Texts.Add(new VideoTextSegment(5.6, 8.6) { Text = L("Title") });
        project.Censors.Add(new VideoCensorSegment(11.1, 13.3, style: VideoCensorStyle.Blur));
        project.Captions.Add(new VideoCaptionSegment(4, 6, L("Caption")));
        project.Captions.Add(new VideoCaptionSegment(9, 10.9, L("Caption")));

        var recording = new CursorRecording(new CursorTelemetry.Header(pixels, pixels, 30, DateTimeOffset.UnixEpoch, true, true),
        [
            new CursorTelemetry.Event.Start(0), new CursorTelemetry.Event.Move(.1, .4f, .5f),
            new CursorTelemetry.Event.Key(.2, true, 8, 0, "c")
        ]);
        var controller = new VideoEditorWindowController
        {
            EditorDocument = new VideoEditorDocument(prepared, project, recording, input, new CameraPlacementTrack([new(0, .85, .82, .24)]))
        };
        try
        {
            var root = controller.BuildInterface(StudioFixtureGradients);
            var preview = StudioFixtureFrame(pixels, framed: true);
            var thumbnail = StudioFixtureFrame(new Size(246, 144), framed: false);
            controller.Stage.SetFrame(preview);
            controller.TimelineView.SetThumbnails(Enumerable.Range(0, 24).Select(i => (i * duration / 23, thumbnail)));
            controller.TimelineView.SetWaveform(Enumerable.Range(0, 2400)
                .Select(i => .1f + .4f * (float)Math.Pow(Math.Abs(Math.Sin(i * .047) * Math.Sin(i * .313)), 3)).ToArray());
            controller.TimeChanged(1.96);

            void Render(string name)
            {
                root.Measure(new Size(width, height));
                root.Arrange(new Rect(0, 0, width, height));
                root.UpdateLayout();
                var image = new RenderTargetBitmap((int)width, (int)height, 96, 96, PixelFormats.Pbgra32);
                image.Render(root);
                SelfTest.SavePng(image, Path.Combine(outDir, "studio-" + name + ".png"));
            }

            foreach (var pane in Enum.GetValues<VideoInspectorView.Section>())
            {
                controller.Inspector.Show(pane);
                Render(pane.ToString().ToLowerInvariant());
            }

            var items = controller.TimelineView.Items;
            foreach (var item in items.DistinctBy(item => item.Selection.GetType()))
            {
                controller.EditorDocument.Select(item.Selection);
                Render("selected-" + item.Selection.GetType().Name.ToLowerInvariant());
            }
            controller.ToggleCrop();
            controller.Stage.SetFrame(StudioFixtureFrame(pixels, framed: false));
            Render("crop");
            if (controller.Stage.CanvasRectInOverlay.IsEmpty || controller.TimelineView.Items.Count != 9)
                throw new InvalidOperationException("The Studio fixture did not lay out its stage and all timeline items.");
            controller.TopBar.CaptionButtons.SaveOffscreenRenders(controller.NewWindow("", width, height),
                controller.TopBar, root, new Size(width, height), outDir, "studio");
            return "Rendered six inspector panes, seven selected-item panels, crop mode and both title-bar states.";
        }
        finally
        {
            controller.TearDown();
            source.Dispose();
            File.Delete(input);
            if (!folder.EnumerateFileSystemInfos().Any()) folder.Delete();
        }
    }

    private static IReadOnlyList<BeautifyStyle> StudioFixtureGradients()
    {
        if (BeautifyRenderer.Styles.Count > 0) return BeautifyRenderer.Styles;
        (uint From, uint To)[] colors =
        [
            (0x891af2, 0xff8099), (0xff1973, 0xffdc4a), (0x132275, 0x43e6ff), (0xffcbaf, 0xd67cfa),
            (0x05ec7d, 0xff9823), (0xffae51, 0x4234aa), (0xed43a6, 0x19dcef), (0xeaecf8, 0x76a3e8),
            (0xffa029, 0x10dce5), (0x263bc5, 0xda66aa), (0xffa510, 0x91177e), (0x18ecbb, 0x2568ee),
            (0x924711, 0xffc947), (0x00ebb6, 0x062341), (0xfbda2b, 0x14ded3), (0x63215b, 0xffbd91),
            (0xfeb057, 0x10548d), (0xffcc6d, 0xe8537e), (0xff9851, 0xed488d), (0xffe1ba, 0xefaaa9),
            (0xe27220, 0xffe43b), (0x26b9db, 0x5b44c6), (0xc3f0fb, 0x80c7ef), (0x214292, 0x4e9af3),
            (0xff669c, 0x7b50ee), (0xf54f7c, 0xff9d9e), (0xb598d9, 0xf3daf8), (0xfe7f57, 0x49c8fa),
            (0x028164, 0x55d08b), (0x0bb99d, 0xb856d4), (0x9de644, 0x1d9a91), (0x89e4f1, 0xfb779b),
            (0xff9650, 0x7f7df8), (0x41206a, 0xfaaa74), (0x59e3e1, 0xff9bdb), (0x141737, 0x3e387f),
            (0x091831, 0x237f91), (0x0a0a0b, 0x292929), (0xffffff, 0xe5e6e9), (0xfff8e7, 0xecdfc8),
            (0x545e72, 0xaab6c5), (0x292b36, 0x6a6a7a), (0x08d9a7, 0x03845b), (0xfe5060, 0x971c3f),
            (0x315dce, 0x172958), (0xf6e6b9, 0xc4ad78), (0xffffff, 0xeaeaea), (0x2a2a2b, 0x0a0a0a)
        ];
        return colors.Select(pair => new BeautifyStyle([(StudioFixtureColor(pair.From), 0), (StudioFixtureColor(pair.To), 1)], 35)).ToArray();
    }

    private static Color StudioFixtureColor(uint hex) => Color.FromRgb((byte)(hex >> 16), (byte)(hex >> 8), (byte)hex);

    private static BitmapSource StudioFixtureFrame(Size size, bool framed) =>
        BitmapUtil.Render(size, 1, drawing =>
        {
            var scale = size.Width / 1556;
            drawing.PushTransform(new ScaleTransform(scale, scale));
            var bounds = new Rect(0, 0, 1556, size.Height / scale);
            if (framed)
            {
                var gradient = new LinearGradientBrush
                {
                    StartPoint = new Point(.07, .08), EndPoint = new Point(.93, .84),
                    GradientStops = new GradientStopCollection
                    {
                        new(StudioFixtureColor(0xff9d23), 0), new(StudioFixtureColor(0xecd44a), .31),
                        new(StudioFixtureColor(0x26d8e4), .59), new(StudioFixtureColor(0x7967d9), 1)
                    }
                };
                drawing.DrawRectangle(gradient, null, bounds);
                bounds = VideoEditorStyle.Inset(bounds, 66, 66);
                for (int i = 20; i >= 0; i -= 2)
                    drawing.DrawRoundedRectangle(Colors.Black.WithAlpha(.023).ToBrush(), null,
                        VideoEditorStyle.Inset(bounds, -i, -i), 15 + i, 15 + i);
            }
            drawing.DrawRoundedRectangle(StudioFixtureColor(0x060810).ToBrush(), null, bounds, 12, 12);
            var x = bounds.X + bounds.Width * .10;
            var y = bounds.Y + bounds.Height * .16;
            drawing.DrawRoundedRectangle(StudioFixtureColor(0x111a35).ToBrush(), null,
                new Rect(x, y, bounds.Width * .8, bounds.Height * .68), 25, 25);
            var inset = 72;
            var center = new Rect(x + inset, y + inset, bounds.Width * .8 - inset * 2, bounds.Height * .68 - inset * 2);
            var card = new LinearGradientBrush(StudioFixtureColor(0x283775), StudioFixtureColor(0x121d3d), 20);
            drawing.DrawRoundedRectangle(card, null, center, 16, 16);
            for (int i = 0; i < 6; i++)
            {
                double barWidth = center.Width * (.42 + .35 * Math.Sin(i * .8 + 1));
                drawing.DrawRoundedRectangle(Colors.White.WithAlpha(i == 0 ? .83 : .12).ToBrush(), null,
                    new Rect(center.X + 48, center.Y + 40 + i * 36, barWidth, i == 0 ? 22 : 12), 6, 6);
            }
            drawing.Pop();
        });
}
