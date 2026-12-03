// UpdateSigner — Winshot's update-signing key and installer signatures.
//
//   UpdateSigner init                 create the key (once); prints the public key to embed in the app
//   UpdateSigner public-key           print the public key (base64 SubjectPublicKeyInfo)
//   UpdateSigner sign <file>          write <file>.sig (base64 ECDSA P-256 / SHA-256, IEEE P1363 r||s)
//   UpdateSigner verify <file>        check <file>.sig against the local key
//   UpdateSigner export-backup        print the private key (base64 PKCS#8) to stdout — pipe it into `gh secret set`
//   UpdateSigner import-backup <file> restore the key from a backup file (base64 PKCS#8), e.g. after recovery
//   UpdateSigner files | release ...  component updates, see ComponentRelease.cs
//
// The private key lives in %APPDATA%\WinshotRelease\update-signing-key.dpapi, encrypted with Windows DPAPI for the
// current user, so only this Windows account on this PC can read it. Its only other copy is the GitHub Actions
// secret WINSHOT_UPDATE_SIGNING_KEY (write-only from here; see .github/workflows/recover-signing-key.yml).
using System.Security.Cryptography;
using System.Text;

static class Program
{
    static readonly string KeyDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "WinshotRelease");
    static readonly string KeyFile = Path.Combine(KeyDir, "update-signing-key.dpapi");
    static readonly byte[] Entropy = Encoding.UTF8.GetBytes("Winshot update signing key v1");

    static int Main(string[] args)
    {
        try
        {
            switch (args.FirstOrDefault())
            {
                case "init": return Init();
                case "public-key": Console.WriteLine(PublicKey(LoadKey())); return 0;
                case "sign" when args.Length == 2: return Sign(args[1]);
                case "verify" when args.Length == 2: return Verify(args[1]);
                case "export-backup": Console.Write(Convert.ToBase64String(LoadKey().ExportPkcs8PrivateKey())); return 0;
                case "import-backup" when args.Length == 2: return Import(args[1]);
                case "files" when args.Length == 3: return ComponentRelease.WriteFileList(args[1], args[2]);
                case "release": return ComponentRelease.Release(args[1..], SignData);
                case "stage": return ComponentRelease.Stage(args[1..]);
                default:
                    Console.Error.WriteLine("usage: UpdateSigner init | public-key | sign <file> | verify <file> | export-backup | import-backup <file>");
                    Console.Error.WriteLine("       UpdateSigner files <publishDir> <version>");
                    Console.Error.WriteLine("       UpdateSigner release --publish <dir> --version <v> --out <dir> --base-url <url> [--previous <manifest>]...");
                    Console.Error.WriteLine("       UpdateSigner stage --manifest <file> --install <dir> --stage <dir> --packages <dir>...");
                    return 2;
            }
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex.Message);
            return 1;
        }
    }

    static int Init()
    {
        if (File.Exists(KeyFile))
        {
            Console.Error.WriteLine($"A signing key already exists at {KeyFile}; not overwriting it.");
            return 1;
        }
        using var key = ECDsa.Create(ECCurve.NamedCurves.nistP256);
        Save(key);
        Console.WriteLine(PublicKey(key));
        return 0;
    }

    static int Import(string backupFile)
    {
        if (File.Exists(KeyFile))
        {
            Console.Error.WriteLine($"A signing key already exists at {KeyFile}; move it away first.");
            return 1;
        }
        using var key = ECDsa.Create();
        key.ImportPkcs8PrivateKey(Convert.FromBase64String(File.ReadAllText(backupFile).Trim()), out _);
        Save(key);
        Console.WriteLine(PublicKey(key));
        return 0;
    }

    static int Sign(string file)
    {
        using var key = LoadKey();
        using var stream = File.OpenRead(file);
        var signature = key.SignData(stream, HashAlgorithmName.SHA256, DSASignatureFormat.IeeeP1363FixedFieldConcatenation);
        File.WriteAllText(file + ".sig", Convert.ToBase64String(signature));
        return Verify(file);
    }

    static byte[] SignData(byte[] data)
    {
        using var key = LoadKey();
        return key.SignData(data, HashAlgorithmName.SHA256, DSASignatureFormat.IeeeP1363FixedFieldConcatenation);
    }

    static int Verify(string file)
    {
        using var key = LoadKey();
        using var stream = File.OpenRead(file);
        var signature = Convert.FromBase64String(File.ReadAllText(file + ".sig").Trim());
        bool ok = key.VerifyData(stream, signature, HashAlgorithmName.SHA256, DSASignatureFormat.IeeeP1363FixedFieldConcatenation);
        Console.WriteLine(ok ? $"signature OK: {Path.GetFileName(file)}" : $"SIGNATURE INVALID: {Path.GetFileName(file)}");
        return ok ? 0 : 1;
    }

    static string PublicKey(ECDsa key) => Convert.ToBase64String(key.ExportSubjectPublicKeyInfo());

    static void Save(ECDsa key)
    {
        Directory.CreateDirectory(KeyDir);
        var protectedKey = ProtectedData.Protect(key.ExportPkcs8PrivateKey(), Entropy, DataProtectionScope.CurrentUser);
        File.WriteAllBytes(KeyFile, protectedKey);
    }

    static ECDsa LoadKey()
    {
        if (!File.Exists(KeyFile)) throw new FileNotFoundException($"No signing key at {KeyFile}. Run `UpdateSigner init` or `import-backup`.");
        var pkcs8 = ProtectedData.Unprotect(File.ReadAllBytes(KeyFile), Entropy, DataProtectionScope.CurrentUser);
        var key = ECDsa.Create();
        key.ImportPkcs8PrivateKey(pkcs8, out _);
        CryptographicOperations.ZeroMemory(pkcs8);
        return key;
    }
}
