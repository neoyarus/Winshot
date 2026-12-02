namespace Winshot;

public abstract record ResolutionPreset
{
    private ResolutionPreset() { }

    public sealed record Freeform : ResolutionPreset;
    public sealed record Ratio(string Title, double Value) : ResolutionPreset;
    public sealed record Resolution(string Title, int W, int H) : ResolutionPreset;

    public string Label => this switch
    {
        Ratio ratio => ratio.Title,
        Resolution resolution => resolution.Title,
        _ => L("Freeform")
    };

    public double? AspectValue => this is Ratio ratio ? ratio.Value : null;
}

public static class ResolutionPresetCatalog
{
    public static IReadOnlyList<ResolutionPreset> Ratios { get; } =
    [
        new ResolutionPreset.Freeform(),
        new ResolutionPreset.Ratio("1 : 1", 1.0),
        new ResolutionPreset.Ratio("4 : 3", 4.0 / 3),
        new ResolutionPreset.Ratio("3 : 2", 3.0 / 2),
        new ResolutionPreset.Ratio("16 : 10", 16.0 / 10),
        new ResolutionPreset.Ratio("16 : 9", 16.0 / 9),
        new ResolutionPreset.Ratio("21 : 9", 21.0 / 9),
        new ResolutionPreset.Ratio("5 : 1", 5.0),
        new ResolutionPreset.Ratio("3 : 4", 3.0 / 4),
        new ResolutionPreset.Ratio("9 : 16", 9.0 / 16)
    ];

    public static IReadOnlyList<ResolutionPreset> Resolutions { get; } =
    [
        new ResolutionPreset.Resolution("1920 × 1080", 1920, 1080),
        new ResolutionPreset.Resolution("1920 × 384", 1920, 384),
        new ResolutionPreset.Resolution("1280 × 720", 1280, 720),
        new ResolutionPreset.Resolution("1080 × 1080", 1080, 1080),
        new ResolutionPreset.Resolution("1080 × 1920", 1080, 1920),
        new ResolutionPreset.Resolution("800 × 600", 800, 600),
        new ResolutionPreset.Resolution("640 × 480", 640, 480)
    ];
}
