using System.Diagnostics;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;

namespace Winshot;

public partial class OverlayView
{
    public enum ScrollCaptureKeyAction { Cancel, Stop, StopAndCopy }

    public static ScrollCaptureKeyAction? ScrollCaptureActionForKey(Key key, ModifierKeys modifiers) => key switch
    {
        Key.Escape => ScrollCaptureKeyAction.Cancel,
        Key.Enter when modifiers == ModifierKeys.None => ScrollCaptureKeyAction.Stop,
        Key.C when modifiers == ModifierKeys.Control => ScrollCaptureKeyAction.StopAndCopy,
        _ => null
    };

    protected override void OnPreviewKeyDown(KeyEventArgs e)
    {
        base.OnPreviewKeyDown(e);
        if (e.Handled || ReferenceEquals(e.OriginalSource, zoomField) || ForeignTextEditing.IsActive(Window.GetWindow(this)))
            return;

        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        var modifiers = Keyboard.Modifiers;
        var command = EditorCommandShortcutManager.ActionFor(e);
        if (TextEditor.IsEditing)
        {
            if (key == Key.Escape)
            {
                CancelTextEditing();
                Focus();
                e.Handled = true;
            }
            else if (key == Key.Enter && modifiers == ModifierKeys.None)
            {
                CommitTextFieldIfNeeded();
                Focus();
                e.Handled = true;
            }
            return;
        }

        if (State == SelectionState.Selected && !IsRecognizingText && !IsScrollCapturing && !IsRecording)
        {
            if (command == EditorCommandShortcutManager.Action.Undo)
            {
                Undo();
                e.Handled = true;
                return;
            }
            if (command == EditorCommandShortcutManager.Action.Redo)
            {
                Redo();
                e.Handled = true;
                return;
            }
            var action = ToolShortcutManager.ActionFor(e);
            if (action is { } configured && !e.IsRepeat && key != Key.Space)
            {
                if (configured == ToolShortcutManager.Action.MoveSelection && StartKeyboardMoveSelection())
                {
                    keyboardMoveKey = key;
                    e.Handled = true;
                    return;
                }
                if (ToolbarAction(configured) is { } toolbar && (toolbar != ToolbarButtonAction.Detach || ShouldAllowDetach()))
                {
                    HandleToolbarAction(toolbar);
                    e.Handled = true;
                    return;
                }
            }
        }

        e.Handled = HandleKeyDown(key, modifiers, e.IsRepeat);
        if (keyboardMove && e.Handled)
            keyboardMoveKey = key;
    }

