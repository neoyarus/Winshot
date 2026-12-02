using System.Globalization;
using System.Windows.Controls;

namespace Winshot;

public interface VideoTimelineDelegate
{
    void Timeline(VideoTimelineView timeline, double sourceTime);
    void TimelineDidBeginScrub(VideoTimelineView timeline);
    void TimelineDidEndScrub(VideoTimelineView timeline);
    void Timeline(VideoTimelineView timeline, VideoTimelineView.Lane kind, double time);
    void TimelineDidRequestTextEdit(VideoTimelineView timeline, Guid id);
    double TimelineCurrentTime(VideoTimelineView timeline);
    IList<NativeMenuItem> Menu(VideoSelection selection);
}

public sealed class VideoTimelineView : FrameworkElement
{
    public enum Lane { Clip, Zoom, Edits, Overlays, Captions }
    public enum Edge { Start, End, Body }

    public sealed record Item(VideoSelection Selection, Lane Lane, int Row, double Start, double End,
        string Title, Color Color, string? Symbol, string? Subtitle = null, bool IsPoint = false);

    public const double LeadingInset = 14, TrailingInset = 24, RulerHeight = 26,
        ClipHeight = 58, LaneHeight = 30, LaneGap = 6;

    private static readonly double[] RulerSteps = [.1, .25, .5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800, 3600];
    private static readonly Pen RulerPen = VideoEditorStyle.Stroke(Colors.White.WithAlpha(.18));
    private static readonly Brush LaneBrush = Colors.White.WithAlpha(.028).ToBrush();
    private readonly VideoEditorDocument document;
    private readonly bool loadMedia;
    private readonly Guid observer;
    private readonly DrawingVisual positionLayer = new();
    private readonly DispatcherTimer autoScroll;
    private readonly CancellationTokenSource lifetime = new();
    private CancellationTokenSource? thumbnailsRequest;
    private IReadOnlyList<(double Time, BitmapSource Image)> thumbnails = [];
    private float[] waveform = [];
    private int thumbnailDensity;
    private int overlayRows = 1;
    private double fitWidth = 800;
    private double pointsPerSecond;
    private double playhead;
    private double? hover;
    private Drag? drag;
    private bool tornDown;

    private enum DragKind { Scrub, TrimStart, TrimEnd, Item }
    private readonly record struct Drag(DragKind Kind, Item? Item = null, Edge Edge = Edge.Body, double Grab = 0);

    public VideoTimelineDelegate? Delegate { get; set; }
    public ScrollViewer? Scroll { get; set; }
    public IReadOnlyList<Item> Items { get; private set; } = [];
    public Action? OnLayoutChange { get; set; }
    public Action? OnZoomChange { get; set; }

    public VideoTimelineView(VideoEditorDocument document, bool loadMedia = true)
    {
        this.document = document;
        this.loadMedia = loadMedia;
        Focusable = true;
        ClipToBounds = true;
        SnapsToDevicePixels = true;
        RenderOptions.SetBitmapScalingMode(this, BitmapScalingMode.HighQuality);
        AddVisualChild(positionLayer);
        observer = document.Observe(change =>
        {
            if ((change & (VideoEditChange.Segments | VideoEditChange.Timing | VideoEditChange.Render | VideoEditChange.Selection)) != 0)
                RebuildItems();
        });
        autoScroll = new DispatcherTimer(DispatcherPriority.Input, Dispatcher) { Interval = TimeSpan.FromMilliseconds(30) };
        autoScroll.Tick += (_, _) => AutoScrollDrag();
        RebuildItems();
        if (loadMedia && document.AudioTrackCount > 0) _ = LoadWaveform();
    }

    public double FitWidth
    {
        get => fitWidth;
        set { if (Math.Abs(fitWidth - value) > .01) { fitWidth = value; RefreshGeometry(); } }
    }

    public double PointsPerSecond
    {
        get => pointsPerSecond;
        set { if (pointsPerSecond != value) { pointsPerSecond = value; RefreshGeometry(); } }
    }

    public double EffectivePointsPerSecond => PointsPerSecond > 0 ? PointsPerSecond :
        Math.Max(100, FitWidth - LeadingInset - TrailingInset) / Math.Max(document.Duration, .1);

    public double FitPointsPerSecond => Math.Max(1, FitWidth - LeadingInset - TrailingInset) / Math.Max(document.Duration, .1);

    public double ContentHeight => RulerHeight + 6 + ClipHeight + LaneGap + (LaneHeight + LaneGap) *
        (2 + overlayRows + (document.Project.Captions.Count == 0 ? 0 : 1)) + 8;

    public double X(double time) => LeadingInset + time * EffectivePointsPerSecond;
    public double Time(double x) => (x - LeadingInset) / EffectivePointsPerSecond;

