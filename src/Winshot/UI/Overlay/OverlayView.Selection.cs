namespace Winshot;

public partial class OverlayView
{
    public enum ResizeHandle { None, TopLeft, TopRight, BottomLeft, BottomRight, Top, Bottom, Left, Right, Move }

    public bool AutoEnterRecordingMode { get; set; }
    public bool AutoOCRMode { get; set; }
    public bool AutoTranslateOverlayMode { get; set; }
    public string? AutoTranslateOverlayLang { get; set; }
    public bool AutoQuickSaveMode { get; set; }
    public bool AutoScrollCaptureMode { get; set; }
    public bool AutoConfirmMode { get; set; }
    public bool IsAutoConfirmingSelection { get; private set; }
    public double? LockedAspect { get; set; }
    public bool KeepRatioForNextCaptures
    {
        get => Defaults.Bool("keepAspectRatio");
        set => Defaults.Set("keepAspectRatio", value);
    }

    public bool ResolutionUnitIsPoints
    {
        get => Defaults.Bool("resolutionUnitIsPoints");
        set => Defaults.Set("resolutionUnitIsPoints", value);
    }

    private const double HandleSize = 10;
    private Point selectionStart;
    private Point lastSelectionPointer;
    private bool isAnchoredSelecting;
    private bool spaceRepositioning;
    private Rect spaceResizeRect;
    private Point spaceResizeAnchor;
    private Rect selectionBeforeDrag;
    private ResizeHandle resizeHandle;
    private bool resizingRemote;
    private bool hasChosenCaptureTool;
    private bool moveModeEnabledForCapture;
    private bool StartsInSelectionMoveMode => !IsEditorMode && !IsRecording && !IsScrollCapturing
        && moveModeEnabledForCapture && !hasChosenCaptureTool;
    public const string StartCapturesInMoveModeKey = "startCapturesInMoveMode";
    public static bool StartCapturesInMoveModeSetting => Defaults.Bool(StartCapturesInMoveModeKey);
    private bool HasPendingSelectionAction => AutoOCRMode || AutoQuickSaveMode || AutoScrollCaptureMode || AutoConfirmMode;
    private int PreSelectionKind => Defaults.Integer("preSelectionResolutionPresetKind");
    private double? PreSelectionRatio => PreSelectionKind switch
    {
        0 => KeepRatioForNextCaptures ? ValidRatio(Defaults.Double("keepAspectRatioValue")) : null,
        2 => ValidRatio(Defaults.Double("preSelectionResolutionPresetAspect")),
        _ => null
    };
    private static double? ValidRatio(double value) => value > 0 && double.IsFinite(value) ? value : null;
    private static bool HasArea(Rect rect) => !rect.IsEmpty && rect.Width > 0 && rect.Height > 0;
    private static bool HasSelectionArea(Rect rect) => HasArea(rect) && rect.Width >= 1 && rect.Height >= 1;

    public void BeginSelection(Point point, bool anchored = false)
    {
        if (!ShouldAllowNewSelection())
            return;
        moveModeEnabledForCapture = StartCapturesInMoveModeSetting;
        hasChosenCaptureTool = false;
        State = SelectionState.Selecting;
        selectionStart = lastSelectionPointer = point;
        isAnchoredSelecting = anchored;
        ClearWindowSnap();
        ShowToolbars = false;
        OverlayDelegate?.OverlayViewDidBeginSelection();
        UpdateSelection(point);
    }

    public void UpdateSelection(Point point, ModifierKeys modifiers = ModifierKeys.None)
    {
        if (State != SelectionState.Selecting)
            return;

        if (spaceRepositioning)
            selectionStart += point - lastSelectionPointer;

        if (PreSelectionKind == 3)
        {
            var size = new Size(Math.Max(1, Defaults.Integer("preSelectionResolutionPresetWidth")) / CaptureRenderScale,
                Math.Max(1, Defaults.Integer("preSelectionResolutionPresetHeight")) / CaptureRenderScale);
            ChangeSelection(FitCenteredRect(point, size));
        }
        else
        {
            bool square = modifiers.HasFlag(ModifierKeys.Shift);
            double? ratio = PreSelectionRatio;
            var original = point;
            boundarySnapGuideX = boundarySnapGuideY = null;
            if (!spaceRepositioning && ratio == null && !square && CanBoundarySnap(modifiers))
                point = SnapMovingPoint(point, selectionStart);

            var rect = RectFromDrag(selectionStart, point, ratio, square);
            ChangeSelection(spaceRepositioning ? BoundarySnappedMovedRect(rect, modifiers) : rect);
            point = original;
        }

        lastSelectionPointer = point;
    }

