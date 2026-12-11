using System.Text.Json;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Documents;

namespace Winshot.Tests.App;

public sealed class ReleaseNotesTests
{
    private const string Notes = "### New\r\n" +
        "- **Studio**: a redesigned\r\n" +
        "  video editor (#429)\r\n" +
        "* Press `R` to bring back the last area\r\n" +
        "\r\n" +
        "## Fixed\r\n" +
        "1. One\r\n" +
        "2) Two\r\n" +
        "<!-- not shown -->\r\n" +
        "Thanks to [someone](https://github.com/someone) and\r\n" +
        "https://example.com/a.\r\n";

    [Fact]
    public void HeadingsListItemsAndParagraphsComeApart()
    {
        var blocks = ReleaseNotes.Parse(Notes);

        Assert.Equal(
            new (ReleaseNotes.BlockKind, int, string?, string)[]
            {
                (ReleaseNotes.BlockKind.Heading, 3, null, "New"),
                (ReleaseNotes.BlockKind.ListItem, 0, "•", "Studio: a redesigned video editor (#429)"),
                (ReleaseNotes.BlockKind.ListItem, 0, "•", "Press R to bring back the last area"),
                (ReleaseNotes.BlockKind.Heading, 2, null, "Fixed"),
                (ReleaseNotes.BlockKind.ListItem, 0, "1.", "One"),
                (ReleaseNotes.BlockKind.ListItem, 0, "2.", "Two"),
                (ReleaseNotes.BlockKind.Paragraph, 0, null, "Thanks to someone and https://example.com/a."),
            },
            blocks.Select(block => (block.Kind, block.Level, block.Marker, block.Text)));
    }

    [Fact]
    public void InlineMarksBecomeStyledRuns()
    {
        var spans = ReleaseNotes.Inline("**Bold** and *italic*, `a*b` [docs](https://example.com/x) see https://example.com/y.");

        Assert.Equal(
            new ReleaseNotes.Span[]
            {
                new("Bold", Bold: true),
                new(" and "),
                new("italic", Italic: true),
                new(", "),
                new("a*b", Code: true),
                new(" "),
                new("docs", Link: "https://example.com/x"),
                new(" see "),
                new("https://example.com/y", Link: "https://example.com/y"),
                new("."),
            },
            spans);
    }

    [Theory]
    [InlineData("2 * 3 = 6")]
    [InlineData("an unclosed ** stays")]
    [InlineData("snake_case_name")]
    [InlineData("a lone ` tick")]
    public void TextThatIsntMarkupStaysAsWritten(string text) =>
        Assert.Equal(new[] { new ReleaseNotes.Span(text) }, ReleaseNotes.Inline(text));

    [Fact]
    public void EscapedMarksAndNonWebLinksAreText()
    {
        Assert.Equal(new[] { new ReleaseNotes.Span("*not italic*") }, ReleaseNotes.Inline(@"\*not italic\*"));
        Assert.All(ReleaseNotes.Inline("[run](javascript:alert(1)) [file](file:///C:/x)"), span => Assert.Null(span.Link));
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData(" \n\n<!-- only a comment -->\n")]
    public void EmptyNotesHaveNoBlocks(string? notes) => Assert.Empty(ReleaseNotes.Parse(notes));

    [Fact]
    public void TheReleaseCarriesItsNotesFromGitHub()
    {
        var release = JsonSerializer.Deserialize<AppController.Release>(
            """{"tag_name":"v1.0.12","html_url":"https://github.com/neoyarus/Winshot/releases/tag/v1.0.12","prerelease":false,"draft":false,"body":"### New\n- A"}""");
        Assert.Equal("### New\n- A", release!.Notes);
    }
}

[Collection("Overlay")]
public sealed class UpdateAlertTests
{
    // WPF registers pack:// resources (the shared control styles, the app icon) in Application's type initializer,
    // which the running app always triggers; touching the type does it here without creating an Application.
    static UpdateAlertTests() => _ = Application.Current;

    [Fact]
    public void TheWindowShowsTheVersionsNotesAndSparklesThreeChoices()
    {
        KeyboardShortcutMatcherTests.RunSta(() =>
        {
            var (window, choice) = UpdateAlertController.Create("1.0.12", "1.0.11", "### New\n- **Faster** capture", installable: true);
            var texts = Descendants<TextBlock>(window).Select(TextOf).ToList();
            Assert.Contains("A new version of Winshot is available!", texts);
            Assert.Contains("Winshot 1.0.12 is now available (you have 1.0.11). Would you like to install it now?", texts);
            Assert.Contains("New", texts);
            Assert.Contains("Faster capture", texts);

            var buttons = Descendants<Button>(window).ToList();
            Assert.Equal(new[] { "Skip This Version", "Remind Me Later", "Install Update" }, buttons.Select(b => (string)b.Content));
            Assert.True(buttons[2].IsDefault);
            Assert.True(buttons[1].IsCancel);
            Assert.Equal(ResizeMode.CanResize, window.ResizeMode);
            Assert.Equal(UpdateAlertChoice.RemindLater, choice());

            buttons[0].RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            Assert.Equal(UpdateAlertChoice.Skip, choice());
        });
    }

    [Fact]
    public void WithoutNotesTheBoxIsHiddenAndTheWindowKeepsItsSize()
    {
        KeyboardShortcutMatcherTests.RunSta(() =>
        {
            var (window, choice) = UpdateAlertController.Create("1.0.12", "1.0.11", "  ", installable: false);
            Assert.Empty(Descendants<ScrollViewer>(window));
            Assert.Equal(ResizeMode.NoResize, window.ResizeMode);
            Assert.Contains("Winshot 1.0.12 is now available (you have 1.0.11). Would you like to download it now?",
                Descendants<TextBlock>(window).Select(TextOf));

            var download = Descendants<Button>(window).Single(b => (string)b.Content == "Download");
            download.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            Assert.Equal(UpdateAlertChoice.Install, choice());
        });
    }

    private static string TextOf(TextBlock block) =>
        block.Inlines.Count == 0 ? block.Text : new TextRange(block.ContentStart, block.ContentEnd).Text;

    private static IEnumerable<T> Descendants<T>(DependencyObject root) where T : DependencyObject
    {
        foreach (var child in LogicalTreeHelper.GetChildren(root).OfType<DependencyObject>())
        {
            if (child is T match) yield return match;
            foreach (var nested in Descendants<T>(child)) yield return nested;
        }
    }
}
