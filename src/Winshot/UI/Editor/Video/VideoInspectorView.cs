using Microsoft.Win32;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using static Winshot.VideoEditChange;

namespace Winshot;

public sealed class VideoInspectorView : Grid
{
    public enum Section { Background, Cursor, Zoom, Keystrokes, Camera, Captions }

    public const double RailWidth = 56, PanelWidth = 304;
    private readonly VideoEditorDocument document;
    private readonly Guid observer;
    private readonly TextBlock title = VideoEditorStyle.Label("", 15, 600);
    private readonly ScrollViewer scroll;
    private readonly StackPanel content = new();
    private readonly List<Action> refreshers = [];
    private readonly Dictionary<Section, VideoIconButton> rail = [];
    private readonly Dictionary<string, BitmapSource> wallpaperThumbnails = new(StringComparer.OrdinalIgnoreCase);
    private readonly Func<IReadOnlyList<BeautifyStyle>> gradientStyles;
    private Section section;
    private (VideoSelection? Selection, VideoBackgroundKind Background, bool Zoom, bool Automatic, bool Captions) structure;
    private bool refreshing;
    private bool tornDown;

    public VideoEditorWindowController? Controller { get; set; }

    private VideoProject Project => document.Project;
    private VideoLook Look => Project.Look;
    private static readonly VideoBackgroundKind[] BackgroundKinds =
        [VideoBackgroundKind.Gradient, VideoBackgroundKind.Wallpaper, VideoBackgroundKind.Color, VideoBackgroundKind.Image];
    private static readonly VideoCensorStyle[] CensorStyles = [VideoCensorStyle.Blur, VideoCensorStyle.Pixelate, VideoCensorStyle.Solid];
    private static readonly string[] SectionIcons =
        ["photo.on.rectangle.angled", "cursorarrow.rays", "plus.magnifyingglass", "keyboard", "person.crop.square", "captions.bubble"];

    public VideoInspectorView(VideoEditorDocument document) : this(document, () => BeautifyRenderer.Styles) { }