    public bool HandleKeyDown(Key key, ModifierKeys modifiers = ModifierKeys.None, bool repeat = false)
    {
        if (IsRecognizingText)
        {
            if (key == Key.Escape)
                OverlayDelegate?.OverlayViewDidCancel();
            return true;
        }
        if (IsScrollCapturing)
        {
            switch (ScrollCaptureActionForKey(key, modifiers))
            {
                case ScrollCaptureKeyAction.Cancel: OverlayDelegate?.OverlayViewDidRequestCancelScrollCapture(); return true;
                case ScrollCaptureKeyAction.Stop: OverlayDelegate?.OverlayViewDidRequestStopScrollCapture(); return true;
                case ScrollCaptureKeyAction.StopAndCopy: OverlayDelegate?.OverlayViewDidRequestCopyScrollCapture(); return true;
                default: return false;
            }
        }
        if (key == Key.Escape)
        {
            if (isAnchoredSelecting)
            {
                ClearSelection();
                OverlayDelegate?.OverlayViewSelectionDidChange(default);
            }
            else if (colorWheel.IsVisible)
            {
                colorWheel.Dismiss();
                DrawLive();
            }
            else if (TextEditor.IsEditing)
                CancelTextEditing();
            else if (PopoverHelper.IsVisible)
                ClosePopovers();
            else if (selectedAnnotations.Count != 0)
                SelectAnnotations([]);
            else
                OverlayDelegate?.OverlayViewDidCancel();
            return true;
        }
        if (IsRecording)
        {
            if (key == Key.Space && modifiers == ModifierKeys.None && !repeat)
                return StartKeyboardMoveSelection();
            return false;
        }

        if (State == SelectionState.Idle && modifiers == ModifierKeys.None)
        {
            switch (key)
            {
                case Key.Tab: CycleSnapMode(); return true;
                case Key.F when !IsEditorMode: ApplyFullScreenSelection(); return true;
                case Key.R when !IsEditorMode: OverlayDelegate?.OverlayViewDidRequestRestoreLastSelection(); return true;
            }
        }

        if (key == Key.Space && modifiers == ModifierKeys.None)
        {
            if (!repeat && (State == SelectionState.Selecting || ActiveAnnotation != null))
            {
                spaceRepositioning = true;
                lastSelectionPointer = ActiveAnnotation == null ? pointer : ViewToCanvas(pointer);
            }
            else if (!repeat && CanStartKeyboardMoveSelection())
            {
                StartKeyboardMoveSelection();
            }
            return true;
        }
        if (State != SelectionState.Selected)
            return false;

        if (modifiers is ModifierKeys.None or ModifierKeys.Shift)
        {
            double step = modifiers == ModifierKeys.Shift ? 10 : 1;
            var delta = key switch
            {
                Key.Left => new Vector(-step, 0),
                Key.Right => new Vector(step, 0),
                Key.Up => new Vector(0, -step),
                Key.Down => new Vector(0, step),
                _ => default
            };
            if (delta != default && selectedAnnotations.Count > 0 && manipulationSnapshots == null)
            {
                NudgeSelectedAnnotations(delta);
                return true;
            }
            if (CurrentTool == AnnotationTool.Measure && !StartsInSelectionMoveMode && (key is Key.D1 or Key.D2))
            {
                autoMeasureVertical = key == Key.D1;
                autoMeasurePreview = ComputeAutoMeasure(ViewToCanvas(pointer), autoMeasureVertical.Value);
                DrawLive();
                return true;
            }
        }

        if ((modifiers & ~(ModifierKeys.Control | ModifierKeys.Shift)) == 0 && modifiers.HasFlag(ModifierKeys.Control))
        {
            switch (key)
            {
                case Key.C when modifiers == ModifierKeys.Control:
                    if (selectedAnnotations.Count > 0)
                        CopySelectedAnnotations();
                    else if (lastMouseUpAt == 0 || Stopwatch.GetElapsedTime(lastMouseUpAt).TotalSeconds >= InjectedCopyWindow)
                        OverlayDelegate?.OverlayViewDidConfirm();
                    return true;
                case Key.V when modifiers == ModifierKeys.Control:
                    if (Clipboard.ContainsData(AnnotationPasteboardType))
                        PasteAnnotations();
                    else
                        PasteImageFromClipboard();
                    return true;
                case Key.D when modifiers == ModifierKeys.Control:
                    DuplicateSelectedAnnotations();
                    return true;
                case Key.S:
                    if (modifiers.HasFlag(ModifierKeys.Shift))
                        OverlayDelegate?.OverlayViewDidRequestSaveAs();
                    else
                        OverlayDelegate?.OverlayViewDidRequestSave();
                    return true;
                case Key.D0:
                case Key.NumPad0:
                    ResetZoom();
                    return true;
                case Key.OemPlus when IsEditorMode:
                    EditorZoom(1.25, Center(SelectionRect), animated: true);
                    return true;
                case Key.OemMinus when IsEditorMode:
                    EditorZoom(.8, Center(SelectionRect), animated: true);
                    return true;
            }
        }

        if (modifiers != ModifierKeys.None)
            return false;
        switch (key)
        {
            case Key.Enter:
                OverlayDelegate?.OverlayViewDidRequestQuickSave();
                return true;
            case Key.Delete:
            case Key.Back:
                DeleteSelectedAnnotations();
                return true;
            default:
                return false;
        }
    }

