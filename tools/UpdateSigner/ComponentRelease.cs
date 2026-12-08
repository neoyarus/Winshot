// Component updates (see src/Winshot/Services/UpdateComponents.cs).
//
//   UpdateSigner files <publishDir> <version>
//       writes <publishDir>\update-files.json: every file with its size, SHA-256 and part. Run by build-installer.ps1.
//   UpdateSigner release --publish <dir> --version <v> --out <dir> --base-url <url> [--previous <winshot-update.json>]...
//       packages the parts no previous manifest already has, then writes the signed winshot-update.json. Run by release.ps1.
//   UpdateSigner stage --manifest <file> --install <dir> --stage <dir> --packages <dir>...
//       an installed copy's update steps against local packages (scripts/test-component-update.ps1).
using System.Text.Json;
using Winshot;
using static Winshot.UpdateComponents;

static class ComponentRelease
{
    private const string NativeZXing = "Winshot.ZXing.Native.dll";
    // ONNX Runtime's GPU path. The Microsoft.AI.DirectML package copies it with build targets, so deps.json omits it.
    private const string DirectML = "DirectML.dll";

    public static int WriteFileList(string publishDirectory, string version)
    {
        var files = ListFiles(publishDirectory);
        File.WriteAllText(Path.Combine(publishDirectory, FileListName), Serialize(new FileList(CurrentFormat, version, files)));
        foreach (var group in files.GroupBy(file => file.Component).OrderBy(group => group.Key, StringComparer.Ordinal))
            Console.WriteLine($"  {group.Key,-26} {group.Count(),4} files {group.Sum(file => file.Size) / 1048576.0,8:F1} MB");
        return 0;
    }

    public static int Release(string[] args, Func<byte[], byte[]> sign)
    {
        string? publish = null, version = null, output = null, baseUrl = null;
        var previous = new List<string>();
        for (int i = 0; i + 1 < args.Length; i += 2)
        {
            switch (args[i])
            {
                case "--publish": publish = args[i + 1]; break;
                case "--version": version = args[i + 1]; break;
                case "--out": output = args[i + 1]; break;
                case "--base-url": baseUrl = args[i + 1]; break;
                case "--previous": previous.Add(args[i + 1]); break;
                default: throw new ArgumentException($"Unknown option {args[i]}");
            }
        }
        if (args.Length % 2 != 0 || publish is null || version is null || output is null || baseUrl is null)
            throw new ArgumentException("usage: UpdateSigner release --publish <dir> --version <v> --out <dir> --base-url <url> [--previous <manifest>]...");
        if (!baseUrl.EndsWith('/') || !IsReleaseDownload(baseUrl + ManifestAssetName))
            throw new ArgumentException($"--base-url must be this repository's release download folder: {baseUrl}");

        // The build's file list is what installed copies will compare against; it must describe this exact folder.
        var listed = ReadFileList(Path.Combine(publish, FileListName))
            ?? throw new InvalidDataException($"{FileListName} is missing from {publish}; run build-installer.ps1.");
        if (listed.Version != version) throw new InvalidDataException($"{FileListName} is for {listed.Version}, not {version}.");
        var files = ListFiles(publish);
        if (!files.SequenceEqual(listed.Files)) throw new InvalidDataException($"{publish} changed after {FileListName} was written.");

        var published = new Dictionary<string, Component>(StringComparer.Ordinal);
        foreach (var path in previous)
        {
            var manifest = ReadSigned(File.ReadAllText(path), UpdateVerification.TrustedPublicKeys);
            Validate(manifest, IsReleaseDownload);
            foreach (var component in manifest.Components) published.TryAdd($"{component.Name}/{component.Id}", component);
            Console.WriteLine($"  previous: {manifest.Version}");
        }

        Directory.CreateDirectory(output);
        var groups = files.GroupBy(file => file.Component).OrderBy(group => group.Key, StringComparer.Ordinal).ToList();
        var components = new Component[groups.Count];
        Parallel.For(0, groups.Count, i =>
        {
            var group = groups[i].ToList();
            string name = groups[i].Key, id = ComponentId(group);
            if (published.TryGetValue($"{name}/{id}", out var existing))
            {
                components[i] = existing;
                return;
            }
            string fileName = $"{name}-{version}{PackageExtension}";
            string package = Path.Combine(output, fileName);
            using (var stream = File.Create(package)) WritePackage(publish, group, stream);
            CheckPackage(package, group);
            components[i] = new Component(name, id, baseUrl + Uri.EscapeDataString(fileName), new FileInfo(package).Length, HashFile(package));
        });

        var result = new Manifest(CurrentFormat, version, files, components);
        Validate(result, IsReleaseDownload);
        string json = Sign(result, sign);
        ReadSigned(json, UpdateVerification.TrustedPublicKeys); // installed copies must accept it
        File.WriteAllText(Path.Combine(output, ManifestAssetName), json);

        foreach (var component in components)
        {
            bool isNew = component.Url.StartsWith(baseUrl, StringComparison.Ordinal);
            Console.WriteLine($"  {component.Name,-26} {component.Size / 1048576.0,8:F1} MB  {(isNew ? "new" : "from " + component.Url)}");
        }
        return 0;
    }

