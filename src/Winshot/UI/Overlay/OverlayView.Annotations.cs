using System.Runtime.InteropServices;

namespace Winshot;

public partial class OverlayView : AnnotationCanvas
{
    private const string AnnotationPasteboardType = "com.sw33tlie.macshot.annotations";
    private readonly List<Annotation> selectedAnnotations = [];
    private Annotation? SelectedAnnotation => selectedAnnotations.Count == 1 ? selectedAnnotations[0] : null;
    private Annotation? hoveredAnnotation;
    private Annotation? pendingDeselect;
    private List<(Annotation Annotation, Annotation Snapshot)>? manipulationSnapshots;
    private Point annotationDragStart;
    private ResizeHandle annotationHandle;
    private int waypointIndex = -1;
    private bool rotatingAnnotation;
    private bool movingLoupeSource;
    private bool resizingLoupeSource;
    private bool didMoveAnnotation;
    private Point? lassoStart;
    private Rect lassoRect;
    private DateTime lastNudge;
    private Vector manipulationOffset;
    private Annotation? autoMeasurePreview;
    private bool? autoMeasureVertical;
    private byte[]? cachedSampler;
    private int samplerStride;
    private Point? cursorCanvasPoint;
    private Annotation? loupePreview;
    private bool selectingText;
    private readonly ColorWheelRenderer colorWheel = new();
    private static readonly Pen AnnotationControlPen = MakePen(Colors.White.WithAlpha(.4), 1);
    private static readonly Brush ControlButtonBrush = ColorExtensions.White(.12, .94).ToBrush();
    private static readonly Pen DeleteBorder = MakePen(ColorExtensions.RGBA(.9, .3, .3, .9), 1.5);
    private static readonly Brush DeleteIconBrush = ColorExtensions.RGBA(1, .4, .4, 1).ToBrush();
    private static readonly Pen BatchDeleteBorder = MakePen(Colors.White.WithAlpha(.08), .5);
    private FormattedText? batchDeleteLabel;
    private int batchDeleteCount;
    private static readonly Pen PencilPreviewBorder = MakePen(Colors.White.WithAlpha(.6), 1);
    private static readonly Pen PencilPreviewInset = MakePen(Colors.Black.WithAlpha(.3), .5);
    private Brush pencilPreviewBrush = Brushes.Transparent;
    private Brush markerPreviewBrush = Brushes.Transparent;
    private Pen markerPreviewBorder = WhitePen;
    private (Color Color, double Opacity, bool Smart) cursorPreviewStyle;

    private Dictionary<AnnotationTool, AnnotationToolHandler>? toolHandlers;
    private Dictionary<AnnotationTool, AnnotationToolHandler> ToolHandlers => toolHandlers ??=
        new AnnotationToolHandler[]
        {
            new PencilToolHandler(), new MarkerToolHandler(), new LineToolHandler(), new ArrowToolHandler(),
            new RectangleToolHandler(), new FilledRectangleToolHandler(), new EllipseToolHandler(), new PixelateToolHandler(),
            new LoupeToolHandler(), new MeasureToolHandler(), new NumberToolHandler(), new StampToolHandler(), new HighlightToolHandler()
        }.ToDictionary(handler => handler.Tool);

    public Annotation? HitTestAnnotation(Point canvasPoint) =>
        Annotations.FindLast(annotation => annotation.IsMovable && annotation.HitTest(canvasPoint, 8 / EffectiveZoom));

    public bool PointHitsAnnotationInteraction(Point canvasPoint) => HitTestAnnotation(canvasPoint) != null
        || HitAnnotationControls(CanvasToView(canvasPoint), begin: false);

    public void SelectAnnotations(IEnumerable<Annotation> selection)
    {
        var list = selection.Where(Annotations.Contains).Distinct().ToList();
        if (selectedAnnotations.SequenceEqual(list))
            return;
        selectedAnnotations.Clear();
        selectedAnnotations.AddRange(list);
        if (SelectedAnnotation is { } item)
        {
            toolOptionsRow.Rebuild(item);
            if (item.Tool == AnnotationTool.Text)
                TextEditor.RestoreState(item);
        }
        else
        {
            toolOptionsRow.ClearEditingAnnotation();
        }
        if (ShowToolbars)
            RebuildToolbarLayout();
        DrawLive();
    }