    internal VideoInspectorView(VideoEditorDocument document, Func<IReadOnlyList<BeautifyStyle>> gradientStyles)
    {
        this.document = document;
        this.gradientStyles = gradientStyles;
        Width = RailWidth + PanelWidth;
        Background = VideoEditorStyle.Panel.ToBrush();
        ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(RailWidth) });
        ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1) });
        ColumnDefinitions.Add(new ColumnDefinition());
        var railStack = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 14, 0, 14) };
        foreach (var pane in Enum.GetValues<Section>())
        {
            var button = new VideoIconButton(SectionIcons[(int)pane], 16, SectionTitle(pane), () => Show(pane))
            {
                Width = 38, Height = 38, CornerRadius = 9, Margin = new Thickness(0, 0, 0, 6)
            };
            rail[pane] = button;
            railStack.Children.Add(button);
        }
        Children.Add(railStack);
        var separator = new Border { Background = VideoEditorStyle.Separator.ToBrush() };
        SetColumn(separator, 1);
        Children.Add(separator);

        var panel = new DockPanel();
        title.Margin = new Thickness(16, 16, 16, 10);
        DockPanel.SetDock(title, Dock.Top);
        panel.Children.Add(title);
        content.Margin = new Thickness(16, 4, 16, 24);
        scroll = new ScrollViewer
        {
            VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            Content = content
        };
        panel.Children.Add(scroll);
        SetColumn(panel, 2);
        Children.Add(panel);

        observer = document.Observe(change =>
        {
            if (refreshing) return;
            var next = GetStructure();
            if (next != structure || change == All) Rebuild(resetScroll: next.Selection != structure.Selection);
            else RefreshRows();
        });
        Rebuild();
    }

    public void TearDown()
    {
        tornDown = true;
        document.RemoveObserver(observer);
    }

    private static string SectionTitle(Section section) => section switch
    {
        Section.Background => L("Background"), Section.Cursor => L("Pointer"), Section.Zoom => L("Zoom"),
        Section.Keystrokes => L("Keystrokes"), Section.Camera => L("Camera"), _ => L("Captions")
    };

    public void Show(Section pane)
    {
        section = pane;
        if (document.Selection is not null) document.Select(null);
        else Rebuild();
    }

    private (VideoSelection? Selection, VideoBackgroundKind Background, bool Zoom, bool Automatic, bool Captions) GetStructure() =>
        (document.Selection,
            section == Section.Background ? Look.Frame.Background.Kind : default,
            section == Section.Zoom && Project.Zooms.Count > 0,
            section == Section.Zoom && Project.Zooms.Exists(z => z.IsAutomatic),
            section == Section.Captions && Project.Captions.Count > 0);

    private void Rebuild(bool resetScroll = true)
    {
        structure = GetStructure();
        refreshers.Clear();
        content.Children.Clear();
        foreach (var (pane, button) in rail) button.IsActive = document.Selection is null && pane == section;
        if (document.Selection is { } selected) BuildSelectionPanel(selected);
        else
        {
            title.Text = SectionTitle(section);
            switch (section)
            {
                case Section.Background: BuildBackgroundPanel(); break;
                case Section.Cursor: BuildCursorPanel(); break;
                case Section.Zoom: BuildZoomPanel(); break;
                case Section.Keystrokes: BuildKeystrokePanel(); break;
                case Section.Camera: BuildCameraPanel(); break;
                case Section.Captions: BuildCaptionsPanel(); break;
            }
        }
        if (resetScroll) scroll.ScrollToTop();
    }

    private void RefreshRows()
    {
        refreshing = true;
        try { foreach (var refresh in refreshers) refresh(); }
        finally { refreshing = false; }
    }

    private void Add(params FrameworkElement[] rows)
    {
        foreach (var row in rows)
        {
            if (content.Children.Count != 0) row.Margin = new Thickness(0, 14, 0, 0);
            content.Children.Add(row);
        }
    }

    private InspectorSliderRow Slider(string title, double min, double max, Func<double> get, Func<double, string> format,
        Action<VideoProject, double> set, VideoEditChange change = Render)
    {
        var row = new InspectorSliderRow(title, min, max, get(), format, document.BeginGesture, value =>
        {
            document.Edit(change, p => set(p, value));
            if (Mouse.LeftButton != MouseButtonState.Pressed) document.RememberLook();
        }, () => { document.EndGesture(); document.RememberLook(); });
        refreshers.Add(() => row.SetValue(get()));
        return row;
    }

    private InspectorSwitchRow Toggle(string title, Func<bool> get, Action<VideoProject, bool> set, string? subtitle = null)
    {
        var row = new InspectorSwitchRow(title, subtitle, get(), value =>
        {
            document.Edit(Render, p => set(p, value));
            document.RememberLook();
        });
        refreshers.Add(() => row.Toggle.IsChecked = get());
        return row;
    }

    private InspectorSegmentRow Segments(string? title, string[] labels, Func<int> get, Action<VideoProject, int> set,
        VideoEditChange change = Render, string[]? symbols = null)
    {
        var row = new InspectorSegmentRow(title, labels, get(), index =>
        {
            document.Edit(change, p => set(p, index));
            document.RememberLook();
        }, symbols);
        refreshers.Add(() => row.SetSelected(get()));
        return row;
    }

    private static Border Note(string text, string symbol = "info.circle")
    {
        var label = VideoEditorStyle.Label(text, 11.5, color: VideoEditorStyle.TextSecondary);
        label.TextWrapping = TextWrapping.Wrap;
        var icon = VideoEditorStyle.Icon(symbol, 13, VideoEditorStyle.TextSecondary);
        icon.VerticalAlignment = VerticalAlignment.Top;
        icon.Margin = new Thickness(0, 1, 8, 0);
        var panel = new DockPanel();
        panel.Children.Add(icon);
        panel.Children.Add(label);
        return new Border
        {
            Background = Colors.White.WithAlpha(.045).ToBrush(), CornerRadius = new CornerRadius(10),
            Padding = new Thickness(12, 11, 12, 11), Child = panel
        };
    }

    private static VideoPillButton Button(string title, string? symbol, Action action, bool primary = false)
    {
        var button = new VideoPillButton(title, symbol, action) { Height = 30 };
        if (primary) button.Primary();
        return button;
    }

    private DockPanel ColorRow(string title, Func<Color> get, Action<Color> set)
    {
        var row = new DockPanel();
        var swatch = new ColorSwatchButton(get(), set);
        DockPanel.SetDock(swatch, Dock.Right);
        row.Children.Add(swatch);
        row.Children.Add(VideoEditorStyle.Label(title));
        refreshers.Add(() => swatch.SetColor(get()));
        return row;
    }

    private VideoPositionGrid PositionGrid(Func<VideoOverlayPosition> get, Action<VideoProject, VideoOverlayPosition> set)
    {
        var grid = new VideoPositionGrid(get(), position =>
        {
            document.Edit(Render, p => set(p, position));
            document.RememberLook();
        });
        refreshers.Add(() => grid.Selected = get());
        return grid;
    }

    private static string Percent(double value) => $"{Math.Round(value * 100, MidpointRounding.AwayFromZero):F0}%";
    private static string PercentOrOff(double value) => value < .01 ? L("Off") : Percent(value);
    private static string Points(double value) => $"{value:F0} pt";
    private static string Multiplier(double value) => $"{value:F1}×";
    private static string Seconds(double value) => $"{value:F1}s";
    private static string FineSeconds(double value) => $"{value:F2}s";

    private void BuildBackgroundPanel()
    {
        Add(Toggle(L("Frame the recording"), () => Look.Frame.Enabled, (p, on) => p.Look.Frame.Enabled = on,
                L("Background, padding, rounded corners and shadow")),
            new InspectorSectionHeader(L("Background")),
            Segments(null, [L("Gradient"), L("Wallpaper"), L("Color"), L("Image")],
                () => Array.IndexOf(BackgroundKinds, Look.Frame.Background.Kind), (p, index) =>
                {
                    var kind = BackgroundKinds[index];
                    p.Look.Frame.Background.Kind = kind;
                    p.Look.Frame.Enabled = true;
                    if (kind == VideoBackgroundKind.Wallpaper && !Path.IsPathFullyQualified(p.Look.Frame.Background.ImageName ?? ""))
                        p.Look.Frame.Background.ImageName = VideoWallpapers.All.FirstOrDefault();
                }));
        switch (Look.Frame.Background.Kind)
        {
            case VideoBackgroundKind.Gradient: Add(GradientGrid()); break;
            case VideoBackgroundKind.Wallpaper: Add(WallpaperGrid()); break;
            case VideoBackgroundKind.Color: Add(ColorGrid()); break;
            case VideoBackgroundKind.Image: Add(Button(L("Choose Image…"), "photo", ChooseBackgroundImage)); break;
        }
        Add(Slider(L("Background blur"), 0, 1, () => Look.Frame.Background.Blur, Percent, (p, v) => p.Look.Frame.Background.Blur = v),
            new InspectorSectionHeader(L("Frame")),
            new InspectorCard(
                Slider(L("Padding"), 0, .35, () => Look.Frame.Padding, Percent, (p, v) => { p.Look.Frame.Padding = v; p.Look.Frame.Enabled = true; }),
                Slider(L("Corner radius"), 0, 64, () => Look.Frame.CornerRadius, Points, (p, v) => { p.Look.Frame.CornerRadius = v; p.Look.Frame.Enabled = true; }),
                Slider(L("Shadow"), 0, 1, () => Look.Frame.Shadow, Percent, (p, v) => { p.Look.Frame.Shadow = v; p.Look.Frame.Enabled = true; }),
                Toggle(L("Edge highlight"), () => Look.Frame.Border, (p, on) => p.Look.Frame.Border = on)));
    }

    private VideoSwatchGrid GradientGrid()
    {
        var styles = gradientStyles();
        var tiles = styles.Select((style, index) =>
        {
            var image = style.Preview(36);
            return new VideoSwatchGrid.Tile(VideoGradientCatalog.IdForStyleIndex(index), (drawing, rect) =>
            {
                drawing.PushClip(new RectangleGeometry(rect, 8, 8));
                drawing.DrawImage(image, rect);
                drawing.Pop();
            });
        }).ToArray();
        int Selected() => Array.FindIndex(tiles, tile => tile.Id == Look.Frame.Background.GradientID);
        var grid = new VideoSwatchGrid(tiles, Selected(), index =>
        {
            document.Edit(Render, p =>
            {
                p.Look.Frame.Background.GradientID = tiles[index].Id;
                p.Look.Frame.Enabled = true;
            });
            document.RememberLook();
        });
        refreshers.Add(() => grid.SelectedIndex = Selected());
        return grid;
    }

    private FrameworkElement WallpaperGrid()
    {
        var wallpapers = VideoWallpapers.All;
        if (wallpapers.Count == 0) return Note(L("No system wallpapers were found. Choose an image instead."));
        var tiles = wallpapers.Select(path => new VideoSwatchGrid.Tile(path, (drawing, rect) =>
        {
            drawing.DrawRoundedRectangle(ColorExtensions.RGBA(.2, .2, .2).ToBrush(), null, rect, 8, 8);
            if (!wallpaperThumbnails.TryGetValue(path, out var image)) return;
            var scale = Math.Max(rect.Width / image.PixelWidth, rect.Height / image.PixelHeight);
            var w = image.PixelWidth * scale;
            var h = image.PixelHeight * scale;
            drawing.PushClip(new RectangleGeometry(rect, 8, 8));
            drawing.DrawImage(image, new Rect(rect.X + (rect.Width - w) / 2, rect.Y + (rect.Height - h) / 2, w, h));
            drawing.Pop();
        })).ToArray();
        int Selected() => Array.FindIndex(tiles, t => string.Equals(t.Id, Look.Frame.Background.ImageName, StringComparison.OrdinalIgnoreCase));
        var grid = new VideoSwatchGrid(tiles, Selected(), index =>
        {
            document.Edit(Render, p => { p.Look.Frame.Background.ImageName = wallpapers[index]; p.Look.Frame.Enabled = true; });
            document.RememberLook();
        });
        refreshers.Add(() => grid.SelectedIndex = Selected());
        foreach (var path in wallpapers.Where(path => !wallpaperThumbnails.ContainsKey(path))) _ = LoadWallpaper(path, grid);
        return grid;
    }

    private async Task LoadWallpaper(string path, VideoSwatchGrid grid)
    {
        var image = await Task.Run(() => VideoWallpapers.Thumbnail(path));
        if (tornDown || image is null) return;
        wallpaperThumbnails[path] = image;
        grid.InvalidateVisual();
    }

    private FrameworkElement ColorGrid()
    {
        VideoRGBA[] presets =
        [
            new(.07, .07, .08), new(.95, .95, .96), new(.11, .14, .24), new(.20, .13, .36),
            new(.93, .36, .33), new(.98, .62, .23), new(.98, .84, .35), new(.30, .75, .45),
            new(.20, .62, .95), new(.52, .42, .96), new(.93, .44, .70), new(.55, .58, .62)
        ];
        var tiles = presets.Select(preset =>
        {
            var brush = VideoEditorStyle.ColorOf(preset).ToBrush();
            return new VideoSwatchGrid.Tile(preset.ToString(), (drawing, rect) => drawing.DrawRoundedRectangle(brush, null, rect, 8, 8));
        }).ToArray();
        int Selected() => Array.IndexOf(presets, Look.Frame.Background.Color);
        void SetColor(VideoRGBA color)
        {
            document.Edit(Render, p => { p.Look.Frame.Background.Color = color; p.Look.Frame.Enabled = true; });
            document.RememberLook();
        }
        var grid = new VideoSwatchGrid(tiles, Selected(), index => SetColor(presets[index]));
        refreshers.Add(() => grid.SelectedIndex = Selected());
        var custom = new ColorSwatchButton(VideoEditorStyle.ColorOf(Look.Frame.Background.Color),
            color => SetColor(VideoEditorStyle.Rgba(color.WithAlpha(1))));
        refreshers.Add(() => custom.SetColor(VideoEditorStyle.ColorOf(Look.Frame.Background.Color)));
        return VideoEditorStyle.Stack(Orientation.Vertical, 10, grid,
            VideoEditorStyle.Stack(Orientation.Horizontal, 8, VideoEditorStyle.Label(L("Custom color")), custom));
    }

    private async void ChooseBackgroundImage()
    {
        var window = System.Windows.Window.GetWindow(this);
        var dialog = new OpenFileDialog { Filter = $"{L("Image")}|*.png;*.jpg;*.jpeg;*.webp;*.heic;*.bmp;*.tif;*.tiff;*.gif|{L("All Files")}|*.*" };
        if (dialog.ShowDialog(window) != true) return;
        var name = await document.ImportBackgroundImage(dialog.FileName);
        if (tornDown) return;
        if (name is null) { Controller?.ShowStatus(L("Save failed"), isError: true); return; }
        document.Edit(Render, p =>
        {
            p.Look.Frame.Background.Kind = VideoBackgroundKind.Image;
            p.Look.Frame.Background.ImageName = name;
            p.Look.Frame.Enabled = true;
        });
    }

    private void BuildCursorPanel()
    {
        if (!document.CursorIsEditable)
        {
            Add(Note(document.HasPointerData
                ? L("This recording already shows the pointer in its pixels, so it can't be restyled. Zooms can still follow it.")
                : L("This video has no recorded pointer data. Recordings made with macshot that open in the editor let you restyle, smooth and resize the pointer after recording.")));
            return;
        }
        Add(Toggle(L("Show pointer"), () => Look.Cursor.Show, (p, v) => p.Look.Cursor.Show = v),
            Segments(L("Style"), [L("macOS").Replace("macOS", "Windows", StringComparison.Ordinal), L("Dot"), L("Ring")], () => (int)Look.Cursor.Appearance,
                (p, i) => p.Look.Cursor.Appearance = (VideoCursorAppearance)i),
            new InspectorCard(
                Slider(L("Size"), .5, 4, () => Look.Cursor.Size, Multiplier, (p, v) => p.Look.Cursor.Size = v),
                Slider(L("Smoothing"), 0, 1, () => Look.Cursor.Smoothing, PercentOrOff, (p, v) => p.Look.Cursor.Smoothing = v),
                Slider(L("Motion blur"), 0, 1, () => Look.Cursor.MotionBlur, PercentOrOff, (p, v) => p.Look.Cursor.MotionBlur = v),
                Slider(L("Sway"), 0, 1, () => Look.Cursor.Sway, PercentOrOff, (p, v) => p.Look.Cursor.Sway = v)),
            new InspectorSectionHeader(L("Clicks")),
            new InspectorCard(
                Segments(null, [L("None"), L("Ripple"), L("Spotlight"), L("Ring")], () => (int)Look.Cursor.ClickEffect,
                    (p, i) => p.Look.Cursor.ClickEffect = (VideoClickEffect)i),
                ColorRow(L("Click color"), () => VideoEditorStyle.ColorOf(Look.Cursor.ClickColor), color =>
                {
                    document.Edit(Render, p => p.Look.Cursor.ClickColor = VideoEditorStyle.Rgba(color));
                    document.RememberLook();
                }),
                Toggle(L("Press animation"), () => Look.Cursor.PressBounce, (p, v) => p.Look.Cursor.PressBounce = v)),
            new InspectorSectionHeader(L("Visibility")),
            new InspectorCard(
                Toggle(L("Hide when idle"), () => Look.Cursor.HideWhenIdle, (p, v) => p.Look.Cursor.HideWhenIdle = v),
                Slider(L("Idle delay"), .5, 10, () => Look.Cursor.IdleDelay, Seconds, (p, v) => p.Look.Cursor.IdleDelay = v),
                Toggle(L("Hide while typing"), () => Look.Cursor.HideWhileTyping, (p, v) => p.Look.Cursor.HideWhileTyping = v),
                Toggle(L("Return to start at the end"), () => Look.Cursor.LoopToStart, (p, v) => p.Look.Cursor.LoopToStart = v,
                    L("Makes looping GIFs seamless"))));
    }

    internal static double TransitionDuration(VideoZoomTransition value) => value switch
    {
        VideoZoomTransition.Gentle => 1.2, VideoZoomTransition.Snappy => .5, _ => .85
    };

    private void BuildZoomPanel()
    {
        var auto = Button(L("Auto Zoom"), "wand.and.stars", () => Controller?.AutoZoom(), primary: true);
        auto.IsEnabled = document.HasPointerData;
        Add(auto, Note(document.HasPointerData
            ? L("Creates zooms that follow the pointer wherever you click or type. Adjust or delete them on the timeline.")
            : L("Auto Zoom needs pointer data, which macshot records with every new recording. You can still add zooms by double-clicking the zoom lane."), "sparkles"));
        if (Project.Zooms.Exists(z => z.IsAutomatic))
            Add(Button(L("Remove Automatic Zooms"), "trash", () => document.Edit(Render | VideoEditChange.Segments, p => p.Zooms.RemoveAll(z => z.IsAutomatic))));
        Add(new InspectorSectionHeader(L("Motion")),
            new InspectorCard(
                Slider(L("Default zoom"), 1.2, 4, () => Look.Zoom.DefaultLevel, Multiplier, (p, v) => p.Look.Zoom.DefaultLevel = v),
                Segments(L("Transition"), [L("Gentle"), L("Smooth"), L("Snappy")], () => (int)Look.Zoom.Transition, (p, index) =>
                {
                    p.Look.Zoom.Transition = (VideoZoomTransition)index;
                    var duration = TransitionDuration(p.Look.Zoom.Transition);
                    foreach (var zoom in p.Zooms) (zoom.FadeIn, zoom.FadeOut) = (duration, duration * .85);
                }, Render | VideoEditChange.Segments),
                Toggle(L("Connect nearby zooms"), () => Look.Zoom.ConnectZooms, (p, v) => p.Look.Zoom.ConnectZooms = v,
                    L("Pan between zooms instead of zooming out")),
                Slider(L("Motion blur"), 0, 1, () => Look.Zoom.MotionBlur, PercentOrOff, (p, v) => p.Look.Zoom.MotionBlur = v),
                Slider(L("Follow tightness"), 0, 1, () => 1 - (Look.Zoom.FollowDeadZone - .1) / .8, Percent,
                    (p, v) => p.Look.Zoom.FollowDeadZone = .1 + (1 - v) * .8)));
        if (Project.Zooms.Count > 0)
            Add(Button(L("Apply Default Zoom to All"), "square.stack.3d.up", () => document.Edit(Render | VideoEditChange.Segments, p =>
            {
                foreach (var zoom in p.Zooms) zoom.ZoomLevel = p.Look.Zoom.DefaultLevel;
            })));
    }

    private void BuildKeystrokePanel()
    {
        if (!document.HasKeystrokes || !document.OverlaysAreEditable)
        {
            Add(Note(document.HasKeystrokes ? L("Keystrokes in this recording are part of the video pixels.")
                : L("Turn on Show Keystrokes before recording. macshot then records them separately so you can style them here.")));
            return;
        }
        Add(Toggle(L("Show keystrokes"), () => Look.Keystrokes.Show, (p, v) => p.Look.Keystrokes.Show = v),
            Toggle(L("Shortcuts only"), () => Look.Keystrokes.ShortcutsOnly, (p, v) => p.Look.Keystrokes.ShortcutsOnly = v,
                L("Hide ordinary typing, show key combinations")),
            new InspectorCard(
                Slider(L("Size"), .5, 2.5, () => Look.Keystrokes.Size, Multiplier, (p, v) => p.Look.Keystrokes.Size = v),
                Toggle(L("Light appearance"), () => Look.Keystrokes.LightAppearance, (p, v) => p.Look.Keystrokes.LightAppearance = v)),
            new InspectorSectionHeader(L("Position")), PositionGrid(() => Look.Keystrokes.Position, (p, v) => p.Look.Keystrokes.Position = v));
    }

    private void BuildCameraPanel()
    {
        if (document.CameraUrl is null)
        {
            Add(Note(L("Turn on the camera before recording. macshot records it separately so you can move, resize, restyle or hide it here, and shrink it during zooms.")));
            return;
        }
        Add(Toggle(L("Show camera"), () => Look.Camera.Show, (p, v) => p.Look.Camera.Show = v),
            Segments(L("Shape"), [L("Circle"), L("Square"), L("Wide"), L("Tall")], () => (int)Look.Camera.Shape,
                (p, i) => p.Look.Camera.Shape = (VideoCameraShape)i),
            new InspectorCard(
                Slider(L("Size"), .08, .6, () => Look.Camera.Size, Percent, (p, v) => { p.Look.Camera.Size = v; p.Look.Camera.FollowsRecording = false; }),
                Toggle(L("Mirror"), () => Look.Camera.Mirror, (p, v) => p.Look.Camera.Mirror = v),
                Toggle(L("Shrink during zooms"), () => Look.Camera.ShrinkOnZoom, (p, v) => p.Look.Camera.ShrinkOnZoom = v),
                Toggle(L("Shadow"), () => Look.Camera.Shadow, (p, v) => p.Look.Camera.Shadow = v)),
            new InspectorSectionHeader(L("Position")));
        if (document.CameraPlacement is not null)
            Add(Toggle(L("Original"), () => Look.Camera.FollowsRecording, (p, v) => p.Look.Camera.FollowsRecording = v));
        Add(PositionGrid(() => Look.Camera.Position, (p, v) => { p.Look.Camera.Position = v; p.Look.Camera.FollowsRecording = false; }));
    }

    private void BuildCaptionsPanel()
    {
        if (document.AudioTrackCount == 0) { Add(Note(L("This recording has no audio to transcribe."))); return; }
        bool empty = Project.Captions.Count == 0;
        Add(Button(empty ? L("Generate Captions") : L("Regenerate Captions"), "waveform", () => Controller?.GenerateCaptions(), empty),
            Note(L("Captions are transcribed on this Mac. Nothing is uploaded.").Replace("this Mac", "this PC", StringComparison.Ordinal), "lock.shield"));
        if (empty) return;
        Add(Toggle(L("Show captions"), () => Look.Captions.Show, (p, v) => p.Look.Captions.Show = v),
            new InspectorCard(
                Slider(L("Size"), 16, 120, () => Look.Captions.FontSize, Points, (p, v) => p.Look.Captions.FontSize = v),
                Toggle(L("Background"), () => Look.Captions.Background, (p, v) => p.Look.Captions.Background = v)),
            new InspectorSectionHeader(L("Position")), PositionGrid(() => Look.Captions.Position, (p, v) => p.Look.Captions.Position = v),
            Button(L("Export Subtitles (.srt)…"), "doc.text", () => Controller?.ExportSubtitles()),
            Button(L("Remove Captions"), "trash", () => document.Edit(Render | VideoEditChange.Segments, p => p.Captions.Clear())));
    }

    private void BuildSelectionPanel(VideoSelection selection)
    {
        Guid id = selection.Id;
        switch (selection)
        {
            case VideoSelection.Zoom:
                title.Text = L("Zoom");
                VideoZoomSegment Zoom(VideoProject project) => project.Zooms.First(z => z.Id == id);
                Add(Slider(L("Zoom level"), VideoZoomSegment.MinZoom, VideoZoomSegment.MaxZoom, () => Zoom(Project).ZoomLevel,
                    Multiplier, (p, v) => Zoom(p).ZoomLevel = v, Render | VideoEditChange.Segments));
                var focus = Segments(L("Focus"), [L("Fixed point"), L("Follow pointer")], () => Zoom(Project).FollowsCursor ? 1 : 0,
                    (p, i) => { Zoom(p).FollowsCursor = i == 1; Zoom(p).IsAutomatic = false; }, Render | VideoEditChange.Segments);
                focus.SetEnabled(1, document.HasPointerData);
                Add(focus, new InspectorCard(
                        Slider(L("Zoom in"), .1, 2.5, () => Zoom(Project).FadeIn, FineSeconds, (p, v) => Zoom(p).FadeIn = v),
                        Slider(L("Zoom out"), .1, 2.5, () => Zoom(Project).FadeOut, FineSeconds, (p, v) => Zoom(p).FadeOut = v)),
                    Note(L("Drag the frame on the preview to choose where the zoom looks.")));
                break;
            case VideoSelection.Censor:
                title.Text = L("Blur");
                VideoCensorSegment Censor(VideoProject project) => project.Censors.First(c => c.Id == id);
                Add(Segments(L("Style"), [L("Blur"), L("Pixelate"), L("Solid")], () => Array.IndexOf(CensorStyles, Censor(Project).Style),
                        (p, i) => Censor(p).Style = CensorStyles[i], Render | VideoEditChange.Segments),
                    Note(L("Use Solid to hide sensitive information: blur and pixelation can sometimes be reversed.")));
                break;
            case VideoSelection.Text:
                title.Text = L("Text");
                BuildTextPanel(id);
                break;
            case VideoSelection.Cut:
                title.Text = L("Cut");
                var cut = Project.Cuts.First(c => c.Id == id);
                var container = Note(CutMessage(cut.EndTime - cut.StartTime), "scissors");
                refreshers.Add(() =>
                {
                    var current = Project.Cuts.First(c => c.Id == id);
                    ((TextBlock)((DockPanel)container.Child).Children[1]).Text = CutMessage(current.EndTime - current.StartTime);
                });
                Add(container);
                break;
            case VideoSelection.Speed:
                title.Text = L("Speed");
                VideoSpeedSegment Speed(VideoProject project) => project.Speeds.First(s => s.Id == id);
                Add(Slider(L("Speed"), VideoSpeedSegment.MinFactor, VideoSpeedSegment.MaxFactor, () => Speed(Project).SpeedFactor,
                    VideoTimelineView.SpeedLabel, (p, v) =>
                    {
                        double[] candidates = [.25, .5, .75, 1.5, 2, 3, 4, 5, 8, 10];
                        var nearest = candidates.MinBy(candidate => Math.Abs(candidate - v));
                        Speed(p).SpeedFactor = Math.Abs(nearest - v) < .08 ? nearest : Math.Round(v * 20) / 20;
                    }, Render | VideoEditChange.Segments | Timing));
                break;
            case VideoSelection.Freeze:
                title.Text = L("Freeze Frame");
                VideoFreezeSegment Freeze(VideoProject project) => project.Freezes.First(f => f.Id == id);
                Add(Slider(L("Duration"), VideoFreezeSegment.MinHoldDuration, 10, () => Freeze(Project).HoldDuration, Seconds,
                    (p, v) => Freeze(p).HoldDuration = VideoFreezeSegment.ClampDuration(Math.Round(v * 10) / 10),
                    Render | VideoEditChange.Segments | Timing));
                break;
            case VideoSelection.Caption:
                title.Text = L("Caption");
                BuildCaptionPanel(id);
                break;
        }
        var delete = Button(L("Delete"), "trash", document.DeleteSelection);
        delete.TextColor = ColorExtensions.RGBA(1, .45, .45);
        Add(delete);
    }

    private static string CutMessage(double length) =>
        LF("Removes %.1f seconds from the video. Drag its edges on the timeline to adjust.", length);

    private void BuildCaptionPanel(Guid id)
    {
        var input = MacControls.TextField(Project.Captions.First(c => c.Id == id).Text);
        VideoEditorStyle.UseDarkControlPalette(input);
        input.Height = 64;
        input.AcceptsReturn = true;
        input.TextWrapping = TextWrapping.Wrap;
        void Commit()
        {
            var index = Project.Captions.FindIndex(c => c.Id == id);
            if (index < 0 || Project.Captions[index].Text == input.Text) return;
            document.Edit(Render | VideoEditChange.Segments, p =>
            {
                var caption = p.Captions[index];
                caption.Text = input.Text;
                p.Captions[index] = caption;
            });
        }
        input.LostKeyboardFocus += (_, _) => Commit();
        input.PreviewKeyDown += (_, args) =>
        {
            if (args.Key != Key.Enter || Keyboard.Modifiers.HasFlag(ModifierKeys.Shift)) return;
            Commit();
            args.Handled = true;
        };
        refreshers.Add(() =>
        {
            if (!input.IsKeyboardFocusWithin) input.Text = Project.Captions.First(c => c.Id == id).Text;
        });
        Add(input);
    }

    private void BuildTextPanel(Guid id)
    {
        VideoTextSegment Text(VideoProject project) => project.Texts.First(t => t.Id == id);
        var fonts = new[] { "System" }.Concat(Fonts.SystemFontFamilies.Select(font => font.Source)
            .Distinct(StringComparer.CurrentCultureIgnoreCase).Order(StringComparer.CurrentCultureIgnoreCase)).ToArray();
        int FontIndex() => Math.Max(0, Array.IndexOf(fonts, Text(Project).FontFamily));
        var fontBox = VideoEditorStyle.PopUpButton(fonts.Select((font, index) => index == 0 ? L("System") : font).ToArray(), FontIndex());
        fontBox.SelectionChanged += (_, _) =>
        {
            if (refreshing || fontBox.SelectedIndex < 0) return;
            document.Edit(Render, p => { Text(p).FontFamily = fonts[fontBox.SelectedIndex]; Text(p).RememberStyle(); });
        };
        refreshers.Add(() => fontBox.SelectedIndex = FontIndex());
        FrameworkElement TextColorRow(string label, Func<VideoTextSegment, VideoRGBA> get,
            Action<VideoTextSegment, VideoRGBA> set) =>
            ColorRow(label, () => VideoEditorStyle.ColorOf(get(Text(Project))), color => document.Edit(Render, p =>
            {
                var item = Text(p);
                set(item, VideoEditorStyle.Rgba(color));
                item.RememberStyle();
            }));
        Add(Note(L("Double-click the text on the preview to edit it."), "character.cursor.ibeam"),
            new InspectorSectionHeader(L("Font")), fontBox,
            new InspectorCard(
                Slider(L("Size"), 12, 200, () => Text(Project).FontSize, Points, (p, v) => { Text(p).FontSize = v; Text(p).RememberStyle(); }),
                Segments(null, [L("Regular"), L("Bold"), L("Italic"), L("Bold Italic")],
                    () => (Text(Project).Bold ? 1 : 0) + (Text(Project).Italic ? 2 : 0), (p, i) =>
                    {
                        var item = Text(p);
                        item.Bold = (i & 1) != 0;
                        item.Italic = i >= 2;
                        item.RememberStyle();
                    }),
                Segments(null, [L("Left"), L("Center"), L("Right")], () => (int)Text(Project).Alignment,
                    (p, i) => { Text(p).Alignment = (VideoTextAlignment)i; Text(p).RememberStyle(); },
                    symbols: ["text.alignleft", "text.aligncenter", "text.alignright"])),
            new InspectorSectionHeader(L("Colors")),
            new InspectorCard(
                TextColorRow(L("Text"), t => t.TextColor, (t, color) => t.TextColor = color),
                Segments(L("Background"), [L("None"), L("Box"), L("Pill")], () => (int)Text(Project).BgStyle,
                    (p, i) => { Text(p).BgStyle = (VideoTextSegment.BackgroundStyle)i; Text(p).RememberStyle(); }),
                TextColorRow(L("Background color"), t => t.BgColor, (t, color) => t.BgColor = color),
                Toggle(L("Outline"), () => Text(Project).OutlineEnabled, (p, on) => { Text(p).OutlineEnabled = on; Text(p).RememberStyle(); }),
                TextColorRow(L("Outline color"), t => t.OutlineColor, (t, color) => t.OutlineColor = color),
                Slider(L("Outline width"), .5, 12, () => Text(Project).OutlineWidth, v => $"{v:F1} pt", (p, v) => Text(p).OutlineWidth = v)),
            new InspectorCard(
                Slider(L("Fade in"), 0, 2, () => Text(Project).FadeIn, FineSeconds, (p, v) => Text(p).FadeIn = v),
                Slider(L("Fade out"), 0, 2, () => Text(Project).FadeOut, FineSeconds, (p, v) => Text(p).FadeOut = v)));
    }
}