    public Rect LaneRect(Lane lane, int row = 0)
    {
        double clipTop = RulerHeight + 6;
        double zoomTop = clipTop + ClipHeight + LaneGap;
        double step = LaneHeight + LaneGap;
        double top = lane switch
        {
            Lane.Clip => clipTop,
            Lane.Zoom => zoomTop,
            Lane.Edits => zoomTop + step,
            Lane.Overlays => zoomTop + step * (2 + row),
            _ => zoomTop + step * (2 + overlayRows)
        };
        return new Rect(0, top, Math.Max(ActualWidth, FitWidth), lane == Lane.Clip ? ClipHeight : LaneHeight);
    }

    public IEnumerable<(Lane Lane, Rect Rect)> LaneLayout
    {
        get
        {
            yield return (Lane.Clip, LaneRect(Lane.Clip));
            yield return (Lane.Zoom, LaneRect(Lane.Zoom));
            yield return (Lane.Edits, LaneRect(Lane.Edits));
            var overlays = LaneRect(Lane.Overlays);
            overlays.Height = LaneHeight * overlayRows + LaneGap * (overlayRows - 1);
            yield return (Lane.Overlays, overlays);
            if (document.Project.Captions.Count > 0) yield return (Lane.Captions, LaneRect(Lane.Captions));
        }
    }

    protected override int VisualChildrenCount => 1;
    protected override Visual GetVisualChild(int index) => index == 0 ? positionLayer : throw new ArgumentOutOfRangeException(nameof(index));
    protected override Size MeasureOverride(Size availableSize) =>
        new(Math.Max(FitWidth, X(document.Duration) + TrailingInset), ContentHeight);

    protected override Size ArrangeOverride(Size finalSize)
    {
        DrawPosition(finalSize);
        RequestThumbnailsIfNeeded();
        return finalSize;
    }

    private void RefreshGeometry()
    {
        InvalidateMeasure();
        InvalidateVisual();
    }

    public void RebuildItems()
    {
        var p = document.Project;
        List<Item> items = [];
        items.AddRange(p.Zooms.Select(z => new Item(new VideoSelection.Zoom(z.Id), Lane.Zoom, 0, z.StartTime, z.EndTime,
            $"{z.ZoomLevel:F1}×", VideoEditorStyle.Zoom, "plus.magnifyingglass",
            z.IsAutomatic ? L("Auto") : z.FollowsCursor ? L("Follow") : L("Fixed"))));
        items.AddRange(p.Cuts.Select(c => new Item(new VideoSelection.Cut(c.Id), Lane.Edits, 0, c.StartTime, c.EndTime,
            L("Cut"), VideoEditorStyle.Cut, "scissors")));
        items.AddRange(p.Speeds.Select(s => new Item(new VideoSelection.Speed(s.Id), Lane.Edits, 0, s.StartTime, s.EndTime,
            SpeedLabel(s.SpeedFactor), VideoEditorStyle.Speed, "gauge.with.dots.needle.67percent")));
        items.AddRange(p.Freezes.Select(f => new Item(new VideoSelection.Freeze(f.Id), Lane.Edits, 0, f.AtTime, f.AtTime + f.HoldDuration,
            $"{f.HoldDuration:F1}s", VideoEditorStyle.Freeze, "snowflake", IsPoint: true)));

        var overlays = p.Texts.Select(t => new Item(new VideoSelection.Text(t.Id), Lane.Overlays, 0, t.StartTime, t.EndTime,
            t.Text.Length == 0 ? L("Text") : t.Text.Replace('\n', ' '), VideoEditorStyle.Text, "textformat"))
            .Concat(p.Censors.Select(c => new Item(new VideoSelection.Censor(c.Id), Lane.Overlays, 0, c.StartTime, c.EndTime,
                CensorLabel(c.Style), VideoEditorStyle.Censor, "eye.slash")));
        List<double> rowEnds = [];
        foreach (var item in overlays.OrderBy(x => x.Start))
        {
            int row = rowEnds.FindIndex(end => end <= item.Start + .0001);
            if (row < 0) { row = rowEnds.Count; rowEnds.Add(item.End); }
            else rowEnds[row] = item.End;
            items.Add(item with { Row = row });
        }
        overlayRows = Math.Max(1, rowEnds.Count);
        items.AddRange(p.Captions.Select(c => new Item(new VideoSelection.Caption(c.Id), Lane.Captions, 0, c.StartTime, c.EndTime, c.Text,
            VideoEditorStyle.Caption, null)));
        Items = items;
        RefreshGeometry();
        OnLayoutChange?.Invoke();
    }

    internal static string CensorLabel(VideoCensorStyle style) => style switch
    {
        VideoCensorStyle.Blur => L("Blur"),
        VideoCensorStyle.Pixelate => L("Pixelate"),
        _ => L("Solid")
    };

    public static string SpeedLabel(double factor) =>
        factor.ToString(factor >= 1 ? factor == Math.Round(factor) ? "F0" : "F1" : "G2", CultureInfo.CurrentCulture) + "×";

    public Rect ItemRect(Item item)
    {
        var lane = LaneRect(item.Lane, item.Row);
        return new Rect(X(item.Start) - (item.IsPoint ? 1 : 0), lane.Y + 2,
            Math.Max(item.IsPoint ? 22 : 6, X(item.End) - X(item.Start)), lane.Height - 4);
    }

