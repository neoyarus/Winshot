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
        return bytes == null ? null : Unprotect(key, bytes);
    }

    internal static string? Unprotect(string key, byte[] bytes)
    {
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
        Defaults.Set(key, Protect(key, value));
    }

    internal static byte[] Protect(string key, string value)
    {
        var plaintext = Encoding.UTF8.GetBytes(value);
        try { return ProtectedData.Protect(plaintext, Encoding.UTF8.GetBytes(key), DataProtectionScope.CurrentUser); }
        finally { CryptographicOperations.ZeroMemory(plaintext); }
    }
}
#endif
