namespace Winshot.Tests;

// Swaps the process-wide Defaults store: must not run alongside other tests.
[Collection(Winshot.Tests.ServicesDefaultsCollection.Name)]
public class FoundationRuntimeTests
{
    [Fact]
    public void DefaultsReadBackValuesSetInTheSameSession()
    {
        var path = Path.Combine(Path.GetTempPath(), $"winshot-defaults-{Guid.NewGuid():N}.json");
        Defaults.UseStore(path);
        Defaults.Set("i", 3);
        Defaults.Set("l", 5_000_000_000L);
        Defaults.Set("d", 0.25);
        Defaults.Set("b", true);
        Defaults.Set("ints", new[] { 1, 2, 3 });
        Assert.Equal(3, Defaults.Integer("i"));
        Assert.Equal(3.0, Defaults.Double("i"));
        Assert.True(Defaults.Bool("i"));
        Assert.Equal("3", Defaults.String("i"));
        Assert.Equal(5_000_000_000L, Defaults.Long("l"));
        Assert.Equal(0.25, Defaults.Double("d"));
        Assert.Equal(0, Defaults.Integer("d"));
        Assert.Equal(1, Defaults.Integer("b"));
        Assert.Equal(new List<int> { 1, 2, 3 }, Defaults.IntArray("ints"));
        Defaults.Flush();
        Defaults.UseStore(path); // reload from disk (JsonElement-backed values)
        Assert.Equal(3, Defaults.Integer("i"));
        Assert.Equal(0.25, Defaults.Double("d"));
        Assert.Equal(new List<int> { 1, 2, 3 }, Defaults.IntArray("ints"));
        File.Delete(path);
    }

    [Fact]
    public void LowLevelHotkeysRequireExactModifiers()
    {
        var winShift = GlobalHotkeys.Modifiers.Win | GlobalHotkeys.Modifiers.Shift;
        Assert.True(LowLevelHotkeys.Matches(0x53, winShift, 0x53, ctrl: false, alt: false, shift: true, win: true));
        Assert.False(LowLevelHotkeys.Matches(0x53, winShift, 0x53, ctrl: false, alt: false, shift: false, win: true)); // Win+S stays Search
        Assert.False(LowLevelHotkeys.Matches(0x53, winShift, 0x53, ctrl: true, alt: false, shift: true, win: true));
        Assert.False(LowLevelHotkeys.Matches(0x53, winShift, 0x58, ctrl: false, alt: false, shift: true, win: true));
    }
}
