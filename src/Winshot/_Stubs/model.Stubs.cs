namespace Winshot;

// STUB(overlay)
public abstract record UndoEntry
{
    public sealed record Added(Annotation Item) : UndoEntry;
}
