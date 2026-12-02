using System.Text;
using System.Text.Json.Serialization;

namespace Winshot;

[JsonConverter(typeof(CodableAnnotation.Converter))]
public sealed class CodableAnnotation
{
    [JsonPropertyName("tool")] public int Tool { get; set; }
    [JsonPropertyName("startX")] public double StartX { get; set; }
    [JsonPropertyName("startY")] public double StartY { get; set; }
    [JsonPropertyName("endX")] public double EndX { get; set; }
    [JsonPropertyName("endY")] public double EndY { get; set; }
    [JsonPropertyName("colorRGBA")] public double[] ColorRGBA { get; set; } = [1, 0, 0, 1];
    [JsonPropertyName("strokeWidth")] public double StrokeWidth { get; set; } = 3;
    [JsonPropertyName("text")] public string? Text { get; set; }
    [JsonPropertyName("attributedTextRTF")] public byte[]? AttributedTextRTF { get; set; }
    [JsonPropertyName("fontSize")] public double FontSize { get; set; } = 20;
    [JsonPropertyName("isBold")] public bool IsBold { get; set; }
    [JsonPropertyName("isItalic")] public bool IsItalic { get; set; }
    [JsonPropertyName("isUnderline")] public bool IsUnderline { get; set; }
    [JsonPropertyName("isStrikethrough")] public bool IsStrikethrough { get; set; }
    [JsonPropertyName("textDrawRect")] public double[]? TextDrawRect { get; set; }
    [JsonPropertyName("textBgColorRGBA")] public double[]? TextBgColorRGBA { get; set; }
    [JsonPropertyName("textOutlineColorRGBA")] public double[]? TextOutlineColorRGBA { get; set; }
    [JsonPropertyName("textGlyphStrokeColorRGBA")] public double[]? TextGlyphStrokeColorRGBA { get; set; }
    [JsonPropertyName("textAlignment")] public int TextAlignment { get; set; }
    [JsonPropertyName("fontFamilyName")] public string? FontFamilyName { get; set; }
    [JsonPropertyName("textImagePNG")] public byte[]? TextImagePNG { get; set; }
    [JsonPropertyName("number")] public int? Number { get; set; }
    [JsonPropertyName("numberFormat")] public int NumberFormat { get; set; }
    [JsonPropertyName("points")] public double[]?[]? Points { get; set; }
    [JsonPropertyName("pressures")] public double[]? Pressures { get; set; }
    [JsonPropertyName("controlPointXY")] public double[]? ControlPointXY { get; set; }
    [JsonPropertyName("anchorPoints")] public double[]?[]? AnchorPoints { get; set; }
    [JsonPropertyName("rotation")] public double Rotation { get; set; }
    [JsonPropertyName("isRounded")] public bool? IsRounded { get; set; }
    [JsonPropertyName("rectCornerRadius")] public double RectCornerRadius { get; set; }
    [JsonPropertyName("lineStyle")] public int LineStyle { get; set; }
    [JsonPropertyName("arrowStyle")] public int ArrowStyle { get; set; }
    [JsonPropertyName("arrowReversed")] public bool ArrowReversed { get; set; }
    [JsonPropertyName("rectFillStyle")] public int RectFillStyle { get; set; }
    [JsonPropertyName("outlineColorRGBA")] public double[]? OutlineColorRGBA { get; set; }
    [JsonPropertyName("stampImagePNG")] public byte[]? StampImagePNG { get; set; }
    [JsonPropertyName("isCaptureStamp")] public bool? IsCaptureStamp { get; set; }
    [JsonPropertyName("bakedBlurPNG")] public byte[]? BakedBlurPNG { get; set; }
    [JsonPropertyName("loupeMagnification")] public double? LoupeMagnification { get; set; }
    [JsonPropertyName("loupeSourceRect")] public double[]? LoupeSourceRect { get; set; }
    [JsonPropertyName("loupeOutlineEnabled")] public bool LoupeOutlineEnabled { get; set; }
    [JsonPropertyName("measureInPoints")] public bool MeasureInPoints { get; set; }
    [JsonPropertyName("measureCalibration")] public MeasureCalibration? MeasureCalibration { get; set; }
    [JsonPropertyName("censorMode")] public int CensorMode { get; set; }
    [JsonPropertyName("groupID")] public string? GroupID { get; set; }
    [JsonPropertyName("randomSeed")] public uint RandomSeed { get; set; }
    [JsonPropertyName("dimOpacity")] public double DimOpacity { get; set; } = 0.55;

    public CodableAnnotation() { }

    public CodableAnnotation(int tool, double startX, double startY, double endX, double endY, double[] colorRGBA, double strokeWidth)
    {
        Tool = tool;
        StartX = startX;
        StartY = startY;
        EndX = endX;
        EndY = endY;
        ColorRGBA = colorRGBA;
        StrokeWidth = strokeWidth;
    }

