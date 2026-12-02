using System.Globalization;
using System.Text.Json;

namespace Winshot.Tests;

public sealed class MeasureCalibrationTests
{
    [Theory]
    [InlineData(" 90 ", MeasureUnit.Millimeters, 90, MeasureUnit.Millimeters)]
    [InlineData("3,5", MeasureUnit.Centimeters, 3.5, MeasureUnit.Centimeters)]
    [InlineData(".5", MeasureUnit.Meters, .5, MeasureUnit.Meters)]
    [InlineData("90MM", MeasureUnit.Inches, 90, MeasureUnit.Millimeters)]
    [InlineData("1 metre.", MeasureUnit.Inches, 1, MeasureUnit.Meters)]
    [InlineData("8′", MeasureUnit.Inches, 8, MeasureUnit.Feet)]
    [InlineData("3 1/2 in", MeasureUnit.Millimeters, 3.5, MeasureUnit.Inches)]
    [InlineData("3-1/2\"", MeasureUnit.Millimeters, 3.5, MeasureUnit.Inches)]
    [InlineData("3½", MeasureUnit.Inches, 3.5, MeasureUnit.Inches)]
    [InlineData("3 ½ in", MeasureUnit.Inches, 3.5, MeasureUnit.Inches)]
    [InlineData("5 3⁄16", MeasureUnit.Inches, 5.1875, MeasureUnit.Inches)]
    [InlineData("6'2\"", MeasureUnit.Millimeters, 6 + 2d / 12, MeasureUnit.Feet)]
    [InlineData("6 ft 2 1/2 in", MeasureUnit.Millimeters, 6 + 2.5 / 12, MeasureUnit.Feet)]
    [InlineData("6 ft 2", MeasureUnit.Millimeters, 6 + 2d / 12, MeasureUnit.Feet)]
    [InlineData("1 m 50 cm", MeasureUnit.Millimeters, 1.5, MeasureUnit.Meters)]
    public void ParsesTypedLengths(string text, MeasureUnit defaultUnit, double expected, MeasureUnit unit)
    {
        var result = Assert.IsType<MeasureLength>(MeasureLengthParser.Parse(text, defaultUnit));
        Assert.Equal(unit, result.Unit);
        Assert.Equal(expected, result.Value, 9);
    }

    [Theory]
    [InlineData("")]
    [InlineData("   ")]
    [InlineData("mm")]
    [InlineData("0 mm")]
    [InlineData("-3")]
    [InlineData("3/0")]
    [InlineData("1 2")]
    [InlineData("2 in 3 ft")]
    [InlineData("3 1/2/4")]
    [InlineData("12 mmx")]
    [InlineData("9e99999")]
    [InlineData("1 in 2 in")]
    public void RejectsInvalidLengths(string text) => Assert.Null(MeasureLengthParser.Parse(text, MeasureUnit.Millimeters));

    [Theory]
    [InlineData(3.456, MeasureUnit.Millimeters, "3.46 mm")]
    [InlineData(34.56, MeasureUnit.Millimeters, "34.6 mm")]
    [InlineData(345.6, MeasureUnit.Millimeters, "346 mm")]
    [InlineData(3.5, MeasureUnit.Inches, "3 1/2 in")]
    [InlineData(.25, MeasureUnit.Inches, "1/4 in")]
    [InlineData(5.19, MeasureUnit.Inches, "5 3/16 in")]
    [InlineData(6 + 2.5 / 12, MeasureUnit.Feet, "6 ft 2 1/2 in")]
    [InlineData(4, MeasureUnit.Feet, "4 ft")]
    [InlineData(.5, MeasureUnit.Feet, "6 in")]
    [InlineData((11 + 31d / 32) / 12, MeasureUnit.Feet, "1 ft")]
    public void FormatsMetricAndTapeMeasureLengths(double value, MeasureUnit unit, string expected) =>
        Assert.Equal(expected, MeasureLengthFormatter.String(value, unit, CultureInfo.InvariantCulture));

    [Fact]
    public void ConvertsAndPersistsScale()
    {
        var scale = Assert.IsType<MeasureCalibration>(MeasureCalibration.FromReference(270, new MeasureLength(90, MeasureUnit.Millimeters)));
        Assert.Equal(3, scale.PointsPerUnit);
        Assert.Equal(200, scale.Length(600));
        Assert.Equal("200 mm", scale.Format(600, CultureInfo.InvariantCulture));
        Assert.Equal(200 / 25.4, scale.Converted(MeasureUnit.Inches).Length(600), 9);
        Assert.Null(MeasureCalibration.FromReference(0, new MeasureLength(90, MeasureUnit.Millimeters)));
        Assert.Equal("2,50 cm", MeasureLengthFormatter.String(2.5, MeasureUnit.Centimeters, CultureInfo.GetCultureInfo("de-DE")));

        var state = new CaptureEditState { MeasureCalibration = scale };
        Assert.True(state.HasEditableState);
        Assert.False(state.HasPostProcessing);
        string json = JsonSerializer.Serialize(state);
        Assert.Contains("\"unit\":\"mm\"", json);
        Assert.Equal(scale, JsonSerializer.Deserialize<CaptureEditState>(json)?.MeasureCalibration);
    }

    [Theory]
    [InlineData("""{"pointsPerUnit":2.5,"unit":"furlong"}""")]
    [InlineData("""{"pointsPerUnit":0,"unit":"cm"}""")]
    [InlineData("""{"unit":"cm"}""")]
    public void RejectsUnsupportedCalibration(string json) =>
        Assert.Throws<JsonException>(() => JsonSerializer.Deserialize<MeasureCalibration>(json));

    [Theory]
    [InlineData(NumberFormat.Decimal, 27, "27")]
    [InlineData(NumberFormat.Roman, 14, "XIV")]
    [InlineData(NumberFormat.Roman, 8000, "MMMCMXCIX")]
    [InlineData(NumberFormat.Roman, 0, "I")]
    [InlineData(NumberFormat.Alpha, 26, "Z")]
    [InlineData(NumberFormat.Alpha, 27, "A")]
    [InlineData(NumberFormat.AlphaLower, 28, "b")]
    public void NumberFormatsPreserveMacshotSemantics(NumberFormat format, int value, string expected) =>
        Assert.Equal(expected, format.Format(value));
}