    public void UpdatePlayhead(double time)
    {
        playhead = time;
        DrawPosition(RenderSize);
    }

    private void DrawPosition(Size size)
    {
        using var drawing = positionLayer.RenderOpen();
        if (size.Height < 18) return;
        if (hover is { } at && at >= X(0) && at <= X(document.Duration))
            drawing.DrawRectangle(Colors.White.WithAlpha(.28).ToBrush(), null, new Rect(Math.Round(at), 0, 1, size.Height));
        var x = Math.Round(X(playhead)) + .5;
        drawing.DrawRectangle(Brushes.White, null, new Rect(x - 1, 12, 2, size.Height - 12));
        var knob = new StreamGeometry();
        using (var line = knob.Open())
        {
            line.BeginFigure(new Point(x - 6, 4), true, true);
            line.LineTo(new Point(x + 6, 4), true, false);
            line.LineTo(new Point(x + 6, 12), true, false);
            line.LineTo(new Point(x, 18), true, false);
            line.LineTo(new Point(x - 6, 12), true, false);
        }
        drawing.DrawGeometry(Brushes.White, null, knob);
    }

    protected override void OnRender(DrawingContext drawing)
    {
        drawing.DrawRectangle(VideoEditorStyle.Panel.ToBrush(), null, new Rect(RenderSize));
        var left = Math.Max(0, Scroll?.HorizontalOffset ?? 0);
        var width = Scroll is { ViewportWidth: > 0 } scroll ? scroll.ViewportWidth : ActualWidth;
        var right = Math.Min(ActualWidth, left + width);
        DrawRuler(drawing, left, right);
        foreach (var (lane, rect) in LaneLayout)
        {
            if (lane != Lane.Clip)
                drawing.DrawRoundedRectangle(LaneBrush, null, new Rect(X(0), rect.Top, X(document.Duration) - X(0), rect.Height), 7, 7);
        }
        DrawClip(drawing, left, right);
        foreach (var item in Items)
        {
            var rect = ItemRect(item);
            if (rect.Right >= left && rect.Left <= right) DrawItem(drawing, item, rect, left, right);
        }

        DrawHint(Lane.Zoom, document.HasPointerData ? L("Double-click to add a zoom, or use Auto Zoom") : L("Double-click to add a zoom"));
        DrawHint(Lane.Edits, L("Cuts, speed and freeze frames"));
        DrawHint(Lane.Overlays, L("Text and blur"));
        void DrawHint(Lane lane, string label)
        {
            if (Items.Any(item => item.Lane == lane)) return;
            drawing.DrawText(VideoEditorStyle.DrawText(this, label, 10.5, VideoEditorStyle.TextTertiary),
                new Point(X(0) + 10, LaneRect(lane).Y + 8));
        }
    }

    private void DrawRuler(DrawingContext drawing, double left, double right)
    {
        var step = RulerSteps.FirstOrDefault(step => step * EffectivePointsPerSecond >= 80, 3600);
        var minor = step / 5;
        var first = (long)Math.Max(0, Math.Floor(Time(left - 90) / minor));
        var last = (long)Math.Ceiling(Math.Min(document.Duration, Time(right) + minor) / minor);
        for (long i = first; i <= last; i++)
        {
            var time = i * minor;
            if (time > document.Duration + .0001) break;
            var x = Math.Round(X(time)) + .5;
            bool major = i % 5 == 0;
            drawing.DrawLine(RulerPen, new Point(x, RulerHeight - (major ? 8 : 4)), new Point(x, RulerHeight));
            if (!major) continue;
            var label = VideoEditorStyle.DrawText(this, FormatRuler(time + .0005, step), 10, VideoEditorStyle.TextTertiary, 500, true);
            drawing.DrawText(label, new Point(x + 4 + label.Width > ActualWidth - 2 ? x - 4 - label.Width : x + 4, 4));
        }
    }

    public static string FormatRuler(double time, double step)
    {
        var total = (long)Math.Floor(time);
        var minutes = total / 60;
        var seconds = total % 60;
        if (step < 1) return $"{minutes}:{seconds:00}.{(int)((time - total) * 10)}";
        return minutes >= 60 ? $"{minutes / 60}:{minutes % 60:00}:{seconds:00}" : $"{minutes}:{seconds:00}";
    }