    public static Rect RectFromDrag(Point start, Point end, double? aspect = null, bool square = false)
    {
        double dx = end.X - start.X, dy = end.Y - start.Y;
        double width = Math.Max(1, Math.Abs(dx)), height = Math.Max(1, Math.Abs(dy));
        if (aspect is > 0 && double.IsFinite(aspect.Value))
        {
            if (Math.Abs(dx) / height > aspect.Value)
                width = Math.Max(1, Math.Abs(dy) * aspect.Value);
            else
                height = Math.Max(1, Math.Abs(dx) / aspect.Value);
        }
        else if (square)
        {
            width = height = Math.Min(width, height);
        }

        return new Rect(start.X + (dx > 0 ? 0 : -width), start.Y + (dy > 0 ? 0 : -height), width, height);
    }

    public void FinishSelection()
    {
        if (State != SelectionState.Selecting)
            return;

        bool anchored = isAnchoredSelecting;
        isAnchoredSelecting = spaceRepositioning = false;
        boundarySnapGuideX = boundarySnapGuideY = null;
        if (SelectionRect.Width > 5 || SelectionRect.Height > 5 || PreSelectionKind == 3)
        {
            LockedAspect = PreSelectionRatio;
        }
        else if (SnapModeSetting != SnapMode.Off && HoveredSnapRect is { } candidate && HasArea(candidate))
        {
            SelectionRect = candidate;
            SelectionIsWindowSnap = SnapModeSetting == SnapMode.Window;
            SnappedWindowID = SelectionIsWindowSnap ? HoveredSnapWindowID : null;
            CaptureSnappedWindow();
        }
        else
        {
            SelectionRect = Bounds;
        }

        HoveredSnapRect = null;
        CompleteSelection(notifyFinish: true, allowDetach: !anchored);
    }

    private void CompleteSelection(bool notifyFinish, bool allowDetach = false)
    {
        if (State == SelectionState.Idle)
        {
            moveModeEnabledForCapture = !warmingCaptureRendering && StartCapturesInMoveModeSetting;
            hasChosenCaptureTool = false;
        }

        State = SelectionState.Selected;
        bool opensEditor = allowDetach && Defaults.Bool("openEditorAfterSelection") && !HasPendingSelectionAction
            && !AutoTranslateOverlayMode && !AutoEnterRecordingMode;
        ShowToolbars = !HasPendingSelectionAction && !opensEditor;
        DrawAllSelectionDependentLayers();
        if (notifyFinish)
            OverlayDelegate?.OverlayViewDidFinishSelection(SelectionRect);
        RunPendingSelectionActions();
        if (opensEditor && State == SelectionState.Selected)
            OverlayDelegate?.OverlayViewDidRequestDetach();
    }

    private void RunPendingSelectionActions()
    {
        if (AutoEnterRecordingMode)
        {
            AutoEnterRecordingMode = false;
            OverlayDelegate?.OverlayViewDidRequestEnterRecordingMode();
        }

        if (AutoOCRMode)
        {
            AutoOCRMode = false;
            OverlayDelegate?.OverlayViewDidRequestOCR();
        }

        if (AutoTranslateOverlayMode)
        {
            AutoTranslateOverlayMode = false;
            var language = AutoTranslateOverlayLang ?? TranslationService.TargetLanguage;
            AutoTranslateOverlayLang = null;
            TranslateEnabled = true;
            _ = PerformTranslate(language);
        }

        if (AutoQuickSaveMode)
        {
            AutoQuickSaveMode = false;
            OverlayDelegate?.OverlayViewDidRequestQuickSave();
        }

        if (AutoScrollCaptureMode)
        {
            AutoScrollCaptureMode = false;
            OverlayDelegate?.OverlayViewDidRequestScrollCapture(SelectionRect);
        }

        if (AutoConfirmMode)
        {
            AutoConfirmMode = false;
            IsAutoConfirmingSelection = true;
            try
            {
                OverlayDelegate?.OverlayViewDidConfirm();
            }
            finally
            {
                IsAutoConfirmingSelection = false;
            }
        }
    }

