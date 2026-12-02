namespace Winshot;

public static class EffectsMigration
{
    public const string MigrationKey = "legacyVividEffectStateCleared";
    public const double LegacyVividContrast = 1.2;
    public const double LegacyVividSaturation = 1.5;

    public static bool RunIfNeeded()
    {
        if (Defaults.Bool(MigrationKey))
            return false;

        bool cleared = HasLegacyVividState();
        if (cleared)
        {
            Defaults.Remove("effectsPreset");
            Defaults.Remove("effectsBrightness");
            Defaults.Remove("effectsContrast");
            Defaults.Remove("effectsSaturation");
            Defaults.Remove("effectsSharpness");
        }
        Defaults.Set(MigrationKey, true);
        return cleared;
    }

    public static bool HasLegacyVividState() =>
        Defaults.Integer("effectsPreset") == (int)ImageEffectPreset.Vivid &&
        Math.Abs(Defaults.Double("effectsContrast") - LegacyVividContrast) < .0001 &&
        Math.Abs(Defaults.Double("effectsSaturation") - LegacyVividSaturation) < .0001;
}
