using System.Diagnostics;
using System.Windows.Controls.Primitives;
using System.Windows.Interop;

namespace Winshot;

public partial class OverlayView
{
    public const double InjectedCopyWindow = .25;
    private Point pointer;
    private Point mouseDownPoint;
    private bool leftDown;
    private bool rightDown;
    private bool hoverFromMouse;
    private bool pendingDoubleClickCopy;
    private int? doubleClickUndoBaseline;
    private bool keyboardMove;
    private Key keyboardMoveKey;
    private long lastMouseUpAt;
    private DispatcherTimer? annotationLongPress;
    private bool isToolbarMoveDragActive;
    private static readonly Lazy<Cursor> SamplerCursor = new(() => MakeCursor("eyedropper"));

    private static Cursor MakeCursor(string symbol)
    {
        var bitmap = SymbolIcons.Render(symbol, 32, Colors.White, paddingFraction: .08);
        byte[] png = BitmapUtil.EncodePng(bitmap);
        using var stream = new MemoryStream();
        using (var writer = new BinaryWriter(stream, System.Text.Encoding.UTF8, leaveOpen: true))
        {
            writer.Write((ushort)0);
            writer.Write((ushort)2);
            writer.Write((ushort)1);
            writer.Write((byte)32);
            writer.Write((byte)32);
            writer.Write((ushort)0);
            writer.Write((ushort)2);
            writer.Write((ushort)29);
            writer.Write(png.Length);
            writer.Write(22);
            writer.Write(png);
        }
        stream.Position = 0;
        try { return new Cursor(stream); }
        catch (ArgumentException) { return Cursors.Cross; }
    }

    protected override void OnMouseDown(MouseButtonEventArgs e)
    {
        base.OnMouseDown(e);
        if (e.Handled || IsScrollCapturing || IsRecognizingText)
            return;
        var point = e.GetPosition(this);
        pointer = point;
        if (e.ChangedButton == MouseButton.Right)
        {
            RightMouseDown(point, Keyboard.Modifiers);
            e.Handled = true;
            return;
        }
        if (e.ChangedButton == MouseButton.Middle)
        {
            if (EffectiveZoom > 1 && PointIsInSelection(point))
                BeginPan(point);
            else
                ToggleSelectionMoveMode();
            e.Handled = true;
            return;
        }
        if (e.ChangedButton != MouseButton.Left)
            return;

        Focus();
        if (isAnchoredSelecting)
        {
            UpdateSelection(point, Keyboard.Modifiers);
            FinishSelection();
            e.Handled = true;
            return;
        }

        if (HandleTopChromeClick(point))
        {
            e.Handled = true;
            return;
        }

        leftDown = true;
        mouseDownPoint = point;
        CaptureMouse();
        if (colorWheel.IsVisible && colorWheel.IsSticky)
        {
            ApplyColorWheelChoice(point);
        }
        else if (State == SelectionState.Idle)
        {
            var handle = HitTestHandle(point, RemoteSelectionRect);
            if (handle != ResizeHandle.None)
                BeginResize(handle, point, remote: true);
            else if (!HasSelectionArea(RemoteSelectionRect))
            {
                QuerySnapTarget(point);
                BeginSelection(point);
            }
        }
        else if (State == SelectionState.Selected)
        {
            bool inside = PointIsInSelection(point);
            bool doubleClickEnabled = !IsEditorMode && !IsRecording && Defaults.Bool("doubleClickToCopy", true);
            if (e.ClickCount >= 2 && doubleClickEnabled
                && HitTestAnnotation(ViewToCanvas(point))?.Tool != AnnotationTool.Text)
            {
                if (inside)
                    pendingDoubleClickCopy = true;
                else
                {
                    doubleClickUndoBaseline = null;
                    leftDown = false;
                    ReleaseMouseCapture();
                    OverlayDelegate?.OverlayViewDidConfirm();
                }
            }
            else
            {
                doubleClickUndoBaseline = e.ClickCount == 1 && inside && doubleClickEnabled ? UndoStack.Count : null;
                SelectedMouseDown(point, e.ClickCount);
            }
        }
        e.Handled = true;
    }

