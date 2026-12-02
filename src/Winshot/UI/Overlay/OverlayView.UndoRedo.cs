using System.Runtime.CompilerServices;

namespace Winshot;

public abstract record UndoEntry
{
    public sealed record Added(Annotation Item) : UndoEntry;
    public sealed record Deleted(Annotation Item, int Index) : UndoEntry;
    public sealed record PropertyChange(Annotation Item, Annotation Snapshot) : UndoEntry;
    public sealed record ImageTransform(BitmapSource PreviousImage, BitmapSource? PreviousSnappedWindowImage,
        List<(Annotation Annotation, Annotation Snapshot)> AnnotationSnapshots) : UndoEntry;
    public sealed record MeasureCalibration(Winshot.MeasureCalibration? Previous,
        List<(Annotation Annotation, Annotation Snapshot)> AnnotationSnapshots) : UndoEntry;
    public sealed record AnnotationsChange(List<(Annotation Annotation, Annotation Snapshot)> AnnotationSnapshots) : UndoEntry;

    public Annotation? Annotation => this switch
    {
        Added added => added.Item,
        Deleted deleted => deleted.Item,
        PropertyChange change => change.Item,
        _ => null
    };
}

public partial class OverlayView
{
    private sealed class UndoIdentity { public Guid Value { get; } = Guid.NewGuid(); }
    private readonly ConditionalWeakTable<UndoEntry, UndoIdentity> undoIdentities = new();
    private Guid initialUndoIdentity = Guid.NewGuid();
    private List<Annotation> annotations = [];
    private Annotation? activeAnnotation;
    private Guid displayedUndoState;

    public List<Annotation> Annotations
    {
        get => annotations;
        set
        {
            annotations = value;
            RefreshAnnotations(rebuildToolbar: true);
        }
    }

    public Annotation? ActiveAnnotation
    {
        get => activeAnnotation;
        set
        {
            bool affectsHighlight = activeAnnotation?.Tool == AnnotationTool.Highlight || value?.Tool == AnnotationTool.Highlight;
            activeAnnotation = value;
            if (affectsHighlight)
                DrawCommittedAnnotations();
            DrawLive();
        }
    }

    public List<UndoEntry> UndoStack { get; set; } = [];
    public List<UndoEntry> RedoStack { get; set; } = [];
    public Guid UndoStateIdentity => UndoStack.Count == 0 ? initialUndoIdentity : undoIdentities.GetOrCreateValue(UndoStack[^1]).Value;

    private void ClearHistory()
    {
        annotations = [];
        selectedAnnotations.Clear();
        ActiveAnnotation = null;
        UndoStack.Clear();
        RedoStack.Clear();
        undoIdentities.Clear();
        initialUndoIdentity = Guid.NewGuid();
        InvalidateAnnotationCaches();
    }

    public void SetAnnotations(List<Annotation> anns)
    {
        annotations = anns;
        UndoStack = anns.Select(annotation => (UndoEntry)new UndoEntry.Added(annotation)).ToList();
        RedoStack.Clear();
        RebindEffectSourcesToCanvas(keepBaked: true);
        AdoptMeasureCalibrationFromAnnotationsIfNeeded();
        RefreshAnnotations(rebuildToolbar: true);
    }

    public void SetNeedsDisplay()
    {
        bool editCommitted = displayedUndoState != UndoStateIdentity;
        if (editCommitted || activeAnnotation == null)
            RefreshAnnotations(rebuildToolbar: editCommitted);
        else
            DrawLive();
    }

    public void PushPropertyChangeUndo(Annotation annotation, Annotation snapshot) =>
        PushUndo(new UndoEntry.PropertyChange(annotation, snapshot));

    private void PushUndo(UndoEntry entry)
    {
        UndoStack.Add(entry);
        RedoStack.Clear();
    }

    private void RefreshAnnotations(bool rebuildToolbar)
    {
        InvalidateAnnotationCaches();
        DrawCommittedAnnotations();
        DrawLive();
        if (rebuildToolbar && ShowToolbars)
            RebuildToolbarLayout();
        var change = UndoStateIdentity;
        if (displayedUndoState != change)
        {
            displayedUndoState = change;
            OnContentChanged?.Invoke();
        }
    }

    public void Undo() => ReplayUndo(undo: true);
    public void Redo() => ReplayUndo(undo: false);