    private void DrawClip(DrawingContext drawing, double left, double right)
    {
        var lane = LaneRect(Lane.Clip);
        var clip = new Rect(X(0), lane.Y, X(document.Duration) - X(0), lane.Height);
        var trimStart = X(document.Project.TrimStart);
        var trimEnd = X(document.Project.TrimEnd);
        drawing.PushClip(new RectangleGeometry(clip, 8, 8));
        drawing.DrawRectangle(ColorExtensions.RGBA(.16, .16, .16).ToBrush(), null, clip);
        DrawThumbnails(drawing, clip, left, right);
        DrawWaveform(drawing, clip, left, right);
        foreach (var speed in document.Project.Speeds)
            drawing.DrawRectangle(VideoEditorStyle.Speed.WithAlpha(.22).ToBrush(), null, Range(speed.StartTime, speed.EndTime));
        foreach (var cut in document.Project.Cuts)
        {
            var rect = Range(cut.StartTime, cut.EndTime);
            if (rect.Right < left || rect.Left > right) continue;
            drawing.DrawRectangle(Colors.Black.WithAlpha(.62).ToBrush(), null, rect);
            Hatch(drawing, rect, VideoEditorStyle.Cut.WithAlpha(.55), left, right);
        }
        if (trimStart > clip.Left)
            drawing.DrawRectangle(Colors.Black.WithAlpha(.64).ToBrush(), null, new Rect(clip.Left, clip.Top, trimStart - clip.Left, clip.Height));
        if (trimEnd < clip.Right)
            drawing.DrawRectangle(Colors.Black.WithAlpha(.64).ToBrush(), null, new Rect(trimEnd, clip.Top, clip.Right - trimEnd, clip.Height));
        drawing.Pop();
        var accent = VideoEditorStyle.Accent;
        var trim = VideoEditorStyle.Inset(new Rect(trimStart, clip.Top, Math.Max(0, trimEnd - trimStart), clip.Height), 1, 1);
        drawing.DrawRoundedRectangle(null, VideoEditorStyle.Stroke(accent, 2), trim, 7, 7);
        foreach (var x in new[] { trimStart, trimEnd - 10 })
        {
            drawing.DrawRoundedRectangle(accent.ToBrush(), null, new Rect(x, clip.Top, 10, clip.Height), 4, 4);
            drawing.DrawRoundedRectangle(Colors.White.WithAlpha(.85).ToBrush(), null,
                new Rect(x + 4, clip.Top + clip.Height / 2 - 8, 2, 16), 1, 1);
        }
        Rect Range(double start, double end) => new(X(start), clip.Top, Math.Max(1, X(end) - X(start)), clip.Height);
    }

    private double ThumbnailWidth => Math.Max(20, ClipHeight * document.ContentSize.Width / Math.Max(document.ContentSize.Height, 1));

    private void DrawThumbnails(DrawingContext drawing, Rect clip, double left, double right)
    {
        if (thumbnails.Count == 0) return;
        var width = ThumbnailWidth;
        var start = clip.Left + Math.Floor((Math.Max(left, clip.Left) - clip.Left) / width) * width;
        for (double x = start; x < Math.Min(right, clip.Right); x += width)
            drawing.DrawImage(NearestThumbnail(Time(x + width / 2)), new Rect(x, clip.Y, width, clip.Height));
        drawing.DrawRectangle(Colors.Black.WithAlpha(.18).ToBrush(), null, clip);
    }

    private BitmapSource NearestThumbnail(double time)
    {
        int lo = 0, hi = thumbnails.Count - 1;
        while (lo < hi)
        {
            int mid = (lo + hi) / 2;
            if (thumbnails[mid].Time < time) lo = mid + 1;
            else hi = mid;
        }
        if (lo > 0 && Math.Abs(thumbnails[lo - 1].Time - time) < Math.Abs(thumbnails[lo].Time - time)) lo--;
        return thumbnails[lo].Image;
    }

    private void DrawWaveform(DrawingContext drawing, Rect clip, double left, double right)
    {
        if (waveform.Length == 0 || document.Project.Muted) return;
        var start = Math.Max(clip.Left, left);
        var end = Math.Min(clip.Right, right);
        if (end <= start) return;
        var baseline = clip.Bottom - 3;
        var geometry = new StreamGeometry();
        using (var path = geometry.Open())
        {
            path.BeginFigure(new Point(start, baseline), true, true);
            for (double x = start; x <= end; x += 1.5)
            {
                int bucket = Math.Clamp((int)(Time(x) / Math.Max(document.Duration, .001) * waveform.Length), 0, waveform.Length - 1);
                path.LineTo(new Point(x, baseline - waveform[bucket] * 16), true, false);
            }
            path.LineTo(new Point(end, baseline), true, false);
        }
        drawing.DrawGeometry(Colors.White.WithAlpha(.38).ToBrush(), null, geometry);
    }

    public static void Hatch(DrawingContext drawing, Rect rect, Color color, double left = 0, double right = double.PositiveInfinity)
    {
        var pen = VideoEditorStyle.Stroke(color, 1.5);
        var start = rect.Left - rect.Height;
        if (left > rect.Left) start += 7 * Math.Floor((left - rect.Left) / 7);
        drawing.PushClip(new RectangleGeometry(rect));
        for (double x = start; x < Math.Min(rect.Right, right); x += 7)
            drawing.DrawLine(pen, new Point(x, rect.Bottom), new Point(x + rect.Height, rect.Top));
        drawing.Pop();
    }

