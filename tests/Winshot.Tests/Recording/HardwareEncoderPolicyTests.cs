namespace Winshot.Tests.Recording;

// Swaps the process-wide Defaults store: must not run alongside other tests.
[Collection(Winshot.Tests.ServicesDefaultsCollection.Name)]
public class HardwareEncoderPolicyTests
{
    [Fact]
    public void KnownFaultingAmdDriverIsBlocked()
    {
        Assert.True(HardwareEncoderPolicy.IsBlocked("1002:32.0.32029.2010"));
        Assert.False(HardwareEncoderPolicy.IsBlocked("1002:32.0.32029.2011"));
        Assert.False(HardwareEncoderPolicy.IsBlocked("10de:32.0.15.6094"));
    }

    [Fact]
    public void CrashLogEntriesBlockMatchingDriverVersionOnAnyVendor()
    {
        var path = Path.Combine(Path.GetTempPath(), $"winshot-encpolicy-{Guid.NewGuid():N}.json");
        Defaults.UseStore(path);
        Defaults.Set("hardwareVideoEncoderBlocklist", new[] { "*:31.0.15.5000" });
        Assert.True(HardwareEncoderPolicy.IsBlocked("10de:31.0.15.5000"));
        Assert.False(HardwareEncoderPolicy.IsBlocked("10de:31.0.15.5001"));
        Defaults.Remove("hardwareVideoEncoderBlocklist");
        Defaults.Flush();
        File.Delete(path);
    }

    [Fact]
    public void VersionFormattingMatchesWindowsDriverNotation()
    {
        long v = (32L << 48) | (0L << 32) | (32029L << 16) | 2010;
        Assert.Equal("32.0.32029.2010", HardwareEncoderPolicy.FormatVersion(v));
    }
}
