using System;
using System.Collections.Generic;
using System.Linq;
using System.Globalization;
using System.Text;
using System.Text.RegularExpressions;

namespace Winshot.Tests;

public sealed class LocalizationTests
{
    private const string Quoted = """((?:[^"\\]|\\.)*)""";
    private static readonly Regex Call = new(
        "\\b(?:LF?|Localization\\.L)\\s*\\(\\s*\"" + Quoted + "\"",
        RegexOptions.CultureInvariant);
    private static readonly Regex Declaration = new(
        "(?m)^\\s*\"" + Quoted + "\"\\s*=", RegexOptions.CultureInvariant);
    private static readonly Regex Placeholder = new(
        """%(?:\d+\$)?[-+ #0]*[\d.*]*(?:hh|h|ll|l|q|L|z|t|j)?[@dDiuUxXoOfeEgGcCsSpaAF%]""",
        RegexOptions.CultureInvariant);
    private static readonly Regex Words = new(@"\p{L}[\p{L}\p{M}]*", RegexOptions.CultureInvariant);
    private static readonly Dictionary<string, int> DiacriticBudget = new()
    {
        ["ca"] = 2, ["cs"] = 17, ["es"] = 0, ["fr"] = 6, ["hr"] = 1, ["pl"] = 0,
        ["pt"] = 1, ["pt-BR"] = 1, ["ro"] = 45, ["sk"] = 3, ["sv"] = 1, ["tr"] = 6, ["vi"] = 33,
    };
    private static readonly Dictionary<string, string[]> ValidPlainWords = new()
    {
        ["vi"] = ["trong", "thay"], ["pl"] = ["linie", "edycje", "aplikacje"],
        ["es"] = ["video", "esta"], ["pt"] = ["esta"], ["pt-BR"] = ["esta"], ["ca"] = ["copia"],
        ["fr"] = ["enregistre"], ["sv"] = ["andra", "fast"], ["tr"] = ["imleci"],
        ["ro"] = ["comanda", "scara", "continua"],
    };

    private static readonly string SourceRoot = FindSourceRoot();
    private static readonly Dictionary<string, Dictionary<string, string>> Tables =
        Directory.EnumerateFiles(Path.Combine(SourceRoot, "Resources", "Localization"), "*.strings")
            .ToDictionary(path => Path.GetFileNameWithoutExtension(path),
                path => StringsFileParser.Parse(File.ReadAllText(path)));

    private static string FindSourceRoot()
    {
        for (var dir = new DirectoryInfo(AppContext.BaseDirectory); dir != null; dir = dir.Parent)
        {
            string sourceRoot = Path.Combine(dir.FullName, "src", "Winshot");
            if (Directory.Exists(Path.Combine(sourceRoot, "Resources", "Localization"))) return sourceRoot;
        }
        throw new DirectoryNotFoundException("Cannot locate src/Winshot/Resources/Localization from the test assembly.");
    }

    private static HashSet<string> SourceKeys()
    {
        var keys = new HashSet<string>(StringComparer.Ordinal);
        foreach (var path in Directory.EnumerateFiles(SourceRoot, "*.cs", SearchOption.AllDirectories))
        {
            var segments = Path.GetRelativePath(SourceRoot, path).Split(Path.DirectorySeparatorChar);
            if (segments[0] is "obj" or "bin") continue;
            foreach (Match call in Call.Matches(File.ReadAllText(path)))
                keys.Add(Regex.Unescape(call.Groups[1].Value));
        }
        return keys;
    }

    [Fact]
    public void ShippedLocalesMatchTheLanguagePicker()
    {
        Assert.Equal(40, Tables.Count);
        Assert.Contains("en", Tables.Keys);
        Assert.Equal(Tables.Keys.Order(), LanguageManager.AvailableLanguages.Where(l => l.Code != "system")
            .Select(l => l.Code).Order());
        Assert.All(LanguageManager.AvailableLanguages, entry => Assert.False(string.IsNullOrWhiteSpace(entry.Name)));
        Assert.Contains(LanguageManager.Shared.ResolvedLanguage, Tables.Keys);
    }