    private void DrawItem(DrawingContext drawing, Item item, Rect rect, double visibleLeft, double visibleRight)
    {
        bool selected = item.Selection == document.Selection;
        drawing.DrawRoundedRectangle(item.Color.WithAlpha(selected ? .92 : .34).ToBrush(), null, rect, 6, 6);
        if (item.Selection is VideoSelection.Cut)
            Hatch(drawing, VideoEditorStyle.Inset(rect, 2, 2), Colors.White.WithAlpha(.18), visibleLeft, visibleRight);
        drawing.DrawRoundedRectangle(null, VideoEditorStyle.Stroke(selected ? Colors.White.WithAlpha(.9) : item.Color.WithAlpha(.85), selected ? 1.5 : 1),
            VideoEditorStyle.Inset(rect, .5, .5), 6, 6);
        var color = Colors.White.WithAlpha(selected ? 1 : .9);
        var x = Math.Max(rect.Left, Math.Min(visibleLeft, rect.Right - 60)) + 7;
        var center = rect.Top + rect.Height / 2;
        if (item.Symbol is not null && rect.Width > 30)
        {
            SymbolIcons.Draw(drawing, item.Symbol, new Rect(x, center - 5, 10, 10), color.ToBrush());
            x += 14;
        }
        double available = rect.Right - x - 6;
        if (available <= 12) return;
        string label = item.Subtitle is null ? item.Title : $"{item.Title}  {item.Subtitle}";
        var text = VideoEditorStyle.DrawText(this, label, 11, color, 600);
        if (item.Subtitle is not null)
        {
            var start = item.Title.Length;
            text.SetFontSize(10, start, label.Length - start);
            text.SetForegroundBrush(color.WithAlpha(.7).ToBrush(), start, label.Length - start);
        }
        text.MaxTextWidth = available;
        text.MaxLineCount = 1;
        text.Trimming = TextTrimming.CharacterEllipsis;
        drawing.DrawText(text, new Point(x, center - text.Height / 2));
        if (selected && !item.IsPoint)
        {
            drawing.DrawRoundedRectangle(Brushes.White, null, new Rect(rect.Left + 3, center - 6, 2, 12), 1, 1);
            drawing.DrawRoundedRectangle(Brushes.White, null, new Rect(rect.Right - 5, center - 6, 2, 12), 1, 1);
        }
    }

    private async Task LoadWaveform()
    {
        try
        {
            using var source = document.Source.Retain();
            var token = lifetime.Token;
            var duration = document.Duration;
            var peaks = await Task.Run(() => WaveformPeaks(source.MediaURL, duration, token), token);
            if (!tornDown) SetWaveform(peaks);
        }
        catch (OperationCanceledException) { }
        catch (Exception error) { Log.Warn(error.Message); }
    }

    public void RequestThumbnailsIfNeeded()
    {
        if (!loadMedia || tornDown || document.Duration <= 0) return;
        var needed = (int)Math.Clamp(Math.Ceiling(document.Duration * EffectivePointsPerSecond / ThumbnailWidth) + 1, 4, 400);
        if (thumbnailDensity > 0 && needed <= thumbnailDensity * 3 / 2) return;
        thumbnailDensity = needed;
        thumbnailsRequest?.Cancel();
        var request = CancellationTokenSource.CreateLinkedTokenSource(lifetime.Token);
        thumbnailsRequest = request;
        _ = LoadThumbnails(needed, request);
    }

    private async Task LoadThumbnails(int needed, CancellationTokenSource request)
    {
        using var source = document.Source.Retain();
        var scale = VisualTreeHelper.GetDpi(this).DpiScaleX;
        var maximumSize = new Size(ThumbnailWidth * scale, ClipHeight * scale);
        var duration = document.Duration;
        try
        {
            var final = await Task.Run(() =>
            {
                using var reader = new StudioFrameReader(source.MediaURL);
                var batch = new List<(double Time, BitmapSource Image)>(needed);
                for (int i = 0; i < needed; i++)
                {
                    request.Token.ThrowIfCancellationRequested();
                    var time = duration * (i + .5) / needed;
                    var frame = reader.Frame(time, request.Token);
                    var factor = Math.Min(maximumSize.Width / frame.PixelWidth, maximumSize.Height / frame.PixelHeight);
                    if (factor < 1)
                    {
                        var resized = new TransformedBitmap(frame, new ScaleTransform(factor, factor));
                        resized.Freeze();
                        frame = resized;
                    }
                    batch.Add((time, frame));
                    if (batch.Count % Math.Max(1, needed / 8) != 0 && batch.Count != needed) continue;
                    var update = batch.ToArray();
                    Dispatcher.BeginInvoke(DispatcherPriority.Background, () =>
                    {
                        if (!tornDown && ReferenceEquals(thumbnailsRequest, request)) SetThumbnails(update);
                    });
                }
                return batch.ToArray();
            }, request.Token);
            if (!tornDown && ReferenceEquals(thumbnailsRequest, request)) SetThumbnails(final);
        }
        catch (OperationCanceledException) { }
        catch (Exception error) { Log.Warn(error.Message); }
        finally
        {
            if (ReferenceEquals(thumbnailsRequest, request)) thumbnailsRequest = null;
            request.Dispose();
        }
    }

