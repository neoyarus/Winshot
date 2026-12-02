using System.Windows.Controls;

namespace Winshot;

public class ScopedUndoTextView : RichTextBox
{
    public ScopedUndoTextView() { }
    public ScopedUndoTextView(System.Windows.Documents.FlowDocument document) : base(document) { }

    public void DiscardUndoHistory()
    {
        bool enabled = IsUndoEnabled;
        IsUndoEnabled = false;
        IsUndoEnabled = enabled;
    }
}