    private void SelectedMouseDown(Point point, int clicks)
    {
        CommitTextFieldIfNeeded();
        var handle = ShouldAllowSelectionResize() ? HitTestHandle(point, SelectionRect) : ResizeHandle.None;
        var modifiers = Keyboard.Modifiers;
        if (handle != ResizeHandle.None && !HitAnnotationControls(point, begin: false))
        {
            BeginResize(handle, point);
            return;
        }
        if (PointIsInSelection(point) || CurrentTool == AnnotationTool.ColorSampler && !StartsInSelectionMoveMode && !IsRecording)
        {
            if (Keyboard.IsKeyDown(Key.Space) && EffectiveZoom > 1)
                BeginPan(point);
            else if (IsRecording || StartsInSelectionMoveMode)
                BeginResize(ResizeHandle.Move, point);
            else
            {
                var canvasPoint = ViewToCanvas(point);
                StartAnnotation(AdjustPointForEditor(canvasPoint), modifiers, clicks);
                if (CurrentTool is AnnotationTool.Pencil or AnnotationTool.Marker && !modifiers.HasFlag(ModifierKeys.Alt)
                    && ActiveAnnotation != null && HitTestAnnotation(canvasPoint) != null)
                    ScheduleAnnotationLongPress(canvasPoint);
            }
        }
        else if (CurrentTool != AnnotationTool.Crop && !modifiers.HasFlag(ModifierKeys.Alt)
            && !StartsInSelectionMoveMode && PointHitsAnnotationInteraction(ViewToCanvas(point)))
        {
            StartAnnotation(AdjustPointForEditor(ViewToCanvas(point)), modifiers, clicks);
        }
    }

    private void ScheduleAnnotationLongPress(Point point)
    {
        annotationLongPress ??= new DispatcherTimer();
        annotationLongPress.Stop();
        annotationLongPress.Interval = TimeSpan.FromMilliseconds(500);
        annotationLongPress.Tick -= HandleAnnotationLongPress;
        annotationLongPress.Tick += HandleAnnotationLongPress;
        annotationDragStart = point;
        annotationLongPress.Start();
    }

    private void HandleAnnotationLongPress(object? sender, EventArgs args)
    {
        annotationLongPress?.Stop();
        if (leftDown && HitTestAnnotation(annotationDragStart) is { } annotation)
        {
            ActiveAnnotation = null;
            SelectAnnotations([annotation]);
            BeginAnnotationManipulation(annotationDragStart);
        }
    }

    private void BeginPan(Point point)
    {
        panStart = point;
        panAnchor = ZoomAnchorView;
        CaptureMouse();
        Cursor = Cursors.SizeAll;
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        base.OnMouseMove(e);
        pointer = e.GetPosition(this);
        hoverFromMouse = true;
        if (e.StylusDevice?.GetStylusPoints(this) is { Count: > 0 } points)
            CurrentPressure = points[^1].PressureFactor;
        else
            CurrentPressure = 1;

        var modifiers = Keyboard.Modifiers;
        if (colorWheel.IsVisible && (rightDown || colorWheel.IsSticky))
        {
            colorWheel.UpdateHover(pointer);
            DrawLive();
            return;
        }
        if (pendingDoubleClickCopy && (pointer - mouseDownPoint).Length > 3)
        {
            pendingDoubleClickCopy = false;
            doubleClickUndoBaseline = UndoStack.Count;
            SelectedMouseDown(mouseDownPoint, 1);
        }
        if (panStart is { } start)
        {
            ZoomAnchorView = panAnchor + (pointer - start);
            return;
        }
        if ((leftDown || keyboardMove || isToolbarMoveDragActive) && resizeHandle != ResizeHandle.None)
        {
            ResizeSelection(pointer, modifiers);
            return;
        }
        if (State == SelectionState.Selecting && (leftDown || isAnchoredSelecting))
        {
            UpdateSelection(pointer, modifiers);
            return;
        }
        if (leftDown)
        {
            var canvasPoint = AdjustPointForEditor(ViewToCanvas(pointer));
            if ((pointer - mouseDownPoint).Length > 3)
                annotationLongPress?.Stop();
            if (manipulationSnapshots != null)
                MoveSelectedAnnotations(canvasPoint, modifiers);
            else if (lassoStart is { } anchor)
            {
                lassoRect = new Rect(anchor, pointer);
                DrawLive();
            }
            else if (selectionDragCropStart is { } cropStart)
            {
                cropPreviewRect = new Rect(cropStart, pointer);
                DrawLive();
            }
            else if (ActiveAnnotation != null)
                UpdateAnnotation(canvasPoint, modifiers.HasFlag(ModifierKeys.Shift));
            return;
        }

        if (State == SelectionState.Idle)
            QuerySnapTarget(pointer);
        else if (State == SelectionState.Selected && !IsRecording)
            UpdateToolPreview(pointer);
        UpdateCursorForPoint(pointer);
    }

