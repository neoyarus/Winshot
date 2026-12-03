using System.Buffers;
using System.Formats.Tar;
using System.IO;
using System.IO.Compression;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace Winshot;

/// <summary>
/// Component updates. Each release lists every installed file with the part it belongs to (app, updater, libraries,
/// runtime, one part per model) in a signed manifest, and uploads a package only for the parts that changed; the
/// manifest points at whichever release first published each part. An installed copy hashes its own files against the
/// manifest and downloads only the parts that differ, so any version updates straight to the newest one.
/// tools/UpdateSigner builds the file list, the packages and the manifest with this same code.
/// </summary>
public static class UpdateComponents
{
    public const int CurrentFormat = 1;
    /// <summary>The installed files of this copy (written by the build, replaced by every component update).</summary>
    public const string FileListName = "update-files.json";
    public const string ManifestAssetName = "winshot-update.json";
    /// <summary>Copies a staged update into the install folder (installer/Winshot.iss built with ApplyOnly).</summary>
    public const string ApplierName = "Winshot-Apply.exe";
    public const string PackageExtension = ".pkg";
    public const string StagedFilesFolder = "files";
    public const string RemovalListName = "remove.txt";

    private const int MaxPathLength = 260;

    public sealed record FileEntry(string Path, long Size, string Sha256, string Component);

    public sealed record FileList(int Format, string Version, IReadOnlyList<FileEntry> Files);

    /// <summary>A part of the app and where its package is: <see cref="Id"/> identifies the part's files,
    /// <see cref="Size"/> and <see cref="Sha256"/> the package.</summary>
    public sealed record Component(string Name, string Id, string Url, long Size, string Sha256);

    public sealed record Manifest(int Format, string Version, IReadOnlyList<FileEntry> Files, IReadOnlyList<Component> Components);

    /// <summary>The published form: <see cref="Manifest"/> as JSON text, signed over its UTF-8 bytes.</summary>
    public sealed record SignedManifest(string Manifest, string Signature);

    /// <summary>What an install needs: the packages to download, the files to take from them, the files to delete.</summary>
    public sealed record UpdatePlan(IReadOnlyList<Component> Components, IReadOnlyList<FileEntry> Files, IReadOnlyList<string> Removals)
    {
        public long DownloadSize => Components.Sum(component => component.Size);
    }

    public static readonly JsonSerializerOptions JsonOptions = new(JsonSerializerDefaults.Web) { WriteIndented = true };

    /// <summary>Update files are only ever downloaded from this repository's GitHub releases.</summary>
    public static bool IsReleaseDownload(string? url) =>
        Uri.TryCreate(url, UriKind.Absolute, out var uri) && uri.Scheme == Uri.UriSchemeHttps && uri.Host == "github.com" &&
        uri.AbsolutePath.StartsWith("/neoyarus/Winshot/releases/download/", StringComparison.OrdinalIgnoreCase);