public sealed class VideoSwatchGrid : FrameworkElement
{
    public sealed record Tile(string Id, Action<DrawingContext, Rect> Draw);
    private const int Columns = 6;
    private const double Spacing = 8;
    private readonly IReadOnlyList<Tile> tiles;
    private readonly Action<int> onSelect;
    private int selected;

    public VideoSwatchGrid(IReadOnlyList<Tile> tiles, int selected, Action<int> onSelect)
    {
        this.tiles = tiles;
        this.selected = selected;
        this.onSelect = onSelect;
    }

    public int SelectedIndex
    {
        get => selected;
        set { if (selected != value) { selected = value; InvalidateVisual(); } }
    }

    private static double TileSize(double width) => (Math.Max(200, width) - Spacing * (Columns - 1)) / Columns;

    protected override Size MeasureOverride(Size available)
    {
        var width = double.IsInfinity(available.Width) ? VideoInspectorView.PanelWidth - 33 : available.Width;
        int rows = (tiles.Count + Columns - 1) / Columns;
        return new Size(width, rows * TileSize(width) + Math.Max(0, rows - 1) * Spacing);
    }

    private Rect RectAt(int index)
    {
        var size = TileSize(ActualWidth);
        var stride = size + Spacing;
        return new Rect(index % Columns * stride, index / Columns * stride, size, size);
    }