    [Fact]
    public void EveryLocalizedSourceKeyInEnglishIsPresentInEveryLocale()
    {
        var keys = SourceKeys();
        Assert.True(keys.Count > 100, $"Only {keys.Count} localization calls matched the source scan.");
        keys.IntersectWith(Tables["en"].Keys);
        var missing = from locale in Tables.OrderBy(t => t.Key)
                      from key in keys.Order()
                      where !locale.Value.ContainsKey(key)
                      select $"{locale.Key}: {key}";
        Assert.Empty(missing);
    }

    [Fact]
    public void TranslationsAreNonemptyAndPreserveFormatPlaceholders()
    {
        var baseTable = Tables["en"];
        List<string> problems = [];
        foreach (var (locale, table) in Tables)
        foreach (var (key, value) in table)
        {
            if (string.IsNullOrWhiteSpace(value)) problems.Add($"{locale}: {key} is empty");
            if (!baseTable.TryGetValue(key, out var english)) continue;
            var expected = Placeholder.Matches(english).Select(m => m.Value).Order();
            var actual = Placeholder.Matches(value).Select(m => m.Value).Order();
            if (!expected.SequenceEqual(actual)) problems.Add($"{locale}: {key} changes format placeholders");
        }
        Assert.Empty(problems);
    }

    [Fact]
    public void AllStringsTablesParseWithoutDuplicateDeclarations()
    {
        foreach (var (locale, table) in Tables)
        {
            var source = File.ReadAllText(Path.Combine(SourceRoot, "Resources", "Localization", locale + ".strings"));
            var declarations = Declaration.Matches(source)
                .Select(m => StringsFileParser.Parse($"\"{m.Groups[1].Value}\" = \"\";").Keys.Single()).ToArray();
            Assert.Equal(declarations.Length, declarations.Distinct().Count());
            Assert.Equal(declarations.Order(), table.Keys.Order());
        }
    }

    [Fact]
    public void TranslationsStayWithinTheirDiacriticBudgets()
    {
        foreach (var (locale, table) in Tables.Where(t => t.Key != "en"))
        {
            var suspects = DiacriticSuspects(locale, table.Values);
            var count = suspects.Values.Sum();
            var budget = DiacriticBudget.GetValueOrDefault(locale);
            Assert.True(count <= budget, $"{locale}: {count} suspect words (budget {budget}): " +
                string.Join(", ", suspects.OrderByDescending(s => s.Value).Take(4).Select(s => $"{s.Key} ×{s.Value}")));
            if (DiacriticBudget.ContainsKey(locale)) Assert.Equal(budget, count);
        }
    }

    [Theory]
    [InlineData("vi", "trong", "trống", "binh", "bình", "binh")]
    [InlineData("es", "video", "vídeo", "camara", "cámara", "camara")]
    public void RegionalSpellingsAndHomographsDoNotHideOtherDamage(
        string locale, string valid, string homograph, string damaged, string accented, string expected)
    {
        var suspects = DiacriticSuspects(locale, [$"{valid} {homograph}", $"{damaged} {accented}"]);
        Assert.Equal(expected, Assert.Single(suspects).Key);
    }

    private static Dictionary<string, int> DiacriticSuspects(string locale, IEnumerable<string> values)
    {
        var accented = new HashSet<string>(StringComparer.Ordinal);
        var plain = new Dictionary<string, int>(StringComparer.Ordinal);
        foreach (var value in values)
        foreach (Match match in Words.Matches(value))
        {
            var word = match.Value;
            if (new StringInfo(word).LengthInTextElements < 4) continue;
            if (word.All(char.IsAscii))
            {
                var lower = word.ToLowerInvariant();
                plain[lower] = plain.GetValueOrDefault(lower) + 1;
            }
            else
            {
                var baseWord = string.Concat(word.Normalize(NormalizationForm.FormD)
                    .Where(c => c is < '\u0300' or > '\u036f')).ToLowerInvariant();
                accented.Add(baseWord);
            }
        }
        var exceptions = ValidPlainWords.GetValueOrDefault(locale) ?? [];
        return plain.Where(word => accented.Contains(word.Key) && !exceptions.Contains(word.Key))
            .ToDictionary(word => word.Key, word => word.Value);
    }
}
