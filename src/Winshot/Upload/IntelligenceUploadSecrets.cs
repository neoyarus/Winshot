#if !OFFLINE
using System.Security.Cryptography;
using System.Text;

namespace Winshot;

/// <summary>Upload credentials stored under the existing defaults keys, protected for the current Windows user.</summary>
public static class IntelligenceUploadSecrets
{
    public const string ImgbbApiKey = "imgbbAPIKey";
    public const string S3AccessKeyId = "s3AccessKeyID";
    public const string S3SecretAccessKey = "s3SecretAccessKey";
    public const string GoogleDriveRefreshToken = "googleDriveRefreshToken";

    public static string? Get(string key)
    {
        var bytes = Defaults.Data(key);
        if (bytes == null) return null;
        try
        {
            var plaintext = ProtectedData.Unprotect(bytes, Encoding.UTF8.GetBytes(key), DataProtectionScope.CurrentUser);
            try { return Encoding.UTF8.GetString(plaintext); }
            finally { CryptographicOperations.ZeroMemory(plaintext); }
        }
        catch (CryptographicException) { return null; }
    }

    public static void Set(string key, string? value)
    {
        if (string.IsNullOrEmpty(value)) { Defaults.Remove(key); return; }
        var plaintext = Encoding.UTF8.GetBytes(value);
        byte[] encrypted;
        try { encrypted = ProtectedData.Protect(plaintext, Encoding.UTF8.GetBytes(key), DataProtectionScope.CurrentUser); }
        finally { CryptographicOperations.ZeroMemory(plaintext); }
        Defaults.Set(key, encrypted);
    }
}
#endif