    private void ReplayUndo(bool undo)
    {
        var source = undo ? UndoStack : RedoStack;
        var destination = undo ? RedoStack : UndoStack;
        if (source.Count == 0)
            return;

        var entry = PopUndoEntry(source);
        var groupID = entry.Annotation?.GroupID;
        while (true)
        {
            UndoEntry reverse = ReplayEntry(entry, undo);
            var identity = undoIdentities.GetOrCreateValue(entry);
            if (!ReferenceEquals(entry, reverse))
                undoIdentities.Add(reverse, identity);
            destination.Add(reverse);

            bool sameBatch = entry is UndoEntry.Added && groupID != null && source.Count > 0
                && source[^1] is UndoEntry.Added next && next.Item.GroupID == groupID;
            if (!sameBatch)
                break;
            entry = PopUndoEntry(source);
        }

        selectedAnnotations.RemoveAll(annotation => !Annotations.Contains(annotation));
        TranslateEnabled = Annotations.Exists(annotation => annotation.Tool == AnnotationTool.TranslateOverlay);
        RefreshAnnotations(rebuildToolbar: true);
    }

    private static UndoEntry PopUndoEntry(List<UndoEntry> stack)
    {
        var entry = stack[^1];
        stack.RemoveAt(stack.Count - 1);
        return entry;
    }

    private UndoEntry ReplayEntry(UndoEntry entry, bool undo)
    {
        switch (entry)
        {
            case UndoEntry.Added added:
                if (undo)
                    RemoveForHistory(added.Item);
                else
                    InsertForHistory(added.Item, Annotations.Count);
                return entry;
            case UndoEntry.Deleted deleted:
                if (undo)
                    InsertForHistory(deleted.Item, deleted.Index);
                else
                    RemoveForHistory(deleted.Item);
                return entry;
            case UndoEntry.PropertyChange change:
                return new UndoEntry.PropertyChange(change.Item, RestoreSnapshot(change.Item, change.Snapshot));
            case UndoEntry.AnnotationsChange change:
                return new UndoEntry.AnnotationsChange(RestoreSnapshots(change.AnnotationSnapshots));
            case UndoEntry.MeasureCalibration calibration:
                var currentScale = MeasureCalibration;
                MeasureCalibration = calibration.Previous;
                RefreshToolOptionsAfterMeasureScaleChange();
                return new UndoEntry.MeasureCalibration(currentScale, RestoreSnapshots(calibration.AnnotationSnapshots));
            case UndoEntry.ImageTransform image:
                var currentImage = ScreenshotImage ?? image.PreviousImage;
                var currentWindow = SnappedWindowImage;
                var snapshots = RestoreSnapshots(image.AnnotationSnapshots);
                ApplyTransformedImage(image.PreviousImage);
                SnappedWindowImage = image.PreviousSnappedWindowImage;
                RebindEffectSourcesToCanvas(keepBaked: true);
                if (!IsInsideScrollView)
                    ResetZoom();
                return new UndoEntry.ImageTransform(currentImage, currentWindow, snapshots);
            default:
                throw new ArgumentOutOfRangeException(nameof(entry));
        }
    }

    private void RemoveForHistory(Annotation annotation)
    {
        if (Annotations.Remove(annotation) && annotation.Tool == AnnotationTool.Number)
            NumberCounter = Math.Max(0, NumberCounter - 1);
    }

    private void InsertForHistory(Annotation annotation, int index)
    {
        Annotations.Insert(Math.Clamp(index, 0, Annotations.Count), annotation);
        if (annotation.Tool == AnnotationTool.Number)
            NumberCounter++;
    }

    private static Annotation RestoreSnapshot(Annotation annotation, Annotation snapshot)
    {
        var current = annotation.Clone();
        annotation.CopyProperties(snapshot);
        return current;
    }

    private static List<(Annotation Annotation, Annotation Snapshot)> RestoreSnapshots(
        List<(Annotation Annotation, Annotation Snapshot)> snapshots) =>
        snapshots.Select(pair => (pair.Annotation, RestoreSnapshot(pair.Annotation, pair.Snapshot))).ToList();

    private static List<(Annotation Annotation, Annotation Snapshot)> TakeSnapshots(IEnumerable<Annotation> list) =>
        list.Select(annotation => (annotation, annotation.Clone())).ToList();
}
