using System.Text;

namespace Winshot;

public static class PIIRedactionPlanner
{
    /// <summary>Bounds are in top-left image points, so proximity scales with text height.</summary>
    public sealed record Line(string Text, Rect Bounds);
    public readonly record struct Match(int LineIndex, string Type, Range Range);

    public static IReadOnlyList<Match> Matches(IReadOnlyList<Line> lines, IReadOnlyCollection<string>? enabledTypes = null)
    {
        bool Enabled(string type) => enabledTypes?.Contains(type) ?? true;
        var valid = Enumerable.Range(0, lines.Count).Where(i => ValidBounds(lines[i].Bounds)).ToArray();
        var matches = new List<Match>();
        var cardBounds = new List<Rect>();
        var cardLines = new HashSet<int>();
        string[] cards = ["credit_card"];

        void Append(Match match)
        {
            bool SameType(Match m) => m.LineIndex == match.LineIndex && m.Type == match.Type;
            if (matches.Any(m => SameType(m) && Covers(m.Range, match.Range))) return;
            matches.RemoveAll(m => SameType(m) && Covers(match.Range, m.Range));
            matches.Add(match);
        }

        foreach (int i in valid)
        {
            foreach (var match in AutoRedactor.SensitiveMatches(lines[i].Text, enabledTypes))
                Append(new Match(i, match.Name, match.Range));
            if (Enabled("cvv") && AutoRedactor.ContainsSensitiveText(lines[i].Text, cards))
            {
                cardBounds.Add(lines[i].Bounds);
                cardLines.Add(i);
            }
        }

        if (Enabled("credit_card") || Enabled("cvv"))
        {
            var rows = new List<List<int>>();
            foreach (int i in valid.Where(i => NumericGroups(lines[i].Text) != null).OrderBy(i => lines[i].Bounds.MidY))
            {
                var row = rows.Find(group => SameRow(lines[group[0]].Bounds, lines[i].Bounds));
                if (row == null) rows.Add([i]);
                else row.Add(i);
            }

            void Inspect(List<int> run)
            {
                if (run.Count < 2) return;
                var joined = new StringBuilder();
                var spans = new List<(int Index, int Start, int End)>();
                foreach (int i in run)
                {
                    if (joined.Length > 0) joined.Append(' ');
                    spans.Add((i, joined.Length, joined.Length + lines[i].Text.Length));
                    joined.Append(lines[i].Text);
                }
                var text = joined.ToString();
                foreach (var match in AutoRedactor.SensitiveMatches(text, cards))
                {
                    var groups = NumericGroups(text[match.Range]);
                    if (groups == null || groups.Length < 3 || groups.Sum() is < 12 or > 19) continue;
                    var covered = spans.Where(span => span.Start < match.Range.End.Value && match.Range.Start.Value < span.End).ToArray();
                    if (covered.Length < 2) continue;
                    var bounds = Rect.Empty;
                    foreach (var span in covered)
                    {
                        bounds.Union(lines[span.Index].Bounds);
                        cardLines.Add(span.Index);
                        if (Enabled("credit_card"))
                        {
                            int start = Math.Max(span.Start, match.Range.Start.Value) - span.Start;
                            int end = Math.Min(span.End, match.Range.End.Value) - span.Start;
                            Append(new Match(span.Index, "credit_card", start..end));
                        }
                    }
                    cardBounds.Add(bounds);
                }
            }

            foreach (var row in rows)
            {
                var run = new List<int>();
                foreach (int i in row.OrderBy(i => lines[i].Bounds.Left))
                {
                    if (run.Count > 0)
                    {
                        var left = lines[run[^1]].Bounds;
                        var right = lines[i].Bounds;
                        if (right.Left - left.Right > Math.Max(left.Height, right.Height) * 2)
                        {
                            Inspect(run);
                            run.Clear();
                        }
                    }
                    run.Add(i);
                }
                Inspect(run);
            }
        }

        if (Enabled("cvv"))
        {
            var anchors = valid.Where(i => lines[i].Text.Trim().Trim(':').Trim().ToUpperInvariant() is "CVV" or "CVC" or "CSC" or "CCV")
                .Select(i => lines[i].Bounds).Concat(cardBounds).ToArray();
            foreach (int i in valid)
            {
                var text = lines[i].Text;
                var value = text.Trim();
                if (value.Length is < 3 or > 4 || !value.All(char.IsDigit) || cardLines.Contains(i) ||
                    !anchors.Any(anchor => Nearby(anchor, lines[i].Bounds))) continue;
                int start = text.IndexOf(value, StringComparison.Ordinal);
                Append(new Match(i, "cvv", start..(start + value.Length)));
            }
        }
        return matches;
    }

    private static bool Covers(Range outer, Range inner) => outer.Start.Value <= inner.Start.Value && outer.End.Value >= inner.End.Value;

    private static int[]? NumericGroups(string text)
    {
        var groups = System.Text.RegularExpressions.Regex.Split(text.Trim(), @"[\s-]+");
        return groups.All(group => group.Length is >= 3 and <= 6 && group.All(char.IsDigit)) ?
            groups.Select(group => group.Length).ToArray() : null;
    }

    private static bool ValidBounds(Rect rect) => !rect.IsEmpty && double.IsFinite(rect.X) && double.IsFinite(rect.Y) &&
        double.IsFinite(rect.Width) && double.IsFinite(rect.Height) && rect.Width > 0 && rect.Height > 0;

    private static bool SameRow(Rect a, Rect b) =>
        Math.Min(a.Bottom, b.Bottom) - Math.Max(a.Top, b.Top) >= Math.Min(a.Height, b.Height) * 0.6 &&
        Math.Max(a.Height, b.Height) <= Math.Min(a.Height, b.Height) * 2;

    private static bool Nearby(Rect anchor, Rect value)
    {
        var height = Math.Max(anchor.Height, value.Height);
        var horizontalGap = Math.Max(0, Math.Max(anchor.Left - value.Right, value.Left - anchor.Right));
        var verticalGap = Math.Max(0, Math.Max(anchor.Top - value.Bottom, value.Top - anchor.Bottom));
        return (SameRow(anchor, value) && horizontalGap <= height * 3) ||
            (horizontalGap == 0 && verticalGap <= height * 2);
    }
}