    protected override void OnRender(DrawingContext drawing)
    {
        drawing.DrawRectangle(Brushes.Transparent, null, new Rect(RenderSize));
        for (int i = 0; i < tiles.Count; i++)
        {
            var rect = VideoEditorStyle.Inset(RectAt(i), 1.5, 1.5);
            tiles[i].Draw(drawing, rect);
            if (i == selected)
                drawing.DrawRoundedRectangle(null, VideoEditorStyle.Stroke(Colors.White, 2), VideoEditorStyle.Inset(rect, -2.5, -2.5), 10, 10);
            else
                drawing.DrawRoundedRectangle(null, VideoEditorStyle.Stroke(Colors.White.WithAlpha(.12)), VideoEditorStyle.Inset(rect, .5, .5), 8, 8);
        }
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        var point = e.GetPosition(this);
        for (int i = 0; i < tiles.Count; i++)
        {
            if (!RectAt(i).Contains(point)) continue;
            SelectedIndex = i;
            onSelect(i);
            e.Handled = true;
            break;
        }
    }
}

public sealed class VideoPositionGrid : FrameworkElement
{
    private readonly Action<VideoOverlayPosition> onSelect;
    private VideoOverlayPosition selected;
    public VideoOverlayPosition Selected
    {
        get => selected;
        set { if (selected != value) { selected = value; InvalidateVisual(); } }
    }

