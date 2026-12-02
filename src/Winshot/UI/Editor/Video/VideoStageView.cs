using System.Windows.Controls;
using System.Windows.Controls.Primitives;

namespace Winshot;

public sealed class VideoStageView : Grid
{
    private readonly VideoEditorDocument document;
    private readonly VideoEditorPlayback playback;
    private readonly Guid observer;
    private readonly Border canvas;
    private readonly Image frame;
    private bool cropping;
    private bool playing;

    public VideoStageOverlay Overlay { get; }
    public VideoSceneLayout? LayoutForDisplay => playback.Planner.Layout(document.Project, showUncropped: IsCropping);
    public Rect CanvasRectInOverlay { get; private set; } = Rect.Empty;

    public bool IsCropping
    {
        get => cropping;
        set
        {
            if (cropping == value) return;
            Overlay.EndTextEditing(commit: true);
            cropping = value;
            playback.Options = playback.Options with { ShowUncropped = value };
            Overlay.EditMode = value ? VideoStageOverlay.Mode.Crop : VideoStageOverlay.Mode.Selection;
            UpdateCameraSuspension();
            InvalidateArrange();
        }
    }

    public bool IsPlaying
    {
        get => playing;
        set
        {
            if (playing == value) return;
            playing = value;
            if (value) Overlay.EndTextEditing(commit: true);
            UpdateCameraSuspension();
            Overlay.InvalidateVisual();
        }
    }

    internal VideoRenderPlanner.Options Options
    {
        get => playback.Options;
        set => playback.Options = value;
    }

    internal double CurrentTime => playback.CurrentSourceTime;

    public VideoStageView(VideoEditorDocument document, VideoEditorPlayback playback)
    {
        this.document = document;
        this.playback = playback;
        Background = VideoEditorStyle.Stage.ToBrush();
        ClipToBounds = true;
        frame = new Image { Stretch = Stretch.Fill, IsHitTestVisible = false };
        RenderOptions.SetBitmapScalingMode(frame, BitmapScalingMode.HighQuality);
        canvas = new Border { Background = Brushes.Black, CornerRadius = new CornerRadius(3), Child = frame, IsHitTestVisible = false };
        Overlay = new VideoStageOverlay(document, this);
        Children.Add(canvas);
        Children.Add(Overlay);
        observer = document.Observe(change =>
        {
            if ((change & (VideoEditChange.Render | VideoEditChange.Selection | VideoEditChange.Segments)) == 0) return;
            if (change.HasFlag(VideoEditChange.Selection)) Overlay.SelectionChanged();
            UpdateCameraSuspension();
            InvalidateArrange();
            Overlay.InvalidateVisual();
        });
    }

    public void SetFrame(BitmapSource image)
    {
        if (!Dispatcher.CheckAccess())
        {
            Dispatcher.BeginInvoke(DispatcherPriority.Render, () => SetFrame(image));
            return;
        }
        frame.Source = image;
    }

    private static Rect FitCanvas(Size size, Size pixels)
    {
        if (size.Width <= 66 || size.Height <= 66 || pixels.Width <= 0 || pixels.Height <= 0 ||
            !double.IsFinite(size.Width) || !double.IsFinite(size.Height)) return Rect.Empty;
        var scale = Math.Min((size.Width - 56) / pixels.Width, (size.Height - 56) / pixels.Height);
        var width = Math.Floor(pixels.Width * scale);
        var height = Math.Floor(pixels.Height * scale);
        return new Rect(Math.Floor((size.Width - width) / 2), Math.Floor((size.Height - height) / 2), width, height);
    }

    protected override Size MeasureOverride(Size available)
    {
        var fit = FitCanvas(available, LayoutForDisplay?.CanvasSize ?? new Size());
        canvas.Measure(fit.IsEmpty ? new Size() : fit.Size);
        Overlay.Measure(available);
        return new Size();
    }

    protected override Size ArrangeOverride(Size size)
    {
        var pixels = LayoutForDisplay?.CanvasSize ?? new Size();
        CanvasRectInOverlay = FitCanvas(size, pixels);
        var canvasBounds = CanvasRectInOverlay.IsEmpty ? new Rect() : CanvasRectInOverlay;
        canvas.Measure(canvasBounds.Size);
        canvas.Arrange(canvasBounds);
        canvas.Clip = new RectangleGeometry(new Rect(canvasBounds.Size), 3, 3);
        Overlay.Arrange(new Rect(size));
        if (CanvasRectInOverlay.IsEmpty) return size;

        var physicalWidth = canvasBounds.Width * VisualTreeHelper.GetDpi(this).DpiScaleX;
        var renderScale = Math.Ceiling(Math.Clamp(physicalWidth / pixels.Width, .1, 1) * 20) / 20;
        if (Math.Abs(playback.PreviewScale - renderScale) > .001) playback.PreviewScale = renderScale;
        return size;
    }

