namespace Winshot;

public sealed class EffectsCompositionInstruction
{
    public readonly record struct TimeMapEntry(double CompStart, double CompEnd, double SourceStart, double Factor);
}
