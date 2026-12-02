namespace Winshot;

public sealed class DeferredRestoration<T>
{
    private readonly List<T> pending = [];
    private ulong generation;
    public IReadOnlyList<T> Pending => pending.AsReadOnly();

    public void Begin(IEnumerable<T> adding)
    {
        generation++;
        foreach (T item in adding)
            if (!pending.Contains(item)) pending.Add(item);
    }

    public ulong? Schedule()
    {
        generation++;
        return pending.Count == 0 ? null : generation;
    }

    public void Remove(T item)
    {
        pending.Remove(item);
        if (pending.Count == 0) generation++;
    }

    public List<T>? Take(ulong ifCurrent) => ifCurrent == generation ? TakeNow() : null;

    public List<T> TakeNow()
    {
        var result = pending.ToList();
        pending.Clear();
        generation++;
        return result;
    }
}