    private void UpdateCameraSuspension()
    {
        bool spatial = document.Selection is VideoSelection.Zoom or VideoSelection.Censor or VideoSelection.Text;
        var suspend = (spatial && !IsPlaying) || IsCropping;
        if (playback.Options.SuspendCamera != suspend) playback.Options = playback.Options with { SuspendCamera = suspend };
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        if (IsPlaying && !IsCropping) { playback.Pause(); return; }
        Overlay.EndTextEditing(commit: true);
        if (!IsCropping) document.Select(null);
    }

    public void TearDown()
    {
        Overlay.EndTextEditing(commit: true);
        Overlay.EndDrag();
        document.RemoveObserver(observer);
    }
}

/// <summary>Spatial handles in top-left, normalized canvas coordinates.</summary>
public sealed class VideoStageOverlay : Canvas
{
    public enum Mode { Selection, Crop }
    private enum Handle { Body, N, S, E, W, Ne, Nw, Se, Sw, Camera }
    private readonly record struct Drag(Handle Handle, Rect StartRect, Point StartPoint);

    private readonly VideoEditorDocument document;
    private readonly VideoStageView stage;
    private Mode mode;
    private Drag? drag;
    private InlineVideoTextView? textEditor;
    private Guid? editingTextId;

    public Mode EditMode
    {
        get => mode;
        set { mode = value; InvalidateVisual(); }
    }

    public VideoStageOverlay(VideoEditorDocument document, VideoStageView stage)
    {
        this.document = document;
        this.stage = stage;
    }

    private Rect CanvasRect => stage.CanvasRectInOverlay;
    private bool IsZoomSelected => EditMode == Mode.Selection && document.Selection is VideoSelection.Zoom;
    private bool HidesForPlayback => EditMode == Mode.Selection && stage.IsPlaying;

    private Rect ViewRect(Rect normalized)
    {
        var canvas = CanvasRect;
        return new Rect(canvas.X + normalized.X * canvas.Width, canvas.Y + normalized.Y * canvas.Height,
            normalized.Width * canvas.Width, normalized.Height * canvas.Height);
    }

    private (Rect Rect, Color Color, string Label)? CurrentRect()
    {
        if (CanvasRect.IsEmpty || stage.LayoutForDisplay is not { } layout) return null;
        if (EditMode == Mode.Crop) return (document.Project.Crop, VideoEditorStyle.Accent, L("Crop"));

        var project = document.Project;
        var id = document.Selection?.Id;
        var size = layout.CanvasSize;
        Rect SceneRect(Rect content)
        {
            var r = layout.CanvasRect(content);
            return new Rect(r.X / size.Width, r.Y / size.Height, r.Width / size.Width, r.Height / size.Height);
        }

        switch (document.Selection)
        {
            case VideoSelection.Zoom when project.Zooms.Find(z => z.Id == id) is { } zoom:
                var focus = CameraState.ClampedFocus(layout.SceneNormalized(zoom.Center), zoom.ZoomLevel);
                var side = 1 / zoom.ZoomLevel;
                var label = zoom.FollowsCursor ? LF("%.1f× · follows pointer", zoom.ZoomLevel) : $"{zoom.ZoomLevel:F1}×";
                return (new Rect(focus.X - side / 2, focus.Y - side / 2, side, side), VideoEditorStyle.Zoom, label);
            case VideoSelection.Censor when project.Censors.Find(c => c.Id == id) is { } censor:
                return (SceneRect(censor.Rect), VideoEditorStyle.Censor, "");
            case VideoSelection.Text when project.Texts.Find(t => t.Id == id) is { } text:
                return (SceneRect(text.Rect), VideoEditorStyle.Text, "");
            default:
                return null;
        }
    }

    private Rect CameraRect()
    {
        var style = document.Project.Look.Camera;
        var canvas = CanvasRect;
        if (HidesForPlayback || EditMode == Mode.Crop || canvas.IsEmpty || !style.Show || document.CameraUrl is null ||
            stage.LayoutForDisplay is not { } layout) return Rect.Empty;
        var rect = VideoSceneRenderer.WebcamRect(style, document.CameraPlacement, layout, 1, stage.CurrentTime);
        var size = layout.CanvasSize;
        return ViewRect(new Rect(rect.X / size.Width, rect.Y / size.Height, rect.Width / size.Width, rect.Height / size.Height));
    }