    protected override void OnPreviewKeyUp(KeyEventArgs e)
    {
        base.OnPreviewKeyUp(e);
        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        if (keyboardMove && key == keyboardMoveKey)
        {
            EndKeyboardMoveSelection();
            e.Handled = true;
        }
        else if (key == Key.Space && spaceRepositioning)
        {
            spaceRepositioning = false;
            boundarySnapGuideX = boundarySnapGuideY = null;
            DrawLive();
            e.Handled = true;
        }
        else if (autoMeasureVertical != null && key is Key.D1 or Key.D2)
        {
            autoMeasurePreview = null;
            autoMeasureVertical = null;
            DrawLive();
            e.Handled = true;
        }
    }

    private static ToolbarButtonAction? ToolbarAction(ToolShortcutManager.Action action) => action switch
    {
        ToolShortcutManager.Action.Select => new ToolbarButtonAction.Tool(AnnotationTool.Select),
        ToolShortcutManager.Action.Pencil => new ToolbarButtonAction.Tool(AnnotationTool.Pencil),
        ToolShortcutManager.Action.Arrow => new ToolbarButtonAction.Tool(AnnotationTool.Arrow),
        ToolShortcutManager.Action.Line => new ToolbarButtonAction.Tool(AnnotationTool.Line),
        ToolShortcutManager.Action.Rectangle => new ToolbarButtonAction.Tool(AnnotationTool.Rectangle),
        ToolShortcutManager.Action.Ellipse => new ToolbarButtonAction.Tool(AnnotationTool.Ellipse),
        ToolShortcutManager.Action.Marker => new ToolbarButtonAction.Tool(AnnotationTool.Marker),
        ToolShortcutManager.Action.Text => new ToolbarButtonAction.Tool(AnnotationTool.Text),
        ToolShortcutManager.Action.Number => new ToolbarButtonAction.Tool(AnnotationTool.Number),
        ToolShortcutManager.Action.Censor => new ToolbarButtonAction.Tool(AnnotationTool.Pixelate),
        ToolShortcutManager.Action.Highlight => new ToolbarButtonAction.Tool(AnnotationTool.Highlight),
        ToolShortcutManager.Action.ColorSampler => new ToolbarButtonAction.Tool(AnnotationTool.ColorSampler),
        ToolShortcutManager.Action.Stamp => new ToolbarButtonAction.Tool(AnnotationTool.Stamp),
        ToolShortcutManager.Action.Measure => new ToolbarButtonAction.Tool(AnnotationTool.Measure),
        ToolShortcutManager.Action.Loupe => ToolbarButtonAction.Loupe,
        ToolShortcutManager.Action.AdjustSelection => ToolbarButtonAction.AdjustSelection,
        ToolShortcutManager.Action.OpenInEditor => ToolbarButtonAction.Detach,
        ToolShortcutManager.Action.Pin => ToolbarButtonAction.Pin,
        ToolShortcutManager.Action.Upload => ToolbarButtonAction.Upload,
        ToolShortcutManager.Action.Copy => ToolbarButtonAction.Copy,
        ToolShortcutManager.Action.Save => ToolbarButtonAction.Save,
        ToolShortcutManager.Action.OCR => ToolbarButtonAction.Ocr,
        ToolShortcutManager.Action.ScrollCapture => ToolbarButtonAction.ScrollCapture,
        ToolShortcutManager.Action.Beautify => ToolbarButtonAction.Beautify,
        ToolShortcutManager.Action.InvertColors => ToolbarButtonAction.InvertColors,
        ToolShortcutManager.Action.RemoveBackground => ToolbarButtonAction.RemoveBackground,
        ToolShortcutManager.Action.Translate => ToolbarButtonAction.Translate,
        _ => null
    };
}
