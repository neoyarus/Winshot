namespace Winshot.Tests;

public class FoundationTests
{
    [Fact]
    public void StringsParserHandlesEscapesAndComments()
    {
        var t = StringsFileParser.Parse("/* c */\n\"A\" = \"B\n\\\"q\\\"\";\n// x\n\"%d s\" = \"%d Sek\";");
        Assert.Equal("B\n\"q\"", t["A"]);
        Assert.Equal("%d Sek", t["%d s"]);
    }

    [Fact]
    public void PrintfSupportsPositionalAndPrecision()
    {
        Assert.Equal("b a", Printf.Format("%2$@ %1$@", "a", "b"));
        Assert.Equal("1.50 7 100%", Printf.Format("%.2f %d 100%%", 1.5, 7));
    }

    [Fact]
    public void ShortcutGlyphsConvertToWindowsNotation()
    {
        Assert.Equal("Save (Ctrl+Shift+S)", PlatformText.ConvertShortcutGlyphs("Save (⇧⌘S)"));
        Assert.Equal("Copy  Ctrl+Enter", PlatformText.ConvertShortcutGlyphs("Copy  ⌘↩"));
        Assert.Equal("(Ctrl, Alt, Win, Shift)", PlatformText.ConvertShortcutGlyphs("(⌘, ⌥, ⌃, ⇧)"));
    }
}