    internal void StartAnnotation(Point canvasPoint, ModifierKeys modifiers, int clicks)
    {
        if (IsRecording)
            return;
        bool drawThrough = CurrentTool != AnnotationTool.Select && modifiers.HasFlag(ModifierKeys.Alt);
        var viewPoint = CanvasToView(canvasPoint);
        if (!drawThrough && CurrentTool != AnnotationTool.ColorSampler && HitAnnotationControls(viewPoint, begin: true))
            return;

        bool combine = modifiers.HasFlag(ModifierKeys.Control);
        bool freehand = CurrentTool is AnnotationTool.Pencil or AnnotationTool.Marker;
        if (!drawThrough && CurrentTool != AnnotationTool.ColorSampler && (!freehand || combine || selectedAnnotations.Count > 1)
            && HitTestAnnotation(canvasPoint) is { } annotation)
        {
            if (clicks >= 2 && annotation.Tool == AnnotationTool.Text)
            {
                EditTextAnnotation(annotation);
                return;
            }
            if (combine && selectedAnnotations.Contains(annotation))
                pendingDeselect = annotation;
            else if (combine)
                SelectAnnotations(selectedAnnotations.Append(annotation));
            else if (!selectedAnnotations.Contains(annotation))
                SelectAnnotations([annotation]);
            BeginAnnotationManipulation(canvasPoint);
            return;
        }

        if (combine || CurrentTool == AnnotationTool.Select)
        {
            if (!combine)
                SelectAnnotations([]);
            lassoStart = viewPoint;
            lassoRect = default;
            DrawLive();
            return;
        }
        if (CurrentTool != AnnotationTool.ColorSampler && !CaptureDrawRect.Contains(canvasPoint))
            return;

        SelectAnnotations([]);
        if (autoMeasurePreview != null && CurrentTool == AnnotationTool.Measure)
        {
            CommitAnnotation(autoMeasurePreview);
            MeasureLineCommitted(autoMeasurePreview);
            autoMeasurePreview = null;
            return;
        }

        switch (CurrentTool)
        {
            case AnnotationTool.Text:
                selectingText = true;
                annotationDragStart = canvasPoint;
                return;
            case AnnotationTool.ColorSampler:
                CopySampledColor(canvasPoint);
                return;
            case AnnotationTool.Crop when IsEditorMode:
                selectionDragCropStart = viewPoint;
                return;
        }

        DrawingCursorPoint = canvasPoint;
        if (ToolHandlers.TryGetValue(CurrentTool == AnnotationTool.Blur ? AnnotationTool.Pixelate : CurrentTool, out var handler))
        {
            ActiveAnnotation = handler.Start(canvasPoint, this);
            if (CurrentTool == AnnotationTool.Blur && ActiveAnnotation != null)
                ActiveAnnotation.CensorMode = CensorMode.Blur;
        }
    }

    internal void UpdateAnnotation(Point canvasPoint, bool shift)
    {
        if (spaceRepositioning && ActiveAnnotation != null)
        {
            ActiveAnnotation.Move(canvasPoint.X - lastSelectionPointer.X, canvasPoint.Y - lastSelectionPointer.Y);
            lastSelectionPointer = canvasPoint;
            DrawLive();
            return;
        }

        if (ToolHandlers.TryGetValue(CurrentTool == AnnotationTool.Blur ? AnnotationTool.Pixelate : CurrentTool, out var handler))
            handler.Update(canvasPoint, shift, this);
        if (ActiveAnnotation?.Tool == AnnotationTool.Highlight)
            DrawCommittedAnnotations();
        DrawLive();
    }

    internal void FinishAnnotation()
    {
        if (ActiveAnnotation == null)
            return;
        if (ToolHandlers.TryGetValue(CurrentTool == AnnotationTool.Blur ? AnnotationTool.Pixelate : CurrentTool, out var handler))
            handler.Finish(this);
        ActiveAnnotation = null;
        SnapGuideX = SnapGuideY = null;
        RefreshAnnotations(rebuildToolbar: true);
    }

    public void CommitAnnotation(Annotation annotation)
    {
        Annotations.Add(annotation);
        PushUndo(new UndoEntry.Added(annotation));
        if (annotation.Tool == AnnotationTool.Number)
            NumberCounter++;
        RefreshAnnotations(rebuildToolbar: true);
    }

    internal void BeginAnnotationManipulation(Point point)
    {
        manipulationSnapshots = TakeSnapshots(selectedAnnotations);
        annotationDragStart = point;
        manipulationOffset = default;
        didMoveAnnotation = false;
        DrawCommittedAnnotations();
        DrawLive();
    }