    /// <summary>
    /// stage --manifest <winshot-update.json> --install <dir> --stage <dir> --packages <dir>...
    /// Runs an installed copy's update steps (verify, compare, download, unpack) with packages from local folders,
    /// found by file name, and prints the applier to run. Used by scripts/test-component-update.ps1.
    /// </summary>
    public static int Stage(string[] args)
    {
        string? manifestPath = null, install = null, stage = null;
        var packages = new List<string>();
        for (int i = 0; i + 1 < args.Length; i += 2)
        {
            switch (args[i])
            {
                case "--manifest": manifestPath = args[i + 1]; break;
                case "--install": install = args[i + 1]; break;
                case "--stage": stage = args[i + 1]; break;
                case "--packages": packages.Add(args[i + 1]); break;
                default: throw new ArgumentException($"Unknown option {args[i]}");
            }
        }
        if (args.Length % 2 != 0 || manifestPath is null || install is null || stage is null)
            throw new ArgumentException("usage: UpdateSigner stage --manifest <file> --install <dir> --stage <dir> --packages <dir>...");

        var manifest = ReadSigned(File.ReadAllText(manifestPath), UpdateVerification.TrustedPublicKeys);
        Validate(manifest, IsReleaseDownload);
        var plan = Plan(manifest, install);
        Console.WriteLine($"  {plan.Files.Count} file(s) to replace from {string.Join(", ", plan.Components.Select(c => c.Name))} " +
            $"({plan.DownloadSize / 1048576.0:F1} MB), {plan.Removals.Count} to remove");

        Task<Stream> Open(string url, CancellationToken token)
        {
            string name = Uri.UnescapeDataString(new Uri(url).Segments[^1]);
            foreach (var folder in packages)
            {
                string path = Path.Combine(folder, name);
                if (File.Exists(path)) return Task.FromResult<Stream>(File.OpenRead(path));
            }
            throw new FileNotFoundException($"No local package {name}");
        }
        Console.WriteLine(StageAsync(manifest, plan, install, stage, Open, null, CancellationToken.None).GetAwaiter().GetResult());
        return 0;
    }

    /// <summary>Unpacks a new package into a scratch folder with the app's own checks.</summary>
    private static void CheckPackage(string package, IReadOnlyCollection<FileEntry> files)
    {
        string scratch = Path.Combine(Path.GetTempPath(), $"winshot-package-check-{Guid.NewGuid():N}");
        try
        {
            using var input = File.OpenRead(package);
            ExtractPackage(input, scratch, files);
        }
        finally
        {
            if (Directory.Exists(scratch)) Directory.Delete(scratch, recursive: true);
        }
    }

    internal static List<FileEntry> ListFiles(string publishDirectory)
    {
        var (runtime, libraries) = ReadDependencies(publishDirectory);
        var files = new List<FileEntry>();
        foreach (var path in Directory.EnumerateFiles(publishDirectory, "*", SearchOption.AllDirectories))
        {
            string relative = Path.GetRelativePath(publishDirectory, path).Replace('\\', '/');
            if (string.Equals(relative, FileListName, StringComparison.OrdinalIgnoreCase)) continue;
            if (!IsSafePath(relative)) throw new InvalidDataException($"Unsupported file name for updates: {relative}");
            files.Add(new FileEntry(relative, new FileInfo(path).Length, HashFile(path), Classify(relative, runtime, libraries)));
        }
        files.Sort((a, b) => StringComparer.Ordinal.Compare(a.Path, b.Path));
        return files;
    }

    /// <summary>Models change rarely and are large, so each is its own part; so are the applier and the Run as
    /// administrator helper (both built reproducibly). The .NET runtime changes with .NET servicing, other packages
    /// when one is bumped, and everything else with every release.</summary>
    internal static string Classify(string path, IReadOnlySet<string> runtime, IReadOnlySet<string> libraries)
    {
        string name = Path.GetFileName(path);
        if (path.StartsWith("Resources/Models/", StringComparison.OrdinalIgnoreCase))
            return "model-" + Path.GetFileNameWithoutExtension(name).ToLowerInvariant().Replace('_', '-');
        if (string.Equals(name, ApplierName, StringComparison.OrdinalIgnoreCase)) return "updater";
        if (string.Equals(path, "Winshot-Elevated.exe", StringComparison.OrdinalIgnoreCase)) return "elevated";
        if (string.Equals(path, NativeZXing, StringComparison.OrdinalIgnoreCase)) return "libraries";
        if (string.Equals(path, DirectML, StringComparison.OrdinalIgnoreCase)) return "libraries";
        if (runtime.Contains(path)) return "runtime";
        if (libraries.Contains(path)) return "libraries";
        return "app";
    }

    /// <summary>The published paths of the runtime packs' and NuGet packages' assets, from Winshot.deps.json.</summary>
    private static (HashSet<string> Runtime, HashSet<string> Libraries) ReadDependencies(string publishDirectory)
    {
        var runtime = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var libraries = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        using var document = JsonDocument.Parse(File.ReadAllText(Path.Combine(publishDirectory, "Winshot.deps.json")));
        var root = document.RootElement;
        string target = root.GetProperty("runtimeTarget").GetProperty("name").GetString()!;
        var types = root.GetProperty("libraries");
        foreach (var library in root.GetProperty("targets").GetProperty(target).EnumerateObject())
        {
            string type = types.TryGetProperty(library.Name, out var info) && info.TryGetProperty("type", out var value) ? value.GetString() ?? "" : "";
            if (type == "project") continue;
            var set = type == "runtimepack" || library.Name.StartsWith("runtimepack.", StringComparison.Ordinal) ? runtime : libraries;
            foreach (var kind in new[] { "runtime", "native" })
            {
                if (library.Value.TryGetProperty(kind, out var assets))
                    foreach (var asset in assets.EnumerateObject()) set.Add(Path.GetFileName(asset.Name));
            }
            if (library.Value.TryGetProperty("resources", out var resources))
            {
                foreach (var asset in resources.EnumerateObject())
                {
                    string locale = asset.Value.TryGetProperty("locale", out var l) ? l.GetString() ?? "" : "";
                    set.Add(locale.Length > 0 ? $"{locale}/{Path.GetFileName(asset.Name)}" : Path.GetFileName(asset.Name));
                }
            }
        }
        return (runtime, libraries);
    }
}