    internal sealed class Converter : ModelObjectConverter<CodableAnnotation>
    {
        protected override CodableAnnotation Decode(JsonElement root, JsonSerializerOptions options)
        {
            if (!root.TryGetProperty("tool", out var tool) || tool.ValueKind != JsonValueKind.Number || !tool.TryGetInt32(out int raw))
                throw new JsonException("An annotation requires a tool.");

            // An explicitly supplied image or RTF field must be restorable.
            // Silently dropping a damaged baked censor could reveal raw pixels.
            byte[]? Payload(string key)
            {
                if (!root.TryGetProperty(key, out var element) || element.ValueKind == JsonValueKind.Null)
                    return null;
                if (element.ValueKind != JsonValueKind.String || !element.TryGetBytesFromBase64(out var bytes))
                    throw new JsonException($"Invalid annotation payload {key}.");
                return bytes;
            }

            return new CodableAnnotation
            {
                Tool = raw,
                StartX = root.Decode<double>("startX", default, options),
                StartY = root.Decode<double>("startY", default, options),
                EndX = root.Decode<double>("endX", default, options),
                EndY = root.Decode<double>("endY", default, options),
                ColorRGBA = root.Decode<double[]>("colorRGBA", [1, 0, 0, 1], options),
                StrokeWidth = root.Decode<double>("strokeWidth", 3, options),
                Text = root.Decode<string?>("text", default, options),
                AttributedTextRTF = Payload("attributedTextRTF"),
                FontSize = root.Decode<double>("fontSize", 20, options),
                IsBold = root.Decode<bool>("isBold", default, options),
                IsItalic = root.Decode<bool>("isItalic", default, options),
                IsUnderline = root.Decode<bool>("isUnderline", default, options),
                IsStrikethrough = root.Decode<bool>("isStrikethrough", default, options),
                TextDrawRect = root.Decode<double[]?>("textDrawRect", default, options),
                TextBgColorRGBA = root.Decode<double[]?>("textBgColorRGBA", default, options),
                TextOutlineColorRGBA = root.Decode<double[]?>("textOutlineColorRGBA", default, options),
                TextGlyphStrokeColorRGBA = root.Decode<double[]?>("textGlyphStrokeColorRGBA", default, options),
                TextAlignment = root.Decode<int>("textAlignment", default, options),
                FontFamilyName = root.Decode<string?>("fontFamilyName", default, options),
                TextImagePNG = Payload("textImagePNG"),
                Number = root.Decode<int?>("number", default, options),
                NumberFormat = root.Decode<int>("numberFormat", default, options),
                Points = root.Decode<double[]?[]?>("points", default, options),
                Pressures = root.Decode<double[]?>("pressures", default, options),
                ControlPointXY = root.Decode<double[]?>("controlPointXY", default, options),
                AnchorPoints = root.Decode<double[]?[]?>("anchorPoints", default, options),
                Rotation = root.Decode<double>("rotation", default, options),
                IsRounded = root.Decode<bool?>("isRounded", default, options),
                RectCornerRadius = root.Decode<double>("rectCornerRadius", default, options),
                LineStyle = root.Decode<int>("lineStyle", default, options),
                ArrowStyle = root.Decode<int>("arrowStyle", default, options),
                ArrowReversed = root.Decode<bool>("arrowReversed", default, options),
                RectFillStyle = root.Decode<int>("rectFillStyle", default, options),
                OutlineColorRGBA = root.Decode<double[]?>("outlineColorRGBA", default, options),
                StampImagePNG = Payload("stampImagePNG"),
                IsCaptureStamp = root.Decode<bool?>("isCaptureStamp", default, options),
                BakedBlurPNG = Payload("bakedBlurPNG"),
                LoupeMagnification = root.Decode<double?>("loupeMagnification", default, options),
                LoupeSourceRect = root.Decode<double[]?>("loupeSourceRect", default, options),
                LoupeOutlineEnabled = root.Decode<bool>("loupeOutlineEnabled", default, options),
                MeasureInPoints = root.Decode<bool>("measureInPoints", default, options),
                MeasureCalibration = root.Decode<MeasureCalibration?>("measureCalibration", default, options),
                CensorMode = root.Decode<int>("censorMode", default, options),
                GroupID = root.Decode<string?>("groupID", default, options),
                RandomSeed = root.Decode<uint>("randomSeed", default, options),
                DimOpacity = root.Decode<double>("dimOpacity", 0.55, options),
            };
        }
    }
}