    internal void MoveSelectedAnnotations(Point point, ModifierKeys modifiers)
    {
        if (manipulationSnapshots is not { Count: > 0 } snapshots)
            return;
        var delta = point - annotationDragStart;
        if (!didMoveAnnotation && delta.Length * EffectiveZoom < 2)
            return;
        didMoveAnnotation = true;
        if (SelectedAnnotation is { } selected && (waypointIndex >= 0 || annotationHandle != ResizeHandle.None
            || rotatingAnnotation || movingLoupeSource || waypointIndex == -2))
        {
            var before = snapshots[0].Snapshot;
            selected.CopyProperties(before);
            selected.SourceImage = CaptureSourceImage ?? ScreenshotImage;
            selected.SourceImageBounds = CaptureDrawRect;
            if (rotatingAnnotation)
            {
                Point center = Center(before.BoundingRect);
                var from = annotationDragStart - center;
                var to = point - center;
                double angle = before.Rotation + Math.Atan2(to.Y, to.X) - Math.Atan2(from.Y, from.X);
                if (modifiers.HasFlag(ModifierKeys.Shift))
                    angle = Math.Round(angle / (Math.PI / 12)) * Math.PI / 12;
                selected.Rotation = angle;
            }
            else if (movingLoupeSource && before.LoupeSourceRect is { } source)
            {
                if (resizingLoupeSource)
                {
                    var distance = (point - Center(source)).Length;
                    selected.LoupeMagnification = Math.Clamp(before.LoupeLensSquareRect.Width / Math.Max(2, distance * 2), 1.1, 6);
                    selected.SyncLoupeSourceToMagnification();
                    source = selected.LoupeSourceRect ?? source;
                    source.Offset(Center(before.LoupeSourceRect.Value) - Center(source));
                }
                else
                {
                    source.Offset(delta);
                }
                selected.LoupeSourceRect = source;
                selected.BakeLoupe();
            }
            else if (waypointIndex == -2)
            {
                selected.ControlPoint = point;
            }
            else if (waypointIndex >= 0)
            {
                var waypoints = before.Waypoints.ToList();
                if (waypointIndex < waypoints.Count)
                {
                    waypoints[waypointIndex] = modifiers.HasFlag(ModifierKeys.Alt) ? point : SnapPoint(point, selected);
                    selected.StartPoint = waypoints[0];
                    selected.EndPoint = waypoints[^1];
                    selected.AnchorPoints = waypoints.Count > 2 ? waypoints : null;
                    selected.ControlPoint = null;
                }
            }
            else
            {
                var original = before.BoundingRect;
                if (before.SupportsRotation && before.Rotation != 0)
                    delta = Rotate(delta, -before.Rotation);
                var target = HandlePoint(annotationHandle, original) + delta;
                var resize = ResizeRect(original, annotationHandle, target,
                    modifiers.HasFlag(ModifierKeys.Shift) ? original.Width / Math.Max(1, original.Height) : null, 1);
                UpdateAnnotationGeometry(selected, before, resize);
            }
        }
        else
        {
            if (!modifiers.HasFlag(ModifierKeys.Alt))
            {
                var origin = snapshots[0].Snapshot.BoundingRect;
                delta = SnapPoint(origin.TopLeft + delta, snapshots[0].Annotation) - origin.TopLeft;
            }

            var incremental = delta - manipulationOffset;
            foreach (var (annotation, _) in snapshots)
                annotation.Move(incremental.X, incremental.Y);
            manipulationOffset = delta;
        }
        DrawLive();
    }

    private static void UpdateAnnotationGeometry(Annotation item, Annotation original, Rect next)
    {
        var prior = original.BoundingRect;
        Point Map(Point point) => new(
            next.X + (point.X - prior.X) * next.Width / Math.Max(1, prior.Width),
            next.Y + (point.Y - prior.Y) * next.Height / Math.Max(1, prior.Height));

        item.StartPoint = Map(original.StartPoint);
        item.EndPoint = Map(original.EndPoint);
        if (original.Points is { } points)
            item.Points = points.Select(Map).ToList();
        if (original.AnchorPoints is { } anchors)
            item.AnchorPoints = anchors.Select(Map).ToList();
        if (original.ControlPoint is { } control)
            item.ControlPoint = Map(control);
        if (item.Tool == AnnotationTool.Text)
        {
            item.TextDrawRect = next;
            item.ReRenderTextImage();
        }
        else if (item.Tool == AnnotationTool.Loupe)
        {
            item.SyncLoupeSourceToMagnification();
            item.BakeLoupe();
        }
        else if (item.Tool is AnnotationTool.Pixelate or AnnotationTool.Blur)
        {
            // Stretching the old effect would show the wrong pixels: the translucent preview stands in until the
            // resize ends and the effect is applied again (as in macshot).
            item.BakedBlurNSImage = null;
        }
    }

    /// <summary>Applies a moved or resized censor or loupe again to what is now under it.</summary>
    private void RebakeEffect(Annotation annotation)
    {
        if (annotation.Tool is AnnotationTool.Pixelate or AnnotationTool.Blur)
        {
            annotation.SourceImage = CaptureSourceImage ?? ScreenshotImage;
            annotation.SourceImageBounds = CaptureDrawRect;
            annotation.BakedBlurNSImage = null;
            annotation.BakePixelate();
        }
        else if (annotation.Tool == AnnotationTool.Loupe)
        {
            annotation.BakeLoupe();
        }
    }

    internal void CommitAnnotationManipulationUndo()
    {
        var snapshots = manipulationSnapshots;
        manipulationSnapshots = null;
        rotatingAnnotation = movingLoupeSource = resizingLoupeSource = false;
        waypointIndex = -1;
        annotationHandle = ResizeHandle.None;
        SnapGuideX = SnapGuideY = null;
        if (snapshots != null && didMoveAnnotation)
        {
            foreach (var (annotation, _) in snapshots)
                RebakeEffect(annotation);
            if (snapshots.Count == 1)
                PushPropertyChangeUndo(snapshots[0].Annotation, snapshots[0].Snapshot);
            else
                PushUndo(new UndoEntry.AnnotationsChange(snapshots));
            if (IsEditorMode)
                ExpandCanvasToFitAnnotations();
        }
        else if (pendingDeselect != null)
        {
            SelectAnnotations(selectedAnnotations.Where(annotation => !ReferenceEquals(annotation, pendingDeselect)));
        }
        pendingDeselect = null;
        didMoveAnnotation = false;
        RefreshAnnotations(rebuildToolbar: true);
    }