    public VideoPositionGrid(VideoOverlayPosition selected, Action<VideoOverlayPosition> onSelect)
    {
        this.selected = selected;
        this.onSelect = onSelect;
        Height = 96;
    }

    private Rect Box => new(0, 0, Math.Min(ActualWidth, ActualHeight * 16 / 9), ActualHeight);

    protected override void OnRender(DrawingContext drawing)
    {
        var box = Box;
        drawing.DrawRoundedRectangle(Colors.White.WithAlpha(.05).ToBrush(), null, box, 10, 10);
        foreach (var position in Enum.GetValues<VideoOverlayPosition>())
        {
            var column = (int)position % 3;
            var row = (int)position / 3;
            var x = 16 + (box.Width - 32) * column / 2;
            var y = 14 + (box.Height - 28) * row / 2;
            bool active = position == selected;
            var dot = active ? new Rect(x - 7, y - 5, 14, 10) : new Rect(x - 4, y - 4, 8, 8);
            double radius = active ? 3 : 4;
            drawing.DrawRoundedRectangle((active ? VideoEditorStyle.Accent : Colors.White.WithAlpha(.28)).ToBrush(), null, dot, radius, radius);
        }
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        var point = e.GetPosition(this);
        var box = Box;
        if (!box.Contains(point) || box.Width == 0) return;
        var column = Math.Clamp((int)(point.X / (box.Width / 3)), 0, 2);
        var row = Math.Clamp((int)(point.Y / (box.Height / 3)), 0, 2);
        Selected = (VideoOverlayPosition)(row * 3 + column);
        onSelect(Selected);
        e.Handled = true;
    }
}