public partial class Annotation
{
    public CodableAnnotation ToCodable() => new((int)Tool, StartPoint.X, StartPoint.Y, EndPoint.X, EndPoint.Y, EncodeColor(Color), StrokeWidth)
    {
        Text = Text,
        AttributedTextRTF = AttributedText?.ToRtf(),
        FontSize = FontSize,
        IsBold = IsBold,
        IsItalic = IsItalic,
        IsUnderline = IsUnderline,
        IsStrikethrough = IsStrikethrough,
        TextDrawRect = TextDrawRect == default || TextDrawRect.IsEmpty ? null : EncodeRect(TextDrawRect),
        TextBgColorRGBA = EncodeOptionalColor(TextBgColor),
        TextOutlineColorRGBA = EncodeOptionalColor(TextOutlineColor),
        TextGlyphStrokeColorRGBA = EncodeOptionalColor(TextGlyphStrokeColor),
        TextAlignment = (int)TextAlignment,
        FontFamilyName = FontFamilyName,
        TextImagePNG = EncodeImage(TextImage),
        Number = Number,
        NumberFormat = (int)NumberFormat,
        Points = Points?.Select(EncodePoint).ToArray(),
        Pressures = Pressures?.ToArray(),
        ControlPointXY = ControlPoint is { } control ? EncodePoint(control) : null,
        AnchorPoints = AnchorPoints?.Select(EncodePoint).ToArray(),
        Rotation = Rotation,
        IsRounded = IsRounded ? true : null,
        RectCornerRadius = RectCornerRadius,
        LineStyle = (int)LineStyle,
        ArrowStyle = (int)ArrowStyle,
        ArrowReversed = ArrowReversed,
        RectFillStyle = (int)RectFillStyle,
        OutlineColorRGBA = EncodeOptionalColor(OutlineColor),
        StampImagePNG = EncodeImage(StampImage),
        IsCaptureStamp = IsCaptureStamp ? true : null,
        BakedBlurPNG = Tool == AnnotationTool.Loupe ? null : EncodeImage(BakedBlurNSImage),
        LoupeMagnification = LoupeMagnification,
        LoupeSourceRect = LoupeSourceRect is { } origin ? EncodeRect(origin) : null,
        LoupeOutlineEnabled = LoupeOutlineEnabled,
        MeasureInPoints = MeasureInPoints,
        MeasureCalibration = MeasureCalibration,
        CensorMode = (int)CensorMode,
        GroupID = GroupID?.ToString("D"),
        RandomSeed = RandomSeed,
        DimOpacity = DimOpacity
    };

