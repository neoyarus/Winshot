using System.Text.Json.Serialization;

namespace Winshot;

[JsonConverter(typeof(CaptureEditState.Converter))]
public sealed record CaptureEditState
{
    [JsonPropertyName("effectsPresetRaw")] public int EffectsPresetRaw { get; set; }
    [JsonPropertyName("effectsBrightness")] public float EffectsBrightness { get; set; }
    [JsonPropertyName("effectsContrast")] public float EffectsContrast { get; set; } = 1;
    [JsonPropertyName("effectsSaturation")] public float EffectsSaturation { get; set; } = 1;
    [JsonPropertyName("effectsSharpness")] public float EffectsSharpness { get; set; }
    [JsonPropertyName("beautifyEnabled")] public bool BeautifyEnabled { get; set; }
    [JsonPropertyName("beautifyModeRaw")] public int BeautifyModeRaw { get; set; }
    [JsonPropertyName("beautifyStyleIndex")] public int BeautifyStyleIndex { get; set; }
    [JsonPropertyName("beautifyPadding")] public double BeautifyPadding { get; set; } = 48;
    [JsonPropertyName("beautifyCornerRadius")] public double BeautifyCornerRadius { get; set; } = 10;
    [JsonPropertyName("beautifyShadowRadius")] public double BeautifyShadowRadius { get; set; } = 20;
    [JsonPropertyName("beautifyBackgroundBlur")] public double BeautifyBackgroundBlur { get; set; }
    [JsonPropertyName("beautifyIsWindowSnap")] public bool BeautifyIsWindowSnap { get; set; }
    [JsonPropertyName("customBeautifyBackgroundPNG")] public byte[]? CustomBeautifyBackgroundPNG { get; set; }
    [JsonPropertyName("beautifyBackgroundEnabled")] public bool BeautifyBackgroundEnabled { get; set; } = true;
    [JsonPropertyName("measureCalibration")] public MeasureCalibration? MeasureCalibration { get; set; }

    public ImageEffectPreset EffectsPreset => Enum.IsDefined((ImageEffectPreset)EffectsPresetRaw)
        ? (ImageEffectPreset)EffectsPresetRaw : ImageEffectPreset.None;
    public ImageEffectsConfig EffectsConfig => new(EffectsPreset,
        SavedCaptureValidation.Bounded(EffectsBrightness, -.5f, .5f, 0),
        SavedCaptureValidation.Bounded(EffectsContrast, .5f, 2, 1),
        SavedCaptureValidation.Bounded(EffectsSaturation, 0, 2, 1),
        SavedCaptureValidation.Bounded(EffectsSharpness, 0, 2, 0));
    public bool HasEffects => !EffectsConfig.IsIdentity;
    public bool HasPostProcessing => HasEffects || BeautifyEnabled;
    public bool HasEditableState => HasPostProcessing || MeasureCalibration is not null;
    public BeautifyMode BeautifyMode => Enum.IsDefined((BeautifyMode)BeautifyModeRaw)
        ? (BeautifyMode)BeautifyModeRaw : BeautifyMode.Window;
    public BitmapSource? CustomBeautifyBackground => CustomBeautifyBackgroundPNG is { } png
        ? SavedCaptureValidation.Image(png) : null;

    public bool Equals(CaptureEditState? other)
    {
        if (ReferenceEquals(this, other))
            return true;
        return other is not null && Values == other.Values &&
            (CustomBeautifyBackgroundPNG is null
                ? other.CustomBeautifyBackgroundPNG is null
                : other.CustomBeautifyBackgroundPNG is { } png && CustomBeautifyBackgroundPNG.AsSpan().SequenceEqual(png));
    }

    public override int GetHashCode() => HashCode.Combine(Values, CustomBeautifyBackgroundPNG?.Length);