    public static string HashFile(string path)
    {
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete, 1 << 16);
        return Convert.ToHexStringLower(SHA256.HashData(stream));
    }

    /// <summary>A relative path with '/' separators that stays inside the folder it is combined with.</summary>
    public static bool IsSafePath(string? path)
    {
        if (string.IsNullOrEmpty(path) || path.Length > MaxPathLength || path.Contains('\\') || path.Contains(':') || path[0] == '/')
            return false;
        foreach (var segment in path.Split('/'))
        {
            if (segment.Length == 0 || segment is "." or ".." || segment.EndsWith('.') || segment.EndsWith(' ') ||
                segment.IndexOfAny(System.IO.Path.GetInvalidFileNameChars()) >= 0)
                return false;
        }
        return true;
    }

    public static string LocalPath(string root, string path) =>
        IsSafePath(path)
            ? System.IO.Path.Combine(root, path.Replace('/', System.IO.Path.DirectorySeparatorChar))
            : throw new InvalidDataException($"Unsafe path in update: {path}");

    /// <summary>Identifies a part by its files, so an unchanged part keeps its id from release to release.</summary>
    public static string ComponentId(IEnumerable<FileEntry> files)
    {
        var text = new StringBuilder();
        foreach (var file in files.OrderBy(file => file.Path, StringComparer.Ordinal))
            text.Append(file.Path).Append('\t').Append(file.Size).Append('\t').Append(file.Sha256).Append('\n');
        return Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(text.ToString())));
    }

    public static string Serialize<T>(T value) => JsonSerializer.Serialize(value, JsonOptions);

    public static FileList? ReadFileList(string path)
    {
        try
        {
            var list = JsonSerializer.Deserialize<FileList>(File.ReadAllText(path), JsonOptions);
            return list is { Format: CurrentFormat, Files: not null } ? list : null;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException)
        {
            return null;
        }
    }

    public static string Sign(Manifest manifest, Func<byte[], byte[]> sign)
    {
        string text = JsonSerializer.Serialize(manifest, JsonOptions);
        return Serialize(new SignedManifest(text, Convert.ToBase64String(sign(Encoding.UTF8.GetBytes(text)))));
    }

    /// <summary>The manifest, if <paramref name="json"/> is signed by one of <paramref name="publicKeys"/>.</summary>
    public static Manifest ReadSigned(string json, IEnumerable<string> publicKeys)
    {
        SignedManifest? envelope;
        try { envelope = JsonSerializer.Deserialize<SignedManifest>(json, JsonOptions); }
        catch (JsonException ex) { throw new InvalidDataException("The update manifest is not valid JSON.", ex); }
        if (envelope?.Manifest is null || envelope.Signature is null) throw new InvalidDataException("The update manifest is incomplete.");
        if (!UpdateVerification.VerifyData(Encoding.UTF8.GetBytes(envelope.Manifest), envelope.Signature, publicKeys))
            throw new InvalidDataException("The update manifest is improperly signed.");
        try
        {
            return JsonSerializer.Deserialize<Manifest>(envelope.Manifest, JsonOptions)
                ?? throw new InvalidDataException("The update manifest is empty.");
        }
        catch (JsonException ex) { throw new InvalidDataException("The update manifest is not valid JSON.", ex); }
    }

    /// <summary>Rejects a manifest that this version can't apply safely: unknown format, unsafe or duplicate paths,
    /// packages outside <paramref name="isAllowedUrl"/>, or parts whose id doesn't match their files.</summary>
    public static void Validate(Manifest manifest, Func<string, bool> isAllowedUrl)
    {
        if (manifest.Format != CurrentFormat) throw new InvalidDataException($"Unsupported update format {manifest.Format}.");
        if (string.IsNullOrWhiteSpace(manifest.Version) || manifest.Files is null || manifest.Components is null)
            throw new InvalidDataException("The update manifest is incomplete.");

        var components = new Dictionary<string, Component>(StringComparer.Ordinal);
        foreach (var component in manifest.Components)
        {
            if (component is null || string.IsNullOrEmpty(component.Name) || !IsSafePath(component.Name) || component.Name.Contains('/') ||
                !IsSha256(component.Id) || !IsSha256(component.Sha256) || component.Size <= 0 ||
                component.Url is null || !isAllowedUrl(component.Url) || !components.TryAdd(component.Name, component))
                throw new InvalidDataException($"Invalid update part {component?.Name}.");
        }

        var paths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var file in manifest.Files)
        {
            if (file is null || !IsSafePath(file.Path) || !IsSha256(file.Sha256) || file.Size < 0 || file.Component is null ||
                !components.ContainsKey(file.Component) || string.Equals(file.Path, FileListName, StringComparison.OrdinalIgnoreCase) ||
                !paths.Add(file.Path))
                throw new InvalidDataException($"Invalid update file {file?.Path}.");
        }

        foreach (var group in manifest.Files.GroupBy(file => file.Component))
        {
            if (ComponentId(group) != components[group.Key].Id)
                throw new InvalidDataException($"Update part {group.Key} doesn't match its files.");
        }
        if (components.Keys.Any(name => manifest.Files.All(file => file.Component != name)))
            throw new InvalidDataException("The update manifest lists a part without files.");
    }

    private static bool IsSha256(string? value) =>
        value is { Length: 64 } && value.All(c => c is >= '0' and <= '9' or >= 'a' and <= 'f');

    /// <summary>Compares the files in <paramref name="installDirectory"/> with <paramref name="manifest"/>. A part is
    /// downloaded when any of its files is missing or different; files the installed version listed and the new one
    /// doesn't are removed.</summary>
    public static UpdatePlan Plan(Manifest manifest, string installDirectory, CancellationToken token = default)
    {
        var changed = new List<FileEntry>();
        foreach (var file in manifest.Files)
        {
            token.ThrowIfCancellationRequested();
            if (!IsInstalled(file, installDirectory)) changed.Add(file);
        }

        var needed = changed.Select(file => file.Component).ToHashSet(StringComparer.Ordinal);
        var components = manifest.Components.Where(component => needed.Contains(component.Name)).ToList();

        var current = manifest.Files.Select(file => file.Path).ToHashSet(StringComparer.OrdinalIgnoreCase);
        var installed = ReadFileList(System.IO.Path.Combine(installDirectory, FileListName));
        var removals = installed?.Files
            .Select(file => file?.Path)
            .Where(path => IsSafePath(path) && !current.Contains(path!) && !string.Equals(path, FileListName, StringComparison.OrdinalIgnoreCase))
            .Select(path => path!)
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .ToList() ?? [];
        return new UpdatePlan(components, changed, removals);
    }

    private static bool IsInstalled(FileEntry file, string installDirectory)
    {
        try
        {
            var path = LocalPath(installDirectory, file.Path);
            var info = new FileInfo(path);
            return info.Exists && info.Length == file.Size && HashFile(path) == file.Sha256;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }

    /// <summary>Downloads the plan's packages into <paramref name="stageDirectory"/>, unpacks the files the install
    /// needs into its "files" folder with the new file list, writes remove.txt and puts the applier next to them.
    /// Returns the applier's path. Every package and file is checked against the signed manifest.</summary>
    public static async Task<string> StageAsync(Manifest manifest, UpdatePlan plan, string installDirectory, string stageDirectory,
        Func<string, CancellationToken, Task<Stream>> open, IProgress<double>? progress, CancellationToken token)
    {
        var filesDirectory = System.IO.Path.Combine(stageDirectory, StagedFilesFolder);
        var packagesDirectory = System.IO.Path.Combine(stageDirectory, "packages");
        Directory.CreateDirectory(filesDirectory);
        Directory.CreateDirectory(packagesDirectory);

        long total = Math.Max(1, plan.DownloadSize), done = 0;
        var buffer = ArrayPool<byte>.Shared.Rent(1 << 16);
        try
        {
            foreach (var component in plan.Components)
            {
                var packagePath = System.IO.Path.Combine(packagesDirectory, component.Name + PackageExtension);
                using (var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256))
                {
                    long received = 0;
                    await using (var source = await open(component.Url, token))
                    await using (var target = File.Create(packagePath))
                    {
                        int read;
                        while ((read = await source.ReadAsync(buffer.AsMemory(0, buffer.Length), token)) > 0)
                        {
                            received += read;
                            if (received > component.Size) throw new InvalidDataException($"Update part {component.Name} is larger than expected.");
                            hash.AppendData(buffer, 0, read);
                            await target.WriteAsync(buffer.AsMemory(0, read), token);
                            done += read;
                            progress?.Report(0.95 * done / total);
                        }
                    }
                    if (received != component.Size || Convert.ToHexStringLower(hash.GetHashAndReset()) != component.Sha256)
                        throw new InvalidDataException($"Update part {component.Name} failed verification.");
                }

                await using (var package = File.OpenRead(packagePath))
                    ExtractPackage(package, filesDirectory, plan.Files.Where(file => file.Component == component.Name).ToList(), token);
                File.Delete(packagePath);
            }
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(buffer);
        }

        token.ThrowIfCancellationRequested();
        File.WriteAllText(System.IO.Path.Combine(filesDirectory, FileListName),
            Serialize(new FileList(CurrentFormat, manifest.Version, manifest.Files)));
        File.WriteAllLines(System.IO.Path.Combine(stageDirectory, RemovalListName),
            plan.Removals.Select(path => path.Replace('/', '\\')), new UTF8Encoding(encoderShouldEmitUTF8Identifier: true));

        // The update's own applier when it brings a new one, else the installed one. It runs from the stage folder
        // because it replaces files in the install folder.
        var applier = System.IO.Path.Combine(stageDirectory, ApplierName);
        var stagedApplier = System.IO.Path.Combine(filesDirectory, ApplierName);
        File.Copy(File.Exists(stagedApplier) ? stagedApplier : System.IO.Path.Combine(installDirectory, ApplierName), applier, overwrite: true);
        progress?.Report(1);
        return applier;
    }

    /// <summary>A package is a tar archive with one Brotli-compressed entry per file, named by its path.</summary>
    public static void WritePackage(string root, IEnumerable<FileEntry> files, Stream output)
    {
        var entries = files.OrderBy(file => file.Path, StringComparer.Ordinal).ToList();
        var compressed = new byte[entries.Count][];
        Parallel.For(0, entries.Count, i => compressed[i] = Compress(File.ReadAllBytes(LocalPath(root, entries[i].Path))));
        using var writer = new TarWriter(output, TarEntryFormat.Pax, leaveOpen: true);
        for (int i = 0; i < entries.Count; i++)
        {
            using var data = new MemoryStream(compressed[i], writable: false);
            writer.WriteEntry(new PaxTarEntry(TarEntryType.RegularFile, entries[i].Path) { DataStream = data });
        }
    }

    private static byte[] Compress(byte[] data)
    {
        // Quality 11 is the smallest; above 32 MB it takes minutes per file for under 1% gain, so those use 10.
        using var encoder = new BrotliEncoder(data.Length > 32 << 20 ? 10 : 11, 24);
        var output = new byte[BrotliEncoder.GetMaxCompressedLength(data.Length)];
        var status = encoder.Compress(data, output, out int consumed, out int written, isFinalBlock: true);
        if (status != OperationStatus.Done || consumed != data.Length) throw new InvalidOperationException($"Brotli compression failed ({status}).");
        return output.AsSpan(0, written).ToArray();
    }

    /// <summary>Unpacks <paramref name="wanted"/> from a package into <paramref name="destination"/>, checking each
    /// file's size and SHA-256. Throws if a wanted file is missing or different.</summary>
    public static void ExtractPackage(Stream package, string destination, IReadOnlyCollection<FileEntry> wanted, CancellationToken token = default)
    {
        var byPath = wanted.ToDictionary(file => file.Path, StringComparer.Ordinal);
        var extracted = new HashSet<string>(StringComparer.Ordinal);
        var buffer = ArrayPool<byte>.Shared.Rent(1 << 16);
        try
        {
            using var reader = new TarReader(package, leaveOpen: true);
            while (reader.GetNextEntry() is { } entry)
            {
                token.ThrowIfCancellationRequested();
                if (entry.EntryType is not (TarEntryType.RegularFile or TarEntryType.V7RegularFile) ||
                    !byPath.TryGetValue(entry.Name, out var file) || entry.DataStream is null)
                    continue;
                if (!extracted.Add(file.Path)) throw new InvalidDataException($"Update file {file.Path} appears twice.");

                var target = LocalPath(destination, file.Path);
                Directory.CreateDirectory(System.IO.Path.GetDirectoryName(target)!);
                long written = 0;
                using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
                using (var brotli = new BrotliStream(entry.DataStream, CompressionMode.Decompress, leaveOpen: true))
                using (var output = File.Create(target))
                {
                    int read;
                    while ((read = brotli.Read(buffer, 0, buffer.Length)) > 0)
                    {
                        written += read;
                        if (written > file.Size) throw new InvalidDataException($"Update file {file.Path} is larger than expected.");
                        hash.AppendData(buffer, 0, read);
                        output.Write(buffer, 0, read);
                    }
                }
                if (written != file.Size || Convert.ToHexStringLower(hash.GetHashAndReset()) != file.Sha256)
                    throw new InvalidDataException($"Update file {file.Path} failed verification.");
            }
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(buffer);
        }

        var missing = byPath.Keys.FirstOrDefault(path => !extracted.Contains(path));
        if (missing is not null) throw new InvalidDataException($"Update file {missing} is missing from its package.");
    }
}
