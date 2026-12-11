using System.Security.Cryptography;

namespace Winshot.Tests.App;

public class UpdaterTests
{
    private static (string PublicKey, string Signature) Sign(byte[] data, ECDsa key) =>
        (Convert.ToBase64String(key.ExportSubjectPublicKeyInfo()),
         Convert.ToBase64String(key.SignData(data, HashAlgorithmName.SHA256, DSASignatureFormat.IeeeP1363FixedFieldConcatenation)));

    [Fact]
    public void SignedInstallerVerifiesAndTamperingIsRejected()
    {
        var path = Path.Combine(Path.GetTempPath(), $"winshot-update-{Guid.NewGuid():N}.exe");
        var payload = new byte[300_000];
        Random.Shared.NextBytes(payload);
        File.WriteAllBytes(path, payload);
        try
        {
            using var key = ECDsa.Create(ECCurve.NamedCurves.nistP256);
            var (publicKey, signature) = Sign(payload, key);
            Assert.True(UpdateVerification.Verify(path, signature, [publicKey]));

            // A different key must not be accepted.
            using var other = ECDsa.Create(ECCurve.NamedCurves.nistP256);
            Assert.False(UpdateVerification.Verify(path, signature, [Convert.ToBase64String(other.ExportSubjectPublicKeyInfo())]));

            // One flipped byte in the installer breaks the signature.
            payload[12345] ^= 0x40;
            File.WriteAllBytes(path, payload);
            Assert.False(UpdateVerification.Verify(path, signature, [publicKey]));

            // Malformed signatures are rejected, not thrown.
            Assert.False(UpdateVerification.Verify(path, "not base64!", [publicKey]));
            Assert.False(UpdateVerification.Verify(path, Convert.ToBase64String(new byte[10]), [publicKey]));
        }
        finally { File.Delete(path); }
    }

    [Fact]
    public void ShippedTrustedKeyIsAValidP256Key()
    {
        Assert.NotEmpty(UpdateVerification.TrustedPublicKeys);
        foreach (var k in UpdateVerification.TrustedPublicKeys)
        {
            using var key = ECDsa.Create();
            key.ImportSubjectPublicKeyInfo(Convert.FromBase64String(k), out _);
            Assert.Equal(256, key.KeySize);
        }
    }

    [Fact]
    public void ReleaseAssetsMustBeTheSignedGitHubInstaller()
    {
        const string Base = "https://github.com/neoyarus/Winshot/releases/download/v1.0.1/";
        var good = new AppController.Release("v1.0.1", "https://github.com/neoyarus/Winshot/releases/tag/v1.0.1", false, false, null,
        [
            new("Winshot-Setup-1.0.1.exe", Base + "Winshot-Setup-1.0.1.exe", 1000),
            new("Winshot-Setup-1.0.1.exe.sig", Base + "Winshot-Setup-1.0.1.exe.sig", 88),
        ]);
        var (installer, signature) = AppController.SignedInstaller(good);
        Assert.Equal("Winshot-Setup-1.0.1.exe", installer?.Name);
        Assert.Equal("Winshot-Setup-1.0.1.exe.sig", signature?.Name);

        var unsigned = good with { Assets = [good.Assets![0]] };
        Assert.Null(AppController.SignedInstaller(unsigned).Signature);

        var elsewhere = good with
        {
            Assets = [new("Winshot-Setup-1.0.1.exe", "https://example.com/Winshot-Setup-1.0.1.exe", 1000), good.Assets![1]],
        };
        Assert.Null(AppController.SignedInstaller(elsewhere).Installer);

        var otherRepo = good with
        {
            Assets = [new("Winshot-Setup-1.0.1.exe", "https://github.com/someone/Winshot/releases/download/v1.0.1/Winshot-Setup-1.0.1.exe", 1000), good.Assets![1]],
        };
        Assert.Null(AppController.SignedInstaller(otherRepo).Installer);
    }

    [Theory]
    [InlineData("v1.0.1", "1.0.0", 1)]
    [InlineData("v1.0.0", "1.0.0", 0)]
    [InlineData("v1.1.0-beta.1", "1.0.9", 1)]
    [InlineData("v1.1.0-beta.1", "1.1.0", -1)]
    [InlineData("v1.1.0-beta.10", "1.1.0-beta.9", 1)]
    public void ReleaseVersionsCompareLikeSemver(string release, string installed, int expected) =>
        Assert.Equal(expected, Math.Sign(AppController.CompareReleaseVersions(release, installed)));

    [Theory]
    [InlineData("v1.0.12", "1.0.11", "", false, true)]
    [InlineData("v1.0.12", "1.0.11", "1.0.12", false, false)]   // skipped
    [InlineData("v1.0.12", "1.0.11", "1.0.12", true, true)]     // checking by hand shows it again
    [InlineData("v1.0.13", "1.0.11", "1.0.12", false, true)]    // a newer version than the skipped one
    [InlineData("v1.0.11", "1.0.11", "", true, false)]
    public void ASkippedVersionIsOfferedOnlyWhenCheckingByHand(string release, string installed, string skipped,
        bool checkedByHand, bool offered) =>
        Assert.Equal(offered, AppController.ShouldOffer(release, installed, skipped, checkedByHand));

    [Fact]
    public void UpdateInstallerShowsProgressLogsAndRelaunches()
    {
        string arguments = AppController.InstallerArguments(@"C:\Users\Ярослав Test\AppData\Local\Winshot\Logs\update-install.log");
        Assert.Contains("/SILENT ", arguments);
        Assert.DoesNotContain("/VERYSILENT", arguments);
        Assert.Contains("/SUPPRESSMSGBOXES", arguments);
        Assert.Contains("/CURRENTUSER", arguments);
        Assert.Contains("/RELAUNCH=1", arguments);
        Assert.EndsWith("\"/LOG=C:\\Users\\Ярослав Test\\AppData\\Local\\Winshot\\Logs\\update-install.log\"", arguments);
    }

    // TD_*_ICON are MAKEINTRESOURCEW(-1/-2/-3): WORD-sized ids. Sign-extended values were read as string
    // pointers by comctl32 and crashed every alert, including the update offer.
    [Fact]
    public void AlertIconsAreIntegerResourceIds()
    {
        Assert.Equal(0xFFFF, Alert.TD_WARNING_ICON.ToInt64());
        Assert.Equal(0xFFFE, Alert.TD_ERROR_ICON.ToInt64());
        Assert.Equal(0xFFFD, Alert.TD_INFORMATION_ICON.ToInt64());
    }
}
