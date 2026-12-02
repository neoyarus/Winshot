namespace Winshot.Tests.Intelligence;

public sealed class AutoRedactorPatternTests
{
    [Theory]
    [InlineData("email", "Contact 📨 jane@example.com today", "jane@example.com")]
    [InlineData("phone", "Call (555) 123-4567", "(555) 123-4567")]
    [InlineData("ssn", "SSN 123-45-6789", "123-45-6789")]
    [InlineData("credit_card", "4111-1111-1111-1111", "4111-1111-1111-1111")]
    [InlineData("credit_card", "4111111111111111", "4111111111111111")]
    [InlineData("credit_card", "3782 822463 10005", "3782 822463 10005")]
    [InlineData("credit_card", "5500 0000 0000 0004", "5500 0000 0000 0004")]
    [InlineData("credit_card", "4111 1111 1111 111", "4111 1111 1111 111")]
    [InlineData("cvv", "CVV: 123", "CVV: 123")]
    [InlineData("expiry", "Expires 2026-12", "2026-12")]
    [InlineData("ipv4", "Server 203.0.113.42 responded", "203.0.113.42")]
    [InlineData("aws_key", "key AKIAIOSFODNN7EXAMPLE", "AKIAIOSFODNN7EXAMPLE")]
    [InlineData("secret_assignment", "token=fixture123", "token=fixture123")]
    [InlineData("hex_key", "d41d8cd98f00b204e9800998ecf8427e", "d41d8cd98f00b204e9800998ecf8427e")]
    [InlineData("bearer", "Authorization: Bearer fixture-ABC=", "Bearer fixture-ABC=")]
    public void EveryAdvertisedTypeDetectsItsRange(string type, string text, string expected)
    {
        Assert.Contains(AutoRedactor.RedactTypeNames, item => item.Key == type && item.Label.Length > 0);
        Assert.Contains(AutoRedactor.SensitiveMatches(text, [type]), match => match.Name == type && text[match.Range] == expected);
    }

    [Theory]
    [InlineData("2026 2026")]
    [InlineData("1024 768")]
    [InlineData("Total 1234 5678")]
    [InlineData("1920 1080 60")]
    [InlineData("4111 1111 1111 1112")]
    [InlineData("4111111111111112")]
    [InlineData("deadbeef")]
    [InlineData("foo@localhost")]
    [InlineData(" \t\r\n")]
    public void OrdinaryTextAndInvalidCardNumbersRemainVisible(string text) =>
        Assert.Empty(AutoRedactor.SensitiveMatches(text, ["credit_card", "hex_key", "email"]));

    [Fact]
    public void SelectedTypesFilterTheSameText()
    {
        const string text = "jane@example.com and 192.168.0.1";
        Assert.Equal("email", Assert.Single(AutoRedactor.SensitiveMatches(text, ["email"])).Name);
        Assert.Equal("ipv4", Assert.Single(AutoRedactor.SensitiveMatches(text, ["ipv4"])).Name);
        Assert.Empty(AutoRedactor.SensitiveMatches(text, []));
        Assert.Equal(2, AutoRedactor.SensitiveMatches(text, null).Count);
    }

    [Fact]
    public void LongTextStillFindsSensitiveRanges()
    {
        var text = new string('x', 50_000) + " user@example.com";
        Assert.True(AutoRedactor.ContainsSensitiveText(text));
        Assert.Equal("user@example.com", text[Assert.Single(AutoRedactor.SensitiveMatches(text, null)).Range]);
    }
}

public sealed class PIIRedactionPlannerTests
{
    private static PIIRedactionPlanner.Line Line(string text, double x = 0, double y = 100, double width = 40) =>
        new(text, new Rect(x, y, width, 20));

    private static PIIRedactionPlanner.Line[] Row(string groups, double gap = 10)
    {
        double x = 0;
        return groups.Split('|').Select(text =>
        {
            var line = Line(text, x, width: text.Length * 10);
            x += line.Bounds.Width + gap;
            return line;
        }).ToArray();
    }

    [Theory]
    [InlineData("2026|2026")]
    [InlineData("1024|768")]
    [InlineData("1234|5678")]
    [InlineData("1920|1080|60")]
    [InlineData("Total 1234|Total 5678|Total 9012")]
    public void OrdinaryPairsAndLabelsStayVisible(string groups) => Assert.Empty(PIIRedactionPlanner.Matches(Row(groups)));

