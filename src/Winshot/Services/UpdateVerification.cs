using System.IO;
using System.Security.Cryptography;

namespace Winshot;

/// <summary>
/// Verifies downloaded update installers (Sparkle's EdDSA check, done with ECDSA P-256 / SHA-256).
/// Each release ships <c>Winshot-Setup-&lt;version&gt;.exe</c> plus <c>….exe.sig</c> (base64 IEEE P1363 r||s signature
/// over the installer bytes) made by tools/UpdateSigner with the private key kept by the release owner.
/// An installer that doesn't verify against one of these public keys is never run. Component updates sign their
/// manifest (<c>winshot-update.json</c>) the same way; it carries the SHA-256 of every package and file.
/// </summary>
public static class UpdateVerification
{
    /// <summary>
    /// Trusted signing keys (base64 SubjectPublicKeyInfo). To rotate: ship a release containing the new key
    /// alongside the old one, then sign later releases with the new key.
    /// </summary>
    internal static readonly string[] TrustedPublicKeys =
    [
        "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEkJ6eDUCyPKVk8gfZCrqxCkzutcsthrOdzm/BNC9yZWL/7ZR33lKSFJtohedywbGVGw9/7E463MixfcJXzgtKkw==",
    ];

    public static bool Verify(string installerPath, string signatureBase64) =>
        Verify(installerPath, signatureBase64, TrustedPublicKeys);

    internal static bool Verify(string installerPath, string signatureBase64, IEnumerable<string> publicKeys)
    {
        using var stream = File.OpenRead(installerPath);
        return VerifyHash(SHA256.HashData(stream), signatureBase64, publicKeys);
    }

    /// <summary>Checks a signature over <paramref name="data"/> (the component-update manifest).</summary>
    internal static bool VerifyData(byte[] data, string signatureBase64, IEnumerable<string> publicKeys) =>
        VerifyHash(SHA256.HashData(data), signatureBase64, publicKeys);

    private static bool VerifyHash(byte[] hash, string signatureBase64, IEnumerable<string> publicKeys)
    {
        byte[] signature;
        try { signature = Convert.FromBase64String(signatureBase64.Trim()); }
        catch (FormatException) { return false; }
        if (signature.Length != 64) return false;

        foreach (var publicKey in publicKeys)
        {
            try
            {
                using var key = ECDsa.Create();
                key.ImportSubjectPublicKeyInfo(Convert.FromBase64String(publicKey), out _);
                if (key.VerifyHash(hash, signature, DSASignatureFormat.IeeeP1363FixedFieldConcatenation)) return true;
            }
            catch (CryptographicException) { }
        }
        return false;
    }
}