    public void NudgeSelectedAnnotations(Vector delta)
    {
        if (selectedAnnotations.Count == 0)
            return;

        var now = DateTime.UtcNow;
        if (now - lastNudge > TimeSpan.FromMilliseconds(400) || UndoStack.LastOrDefault() is not UndoEntry.AnnotationsChange last
            || !last.AnnotationSnapshots.Select(pair => pair.Annotation).SequenceEqual(selectedAnnotations))
            PushUndo(new UndoEntry.AnnotationsChange(TakeSnapshots(selectedAnnotations)));
        lastNudge = now;
        foreach (var annotation in selectedAnnotations)
        {
            annotation.Move(delta.X, delta.Y);
            RebakeEffect(annotation);
        }
        RefreshAnnotations(rebuildToolbar: false);
    }

    private void DrawAnnotationControls(DrawingContext dc)
    {
        if (selectedAnnotations.Count == 0 && hoveredAnnotation is { } hover)
            dc.DrawRectangle(null, AnnotationControlPen, ToViewRect(hover.BoundingRect));
        if (selectedAnnotations.Count == 0)
            return;

        foreach (var annotation in selectedAnnotations)
        {
            var box = AnnotationControlBox(annotation);
            if (!box.IsEmpty && !HasWaypoints(annotation))
            {
                dc.PushTransform(new RotateTransform(annotation.Rotation * 180 / Math.PI, Center(box).X, Center(box).Y));
                dc.DrawRectangle(null, annotationAccentPen, box);
                dc.Pop();
            }
        }

        if (SelectedAnnotation is { } item)
        {
            var box = AnnotationControlBox(item);
            if (HasWaypoints(item))
            {
                var waypoints = item.Waypoints;
                for (int i = 0; i < waypoints.Count; i++)
                {
                    if (item.Tool != AnnotationTool.Number || i != 0)
                        DrawControlHandle(dc, CanvasToView(WaypointPosition(item, i)), i == 0 || i == waypoints.Count - 1 ? 5 : 4,
                            fill: accentBrush, border: WhitePen);
                }
                if (item.Tool is AnnotationTool.Line or AnnotationTool.Arrow && waypoints.Count == 2)
                    DrawControlHandle(dc, CanvasToView(BendPoint(item)), 4, fill: accentBrush, border: WhitePen);
            }
            else if (HasArea(box))
            {
                if (item.Tool is not (AnnotationTool.Pencil or AnnotationTool.Marker))
                {
                    foreach (var handle in Handles)
                        DrawControlHandle(dc, RotatedHandle(item, HandlePoint(handle, box), box), 4, Brushes.White, annotationAccentPen);
                }

                if (item.SupportsRotation)
                {
                    var top = RotatedHandle(item, HandlePoint(ResizeHandle.Top, box), box);
                    var knob = RotationKnob(item, box);
                    dc.DrawLine(AnnotationControlPen, top, knob);
                    DrawControlButton(dc, knob, "arrow.triangle.2.circlepath", Brushes.White, annotationAccentPen);
                }
            }

            if (item.Tool == AnnotationTool.Loupe && item.LoupeSourceRect is { } source)
            {
                var src = ToViewRect(source);
                dc.DrawEllipse(null, WhitePen, Center(src), src.Width / 2, src.Height / 2);
                DrawControlHandle(dc, LoupeSourceHandle(item, src), 6, Brushes.White, annotationAccentPen);
            }
            if (item.Tool == AnnotationTool.Text && TextEditButton(item) is { } editPoint)
                DrawControlButton(dc, editPoint, "pencil", Brushes.White, annotationAccentPen);
        }

        if (AnnotationDeleteRect() is { } delete)
        {
            if (selectedAnnotations.Count > 1)
            {
                dc.DrawRoundedRectangle(ControlButtonBrush, BatchDeleteBorder, delete, 14, 14);
                SymbolIcons.Draw(dc, "trash", new Rect(delete.Left + 12, delete.Top + 7.5, 13, 13), DeleteIconBrush);
                if (batchDeleteLabel != null)
                    dc.DrawText(batchDeleteLabel, new Point(delete.Left + 30, Center(delete).Y - batchDeleteLabel.Height / 2));
            }
            else
            {
                DrawControlButton(dc, Center(delete), "xmark", DeleteIconBrush, DeleteBorder);
            }
        }
    }

    private static void DrawControlHandle(DrawingContext dc, Point center, double radius, Brush fill, Pen border) =>
        dc.DrawEllipse(fill, border, center, radius - .5, radius - .5);

    private static void DrawControlButton(DrawingContext dc, Point center, string symbol, Brush icon, Pen border)
    {
        dc.DrawEllipse(ControlButtonBrush, border, center, 10.25, 10.25);
        SymbolIcons.Draw(dc, symbol, new Rect(center.X - 4.5, center.Y - 4.5, 9, 9), icon);
    }

    private Rect AnnotationControlBox(Annotation item)
    {
        var box = ToViewRect(item.BoundingRect);
        if (!box.IsEmpty)
            box.Inflate(4, 4);
        return box;
    }

    private static Point RotatedHandle(Annotation item, Point point, Rect box) =>
        item.SupportsRotation && item.Rotation != 0 ? Center(box) + Rotate(point - Center(box), item.Rotation) : point;

    private static Point RotationKnob(Annotation item, Rect box) =>
        RotatedHandle(item, HandlePoint(ResizeHandle.Top, box) - new Vector(0, 20), box);