    [Theory]
    [InlineData("4111|1111|1111|1111")]
    [InlineData("3782|822463|10005")]
    [InlineData("4111|1111|1111|111")]
    [InlineData("4111 1111|1111 1111")]
    public void AdjacentCardGroupsAreCoveredWithUnevenOcrSplits(string groups)
    {
        var lines = Row(groups);
        var matches = PIIRedactionPlanner.Matches(lines, ["credit_card"]);
        Assert.Equal(Enumerable.Range(0, lines.Length), matches.Select(match => match.LineIndex).Distinct().Order());
        Assert.All(matches, match => Assert.Equal(lines[match.LineIndex].Text, lines[match.LineIndex].Text[match.Range]));
    }

    [Fact]
    public void DistantColumnsAndDifferentRowsDoNotFormCards()
    {
        Assert.Empty(PIIRedactionPlanner.Matches(Row("4111|1111|1111|1111", gap: 200)));
        var lines = Row("4111|1111|1111|1111").Select((line, i) => line with { Bounds = new Rect(line.Bounds.X, i * 30, 40, 20) }).ToArray();
        Assert.Empty(PIIRedactionPlanner.Matches(lines));
    }

    [Theory]
    [InlineData("123")]
    [InlineData("1234")]
    public void CardCvvAndExpirySelectionsAreIndependent(string code)
    {
        var lines = Row($"4111|1111|1111|1111|{code}").Concat([Line("12/26", y: 60), Line("456", x: 800)]).ToArray();
        Assert.Equal(new[] { 0, 1, 2, 3 }, PIIRedactionPlanner.Matches(lines, ["credit_card"]).Select(match => match.LineIndex));
        Assert.Equal(4, Assert.Single(PIIRedactionPlanner.Matches(lines, ["cvv"])).LineIndex);
        Assert.Equal(5, Assert.Single(PIIRedactionPlanner.Matches(lines, ["expiry"])).LineIndex);
        foreach (string[] types in new[] { Array.Empty<string>(), ["email"], ["unknown"] })
            Assert.Empty(PIIRedactionPlanner.Matches(lines, types));
    }

    [Theory]
    [InlineData("CVV")]
    [InlineData(" cvc: ")]
    [InlineData("CSC")]
    [InlineData("CCV")]
    public void SeparateCvvLabelsIdentifyOnlyNearbyValues(string label)
    {
        PIIRedactionPlanner.Line[] lines = [Line(label), Line(" 1234 ", x: 50), Line("2026", x: 500)];
        var match = Assert.Single(PIIRedactionPlanner.Matches(lines, ["cvv"]));
        Assert.Equal(1, match.LineIndex);
        Assert.Equal("1234", lines[1].Text[match.Range]);
        Assert.Empty(PIIRedactionPlanner.Matches(lines, ["credit_card"]));
    }

    [Theory]
    [InlineData(0.25)]
    [InlineData(1)]
    [InlineData(4)]
    public void GroupingUsesTextSizeAndKeepsUnicodeRanges(double scale)
    {
        var lines = Row("٤١١١|١١١١|١١١١|١١١١").Select(line => line with
        {
            Bounds = new Rect(line.Bounds.X * scale, line.Bounds.Y * scale, line.Bounds.Width * scale, line.Bounds.Height * scale),
        }).ToArray();
        var matches = PIIRedactionPlanner.Matches(lines, ["credit_card"]);
        Assert.Equal(new[] { 0, 1, 2, 3 }, matches.Select(match => match.LineIndex));
        Assert.All(matches, match => Assert.Equal(lines[match.LineIndex].Text, lines[match.LineIndex].Text[match.Range]));
    }

    [Fact]
    public void EmailAndInvalidBoxesDoNotProvideCvvContext()
    {
        PIIRedactionPlanner.Line[] lines = [Line("user@example.com", width: 180), Line("123", x: 190),
            new("4111 1111 1111 1111", new Rect(double.NaN, 0, 100, 20)), new("a@b.co", Rect.Empty)];
        Assert.Equal("email", Assert.Single(PIIRedactionPlanner.Matches(lines)).Type);
    }
}