    private static float[] WaveformPeaks(string path, double duration, CancellationToken token)
    {
        const int bucketCount = 2400;
        const int samplesPerSecond = 8000;
        var streams = StudioMedia.ReadMetadata(path, token, inspectCadence: false).AudioStreams;
        if (streams.Length == 0 || duration <= 0) return [];
        using var audio = new StudioAudioReader(path, streams[0]);
        var peaks = new float[bucketCount];
        double samplesPerBucket = Math.Max(1, duration * samplesPerSecond / bucketCount);
        var total = (long)Math.Ceiling(duration * samplesPerSecond);
        for (long sample = 0; sample < total; sample++)
        {
            if ((sample & 255) == 0) token.ThrowIfCancellationRequested();
            var (left, right) = audio.Sample((double)sample / samplesPerSecond, token);
            int bucket = Math.Min(bucketCount - 1, (int)(sample / samplesPerBucket));
            var peak = Math.Max(Math.Abs((int)left), Math.Abs((int)right)) / 32768f;
            if (peak > peaks[bucket]) peaks[bucket] = peak;
        }
        var maximum = Math.Max(.05f, peaks.Max());
        for (int i = 0; i < peaks.Length; i++) peaks[i] = MathF.Sqrt(peaks[i] / maximum);
        return peaks;
    }

    internal void SetThumbnails(IEnumerable<(double Time, BitmapSource Image)> images)
    {
        thumbnails = images.OrderBy(item => item.Time).ToArray();
        InvalidateVisual();
    }

    internal void SetWaveform(float[] peaks) { waveform = peaks; InvalidateVisual(); }

    public static Edge? HitEdge(Rect rect, bool pointItem, Point point)
    {
        if (!VideoEditorStyle.Inset(rect, -4, 0).Contains(point)) return null;
        if (pointItem) return Edge.Body;
        if (Math.Abs(point.X - rect.Left) <= 6) return Edge.Start;
        if (Math.Abs(point.X - rect.Right) <= 6) return Edge.End;
        return rect.Contains(point) ? Edge.Body : null;
    }

    private (Item Item, Edge Edge)? HitItem(Point point)
    {
        if (document.Selection is { } selected)
        {
            var picked = Items.FirstOrDefault(item => item.Selection == selected);
            if (picked is not null && HitEdge(ItemRect(picked), picked.IsPoint, point) is { } first) return (picked, first);
        }
        foreach (var item in Items)
            if (HitEdge(ItemRect(item), item.IsPoint, point) is { } edge) return (item, edge);
        return null;
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        Focus();
        var point = e.GetPosition(this);
        var hit = HitItem(point);
        if (e.ClickCount == 2)
        {
            if (hit is { Item.Selection: VideoSelection.Text text }) Delegate?.TimelineDidRequestTextEdit(this, text.Id);
            else if (hit is null)
            {
                foreach (var (lane, rect) in LaneLayout)
                    if (lane is not (Lane.Clip or Lane.Captions) && point.Y >= rect.Top && point.Y <= rect.Bottom)
                        Delegate?.Timeline(this, lane, ClampTime(Time(point.X)));
            }
        }
        else if (VideoEditorStyle.Inset(LaneRect(Lane.Clip), 0, -4).Contains(point) &&
            Math.Abs(point.X - X(document.Project.TrimEnd)) < 9) BeginDrag(new(DragKind.TrimEnd));
        else if (VideoEditorStyle.Inset(LaneRect(Lane.Clip), 0, -4).Contains(point) &&
            Math.Abs(point.X - X(document.Project.TrimStart)) < 9) BeginDrag(new(DragKind.TrimStart));
        else if (hit is { } item)
        {
            document.Select(item.Item.Selection);
            BeginDrag(new(DragKind.Item, item.Item, item.Edge, Time(point.X) - item.Item.Start));
        }
        else
        {
            document.Select(null);
            BeginDrag(new(DragKind.Scrub));
            Delegate?.Timeline(this, ClampTime(Time(point.X)));
        }
        e.Handled = true;
    }

    private void BeginDrag(Drag value)
    {
        drag = value;
        if (value.Kind == DragKind.Scrub) Delegate?.TimelineDidBeginScrub(this);
        else document.BeginGesture();
        if (CaptureMouse()) autoScroll.Start();
        else EndDrag();
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        var point = e.GetPosition(this);
        hover = point.X;
        DrawPosition(RenderSize);
        if (drag is not null) DragAt(point);
        else UpdateCursor(point);
    }

    private void UpdateCursor(Point point)
    {
        var hit = HitItem(point);
        bool trim = LaneRect(Lane.Clip).Contains(point) &&
            Math.Min(Math.Abs(point.X - X(document.Project.TrimStart)), Math.Abs(point.X - X(document.Project.TrimEnd))) < 8;
        Cursor = trim || hit is { Edge: not Edge.Body } ? Cursors.SizeWE : hit is null ? Cursors.Arrow : Cursors.Hand;
    }

    protected override void OnMouseLeave(MouseEventArgs e)
    {
        hover = null;
        DrawPosition(RenderSize);
    }

    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
    {
        EndDrag();
        if (IsMouseCaptured) ReleaseMouseCapture();
        UpdateCursor(e.GetPosition(this));
    }

    protected override void OnLostMouseCapture(MouseEventArgs e) => EndDrag();