public static class VideoWallpapers
{
    private static readonly Lazy<IReadOnlyList<string>> Wallpapers = new(Find);
    public static IReadOnlyList<string> All => Wallpapers.Value;

    private static IReadOnlyList<string> Find()
    {
        var directory = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "Web", "Wallpaper");
        var types = new HashSet<string>([".heic", ".jpg", ".jpeg", ".png"], StringComparer.OrdinalIgnoreCase);
        if (!Directory.Exists(directory)) return [];
        try
        {
            return Directory.EnumerateFiles(directory, "*", new EnumerationOptions { RecurseSubdirectories = true, IgnoreInaccessible = true })
                .Where(path => types.Contains(Path.GetExtension(path))).OrderBy(Path.GetFileName).ToArray();
        }
        catch (IOException) { return []; }
        catch (UnauthorizedAccessException) { return []; }
    }

    public static BitmapSource? Thumbnail(string path)
    {
        try
        {
            using var source = File.OpenRead(path);
            var bitmap = new BitmapImage();
            bitmap.BeginInit();
            bitmap.CacheOption = BitmapCacheOption.OnLoad;
            bitmap.DecodePixelWidth = 160;
            bitmap.StreamSource = source;
            bitmap.EndInit();
            bitmap.Freeze();
            return bitmap;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or NotSupportedException or FileFormatException)
        {
            Log.Warn(error.Message);
            return null;
        }
    }
}