    protected override void OnMouseUp(MouseButtonEventArgs e)
    {
        base.OnMouseUp(e);
        var point = e.GetPosition(this);
        if (e.ChangedButton == MouseButton.Right && rightDown)
        {
            RightMouseUp(point);
            e.Handled = true;
            return;
        }
        if (panStart != null && e.ChangedButton is MouseButton.Left or MouseButton.Middle)
        {
            panStart = null;
            ReleaseMouseCapture();
            UpdateCursorForPoint(point);
        }
        if (e.ChangedButton != MouseButton.Left || !leftDown && !isToolbarMoveDragActive)
            return;

        leftDown = isToolbarMoveDragActive = false;
        annotationLongPress?.Stop();
        ReleaseMouseCapture();
        lastMouseUpAt = Stopwatch.GetTimestamp();
        if (pendingDoubleClickCopy)
        {
            pendingDoubleClickCopy = false;
            ActiveAnnotation = null;
            int baseline = doubleClickUndoBaseline ?? UndoStack.Count;
            doubleClickUndoBaseline = null;
            while (UndoStack.Count > baseline)
                Undo();
            InvalidateAnnotationCaches();
            OverlayDelegate?.OverlayViewDidConfirm();
        }
        else if (resizeHandle != ResizeHandle.None)
        {
            if (resizingRemote)
            {
                ResizeSelection(point, Keyboard.Modifiers);
                OverlayDelegate?.OverlayViewRemoteSelectionDidFinish(RemoteSelectionFullRect);
            }
            resizeHandle = ResizeHandle.None;
            resizingRemote = false;
            boundarySnapGuideX = boundarySnapGuideY = null;
            DrawLive();
        }
        else if (State == SelectionState.Selecting && !isAnchoredSelecting)
        {
            UpdateSelection(point, Keyboard.Modifiers);
            FinishSelection();
        }
        else if (manipulationSnapshots != null)
        {
            CommitAnnotationManipulationUndo();
        }
        else if (lassoStart != null)
        {
            Rect area = ToCanvasRect(lassoRect);
            if (HasArea(area))
                SelectAnnotations(selectedAnnotations.Concat(Annotations.Where(item => item.IsMovable && area.IntersectsWith(item.BoundingRect))));
            lassoStart = null;
            lassoRect = default;
            DrawLive();
        }
        else if (selectingText)
        {
            selectingText = false;
            var canvasPoint = ViewToCanvas(point);
            var textFrame = new Rect(annotationDragStart, canvasPoint);
            ShowTextField(annotationDragStart, existingFrame: textFrame.Width > 5 && textFrame.Height > 5 ? textFrame : default);
        }
        else if (selectionDragCropStart != null)
        {
            var crop = cropPreviewRect;
            selectionDragCropStart = null;
            cropPreviewRect = default;
            if (HasArea(crop) && crop.Width > 5 && crop.Height > 5)
                CommitCrop(crop);
            DrawLive();
        }
        else
        {
            FinishAnnotation();
        }
        spaceRepositioning = false;
        UpdateCursorForPoint(point);
        e.Handled = true;
    }

    public void RightMouseDown(Point point, ModifierKeys modifiers = ModifierKeys.None)
    {
        if (isAnchoredSelecting)
        {
            UpdateSelection(point, modifiers);
            FinishSelection();
            return;
        }
        if (State == SelectionState.Idle)
        {
            QuerySnapTarget(point);
            BeginSelection(point, anchored: true);
            return;
        }
        if (!PointIsInSelection(point) || IsRecording)
            return;

        var canvasPoint = ViewToCanvas(point);
        if (HitTestAnnotation(canvasPoint) is { Tool: AnnotationTool.Line or AnnotationTool.Arrow } annotation)
        {
            PushPropertyChangeUndo(annotation, annotation.Clone());
            AddAnchorPoint(annotation, canvasPoint);
            SelectAnnotations([annotation]);
            RefreshAnnotations(rebuildToolbar: false);
            return;
        }
        if (StartsInSelectionMoveMode)
            return;

        rightDown = true;
        colorWheel.Show(point);
        colorWheel.IsSticky = modifiers.HasFlag(ModifierKeys.Control);
        if (!colorWheel.IsSticky)
            CaptureMouse();
        DrawLive();
    }

    internal void RightMouseUp(Point point)
    {
        rightDown = false;
        if (colorWheel.IsVisible && !colorWheel.IsSticky)
        {
            colorWheel.UpdateHover(point);
            if (colorWheel.HoveredColor != null)
                ApplyColorWheelChoice(point);
            else
            {
                // Released without dragging to a color (a trackpad tap, say):
                // keep the wheel open so the next click picks one.
                colorWheel.IsSticky = true;
                DrawLive();
            }
        }
        ReleaseMouseCapture();
    }

