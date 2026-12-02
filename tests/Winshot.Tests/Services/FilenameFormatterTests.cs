using System.Globalization;
using System.Text;

namespace Winshot.Tests;

[Collection(ServicesDefaultsCollection.Name)]
public sealed class FilenameFormatterTests
{
    private static readonly DateTimeOffset Date = new(new DateTime(2026, 4, 20, 13, 14, 15, 271, DateTimeKind.Local));

    [Fact]
    public void DefaultAndRecordingTemplatesUseTheLocalDateAndDashDelimitedTime()
    {
        Assert.Equal("Screenshot 2026-04-20 at 13-14-15", FilenameFormatter.Format(FilenameFormatter.DefaultTemplate, date: Date));
        Assert.Equal("Recording 2026-04-20 at 13-14-15", FilenameFormatter.Format(FilenameFormatter.DefaultRecordingTemplate, date: Date));
    }

    [Fact]
    public void ExpandsEveryTokenAsLiteralDataOnce()
    {
        string unix = Date.ToUnixTimeSeconds().ToString(CultureInfo.InvariantCulture);
        Assert.Equal($"2026-04-20_13-14-15 {unix} 2026 04 20 13 14 15 271 Editor 4 work-{{date}}-{{random}} {{Date}}",
            FilenameFormatter.Format("{timestamp} {unix} {yyyy} {MM} {dd} {HH} {mm} {ss} {ms} {app} {index} {window} {Date}",
                "work/{date}|{random}", "Editor", 4, Date));
        Assert.Equal("name", FilenameFormatter.Format(" {app}{window}{index}name ", date: Date));
        Assert.Equal("unfinished {", FilenameFormatter.Format("unfinished {", date: Date));
    }

    [Fact]
    public void RandomTokensUseIndependentEightCharacterBase36Values()
    {
        string[] values = FilenameFormatter.Format("{random} {random}").Split(' ');
        Assert.All(values, value => Assert.Matches("^[a-z0-9]{8}$", value));
        Assert.NotEqual(values[0], values[1]);
        Assert.NotEqual(values[0], FilenameFormatter.Format("{random}"));
    }

    [Theory]
    [InlineData(" c:/Windows\\?\\System* <data>|.   ", "c--Windows---System- -data--")]
    [InlineData("re\nmov\te\u0001\u0082\0me", "remove-me")]
    [InlineData("CON", "_CON")]
    [InlineData("nul.txt", "_nul.txt")]
    [InlineData("COM¹.dat", "_COM¹.dat")]
    [InlineData("LPT9", "_LPT9")]
    public void SanitizesWindowsPathCharactersAndDeviceNames(string input, string expected) =>
        Assert.Equal(expected, FilenameSanitizer.Sanitize(input));

    [Fact]
    public void LimitPreservesUnicodeGraphemesAndDropsTrailingDotsExposedByCapping()
    {
        string emoji = "👩🏽‍💻";
        string input = new string('é', 98) + emoji;
        Assert.Equal(new string('é', 98), FilenameSanitizer.Sanitize(input));
        Assert.Equal(196, Encoding.UTF8.GetByteCount(FilenameSanitizer.Sanitize(input)));
        Assert.Equal("name", FilenameSanitizer.Sanitize("name. more", 6));
    }

    [Theory]
    [InlineData("")]
    [InlineData("   ")]
    [InlineData("  . .  ")]
    public void EmptyNamesFallBackToDefault(string template)
    {
        Assert.Equal("Screenshot 2026-04-20 at 13-14-15", FilenameFormatter.Format(template, date: Date));
        Assert.Equal("Untitled", FilenameFormatter.Format(template, date: Date, fallback: "."));
    }

    [Fact]
    public void OnlyTemplateSlashesCreateFolders()
    {
        Assert.Equal(["2026", "04", "Editor-Windows-page"], FilenameFormatter.FormatRelativePath(
            "/../{yyyy}/./{MM}//{app}-{window}/", windowTitle: "Windows/page", appName: "Editor", date: Date));
        Assert.Equal(["no-app", "20"], FilenameFormatter.FormatRelativePath("{app}/{window}", "no-app/{dd}", date: Date));
        Assert.Equal(["Editor", "Doc"], FilenameFormatter.FormatRelativePath("{app}/{window}", "no-app/{dd}",
            windowTitle: "Doc", appName: "Editor", date: Date));
        Assert.Equal(["Screenshot 2026-04-20 at 13-14-15"], FilenameFormatter.FormatRelativePath("../..", date: Date));
        Assert.Null(FilenameFormatter.AppNameForTemplate("  Winshot  "));
        Assert.Equal("Editor", FilenameFormatter.AppNameForTemplate(" Editor "));
    }

    [Fact]
    public void UsesTheSavedFilenameAndExtension()
    {
        using var defaults = new ServicesTestDefaults();
        Defaults.Set("filenameTemplate", "Named {index}");
        Assert.Equal("Named 3.jpeg", FilenameFormatter.DefaultImageFilename(index: 3, fileExtension: "jpeg"));
        Defaults.Set("recordingFilenameTemplate", "{app}/{window}");
        Defaults.Set("recordingFilenameTemplateNoApp", "Demo/{window}");
        Assert.Equal(Path.Combine("Editor", "Doc.mov"), ImageSaveService.DefaultRecordingRelativePath("Doc", "Editor", "mov"));
        Assert.Equal(Path.Combine("Demo", "Doc.mp4"), ImageSaveService.DefaultRecordingRelativePath("Doc"));
    }
}