    private static Vector Rotate(Vector vector, double radians) =>
        new(vector.X * Math.Cos(radians) - vector.Y * Math.Sin(radians),
            vector.X * Math.Sin(radians) + vector.Y * Math.Cos(radians));

    private static Point BendPoint(Annotation item) => item.ControlPoint ?? item.StartPoint + (item.EndPoint - item.StartPoint) / 2;

    private static Point WaypointPosition(Annotation item, int i)
    {
        if (item.Tool == AnnotationTool.Number && i == 1 && (item.EndPoint - item.StartPoint).Length <= 4)
            return item.StartPoint + new Vector(1, 1) / Math.Sqrt(2) * (16 + item.StrokeWidth * 3);
        return item.Waypoints[i];
    }

    private Point LoupeSourceHandle(Annotation item, Rect source)
    {
        var center = Center(source);
        var direction = Center(ToViewRect(item.LoupeLensSquareRect)) - center;
        if (direction.LengthSquared < 1e-6)
            direction = new Vector(1, 0);
        direction.Normalize();
        return center + direction * Math.Min(source.Width, source.Height) / 2;
    }

    private Point? TextEditButton(Annotation item)
    {
        var box = AnnotationControlBox(item);
        return box.IsEmpty ? null : new Point(box.Right + 17, box.Top + 37);
    }

    private Rect? AnnotationDeleteRect()
    {
        if (selectedAnnotations.Count == 0)
            return null;
        Rect union = Rect.Empty;
        foreach (var annotation in selectedAnnotations)
            union.Union(AnnotationControlBox(annotation));
        if (union.IsEmpty)
            return null;
        if (selectedAnnotations.Count == 1)
            return new Rect(union.Right + 6, union.Top, 22, 22);
        if (batchDeleteCount != selectedAnnotations.Count || batchDeleteLabel == null)
        {
            batchDeleteCount = selectedAnnotations.Count;
            batchDeleteLabel = UIFonts.Text($"{L("Delete")} {batchDeleteCount}", 13, Colors.White, 500,
                pixelsPerDip: VisualTreeHelper.GetDpi(this).PixelsPerDip);
        }
        double width = 42 + batchDeleteLabel.Width;
        return new Rect(Center(union).X - width / 2, union.Bottom + 8, width, 28);
    }

    internal bool HitAnnotationControls(Point viewPoint, bool begin)
    {
        if (AnnotationDeleteRect() is { } delete && delete.Contains(viewPoint))
        {
            if (begin)
                DeleteSelectedAnnotations();
            return true;
        }
        if (SelectedAnnotation is not { } annotation)
            return false;
        Point canvasPoint = ViewToCanvas(viewPoint);
        var box = AnnotationControlBox(annotation);
        if (annotation.Tool == AnnotationTool.Text && TextEditButton(annotation) is { } edit
            && (edit - viewPoint).LengthSquared <= 121)
        {
            if (begin)
                EditTextAnnotation(annotation);
            return true;
        }
        if (annotation.Tool == AnnotationTool.Loupe && annotation.LoupeSourceRect is { } source)
        {
            bool resize = (LoupeSourceHandle(annotation, ToViewRect(source)) - viewPoint).LengthSquared <= 64;
            if (resize || source.Contains(canvasPoint))
            {
                if (begin)
                {
                    movingLoupeSource = true;
                    resizingLoupeSource = resize;
                    BeginAnnotationManipulation(canvasPoint);
                }
                return true;
            }
        }
        if (HasWaypoints(annotation))
        {
            var points = annotation.Waypoints;
            for (int i = 0; i < points.Count; i++)
            {
                if ((CanvasToView(WaypointPosition(annotation, i)) - viewPoint).LengthSquared > 49)
                    continue;
                if (begin)
                {
                    waypointIndex = i;
                    BeginAnnotationManipulation(canvasPoint);
                }
                return true;
            }
            if (annotation.Tool is AnnotationTool.Line or AnnotationTool.Arrow && points.Count == 2
                && (CanvasToView(BendPoint(annotation)) - viewPoint).LengthSquared <= 36)
            {
                if (begin)
                {
                    waypointIndex = -2;
                    BeginAnnotationManipulation(canvasPoint);
                }
                return true;
            }
            return false;
        }

        if (!HasArea(box))
            return false;
        var handle = ResizeHandle.None;
        if (annotation.Tool is not (AnnotationTool.Pencil or AnnotationTool.Marker))
        {
            foreach (var side in Handles)
            {
                if ((RotatedHandle(annotation, HandlePoint(side, box), box) - viewPoint).LengthSquared > 36)
                    continue;
                handle = side;
                break;
            }
        }
        bool rotate = annotation.SupportsRotation && (RotationKnob(annotation, box) - viewPoint).LengthSquared <= 121;
        if (!rotate && handle == ResizeHandle.None)
            return false;
        if (begin)
        {
            annotationHandle = handle;
            rotatingAnnotation = rotate;
            BeginAnnotationManipulation(canvasPoint);
        }
        return true;
    }

    private static bool HasWaypoints(Annotation annotation) =>
        annotation.Tool is AnnotationTool.Line or AnnotationTool.Arrow or AnnotationTool.Measure or AnnotationTool.Number;