    protected override void OnRender(DrawingContext drawing)
    {
        if (HidesForPlayback || CurrentRect() is not { } current) return;
        var rect = ViewRect(current.Rect);
        if (EditMode == Mode.Crop || IsZoomSelected)
        {
            var outside = new CombinedGeometry(GeometryCombineMode.Exclude, new RectangleGeometry(CanvasRect), new RectangleGeometry(rect));
            drawing.DrawGeometry(Colors.Black.WithAlpha(.45).ToBrush(), null, outside);
        }
        drawing.DrawRectangle(null, VideoEditorStyle.Stroke(current.Color, 2), VideoEditorStyle.Inset(rect, -.5, -.5));
        if (EditMode == Mode.Crop)
        {
            var pen = VideoEditorStyle.Stroke(Colors.White.WithAlpha(.3));
            for (int i = 1; i <= 2; i++)
            {
                var x = rect.X + rect.Width * i / 3;
                var y = rect.Y + rect.Height * i / 3;
                drawing.DrawLine(pen, new Point(x, rect.Top), new Point(x, rect.Bottom));
                drawing.DrawLine(pen, new Point(rect.Left, y), new Point(rect.Right, y));
            }
        }
        var ring = VideoEditorStyle.Stroke(current.Color, 1.5);
        foreach (var (_, point) in Handles(rect))
            drawing.DrawEllipse(Brushes.White, ring, point, 5, 5);

        if (current.Label.Length == 0) return;
        var label = VideoEditorStyle.DrawText(this, current.Label, 11, Colors.White, 600);
        var top = Math.Max(CanvasRect.Top, rect.Top - label.Height - 10);
        drawing.DrawRoundedRectangle(current.Color.ToBrush(), null, new Rect(rect.X, top, label.Width + 14, label.Height + 6), 5, 5);
        drawing.DrawText(label, new Point(rect.X + 7, top + 3));
    }

    private IEnumerable<(Handle Handle, Point Point)> Handles(Rect rect)
    {
        yield return (Handle.Nw, rect.TopLeft);
        yield return (Handle.Ne, rect.TopRight);
        yield return (Handle.Sw, rect.BottomLeft);
        yield return (Handle.Se, rect.BottomRight);
        if (IsZoomSelected) yield break;
        var x = rect.X + rect.Width / 2;
        var y = rect.Y + rect.Height / 2;
        yield return (Handle.N, new Point(x, rect.Top));
        yield return (Handle.S, new Point(x, rect.Bottom));
        yield return (Handle.W, new Point(rect.Left, y));
        yield return (Handle.E, new Point(rect.Right, y));
    }

    protected override HitTestResult? HitTestCore(PointHitTestParameters parameters)
    {
        if (HidesForPlayback) return null;
        var point = parameters.HitPoint;
        if ((CurrentRect() is { } current && VideoEditorStyle.Inset(ViewRect(current.Rect), -8, -8).Contains(point)) ||
            CameraRect().Contains(point))
            return new PointHitTestResult(this, point);
        return null;
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        var point = e.GetPosition(this);
        if (e.OriginalSource is TextBoxBase) return;
        if (CurrentRect() is { } current && VideoEditorStyle.Inset(ViewRect(current.Rect), -8, -8).Contains(point))
        {
            if (e.ClickCount == 2 && document.Selection is VideoSelection.Text text)
            {
                BeginTextEditing(text.Id);
                e.Handled = true;
                return;
            }
            var handle = Handles(ViewRect(current.Rect)).FirstOrDefault(h => (h.Point - point).LengthSquared < 81).Handle;
            drag = new Drag(handle, current.Rect, point);
        }
        else if (CameraRect().Contains(point)) drag = new Drag(Handle.Camera, Rect.Empty, point);
        if (drag is null) return;
        document.BeginGesture();
        if (!CaptureMouse()) EndDrag();
        e.Handled = true;
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        if (drag is not { } current) return;
        var canvas = CanvasRect;
        if (canvas.IsEmpty || canvas.Width <= 0 || canvas.Height <= 0) return;
        var point = e.GetPosition(this);
        var delta = point - current.StartPoint;
        if (delta.LengthSquared < .01) return;
        if (current.Handle == Handle.Camera)
        {
            var column = Math.Clamp((int)((point.X - canvas.X) * 3 / canvas.Width), 0, 2);
            var row = Math.Clamp((int)((point.Y - canvas.Y) * 3 / canvas.Height), 0, 2);
            var position = (VideoOverlayPosition)(row * 3 + column);
            var style = document.Project.Look.Camera;
            if (style.Position == position && !style.FollowsRecording) return;
            document.Edit(VideoEditChange.Render, project =>
            {
                project.Look.Camera.Position = position;
                project.Look.Camera.FollowsRecording = false;
            });
            return;
        }
        var dx = delta.X / canvas.Width;
        var dy = delta.Y / canvas.Height;
        bool moving = current.Handle == Handle.Body;
        Rect rect = current.StartRect;
        if (moving)
        {
            rect.X = Math.Clamp(rect.X + dx, 0, Math.Max(0, 1 - rect.Width));
            rect.Y = Math.Clamp(rect.Y + dy, 0, Math.Max(0, 1 - rect.Height));
        }
        else rect = Resized(rect, current.Handle, dx, dy);
        Apply(rect, moving);
        InvalidateVisual();
    }

    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
    {
        EndDrag();
        if (IsMouseCaptured) ReleaseMouseCapture();
    }

