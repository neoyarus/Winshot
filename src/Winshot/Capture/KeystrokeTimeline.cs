using System.Globalization;

namespace Winshot;

public static class KeystrokeTimeline
{
    public readonly record struct Label(double Start, double End, string Text);
    // Preserve MSTL's macOS modifier bit positions. Windows capture stores its modifier state in these same bits.
    public const uint ShiftMask = 1 << 17;
    public const uint ControlMask = 1 << 18;
    public const uint OptionMask = 1 << 19;
    public const uint CommandMask = 1 << 20;
    public const double Hold = 1.4;
    public const double TypingJoin = 1.3;
    public const int MaxTypedCharacters = 24;
    public static IReadOnlySet<string> CommandSymbols { get; } = new HashSet<string>
    {
        "↩", "⇥", "⌫", "⌦", "⎋", "↑", "↓", "←", "→", "↖", "↘", "⇞", "⇟",
        "Backspace", "Tab", "Enter", "Esc", "Page Up", "Page Down", "End", "Home", "Delete",
        "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
        "F13", "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24"
    };

    public static List<Label> Labels(IEnumerable<CursorRecording.Key> keys, bool shortcutsOnly)
    {
        var labels = new List<Label>();
        (double Last, string Text)? typing = null;
        void Flush()
        {
            if (typing is not { } current) return;
            labels.Add(new(current.Last, current.Last + Hold, current.Text));
            typing = null;
        }

        foreach (var key in keys.OrderBy(k => k.Time))
        {
            string name = key.Characters;
            if (name.Length == 0) continue;
            bool command = (key.Modifiers & (ControlMask | OptionMask | CommandMask)) != 0;
            if (command || CommandSymbols.Contains(name))
            {
                Flush();
                if (command || !shortcutsOnly) labels.Add(new(key.Time, key.Time + Hold, ShortcutText(key.Modifiers, name)));
                continue;
            }
            if (shortcutsOnly) continue;
            string character = name == "Space" || name == L("Space") ? " " : name;
            if (typing is { } current && key.Time - current.Last <= TypingJoin)
            {
                labels.Add(new(current.Last, key.Time, current.Text));
                string text = current.Text + character;
                int[] starts = StringInfo.ParseCombiningCharacters(text);
                if (starts.Length > MaxTypedCharacters) text = "…" + text[starts[^(MaxTypedCharacters - 1)]..];
                typing = (key.Time, text);
            }
            else
            {
                Flush();
                typing = (key.Time, character);
            }
        }
        Flush();
        labels = labels.OrderBy(l => l.Start).ToList();
        for (int i = 0; i + 1 < labels.Count; i++)
            if (labels[i].End > labels[i + 1].Start) labels[i] = labels[i] with { End = labels[i + 1].Start };
        labels.RemoveAll(label => label.End <= label.Start || string.IsNullOrWhiteSpace(label.Text));
        return labels;
    }

    public static string ShortcutText(uint modifiers, string key)
    {
        var parts = new List<string>(5);
        if ((modifiers & ControlMask) != 0) parts.Add("Ctrl");
        if ((modifiers & OptionMask) != 0) parts.Add("Alt");
        if ((modifiers & ShiftMask) != 0) parts.Add("Shift");
        if ((modifiers & CommandMask) != 0) parts.Add("Win");
        parts.Add(new StringInfo(key).LengthInTextElements == 1 ? key.ToUpperInvariant() : key);
        return string.Join(' ', parts);
    }

    public static (Label Label, double Opacity)? Active(double time, IReadOnlyList<Label> labels, double fadeIn = 0.1, double fadeOut = 0.25)
    {
        int low = 0, high = labels.Count;
        while (low < high)
        {
            int mid = (low + high) / 2;
            if (labels[mid].Start <= time) low = mid + 1;
            else high = mid;
        }
        int i = low - 1;
        if (i < 0 || time >= labels[i].End) return null;
        var label = labels[i];
        double appear = i > 0 && Math.Abs(labels[i - 1].End - label.Start) < 0.0001
            ? 1 : Math.Min(1, (time - label.Start) / fadeIn);
        double vanish = i + 1 < labels.Count && Math.Abs(labels[i + 1].Start - label.End) < 0.0001
            ? 1 : Math.Min(1, (label.End - time) / fadeOut);
        return (label, Math.Max(0, Math.Min(appear, vanish)));
    }
}

public static class CaptionTimeline
{
    public readonly record struct Word(string Text, double Start, double End);

    public static List<VideoCaptionSegment> Segments(IEnumerable<Word> words, int maxWords, double maxGap = 0.9)
    {
        var result = new List<VideoCaptionSegment>();
        var current = new List<Word>();
        void Flush()
        {
            if (current.Count == 0) return;
            result.Add(new(current[0].Start, Math.Max(current[^1].End, current[0].Start + 0.4),
                string.Join(' ', current.Select(w => w.Text))));
            current.Clear();
        }
        foreach (var word in words.Where(w => !string.IsNullOrWhiteSpace(w.Text)))
        {
            if (current.Count > 0 && (word.Start - current[^1].End > maxGap || current.Count >= maxWords)) Flush();
            current.Add(word);
            if (".!?".Contains(word.Text[^1])) Flush();
        }
        Flush();
        for (int i = 0; i + 1 < result.Count; i++)
            result[i].EndTime = Math.Min(result[i].EndTime, result[i + 1].StartTime);
        return result;
    }

    public static (VideoCaptionSegment Caption, double Opacity)? Active(double time, IReadOnlyList<VideoCaptionSegment> captions)
    {
        for (int i = captions.Count - 1; i >= 0; i--)
        {
            var caption = captions[i];
            if (caption.StartTime <= time && time < caption.EndTime)
                return (caption, Math.Min(1, Math.Min(time - caption.StartTime, caption.EndTime - time) / 0.12));
        }
        return null;
    }

    public static string Srt(IEnumerable<VideoCaptionSegment> captions, Func<double, double> mapTime)
    {
        static string Stamp(double seconds)
        {
            long ms = (long)Math.Round(Math.Max(0, seconds) * 1000, MidpointRounding.AwayFromZero);
            return FormattableString.Invariant($"{ms / 3_600_000:00}:{ms / 60_000 % 60:00}:{ms / 1000 % 60:00},{ms % 1000:000}");
        }
        var lines = new List<string>();
        int i = 0;
        foreach (var caption in captions.OrderBy(c => c.StartTime))
        {
            i++;
            double start = mapTime(caption.StartTime), end = mapTime(caption.EndTime);
            if (end > start) lines.Add($"{i}\n{Stamp(start)} --> {Stamp(end)}\n{caption.Text}\n");
        }
        return string.Join('\n', lines);
    }
}
