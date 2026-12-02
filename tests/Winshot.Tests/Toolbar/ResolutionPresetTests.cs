using System.Globalization;

namespace Winshot.Tests;

public class ResolutionPresetTests
{
    [Fact]
    public void RatiosStartWithFreeformAndMatchTheirLabels()
    {
        Assert.IsType<ResolutionPreset.Freeform>(ResolutionPresetCatalog.Ratios[0]);
        Assert.Null(ResolutionPresetCatalog.Ratios[0].AspectValue);
        Assert.All(ResolutionPresetCatalog.Ratios, preset => Assert.NotEmpty(preset.Label));
        var ratios = ResolutionPresetCatalog.Ratios.OfType<ResolutionPreset.Ratio>().ToArray();
        Assert.Equal(ratios.Length, ratios.Select(ratio => ratio.Value).Distinct().Count());
        Assert.All(ratios, ratio =>
        {
            var parts = ratio.Label.Split(':', StringSplitOptions.TrimEntries);
            var width = double.Parse(parts[0], CultureInfo.InvariantCulture);
            var height = double.Parse(parts[1], CultureInfo.InvariantCulture);
            Assert.Equal(width / height, ratio.Value, 4);
        });
        foreach (double value in new[] { 16.0 / 9, 9.0 / 16, 4.0 / 3, 3.0 / 4 })
            Assert.Contains(ratios, ratio => Math.Abs(ratio.Value - value) < 0.001);
    }

    [Fact]
    public void ResolutionsArePositiveAndDistinctAndMatchTheirLabels()
    {
        var resolutions = ResolutionPresetCatalog.Resolutions.Select(Assert.IsType<ResolutionPreset.Resolution>).ToArray();
        Assert.Equal(resolutions.Length, resolutions.Select(item => (item.W, item.H)).Distinct().Count());
        Assert.All(resolutions, item =>
        {
            Assert.True(item.W > 0 && item.H > 0);
            Assert.Equal($"{item.W} × {item.H}", item.Label);
        });
    }

    [Theory]
    [InlineData("#1a2B3C")]
    [InlineData(" 1A2B3C ")]
    public void ColorCodeAcceptsOnlySixHexDigitsWithOptionalPrefix(string code)
    {
        Assert.Equal(Color.FromRgb(0x1A, 0x2B, 0x3C), ColorCode.Color(code));
        Assert.Null(ColorCode.Color("#FFF"));
        Assert.Null(ColorCode.Color("#FF112233"));
        Assert.Null(ColorCode.Color("G23456"));
        Assert.Null(ColorCode.Color("##112233"));
    }
}