    protected override void OnLostMouseCapture(MouseEventArgs e) => EndDrag();

    internal void EndDrag()
    {
        if (drag is not { } current) return;
        drag = null;
        document.EndGesture();
        if (current.Handle == Handle.Camera) document.RememberLook();
    }

    private Rect Resized(Rect start, Handle handle, double dx, double dy)
    {
        var left = start.Left;
        var top = start.Top;
        var right = start.Right;
        var bottom = start.Bottom;
        if (handle is Handle.W or Handle.Nw or Handle.Sw) left += dx;
        if (handle is Handle.E or Handle.Ne or Handle.Se) right += dx;
        if (handle is Handle.N or Handle.Ne or Handle.Nw) top += dy;
        if (handle is Handle.S or Handle.Se or Handle.Sw) bottom += dy;
        if (IsZoomSelected)
        {
            double width = Math.Max(right - left, bottom - top);
            double limit = 1 / VideoZoomSegment.MinZoom;
            bool west = handle is Handle.Nw or Handle.Sw;
            bool north = handle is Handle.Nw or Handle.Ne;
            limit = Math.Min(limit, west ? right : 1 - left);
            limit = Math.Min(limit, north ? bottom : 1 - top);
            width = Math.Max(1 / VideoZoomSegment.MaxZoom, Math.Min(width, limit));
            return new Rect(west ? right - width : left, north ? bottom - width : top, width, width);
        }
        const double minimum = .03;
        left = Math.Clamp(left, 0, Math.Max(0, Math.Min(1 - minimum, right - minimum)));
        top = Math.Clamp(top, 0, Math.Max(0, Math.Min(1 - minimum, bottom - minimum)));
        right = Math.Clamp(right, left + minimum, 1);
        bottom = Math.Clamp(bottom, top + minimum, 1);
        return new Rect(left, top, right - left, bottom - top);
    }

    private void Apply(Rect rect, bool moving)
    {
        if (stage.LayoutForDisplay is not { } layout) return;
        if (EditMode == Mode.Crop)
        {
            document.Edit(VideoEditChange.Render, p => p.Crop = VideoProjectLimits.NormalizedRect(rect));
            return;
        }
        Rect ContentRect() => new(layout.ContentNormalized(rect.TopLeft), layout.ContentNormalized(rect.BottomRight));
        var id = document.Selection?.Id;
        switch (document.Selection)
        {
            case VideoSelection.Zoom:
                document.Edit(VideoEditChange.Render | VideoEditChange.Segments, p =>
                {
                    if (p.Zooms.Find(z => z.Id == id) is not { } zoom) return;
                    zoom.ZoomLevel = Math.Clamp(1 / Math.Max(.0001, Math.Max(rect.Width, rect.Height)), VideoZoomSegment.MinZoom, VideoZoomSegment.MaxZoom);
                    var focus = CameraState.ClampedFocus(new Point(rect.X + rect.Width / 2, rect.Y + rect.Height / 2), zoom.ZoomLevel);
                    var center = layout.ContentNormalized(focus);
                    zoom.Center = new Point(Math.Clamp(center.X, 0, 1), Math.Clamp(center.Y, 0, 1));
                    if (moving) { zoom.FollowsCursor = false; zoom.IsAutomatic = false; }
                });
                break;
            case VideoSelection.Censor:
                document.Edit(VideoEditChange.Render, p =>
                {
                    if (p.Censors.Find(c => c.Id == id) is { } censor) censor.Rect = VideoCensorSegment.ClampedRect(ContentRect());
                });
                break;
            case VideoSelection.Text:
                document.Edit(VideoEditChange.Render, p =>
                {
                    if (p.Texts.Find(t => t.Id == id) is { } text) text.Rect = VideoTextSegment.ClampedRect(ContentRect());
                });
                break;
        }
    }

