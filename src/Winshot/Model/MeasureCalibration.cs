using System.Globalization;
using System.Text.Json.Serialization;

namespace Winshot;

[JsonConverter(typeof(MeasureUnitConverter))]
public enum MeasureUnit
{
    Millimeters, Centimeters, Meters, Inches, Feet
}

public static class MeasureUnitExtensions
{
    extension(MeasureUnit unit)
    {
        public string Symbol => unit switch
        {
            MeasureUnit.Millimeters => "mm", MeasureUnit.Centimeters => "cm", MeasureUnit.Meters => "m",
            MeasureUnit.Inches => "in", MeasureUnit.Feet => "ft", _ => ""
        };

        public double MillimetersPerUnit => unit switch
        {
            MeasureUnit.Millimeters => 1, MeasureUnit.Centimeters => 10, MeasureUnit.Meters => 1000,
            MeasureUnit.Inches => 25.4, MeasureUnit.Feet => 304.8, _ => double.NaN
        };

        public bool IsImperial => unit is MeasureUnit.Inches or MeasureUnit.Feet;
        public double Convert(double value, MeasureUnit to) => value * unit.MillimetersPerUnit / to.MillimetersPerUnit;
    }
}

public readonly record struct MeasureLength(double Value, MeasureUnit Unit);

[JsonConverter(typeof(MeasureCalibration.Converter))]
public readonly record struct MeasureCalibration(double PointsPerUnit, MeasureUnit Unit)
{
    public static MeasureCalibration? FromReference(double referencePoints, MeasureLength length)
    {
        if (!double.IsFinite(referencePoints) || referencePoints < 1 || !double.IsFinite(length.Value) || length.Value <= 0)
            return null;
        var scale = new MeasureCalibration(referencePoints / length.Value, length.Unit);
        return scale.IsValid ? scale : null;
    }

    public bool IsValid => PointsPerUnit is >= 1e-6 and <= 1e9 && Enum.IsDefined(Unit);
    public double Length(double points) => points / PointsPerUnit;
    public MeasureCalibration Converted(MeasureUnit newUnit) => new(PointsPerUnit * newUnit.MillimetersPerUnit / Unit.MillimetersPerUnit, newUnit);
    public string Format(double points, CultureInfo? locale = null) =>
        MeasureLengthFormatter.String(Length(points), Unit, locale);

    public sealed class Converter : JsonConverter<MeasureCalibration>
    {
        public override MeasureCalibration Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options)
        {
            using var document = JsonDocument.ParseValue(ref reader);
            var root = document.RootElement;
            var unit = root.Decode<MeasureUnit?>("unit", null, options);
            var result = new MeasureCalibration(root.Decode("pointsPerUnit", 0d, options), unit ?? (MeasureUnit)(-1));
            return result.IsValid ? result : throw new JsonException("Invalid measure scale.");
        }

        public override void Write(Utf8JsonWriter writer, MeasureCalibration value, JsonSerializerOptions options)
        {
            writer.WriteStartObject();
            writer.WriteNumber("pointsPerUnit", value.PointsPerUnit);
            writer.WritePropertyName("unit");
            JsonSerializer.Serialize(writer, value.Unit, options);
            writer.WriteEndObject();
        }
    }
}

public sealed class MeasureUnitConverter : JsonConverter<MeasureUnit>
{
    public override MeasureUnit Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options) =>
        reader.TokenType == JsonTokenType.String ? reader.GetString() switch
        {
            "mm" => MeasureUnit.Millimeters, "cm" => MeasureUnit.Centimeters, "m" => MeasureUnit.Meters,
            "in" => MeasureUnit.Inches, "ft" => MeasureUnit.Feet, _ => throw new JsonException("Unknown measure unit.")
        } : throw new JsonException("Expected a measure unit.");

    public override void Write(Utf8JsonWriter writer, MeasureUnit value, JsonSerializerOptions options) =>
        writer.WriteStringValue(value.Symbol);
}

public static class MeasureLengthFormatter
{
    public static string String(double value, MeasureUnit unit, CultureInfo? locale = null)
    {
        if (!double.IsFinite(value))
            return "–";

        double v = Math.Abs(value);
        if (!unit.IsImperial)
            return $"{Decimal(v, v >= 100 ? 0 : v >= 10 ? 1 : 2, locale)} {unit.Symbol}";

        double scaled = Math.Round(v * (unit == MeasureUnit.Feet ? 192 : 16), MidpointRounding.AwayFromZero);
        if (scaled >= long.MaxValue)
            return $"{Decimal(v, 0, locale)} {unit.Symbol}";

        long sixteenths = (long)scaled;
        if (unit == MeasureUnit.Inches || sixteenths < 192)
            return Inches(sixteenths);
        long feet = sixteenths / 192, remainder = sixteenths % 192;
        return remainder == 0 ? $"{feet} ft" : $"{feet} ft {Inches(remainder)}";
    }

    public static string Decimal(double value, int digits, CultureInfo? locale = null) =>
        value.ToString($"F{digits}", locale ?? CultureInfo.CurrentCulture);

    private static string Inches(long sixteenths)
    {
        long whole = sixteenths / 16, numerator = sixteenths % 16;
        int denominator = 16;
        if (numerator == 0)
            return $"{whole} in";
        while (numerator % 2 == 0)
        {
            numerator /= 2;
            denominator /= 2;
        }
        return whole == 0 ? $"{numerator}/{denominator} in" : $"{whole} {numerator}/{denominator} in";
    }
}