    private static void AddAnchorPoint(Annotation annotation, Point point)
    {
        var points = annotation.Waypoints.ToList();
        int index = 1;
        double distance = double.PositiveInfinity;
        Point projected = point;
        for (int i = 1; i < points.Count; i++)
        {
            var start = points[i - 1];
            var direction = points[i] - start;
            double fraction = direction.LengthSquared < .001 ? .5 : Vector.Multiply(point - start, direction) / direction.LengthSquared;
            double candidate = (start + Math.Clamp(fraction, 0, 1) * direction - point).LengthSquared;
            if (candidate >= distance)
                continue;
            distance = candidate;
            index = i;
            projected = start + Math.Clamp(fraction, .05, .95) * direction;
        }

        if (points.Count < 2)
            return;
        points.Insert(index, projected);
        annotation.AnchorPoints = points;
        annotation.ControlPoint = null;
    }

    public Point SnapPoint(Point point, Annotation? excluding = null)
    {
        SnapGuideX = SnapGuideY = null;
        if (!Defaults.Bool("snapGuidesEnabled", true))
            return point;

        double xDistance = 5 / EffectiveZoom, yDistance = xDistance;
        AddRect(SelectionRect);
        foreach (var annotation in Annotations)
        {
            if (!ReferenceEquals(annotation, excluding) && (manipulationSnapshots == null || !selectedAnnotations.Contains(annotation)))
                AddRect(annotation.BoundingRect);
        }

        return new Point(SnapGuideX ?? point.X, SnapGuideY ?? point.Y);

        void AddRect(Rect rect)
        {
            if (rect.IsEmpty)
                return;
            SnapX(rect.Left);
            SnapX(rect.Right);
            SnapX(Center(rect).X);
            SnapY(rect.Top);
            SnapY(rect.Bottom);
            SnapY(Center(rect).Y);
        }
        void SnapX(double x)
        {
            double distance = Math.Abs(x - point.X);
            if (distance > xDistance)
                return;
            xDistance = distance;
            SnapGuideX = x;
        }
        void SnapY(double y)
        {
            double distance = Math.Abs(y - point.Y);
            if (distance > yDistance)
                return;
            yDistance = distance;
            SnapGuideY = y;
        }
    }

    private void DeleteSelectedAnnotations()
    {
        foreach (var annotation in selectedAnnotations)
        {
            int index = Annotations.IndexOf(annotation);
            if (index < 0)
                continue;
            RemoveForHistory(annotation);
            PushUndo(new UndoEntry.Deleted(annotation, index));
        }
        SelectAnnotations([]);
        RefreshAnnotations(rebuildToolbar: true);
    }

    private void EditSelectedAnnotations(Action<Annotation> change, Predicate<Annotation>? filter = null)
    {
        var affected = selectedAnnotations.Where(item => filter?.Invoke(item) != false).ToList();
        if (affected.Count == 0)
            return;
        var previous = TakeSnapshots(affected);
        PushUndo(new UndoEntry.AnnotationsChange(previous));
        foreach (var annotation in affected)
            change(annotation);
        RefreshAnnotations(rebuildToolbar: false);
    }

    public void CopySelectedAnnotations()
    {
        if (selectedAnnotations.Count == 0)
            return;
        try
        {
            if (AnnotationSerializer.Encode(selectedAnnotations) is { } data)
                Clipboard.SetData(AnnotationPasteboardType, data);
        }
        catch (ExternalException ex)
        {
            Log.Warn(ex.Message);
        }
    }

    public void PasteAnnotations()
    {
        try
        {
            if (Clipboard.GetData(AnnotationPasteboardType) is byte[] bytes
                && AnnotationSerializer.Decode(bytes) is { } decoded)
                InsertAnnotationCopies(decoded);
        }
        catch (ExternalException ex)
        {
            Log.Warn(ex.Message);
        }
    }

    public void DuplicateSelectedAnnotations() => InsertAnnotationCopies(selectedAnnotations);

    private void InsertAnnotationCopies(IEnumerable<Annotation> source)
    {
        var duplicates = source.Select(annotation => annotation.Clone()).ToList();
        if (duplicates.Count == 0)
            return;
        var group = duplicates.Count > 1 ? Guid.NewGuid() : (Guid?)null;
        foreach (var item in duplicates)
        {
            item.GroupID = group;
            item.Move(10, 10);
            Annotations.Add(item);
            PushUndo(new UndoEntry.Added(item));
            if (item.Tool == AnnotationTool.Number)
                NumberCounter++;
        }
        if (StartsInSelectionMoveMode)
            CurrentTool = AnnotationTool.Select;
        SelectAnnotations(duplicates);
        RefreshAnnotations(rebuildToolbar: true);
    }

    public bool PasteImageFromClipboard()
    {
        try
        {
            if (Clipboard.GetImage() is not { } image || !HasArea(SelectionRect))
                return false;
            if (!image.IsFrozen)
                image.Freeze();
            var size = BitmapUtil.PointSize(image);
            double scale = Math.Min(1, Math.Min(SelectionRect.Width / size.Width, SelectionRect.Height / size.Height));
            var center = Center(SelectionRect);
            var halfSize = new Vector(size.Width * scale / 2, size.Height * scale / 2);
            var stamp = new Annotation(AnnotationTool.Stamp, center - halfSize, center + halfSize, Colors.White, 0)
            {
                StampImage = image,
                IsCaptureStamp = true
            };
            CommitAnnotation(stamp);
            SelectAnnotations([stamp]);
            return true;
        }
        catch (ExternalException)
        {
            return false;
        }
    }