    public void ApplySelection(Rect rect)
    {
        if (!HasArea(rect))
            return;
        ClearWindowSnap();
        SelectionRect = rect;
        selectionStart = rect.TopLeft;
        CompleteSelection(notifyFinish: false);
    }

    public void ApplyFullScreenSelection()
    {
        if (!HasArea(Bounds))
            return;
        ClearWindowSnap();
        SelectionRect = Bounds;
        selectionStart = Bounds.TopLeft;
        CompleteSelection(notifyFinish: true);
    }

    public void ClearSelection()
    {
        State = SelectionState.Idle;
        SelectionRect = RemoteSelectionRect = RemoteSelectionFullRect = default;
        isAnchoredSelecting = spaceRepositioning = resizingRemote = false;
        resizeHandle = ResizeHandle.None;
        boundarySnapGuideX = boundarySnapGuideY = null;
        ClearWindowSnap();
        ShowToolbars = false;
        DrawAllSelectionDependentLayers();
    }

    private void ChangeSelection(Rect rect, bool notify = true)
    {
        bool changed = SelectionRect != rect;
        SelectionRect = rect;
        DrawChrome();
        DrawLive();
        if (changed)
        {
            UpdateAnnotationClip();
            CachedCompositedImage = null;
            InvalidateBeautifyPreview();
            InvalidateHighlightLayer();
            RepositionToolbars();
            if (notify)
                OverlayDelegate?.OverlayViewSelectionDidChange(rect);
        }
    }

    private void DrawAllSelectionDependentLayers()
    {
        if (IsEditorMode)
            DrawBackground();
        DrawChrome();
        DrawLive();
        UpdateAnnotationClip();
        InvalidateHighlightLayer();
        DrawZoomedBackground();
        DrawBeautifyPreview();
        RepositionToolbars();
    }

    private static Point HandlePoint(ResizeHandle handle, Rect rect) => handle switch
    {
        ResizeHandle.TopLeft => rect.TopLeft,
        ResizeHandle.TopRight => rect.TopRight,
        ResizeHandle.BottomLeft => rect.BottomLeft,
        ResizeHandle.BottomRight => rect.BottomRight,
        ResizeHandle.Top => new(rect.Left + rect.Width / 2, rect.Top),
        ResizeHandle.Bottom => new(rect.Left + rect.Width / 2, rect.Bottom),
        ResizeHandle.Left => new(rect.Left, rect.Top + rect.Height / 2),
        ResizeHandle.Right => new(rect.Right, rect.Top + rect.Height / 2),
        _ => rect.TopLeft
    };

    private static readonly ResizeHandle[] Handles =
        [ResizeHandle.TopLeft, ResizeHandle.TopRight, ResizeHandle.BottomLeft, ResizeHandle.BottomRight,
         ResizeHandle.Top, ResizeHandle.Bottom, ResizeHandle.Left, ResizeHandle.Right];

