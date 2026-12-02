using Microsoft.Win32;
using Xunit;

namespace Winshot.Tests;

public sealed class TrayIconTests
{
    [Fact]
    public void TryPromoteRegistryEntryMatchesFullExecutablePathIgnoringCase()
    {
        string keyName = $@"Software\Winshot-TrayIconTest-{Guid.NewGuid():N}";
        const string executablePath = @"C:\Apps\Winshot\Winshot.exe";

        try
        {
            using var fixture = Registry.CurrentUser.CreateSubKey(keyName);
            using var settings = Registry.CurrentUser.OpenSubKey(keyName)!;
            using var other = fixture.CreateSubKey("1");
            other.SetValue("ExecutablePath", @"C:\Other\Winshot.exe");
            other.SetValue("IsPromoted", 0, RegistryValueKind.DWord);
            using var missingPath = fixture.CreateSubKey("2");

            Assert.False(TrayIcon.TryPromoteRegistryEntry(settings, executablePath));

            using var match = fixture.CreateSubKey("3");
            match.SetValue("ExecutablePath", @"c:\apps\winshot\WINSHOT.EXE");

            Assert.True(TrayIcon.TryPromoteRegistryEntry(settings, executablePath));
            Assert.Equal(1, match.GetValue("IsPromoted"));
            Assert.Equal(RegistryValueKind.DWord, match.GetValueKind("IsPromoted"));
            Assert.Equal(0, other.GetValue("IsPromoted"));
            Assert.Null(missingPath.GetValue("IsPromoted"));
        }
        finally
        {
            Registry.CurrentUser.DeleteSubKeyTree(keyName, throwOnMissingSubKey: false);
        }
    }
}