    private void ShowTextField(Point point, Rect existingFrame = default)
    {
        TextEditor.Show(this, point, CurrentColor, null, existingFrame, this);
        RebuildToolbarLayout();
    }

    private void EditTextAnnotation(Annotation annotation)
    {
        CommitTextFieldIfNeeded();
        TextEditor.Edit(this, annotation, this);
        RebuildToolbarLayout();
    }

    public void CommitTextFieldIfNeeded()
    {
        if (TextEditor.IsEditing)
        {
            TextEditor.Commit(this);
            RefreshAnnotations(rebuildToolbar: true);
        }
    }

    public void CancelTextEditing()
    {
        if (TextEditor.IsEditing)
            TextEditor.Cancel(this);
    }

    /// <summary>
    /// Where the tool's cursor preview is drawn, or null while it is hidden. The pencil and marker previews follow
    /// <see cref="DrawingCursorPoint"/>, which a finished stroke moves to its last point, as in macshot: the pointer
    /// isn't tracked during a stroke, so its last hover position is where the stroke began.
    /// </summary>
    internal Point? ToolPreviewPoint
    {
        get
        {
            if (cursorCanvasPoint is not { } point || ActiveAnnotation != null || StartsInSelectionMoveMode
                || State != SelectionState.Selected)
                return null;
            if (CurrentTool is AnnotationTool.Pencil or AnnotationTool.Marker)
                point = DrawingCursorPoint;
            return SelectionRect.Contains(point) ? point : null;
        }
    }

    private void DrawToolPreview(DrawingContext dc)
    {
        if (ToolPreviewPoint is not { } point)
            return;

        switch (CurrentTool)
        {
            case AnnotationTool.Pencil:
                UpdateCursorPreviewStyle();
                double pencilRadius = Math.Max(CurrentStrokeWidth / 2, 2);
                dc.DrawEllipse(pencilPreviewBrush, null, point, pencilRadius, pencilRadius);
                dc.DrawEllipse(null, PencilPreviewBorder, point, pencilRadius + .5, pencilRadius + .5);
                dc.DrawEllipse(null, PencilPreviewInset, point, pencilRadius - .5, pencilRadius - .5);
                break;
            case AnnotationTool.Marker:
                UpdateCursorPreviewStyle();
                double height = Math.Max(1, CurrentMarkerSize * 6);
                if (SmartMarkerEnabled)
                {
                    if (ToolHandlers.GetValueOrDefault(AnnotationTool.Marker) is MarkerToolHandler marker
                        && marker.TextLineHeight(point, this) is { } detected)
                        height = detected;
                    double width = Math.Min(height * .55, 14);
                    dc.DrawRoundedRectangle(markerPreviewBrush, markerPreviewBorder,
                        new Rect(point.X - width / 2, point.Y - height / 2, width, height), width / 2, width / 2);
                }
                else
                {
                    dc.DrawEllipse(markerPreviewBrush, markerPreviewBorder, point, height / 2, height / 2);
                }
                break;
            case AnnotationTool.Stamp when CurrentStampImage is { } stamp:
                dc.PushOpacity(.5);
                dc.DrawImage(stamp, new Rect(point.X - CurrentStampSize / 2, point.Y - CurrentStampSize / 2, CurrentStampSize, CurrentStampSize));
                dc.Pop();
                break;
            case AnnotationTool.Loupe:
                loupePreview?.Draw(dc);
                break;
        }

        if (selectionDragCropStart != null && HasArea(cropPreviewRect))
            dc.DrawRectangle(null, WhitePen, ToCanvasRect(cropPreviewRect));
    }

    private void UpdateCursorPreviewStyle()
    {
        var style = (CurrentColor, CurrentColorOpacity, SmartMarkerEnabled);
        if (cursorPreviewStyle == style)
            return;
        cursorPreviewStyle = style;
        pencilPreviewBrush = OpacityAppliedColor(AnnotationTool.Pencil).ToBrush();
        markerPreviewBrush = CurrentColor.WithAlpha(SmartMarkerEnabled ? .45 : .35).ToBrush();
        markerPreviewBorder = MakePen(CurrentColor.WithAlpha(SmartMarkerEnabled ? .8 : .7), 1);
    }

    internal void UpdateToolPreview(Point viewPoint)
    {
        var point = ViewToCanvas(viewPoint);
        cursorCanvasPoint = point;
        DrawingCursorPoint = point;
        hoveredAnnotation = CurrentTool == AnnotationTool.Select ? HitTestAnnotation(point) : null;
        if (CurrentTool == AnnotationTool.Loupe && SelectionRect.Contains(point))
        {
            loupePreview ??= new Annotation(AnnotationTool.Loupe, point, point, CurrentLoupeOutlineColor, CurrentLoupeSize);
            double half = CurrentLoupeSize / 2;
            loupePreview.StartPoint = point - new Vector(half, half);
            loupePreview.EndPoint = point + new Vector(half, half);
            loupePreview.SourceImage = ScreenshotImage;
            loupePreview.SourceImageBounds = CaptureDrawRect;
            loupePreview.LoupeMagnification = CurrentLoupeMagnification;
            loupePreview.LoupeOutlineEnabled = CurrentLoupeOutlineEnabled;
            loupePreview.SyncLoupeSourceToMagnification();
        }
        if (autoMeasureVertical is { } vertical)
            autoMeasurePreview = ComputeAutoMeasure(point, vertical);
        DrawLive();
    }

