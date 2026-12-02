using System.Windows.Controls;
using System.Windows.Controls.Primitives;

namespace Winshot;

public static class ForeignTextEditing
{
    public static bool IsActive(Window? window)
    {
        if (Keyboard.FocusedElement is not TextBoxBase { IsReadOnly: false } editor) return false;
        return window == null || PresentationSource.FromVisual(editor) != PresentationSource.FromVisual(window);
    }

    public static bool KeyEquivalentResult(KeyEventArgs e) => EditorCommandShortcutManager.ActionFor(e) != null;
}