    private void EndDrag()
    {
        autoScroll.Stop();
        if (drag is not { } current) return;
        drag = null;
        if (current.Kind == DragKind.Scrub) Delegate?.TimelineDidEndScrub(this);
        else document.EndGesture();
    }

    private void AutoScrollDrag()
    {
        if (drag is null || Scroll is not { } scroll) return;
        var pointer = Mouse.GetPosition(scroll);
        var offset = pointer.X < 12 ? Math.Max(-32, pointer.X - 12) :
            pointer.X > scroll.ViewportWidth - 12 ? Math.Min(32, pointer.X - scroll.ViewportWidth + 12) : 0;
        var destination = Math.Clamp(scroll.HorizontalOffset + offset, 0, scroll.ScrollableWidth);
        if (destination == scroll.HorizontalOffset) return;
        scroll.ScrollToHorizontalOffset(destination);
        DragAt(new Point(pointer.X + destination, pointer.Y + scroll.VerticalOffset));
    }

    private void DragAt(Point point)
    {
        if (drag is not { } current) return;
        var time = ClampTime(Time(point.X));
        if (current.Kind == DragKind.Scrub) { Delegate?.Timeline(this, time); return; }

        if (current.Kind is DragKind.TrimStart or DragKind.TrimEnd)
        {
            var snapped = ClampTime(Snap(time, null));
            var minimum = Math.Min(.1, document.Duration);
            bool start = current.Kind == DragKind.TrimStart;
            document.Edit(VideoEditChange.Timing | VideoEditChange.Render, p =>
            {
                if (start) p.TrimStart = Math.Max(0, Math.Min(snapped, p.TrimEnd - minimum));
                else p.TrimEnd = Math.Min(document.Duration, Math.Max(snapped, p.TrimStart + minimum));
            });
            Delegate?.Timeline(this, start ? document.Project.TrimStart : document.Project.TrimEnd);
            return;
        }

        var item = current.Item!;
        double from = item.Start, to = item.End;
        if (current.Edge == Edge.Body)
        {
            var length = to - from;
            var desiredStart = time - current.Grab;
            from = Snap(desiredStart, item.Selection);
            var snappedEnd = Snap(from + length, item.Selection);
            var endDistance = Math.Abs(snappedEnd - (from + length));
            if (endDistance > .0001 && endDistance < Math.Abs(from - desiredStart) + .0001) from = snappedEnd - length;
            from = Math.Clamp(from, 0, Math.Max(0, document.Duration - (item.IsPoint ? .01 : length)));
            to = from + length;
        }
        else if (current.Edge == Edge.Start) from = Math.Min(Snap(time, item.Selection), to - .2);
        else to = Math.Max(Snap(time, item.Selection), from + .2);
        ApplyRange(item.Selection, ClampTime(from), ClampTime(to), current.Edge);
    }

    private double ClampTime(double time) => Math.Clamp(time, 0, document.Duration);

    public static double Snap(double time, double pointsPerSecond, IEnumerable<double> candidates)
    {
        var distance = 7 / pointsPerSecond;
        var best = time;
        foreach (var candidate in candidates)
        {
            var gap = Math.Abs(candidate - time);
            if (gap >= distance) continue;
            best = candidate;
            distance = gap;
        }
        return best;
    }

    private double Snap(double time, VideoSelection? excluded)
    {
        IEnumerable<double> Candidates()
        {
            yield return Delegate?.TimelineCurrentTime(this) ?? -1;
            yield return document.Project.TrimStart;
            yield return document.Project.TrimEnd;
            yield return 0;
            yield return document.Duration;
            foreach (var item in Items)
            {
                if (item.Selection == excluded) continue;
                yield return item.Start;
                yield return item.End;
            }
        }
        return Snap(time, EffectivePointsPerSecond, Candidates());
    }

    private void ApplyRange(VideoSelection selection, double start, double end, Edge edge)
    {
        if (end < start) return;
        document.Edit(VideoEditChange.Segments | VideoEditChange.Render | VideoEditChange.Timing, p =>
        {
            var id = selection.Id;
            switch (selection)
            {
                case VideoSelection.Zoom when p.Zooms.Find(s => s.Id == id) is { } z:
                    (z.StartTime, z.EndTime) = Resolve(start, end, edge, p.Zooms.Where(s => s.Id != id).Select(s => (s.StartTime, s.EndTime)), (z.StartTime, z.EndTime));
                    break;
                case VideoSelection.Speed when p.Speeds.Find(s => s.Id == id) is { } speed:
                    (speed.StartTime, speed.EndTime) = Resolve(start, end, edge, p.Speeds.Where(s => s.Id != id).Select(s => (s.StartTime, s.EndTime)), (speed.StartTime, speed.EndTime));
                    break;
                case VideoSelection.Cut when p.Cuts.Find(s => s.Id == id) is { } cut: (cut.StartTime, cut.EndTime) = (start, end); break;
                case VideoSelection.Freeze when p.Freezes.Find(s => s.Id == id) is { } freeze: freeze.AtTime = start; break;
                case VideoSelection.Censor when p.Censors.Find(s => s.Id == id) is { } censor: (censor.StartTime, censor.EndTime) = (start, end); break;
                case VideoSelection.Text when p.Texts.Find(s => s.Id == id) is { } text: (text.StartTime, text.EndTime) = (start, end); break;
                case VideoSelection.Caption:
                    int index = p.Captions.FindIndex(s => s.Id == id);
                    if (index >= 0)
                    {
                        var caption = p.Captions[index];
                        (caption.StartTime, caption.EndTime) = (start, end);
                        p.Captions[index] = caption;
                    }
                    break;
            }
        });
    }