    internal ColorWheelRenderer ColorWheel => colorWheel;

    internal void ApplyColorWheelChoice(Point point)
    {
        colorWheel.UpdateHover(point);
        if (colorWheel.HoveredColor is { } color)
        {
            CurrentColor = color;
            TextEditor.ApplyColorToLiveText(color);
            EditSelectedAnnotations(item => item.Color = OpacityAppliedColor(item.Tool));
        }
        colorWheel.Dismiss();
        DrawLive();
    }

    protected override void OnMouseLeave(MouseEventArgs e)
    {
        base.OnMouseLeave(e);
        hoverFromMouse = false;
        if (IsMouseCaptured || isAnchoredSelecting)
            return;
        cursorCanvasPoint = null;
        hoveredAnnotation = null;
        DrawLive();
    }

    public void UpdateCursorForCurrentTool()
    {
        if (IsMouseOver || hoverFromMouse)
            UpdateCursorForPoint(Mouse.GetPosition(this));
    }

    public void UpdateCursorForPoint(Point point)
    {
        if (UpdateCursorForChrome(point))
            return;
        var handle = resizeHandle != ResizeHandle.None ? resizeHandle
            : ShouldAllowSelectionResize() ? HitTestHandle(point, State == SelectionState.Selected ? SelectionRect : RemoteSelectionRect)
            : ResizeHandle.None;
        if (handle != ResizeHandle.None)
        {
            Cursor = handle switch
            {
                ResizeHandle.TopLeft or ResizeHandle.BottomRight => Cursors.SizeNWSE,
                ResizeHandle.TopRight or ResizeHandle.BottomLeft => Cursors.SizeNESW,
                ResizeHandle.Left or ResizeHandle.Right => Cursors.SizeWE,
                ResizeHandle.Top or ResizeHandle.Bottom => Cursors.SizeNS,
                _ => Cursors.SizeAll
            };
            return;
        }

        if (State != SelectionState.Selected
            || !PointIsInSelection(point) && CurrentTool != AnnotationTool.ColorSampler && !HitAnnotationControls(point, begin: false))
        {
            Cursor = IsEditorMode ? Cursors.Arrow : Cursors.Cross;
            return;
        }
        if (StartsInSelectionMoveMode || IsRecording)
            Cursor = Cursors.SizeAll;
        else if (CurrentTool == AnnotationTool.ColorSampler)
            Cursor = SamplerCursor.Value;
        else if (CurrentTool == AnnotationTool.Text)
            Cursor = Cursors.IBeam;
        else if (CurrentTool == AnnotationTool.Select)
            Cursor = HitTestAnnotation(ViewToCanvas(point)) != null ? Cursors.SizeAll : Cursors.Arrow;
        else
            Cursor = ToolHandlers.GetValueOrDefault(CurrentTool)?.CursorForCanvas(this) ?? Cursors.Cross;
    }

    private void ToggleSelectionMoveMode()
    {
        if (State != SelectionState.Selected || IsEditorMode || IsRecording)
            return;
        moveModeEnabledForCapture = !StartsInSelectionMoveMode;
        hasChosenCaptureTool = false;
        SelectAnnotations([]);
        RebuildToolbarLayout();
        UpdateCursorForCurrentTool();
    }

    public bool CanStartKeyboardMoveSelection() => State == SelectionState.Selected && TextEditView == null
        && !IsEditorMode && !IsScrollCapturing && resizeHandle == ResizeHandle.None;

    public bool StartKeyboardMoveSelection()
    {
        if (!CanStartKeyboardMoveSelection())
            return false;
        keyboardMove = true;
        BeginResize(ResizeHandle.Move, Mouse.GetPosition(this));
        UpdateCursorForCurrentTool();
        return true;
    }

    private void EndKeyboardMoveSelection()
    {
        keyboardMove = false;
        resizeHandle = ResizeHandle.None;
        boundarySnapGuideX = boundarySnapGuideY = null;
        UpdateCursorForCurrentTool();
        DrawLive();
    }

    private void ClearInteractionState()
    {
        annotationLongPress?.Stop();
        leftDown = rightDown = keyboardMove = isToolbarMoveDragActive = pendingDoubleClickCopy = false;
        lastMouseUpAt = 0;
        doubleClickUndoBaseline = null;
        manipulationSnapshots = null;
        pendingDeselect = hoveredAnnotation = null;
        lassoStart = selectionDragCropStart = null;
        cropPreviewRect = lassoRect = default;
        autoMeasureVertical = null;
        autoMeasurePreview = loupePreview = null;
        cursorCanvasPoint = null;
        colorWheel.Dismiss();
        selectingText = false;
    }
}