    private (int, float, float, float, float, bool, int, int, double, double, double, double, bool, bool, MeasureCalibration?) Values =>
        (EffectsPresetRaw, EffectsBrightness, EffectsContrast, EffectsSaturation, EffectsSharpness, BeautifyEnabled,
            BeautifyModeRaw, BeautifyStyleIndex, BeautifyPadding, BeautifyCornerRadius, BeautifyShadowRadius,
            BeautifyBackgroundBlur, BeautifyIsWindowSnap, BeautifyBackgroundEnabled, MeasureCalibration);

    public BeautifyConfig BeautifyConfig()
    {
        var normalized = this with { };
        normalized.NormalizeValues();
        var config = new BeautifyConfig
        {
            Mode = BeautifyMode,
            StyleIndex = BeautifyStyleIndex,
            Padding = normalized.BeautifyPadding,
            CornerRadius = normalized.BeautifyCornerRadius,
            ShadowRadius = normalized.BeautifyShadowRadius,
            BgRadius = 0,
            IsWindowSnap = BeautifyIsWindowSnap,
            CustomBackgroundImage = CustomBeautifyBackground,
            BackgroundBlur = normalized.BeautifyBackgroundBlur,
            BackgroundEnabled = BeautifyBackgroundEnabled
        };
        if (config.CustomBackgroundImage is not null)
            config.PrepareBackgroundCache();
        return config;
    }

    public void NormalizeValues()
    {
        var effects = EffectsConfig;
        EffectsBrightness = effects.Brightness;
        EffectsContrast = effects.Contrast;
        EffectsSaturation = effects.Saturation;
        EffectsSharpness = effects.Sharpness;
        BeautifyPadding = SavedCaptureValidation.Bounded(BeautifyPadding, 0, 1024, 48);
        BeautifyCornerRadius = SavedCaptureValidation.Bounded(BeautifyCornerRadius, 0, 1024, 10);
        BeautifyShadowRadius = SavedCaptureValidation.Bounded(BeautifyShadowRadius, 0, 100, 20);
        BeautifyBackgroundBlur = SavedCaptureValidation.Bounded(BeautifyBackgroundBlur, 0, 50, 0);
    }

    internal sealed class Converter : ModelObjectConverter<CaptureEditState>
    {
        protected override CaptureEditState Decode(JsonElement root, JsonSerializerOptions options)
        {
            var state = new CaptureEditState
            {
                EffectsPresetRaw = root.Decode<int>("effectsPresetRaw", default, options),
                EffectsBrightness = root.Decode<float>("effectsBrightness", default, options),
                EffectsContrast = root.Decode<float>("effectsContrast", 1, options),
                EffectsSaturation = root.Decode<float>("effectsSaturation", 1, options),
                EffectsSharpness = root.Decode<float>("effectsSharpness", default, options),
                BeautifyEnabled = root.Decode<bool>("beautifyEnabled", default, options),
                BeautifyModeRaw = root.Decode<int>("beautifyModeRaw", default, options),
                BeautifyStyleIndex = root.Decode<int>("beautifyStyleIndex", default, options),
                BeautifyPadding = root.Decode<double>("beautifyPadding", 48, options),
                BeautifyCornerRadius = root.Decode<double>("beautifyCornerRadius", 10, options),
                BeautifyShadowRadius = root.Decode<double>("beautifyShadowRadius", 20, options),
                BeautifyBackgroundBlur = root.Decode<double>("beautifyBackgroundBlur", default, options),
                BeautifyIsWindowSnap = root.Decode<bool>("beautifyIsWindowSnap", default, options),
                CustomBeautifyBackgroundPNG = root.Decode<byte[]?>("customBeautifyBackgroundPNG", default, options),
                BeautifyBackgroundEnabled = root.Decode<bool>("beautifyBackgroundEnabled", true, options),
                MeasureCalibration = root.Decode<MeasureCalibration?>("measureCalibration", default, options),
            };
            state.NormalizeValues();
            return state;
        }
    }
}