    private bool TryGetSampleLocation(Point point, out int x, out int y)
    {
        x = y = 0;
        if (ScreenshotImage is not { } image || !HasArea(CaptureDrawRect) || !CaptureDrawRect.Contains(point))
            return false;
        x = Math.Clamp((int)((point.X - CaptureDrawRect.X) * image.PixelWidth / CaptureDrawRect.Width), 0, image.PixelWidth - 1);
        y = Math.Clamp((int)((point.Y - CaptureDrawRect.Y) * image.PixelHeight / CaptureDrawRect.Height), 0, image.PixelHeight - 1);
        cachedSampler ??= BitmapUtil.GetBgraPixels(image, out samplerStride);
        return true;
    }

    private Color SamplePixel(int x, int y)
    {
        int i = y * samplerStride + x * 4;
        var pixels = cachedSampler!;
        return Color.FromRgb(pixels[i + 2], pixels[i + 1], pixels[i]);
    }

    private void CopySampledColor(Point point)
    {
        if (!TryGetSampleLocation(point, out int x, out int y))
            return;
        var color = SamplePixel(x, y);
        var hex = $"#{color.R:X2}{color.G:X2}{color.B:X2}";
        try
        {
            Clipboard.SetText(hex);
            ShowOverlayError(LF("Copied %@", hex), isError: false);
        }
        catch (ExternalException ex)
        {
            Log.Warn(ex.Message);
        }
    }

    private void DrawColorSampler(DrawingContext dc, Point point)
    {
        if (!TryGetSampleLocation(point, out int x, out int y) || ScreenshotImage is not { } image)
            return;
        const int radius = 5;
        const int cell = 8;
        const int size = (2 * radius + 1) * cell;
        var start = point + new Vector(18, 18);
        if (start.X + size > CaptureDrawRect.Right)
            start.X = point.X - size - 18;
        if (start.Y + size + 24 > CaptureDrawRect.Bottom)
            start.Y = point.Y - size - 36;
        var frame = new Rect(start.X, start.Y, size, size + 20);
        dc.DrawRoundedRectangle(helperPillBrush, WhitePen, frame, 4, 4);
        for (int row = -radius; row <= radius; row++)
        for (int column = -radius; column <= radius; column++)
        {
            var color = SamplePixel(Math.Clamp(x + column, 0, image.PixelWidth - 1), Math.Clamp(y + row, 0, image.PixelHeight - 1));
            dc.DrawRectangle(color.ToBrush(), null, new Rect(start.X + (column + radius) * cell, start.Y + (row + radius) * cell, cell, cell));
        }
        dc.DrawRectangle(null, WhitePen, new Rect(start.X + radius * cell, start.Y + radius * cell, cell, cell));
        var pixel = SamplePixel(x, y);
        var text = UIFonts.Text($"#{pixel.R:X2}{pixel.G:X2}{pixel.B:X2}", 11, Colors.White, 500, mono: true);
        dc.DrawText(text, new Point(start.X + (size - text.Width) / 2, start.Y + size + 2));
    }

    private Annotation? ComputeAutoMeasure(Point point, bool vertical)
    {
        if (!TryGetSampleLocation(point, out int x, out int y) || ScreenshotImage is not { } image)
            return null;
        int at = vertical ? y : x, limit = vertical ? image.PixelHeight : image.PixelWidth;
        int first = at, last = at;
        var reference = SamplePixel(x, y);
        while (first > 0 && Matches(first - 1))
            first--;
        while (last + 1 < limit && Matches(last + 1))
            last++;
        var drawRect = CaptureDrawRect;
        var start = ToCanvas(first);
        var end = ToCanvas(last);
        if (CurrentMeasureClampToSelection && SelectionRect.Contains(point))
        {
            start = ClampPoint(start, SelectionRect);
            end = ClampPoint(end, SelectionRect);
        }
        return new Annotation(AnnotationTool.Measure, start, end, OpacityAppliedColor(AnnotationTool.Measure), CurrentStrokeWidth)
        {
            MeasureCalibration = MeasureCalibration,
            MeasureInPoints = CurrentMeasureInPoints
        };

        bool Matches(int index)
        {
            var sampled = vertical ? SamplePixel(x, index) : SamplePixel(index, y);
            return Math.Abs(sampled.R - reference.R) + Math.Abs(sampled.G - reference.G) + Math.Abs(sampled.B - reference.B) <= 30;
        }
        Point ToCanvas(int index) => new(drawRect.Left + (vertical ? x : index) * drawRect.Width / image.PixelWidth,
            drawRect.Top + (vertical ? index : y) * drawRect.Height / image.PixelHeight);
    }

    private static Point ClampPoint(Point point, Rect bounds) =>
        new(Math.Clamp(point.X, bounds.Left, bounds.Right), Math.Clamp(point.Y, bounds.Top, bounds.Bottom));
}
