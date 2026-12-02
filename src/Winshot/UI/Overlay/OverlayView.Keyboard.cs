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

        var key = KeyboardShortcutMatcher.EventKey(e);
        var modifiers = KeyboardShortcutMatcher.Modifiers(e);
        var command = EditorCommandShortcutManager.ActionFor(e);
        if (TextEditor.IsEditing)
        {
            if (TextEditView is TextBoxBase textBox && command != null)
            {
                if (command == EditorCommandShortcutManager.Action.Undo)
                    textBox.Undo();
                else
                    textBox.Redo();
                e.Handled = true;
            }
            else if (key == Key.Escape)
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

        if (State == SelectionState.Selected && !IsRecognizingText && !IsScrollCapturing)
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
            if (!e.IsRepeat && key != Key.Space && (modifiers & ~ModifierKeys.Shift) == 0)
            {
                var action = KeyboardShortcutMatcher.ToolCharacters(e).Select(ToolShortcutManager.LookupAction)
                    .FirstOrDefault(action => action != null);
                if (action == ToolbarButtonAction.MoveSelection && StartKeyboardMoveSelection())
                {
                    keyboardMoveKey = key;
                    e.Handled = true;
                    return;
                }
                if (!IsRecording && action != null && (action != ToolbarButtonAction.Detach || ShouldAllowDetach()))
                {
                    HandleToolbarAction(action);
                    e.Handled = true;
                    return;
                }
            }
        }

        var semantic = KeyboardShortcutMatcher.SemanticCharacter(e);
        if (semantic is { Length: 1 } && semantic[0] is >= 'a' and <= 'z'
            && (modifiers.HasFlag(ModifierKeys.Control) || State == SelectionState.Idle))
            key = Key.A + (semantic[0] - 'a');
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
            if (!repeat && (State == SelectionState.Selecting || ActiveAnnotation != null || resizeHandle != ResizeHandle.None && !keyboardMove))
            {
                spaceRepositioning = true;
                lastSelectionPointer = ActiveAnnotation == null ? pointer : ViewToCanvas(pointer);
                spaceResizeRect = SelectionRect;
                spaceResizeAnchor = pointer;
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
        var key = KeyboardShortcutMatcher.EventKey(e);
        if (keyboardMove && key == keyboardMoveKey)
        {
            EndKeyboardMoveSelection();
            e.Handled = true;
        }
        else if (key == Key.Space && spaceRepositioning)
        {
            spaceRepositioning = false;
            if (resizeHandle != ResizeHandle.None && !resizingRemote)
                BeginResize(resizeHandle, pointer);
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

}