    public static (double Start, double End) Resolve(double start, double end, Edge edge,
        IEnumerable<(double Start, double End)> others, (double Start, double End) fallback)
    {
        var neighbors = others.ToArray();
        if (!neighbors.Any(r => r.Start < end - .0001 && r.End > start + .0001)) return (start, end);
        return edge switch
        {
            Edge.Start => (Math.Max(start, neighbors.Select(r => r.End).Where(t => t <= end && t <= fallback.End + .0001).DefaultIfEmpty(start).Max()), end),
            Edge.End => (start, Math.Min(end, neighbors.Select(r => r.Start).Where(t => t >= start && t >= fallback.Start - .0001).DefaultIfEmpty(end).Min())),
            _ => fallback
        };
    }

    protected override void OnMouseRightButtonUp(MouseButtonEventArgs e)
    {
        var point = e.GetPosition(this);
        if (HitItem(point) is { } hit)
        {
            document.Select(hit.Item.Selection);
            if (Delegate is not null) VideoEditorStyle.ShowMenu(this, Delegate.Menu(hit.Item.Selection), point);
        }
        else
        {
            var time = ClampTime(Time(point.X));
            VideoEditorStyle.ShowMenu(this, new List<NativeMenuItem>
            {
                new(L("Add Zoom Here"), () => Delegate?.Timeline(this, Lane.Zoom, time), "plus.magnifyingglass"),
                new(L("Add Cut Here"), () => Delegate?.Timeline(this, Lane.Edits, time), "scissors"),
                new(L("Add Text Here"), () => Delegate?.Timeline(this, Lane.Overlays, time), "textformat")
            }, point);
        }
        e.Handled = true;
    }

    protected override void OnMouseWheel(MouseWheelEventArgs e)
    {
        if ((Keyboard.Modifiers & (ModifierKeys.Control | ModifierKeys.Alt)) == 0) return;
        Zoom(Math.Pow(1.1, e.Delta / 120.0), e.GetPosition(this).X);
        e.Handled = true;
    }

    public void Zoom(double factor, double anchorX)
    {
        if (Scroll is not { } scroll) return;
        var time = Time(anchorX);
        var visibleOffset = anchorX - scroll.HorizontalOffset;
        var next = Math.Max(FitPointsPerSecond, Math.Min(400, EffectivePointsPerSecond * factor));
        PointsPerSecond = next <= FitPointsPerSecond * 1.001 ? 0 : next;
        OnZoomChange?.Invoke();
        scroll.UpdateLayout();
        scroll.ScrollToHorizontalOffset(Math.Max(0, X(time) - visibleOffset));
        RequestThumbnailsIfNeeded();
    }

    public void RevealPlayhead(double time)
    {
        if (PointsPerSecond <= 0 || Scroll is not { } scroll) return;
        var x = X(time);
        if (x > scroll.HorizontalOffset + scroll.ViewportWidth - 40 || x < scroll.HorizontalOffset)
            scroll.ScrollToHorizontalOffset(Math.Max(0, x - 60));
    }

    public void TearDown()
    {
        if (tornDown) return;
        tornDown = true;
        EndDrag();
        lifetime.Cancel();
        lifetime.Dispose();
        document.RemoveObserver(observer);
    }
}

public sealed class VideoTimelineGutter : FrameworkElement
{
    public VideoTimelineView? Timeline { get; set; }

    public VideoTimelineGutter() { Width = 38; ClipToBounds = true; }

    protected override void OnRender(DrawingContext drawing)
    {
        drawing.DrawRectangle(VideoEditorStyle.Panel.ToBrush(), null, new Rect(RenderSize));
        if (Timeline is not { } timeline) return;
        var offset = timeline.Scroll?.VerticalOffset ?? 0;
        foreach (var (lane, rect) in timeline.LaneLayout)
        {
            var symbol = lane switch
            {
                VideoTimelineView.Lane.Clip => "film",
                VideoTimelineView.Lane.Zoom => "plus.magnifyingglass",
                VideoTimelineView.Lane.Edits => "scissors",
                VideoTimelineView.Lane.Overlays => "textformat",
                _ => "captions.bubble"
            };
            var y = rect.Top - offset + Math.Min(rect.Height, VideoTimelineView.LaneHeight) / 2;
            SymbolIcons.Draw(drawing, symbol, new Rect((ActualWidth - 12) / 2, y - 6, 12, 12), VideoEditorStyle.TextTertiary.ToBrush());
        }
    }
}