    public static ResizeHandle HitTestHandle(Point point, Rect rect)
    {
        if (!HasSelectionArea(rect))
            return ResizeHandle.None;

        const double cornerHit = HandleSize / 2 + 2;
        for (int i = 0; i < 4; i++)
        {
            var center = HandlePoint(Handles[i], rect);
            if (Math.Abs(center.X - point.X) <= cornerHit && Math.Abs(center.Y - point.Y) <= cornerHit)
                return Handles[i];
        }

        const double edgeHit = 3;
        if (point.X >= rect.Left && point.X <= rect.Right)
        {
            if (Math.Abs(point.Y - rect.Top) <= edgeHit)
                return ResizeHandle.Top;
            if (Math.Abs(point.Y - rect.Bottom) <= edgeHit)
                return ResizeHandle.Bottom;
        }
        if (point.Y >= rect.Top && point.Y <= rect.Bottom)
        {
            if (Math.Abs(point.X - rect.Left) <= edgeHit)
                return ResizeHandle.Left;
            if (Math.Abs(point.X - rect.Right) <= edgeHit)
                return ResizeHandle.Right;
        }

        return ResizeHandle.None;
    }

    private void BeginResize(ResizeHandle handle, Point point, bool remote = false)
    {
        resizeHandle = handle;
        resizingRemote = remote;
        selectionStart = point;
        selectionBeforeDrag = remote
            ? (HasSelectionArea(RemoteSelectionFullRect) ? RemoteSelectionFullRect : RemoteSelectionRect)
            : SelectionRect;
        ClearWindowSnap();
    }

    private void ResizeSelection(Point point, ModifierKeys modifiers)
    {
        if (resizeHandle == ResizeHandle.Move || spaceRepositioning && !resizingRemote)
        {
            var moved = spaceRepositioning ? spaceResizeRect : selectionBeforeDrag;
            moved.Offset(point - (spaceRepositioning ? spaceResizeAnchor : selectionStart));
            ChangeSelection(BoundarySnappedMovedRect(moved, modifiers));
            return;
        }

        double? aspect = LockedAspect ?? (modifiers.HasFlag(ModifierKeys.Shift) ? 1 : null);
        Point target = HandlePoint(resizeHandle, selectionBeforeDrag) + (point - selectionStart);
        boundarySnapGuideX = boundarySnapGuideY = null;
        if (!resizingRemote && aspect == null && CanBoundarySnap(modifiers))
        {
            var original = selectionBeforeDrag;
            if (IsLeft(resizeHandle) || IsRight(resizeHandle))
                boundarySnapGuideX = NearestVertical(target.X, original.Top, original.Bottom);
            if (IsTop(resizeHandle) || IsBottom(resizeHandle))
                boundarySnapGuideY = NearestHorizontal(target.Y, original.Left, original.Right);
            target = new(boundarySnapGuideX ?? target.X, boundarySnapGuideY ?? target.Y);
        }

        var rect = ResizeRect(selectionBeforeDrag, resizeHandle, target, aspect, 10);
        if (resizingRemote)
        {
            RemoteSelectionFullRect = rect;
            RemoteSelectionRect = Rect.Intersect(rect, Bounds);
            DrawChrome();
            OverlayDelegate?.OverlayViewRemoteSelectionDidChange(rect);
        }
        else
            ChangeSelection(rect);
    }

    public static Rect ResizeRect(Rect original, ResizeHandle handle, Point target, double? aspect = null, double minimumSize = 10)
    {
        if (!HasArea(original) || handle is ResizeHandle.None or ResizeHandle.Move)
            return original;

        double left = original.Left, right = original.Right, top = original.Top, bottom = original.Bottom;
        if (IsLeft(handle))
            left = Math.Min(target.X, right - minimumSize);
        if (IsRight(handle))
            right = Math.Max(target.X, left + minimumSize);
        if (IsTop(handle))
            top = Math.Min(target.Y, bottom - minimumSize);
        if (IsBottom(handle))
            bottom = Math.Max(target.Y, top + minimumSize);

        if (aspect is > 0 && double.IsFinite(aspect.Value))
        {
            bool movesX = IsLeft(handle) || IsRight(handle);
            bool movesY = IsTop(handle) || IsBottom(handle);
            double width = right - left, height = bottom - top;
            double ratio = aspect.Value;
            if (!movesX || (movesY && width / height < ratio))
                width = Math.Max(minimumSize, height) * ratio;
            else
                height = Math.Max(minimumSize, width) / ratio;
            double constraint = Math.Max(1, Math.Max(minimumSize / width, minimumSize / height));
            width *= constraint;
            height *= constraint;

            if (IsLeft(handle))
                left = right - width;
            else if (IsRight(handle))
                right = left + width;
            else
            {
                left = original.Left + (original.Width - width) / 2;
                right = left + width;
            }

            if (IsTop(handle))
                top = bottom - height;
            else if (IsBottom(handle))
                bottom = top + height;
            else
            {
                top = original.Top + (original.Height - height) / 2;
                bottom = top + height;
            }
        }

        return new Rect(new Point(left, top), new Point(right, bottom));
    }