    protected override Size ArrangeOverride(Size size)
    {
        if (textEditor is not null && CurrentRect() is { } current) PositionEditor(textEditor, ViewRect(current.Rect));
        return base.ArrangeOverride(size);
    }

    public void BeginTextEditing(Guid id)
    {
        EndTextEditing(commit: true);
        if (document.Project.Texts.Find(t => t.Id == id) is not { } text ||
            CurrentRect() is not { } current || stage.LayoutForDisplay is not { } layout) return;
        var rect = ViewRect(current.Rect);
        var videoHeight = CanvasRect.Height * layout.VideoRect.Height / Math.Max(layout.Crop.Height, .01) / layout.CanvasSize.Height;
        var fontSize = Math.Max(8, Math.Min(text.FontSize * videoHeight / 1080, rect.Height * .78));
        var editor = new InlineVideoTextView
        {
            Text = text.Text, FontSize = fontSize,
            FontFamily = text.FontFamily == "System" ? UIFonts.System : new FontFamily(text.FontFamily),
            FontWeight = text.Bold ? FontWeights.Bold : FontWeights.Normal,
            FontStyle = text.Italic ? FontStyles.Italic : FontStyles.Normal,
            TextAlignment = text.Alignment switch
            {
                VideoTextAlignment.Left => TextAlignment.Left,
                VideoTextAlignment.Right => TextAlignment.Right,
                _ => TextAlignment.Center
            },
            Foreground = VideoEditorStyle.ColorOf(text.TextColor).ToBrush(),
            Background = text.BgStyle == VideoTextSegment.BackgroundStyle.None ? Colors.Black.WithAlpha(.45).ToBrush() :
                VideoEditorStyle.ColorOf(text.BgColor).WithAlpha(Math.Max(.55, text.BgColor.A)).ToBrush(),
            BorderBrush = VideoEditorStyle.Text.ToBrush(), BorderThickness = new Thickness(1.5),
            CaretBrush = VideoEditorStyle.Text.ToBrush(), Padding = new Thickness(Math.Max(2, fontSize * .18), 0, Math.Max(2, fontSize * .18), 0),
            OnCommit = () => EndTextEditing(commit: true), OnCancel = () => EndTextEditing(commit: false)
        };
        textEditor = editor;
        editingTextId = id;
        PositionEditor(editor, rect);
        Children.Add(editor);
        stage.Options = stage.Options with { HiddenTextID = id };
        editor.Focus();
        editor.SelectAll();
    }

    private static void PositionEditor(InlineVideoTextView editor, Rect rect)
    {
        SetLeft(editor, rect.X);
        SetTop(editor, rect.Y);
        editor.Width = rect.Width;
        editor.Height = rect.Height;
    }

    internal void SelectionChanged()
    {
        if (editingTextId is { } id && document.Selection != new VideoSelection.Text(id)) EndTextEditing(commit: true);
    }

    public void EndTextEditing(bool commit)
    {
        if (editingTextId is not { } id || textEditor is not { } editor) return;
        editingTextId = null;
        textEditor = null;
        Children.Remove(editor);
        stage.Options = stage.Options with { HiddenTextID = null };
        if (commit && document.Project.Texts.Find(t => t.Id == id) is { } segment && segment.Text != editor.Text)
            document.Edit(VideoEditChange.Render | VideoEditChange.Segments, _ => segment.Text = editor.Text);
    }
}

public sealed class InlineVideoTextView : TextBox
{
    public Action? OnCommit { get; set; }
    public Action? OnCancel { get; set; }

    public InlineVideoTextView()
    {
        AcceptsReturn = true;
        TextWrapping = TextWrapping.Wrap;
        VerticalContentAlignment = VerticalAlignment.Center;
    }

    protected override void OnPreviewKeyDown(KeyEventArgs e)
    {
        if (e.Key == Key.Escape) { e.Handled = true; OnCancel?.Invoke(); }
        else if (e.Key == Key.Enter && !Keyboard.Modifiers.HasFlag(ModifierKeys.Shift))
        {
            e.Handled = true;
            OnCommit?.Invoke();
        }
        base.OnPreviewKeyDown(e);
    }

    protected override void OnLostKeyboardFocus(KeyboardFocusChangedEventArgs e)
    {
        base.OnLostKeyboardFocus(e);
        Dispatcher.BeginInvoke(DispatcherPriority.Input, () => { if (!IsKeyboardFocusWithin && IsLoaded) OnCommit?.Invoke(); });
    }
}