public static class MeasureLengthParser
{
    private static readonly (MeasureUnit Unit, string Words)[] UnitWords =
    [
        (MeasureUnit.Millimeters, "millimeters millimetres millimeter millimetre mm"),
        (MeasureUnit.Centimeters, "centimeters centimetres centimeter centimetre cm"),
        (MeasureUnit.Meters, "meters metres meter metre m"),
        (MeasureUnit.Inches, "inches inch in \" ″ ”"),
        (MeasureUnit.Feet, "feet foot ft ' ′ ’")
    ];

    private static readonly (string Word, MeasureUnit Unit)[] Suffixes = UnitWords
        .SelectMany(item => item.Words.Split(' ').Select(word => (word, item.Unit))).ToArray();

    private static readonly Dictionary<char, double> Fractions = new()
    {
        ['½'] = .5, ['¼'] = .25, ['¾'] = .75, ['⅛'] = .125, ['⅜'] = .375, ['⅝'] = .625, ['⅞'] = .875,
        ['⅓'] = 1d / 3, ['⅔'] = 2d / 3, ['⅕'] = .2, ['⅖'] = .4, ['⅗'] = .6, ['⅘'] = .8,
        ['⅙'] = 1d / 6, ['⅚'] = 5d / 6, ['⅒'] = .1,
    };

    public static MeasureLength? Parse(string text, MeasureUnit defaultUnit)
    {
        var parts = new List<(double Value, MeasureUnit? Unit)>();
        var rest = text.AsSpan().TrimStart();
        while (!rest.IsEmpty)
        {
            if (!ReadNumber(ref rest, out double number))
                return null;
            rest = rest.TrimStart();
            MeasureUnit? unit = null;
            foreach (var (word, candidate) in Suffixes)
            {
                if (!rest.StartsWith(word, StringComparison.OrdinalIgnoreCase) ||
                    (rest.Length > word.Length && char.IsLetter(rest[word.Length])))
                    continue;
                unit = candidate;
                rest = rest[word.Length..];
                break;
            }

            parts.Add((number, unit));
            while (!rest.IsEmpty && (char.IsWhiteSpace(rest[0]) || rest[0] is '.' or ','))
                rest = rest[1..];
        }

        if (parts.Count == 0)
            return null;
        var outputUnit = parts[0].Unit ?? defaultUnit;
        var total = parts[0].Value;
        if (parts.Count > 1)
        {
            if (parts[0].Unit is null)
                return null;
            var previous = outputUnit;
            for (int i = 1; i < parts.Count; i++)
            {
                var unit = parts[i].Unit;
                if (unit is null && i == parts.Count - 1 && previous == MeasureUnit.Feet)
                    unit = MeasureUnit.Inches;
                if (unit is not { } current || current.MillimetersPerUnit >= previous.MillimetersPerUnit)
                    return null;
                total += current.Convert(parts[i].Value, outputUnit);
                previous = current;
            }
        }
        return double.IsFinite(total) && total > 0 ? new MeasureLength(total, outputUnit) : null;
    }

    private static bool ReadNumber(ref ReadOnlySpan<char> rest, out double value)
    {
        if (!rest.IsEmpty && Fractions.TryGetValue(rest[0], out value))
        {
            rest = rest[1..];
            return true;
        }
        if (!ReadDigits(ref rest, out value, decimalAllowed: true))
            return false;

        if (!rest.IsEmpty && rest[0] is '/' or '⁄')
        {
            rest = rest[1..];
            if (Math.Truncate(value) != value || !ReadDigits(ref rest, out double denominator) || denominator <= 0)
                return false;
            value /= denominator;
            return true;
        }

        var tail = rest;
        while (!tail.IsEmpty && tail[0] is ' ' or '-')
            tail = tail[1..];

        if (!tail.IsEmpty && Fractions.TryGetValue(tail[0], out double fraction))
        {
            value += fraction;
            rest = tail[1..];
        }
        else if (tail.Length < rest.Length && value == Math.Truncate(value) &&
                 ReadDigits(ref tail, out double numerator) && !tail.IsEmpty && tail[0] is '/' or '⁄')
        {
            tail = tail[1..];
            if (!ReadDigits(ref tail, out double denominator) || denominator <= numerator)
                return false;
            value += numerator / denominator;
            rest = tail;
        }
        return true;
    }

    private static bool ReadDigits(ref ReadOnlySpan<char> rest, out double value, bool decimalAllowed = false)
    {
        int n = 0;
        while (n < rest.Length && char.IsAsciiDigit(rest[n]))
            n++;
        if (decimalAllowed && n + 1 < rest.Length && rest[n] is '.' or ',' && char.IsAsciiDigit(rest[n + 1]))
        {
            n += 2;
            while (n < rest.Length && char.IsAsciiDigit(rest[n]))
                n++;
        }
        value = 0;
        if (n == 0 || n > (decimalAllowed ? 15 : 9) ||
            !double.TryParse(rest[..n].ToString().Replace(',', '.'), NumberStyles.AllowDecimalPoint, CultureInfo.InvariantCulture, out value))
            return false;
        rest = rest[n..];
        return true;
    }
}