    private static bool IsLeft(ResizeHandle h) => h is ResizeHandle.Left or ResizeHandle.TopLeft or ResizeHandle.BottomLeft;
    private static bool IsRight(ResizeHandle h) => h is ResizeHandle.Right or ResizeHandle.TopRight or ResizeHandle.BottomRight;
    private static bool IsTop(ResizeHandle h) => h is ResizeHandle.Top or ResizeHandle.TopLeft or ResizeHandle.TopRight;
    private static bool IsBottom(ResizeHandle h) => h is ResizeHandle.Bottom or ResizeHandle.BottomLeft or ResizeHandle.BottomRight;

    public (int W, int H) SelectionPixelSize => SelectionSize(CaptureRenderScale);
    public (int W, int H) SelectionDisplaySize => SelectionSize(ResolutionUnitIsPoints ? 1 : CaptureRenderScale);
    private (int W, int H) SelectionSize(double scale) =>
        ((int)Math.Round(SelectionRect.Width * scale, MidpointRounding.AwayFromZero),
         (int)Math.Round(SelectionRect.Height * scale, MidpointRounding.AwayFromZero));

    public bool ApplyDisplaySize(int w, int h, ResolutionBoxView.EditedDimension edited = ResolutionBoxView.EditedDimension.Both)
    {
        if (LockedAspect is > 0)
        {
            if (edited == ResolutionBoxView.EditedDimension.Width)
                h = Math.Max(1, (int)Math.Round(w / LockedAspect.Value));
            if (edited == ResolutionBoxView.EditedDimension.Height)
                w = Math.Max(1, (int)Math.Round(h * LockedAspect.Value));
        }
        double scale = ResolutionUnitIsPoints ? CaptureRenderScale : 1;
        return ApplyPixelSize((int)Math.Round(w * scale), (int)Math.Round(h * scale));
    }

    public bool ApplyPixelSize(int w, int h)
    {
        if (w <= 0 || h <= 0 || !HasArea(Bounds))
            return false;

        Size size = new(w / CaptureRenderScale, h / CaptureRenderScale);
        ClearWindowSnap();
        var rect = FitCenteredRect(Center(HasArea(SelectionRect) ? SelectionRect : Bounds), size);
        ChangeSelection(rect);
        return rect.Size == size;
    }

    public void ApplyLockedAspect(double? aspect)
    {
        LockedAspect = aspect is { } value ? ValidRatio(value) : null;
        ClearWindowSnap();
        if (LockedAspect is { } ratio && HasSelectionArea(SelectionRect))
            ChangeSelection(FitCenteredRect(Center(SelectionRect), new Size(SelectionRect.Width, SelectionRect.Width / ratio)));
        UpdateResolutionBox();
    }

    public void ApplyPersistedRatioIfNeeded()
    {
        if (KeepRatioForNextCaptures)
            LockedAspect = ValidRatio(Defaults.Double("keepAspectRatioValue"));
    }

    private Rect FitCenteredRect(Point center, Size original)
    {
        var bounds = Bounds;
        var scale = Math.Min(1, Math.Min(bounds.Width / original.Width, bounds.Height / original.Height));
        double width = original.Width * scale, height = original.Height * scale;
        return new Rect(Math.Max(bounds.Left, Math.Min(center.X - width / 2, bounds.Right - width)),
            Math.Max(bounds.Top, Math.Min(center.Y - height / 2, bounds.Bottom - height)), width, height);
    }

    private static Point Center(Rect rect) => new(rect.Left + rect.Width / 2, rect.Top + rect.Height / 2);
}