    public static Annotation? FromCodable(CodableAnnotation value)
    {
        if (!Enum.IsDefined((AnnotationTool)value.Tool) ||
            SavedCaptureValidation.Point([value.StartX, value.StartY]) is not { } start ||
            SavedCaptureValidation.Point([value.EndX, value.EndY]) is not { } end ||
            (value.Text is { } text && Encoding.UTF8.GetByteCount(text) > SavedCaptureValidation.MaximumRTFBytes))
            return null;

        var annotation = new Annotation((AnnotationTool)value.Tool, start, end, DecodeColor(value.ColorRGBA),
            SavedCaptureValidation.Bounded(value.StrokeWidth, 0, 1024, 3))
        {
            Text = value.Text,
            FontSize = SavedCaptureValidation.Bounded(value.FontSize, 1, 4096, 20),
            IsBold = value.IsBold,
            IsItalic = value.IsItalic,
            IsUnderline = value.IsUnderline,
            IsStrikethrough = value.IsStrikethrough,
            TextDrawRect = SavedCaptureValidation.Rect(value.TextDrawRect) ?? default,
            TextBgColor = DecodeOptionalColor(value.TextBgColorRGBA),
            TextOutlineColor = DecodeOptionalColor(value.TextOutlineColorRGBA),
            TextGlyphStrokeColor = DecodeOptionalColor(value.TextGlyphStrokeColorRGBA),
            TextAlignment = EnumValue<TextAlignment>(value.TextAlignment),
            FontFamilyName = value.FontFamilyName,
            Number = value.Number,
            NumberFormat = EnumValue<NumberFormat>(value.NumberFormat),
            ControlPoint = SavedCaptureValidation.Point(value.ControlPointXY),
            AnchorPoints = DecodePoints(value.AnchorPoints),
            Rotation = SavedCaptureValidation.Bounded(value.Rotation, -1_000_000, 1_000_000, 0),
            IsRounded = value.IsRounded ?? false,
            RectCornerRadius = SavedCaptureValidation.Bounded(value.RectCornerRadius, 0, 1024, 0),
            LineStyle = EnumValue<LineStyle>(value.LineStyle),
            ArrowStyle = EnumValue<ArrowStyle>(value.ArrowStyle),
            ArrowReversed = value.ArrowReversed,
            RectFillStyle = EnumValue<RectFillStyle>(value.RectFillStyle),
            OutlineColor = DecodeOptionalColor(value.OutlineColorRGBA),
            IsCaptureStamp = value.IsCaptureStamp ?? false,
            LoupeMagnification = SavedCaptureValidation.Bounded(value.LoupeMagnification ?? 2, .1, 100, 2),
            LoupeSourceRect = SavedCaptureValidation.Rect(value.LoupeSourceRect),
            LoupeOutlineEnabled = value.LoupeOutlineEnabled,
            MeasureInPoints = value.MeasureInPoints,
            MeasureCalibration = value.MeasureCalibration is { IsValid: true } scale ? scale : null,
            CensorMode = EnumValue<CensorMode>(value.CensorMode),
            GroupID = Guid.TryParse(value.GroupID, out var group) ? group : null,
            DimOpacity = double.IsFinite(value.DimOpacity) && value.DimOpacity > 0 ? Math.Min(1, value.DimOpacity) : .55
        };

        if (value.RandomSeed != 0)
            annotation.RandomSeed = value.RandomSeed;
        if (value.Points is { } points)
        {
            annotation.Points = [];
            if (value.Pressures is not null)
                annotation.Pressures = [];
            for (int i = 0; i < points.Length; i++)
            {
                if (SavedCaptureValidation.Point(points[i]) is not { } p)
                    continue;
                annotation.Points.Add(p);
                if (value.Pressures is { } pressures)
                    annotation.Pressures!.Add(SavedCaptureValidation.Bounded(i < pressures.Length ? pressures[i] : 1, 0, 1, 1));
            }
        }

        if (value.AttributedTextRTF is { } rtf && (annotation.AttributedText = AttributedText.FromRtf(rtf)) is null ||
            value.TextImagePNG is { } textPng && (annotation.TextImage = SavedCaptureValidation.Image(textPng)) is null ||
            value.StampImagePNG is { } stampPng && (annotation.StampImage = SavedCaptureValidation.Image(stampPng)) is null ||
            value.BakedBlurPNG is { } bakedPng && (annotation.BakedBlurNSImage = SavedCaptureValidation.Image(bakedPng)) is null)
            return null;

        if (annotation.Tool == AnnotationTool.Text && annotation.TextGlyphStrokeColor is not null &&
            annotation.AttributedText is not null && annotation.TextDrawRect != default && !annotation.ReRenderTextImage(applyFormatting: false))
            return null;
        return annotation;
    }

    private static T EnumValue<T>(int raw) where T : struct, Enum
    {
        var value = (T)Enum.ToObject(typeof(T), raw);
        return Enum.IsDefined(value) ? value : default;
    }

    private static double[] EncodeColor(Color c) => [c.RedComponent, c.GreenComponent, c.BlueComponent, c.AlphaComponent];
    private static double[]? EncodeOptionalColor(Color? c) => c is { } color ? EncodeColor(color) : null;
    private static Color DecodeColor(double[] rgba) => rgba.Length >= 4 && rgba.Take(4).All(double.IsFinite)
        ? ColorExtensions.RGBA(rgba[0], rgba[1], rgba[2], rgba[3]) : Colors.Red;
    private static Color? DecodeOptionalColor(double[]? rgba) => rgba is null ? null : DecodeColor(rgba);
    private static double[] EncodeRect(Rect rect) => [rect.X, rect.Y, rect.Width, rect.Height];
    private static double[] EncodePoint(Point p) => [p.X, p.Y];
    private static List<Point>? DecodePoints(double[]?[]? values) =>
        values?.Select(SavedCaptureValidation.Point).OfType<Point>().ToList();
    private static byte[]? EncodeImage(BitmapSource? image) => image is null ? null : BitmapUtil.EncodePng(image);
}

public static class AnnotationSerializer
{
    public static byte[]? Encode(IEnumerable<Annotation> annotations)
    {
        try { return JsonSerializer.SerializeToUtf8Bytes(annotations.Select(a => a.ToCodable()).ToList(), JsonOptions.Lenient); }
        catch (Exception e) when (e is JsonException or ArgumentException or IOException or InvalidOperationException or NotSupportedException)
        {
            return null;
        }
    }

    public static List<Annotation>? Decode(byte[] data, bool requireAll = false)
    {
        var codables = LenientArrayDecoder.Decode<CodableAnnotation>(data, requireAll);
        if (codables is null)
            return null;

        var result = new List<Annotation>(codables.Count);
        foreach (var value in codables)
        {
            if (Annotation.FromCodable(value) is { } annotation)
                result.Add(annotation);
            else if (requireAll)
                return null;
        }
        return requireAll || result.Count > 0 ? result : null;
    }
}

