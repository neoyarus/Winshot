using System.Formats.Tar;
using System.IO.Compression;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using static Winshot.UpdateComponents;

namespace Winshot.Tests.App;

public class ComponentUpdateTests
{
    private const string Version = "2.0.0";
    private const string DownloadBase = "https://github.com/neoyarus/Winshot/releases/download/v2.0.0/";
    private const string OtherHost = "https://example.com/neoyarus/Winshot/releases/download/v2.0.0/";
    private const string OtherRepository = "https://github.com/someone/Winshot/releases/download/v2.0.0/";
    private const string InsecureUrl = "http://github.com/neoyarus/Winshot/releases/download/v2.0.0/";

    [Fact]
    public void SignedManifestRoundTripsAndRejectsTampering()
    {
        var manifest = CreateManifest(Entry("Winshot.dll", "app", "app v2"),
            Entry("Resources/Models/m.onnx", "models", "model"), Entry("Resources/Models/empty.bin", "models", ""));
        using var key = ECDsa.Create(ECCurve.NamedCurves.nistP256);
        using var otherKey = ECDsa.Create(ECCurve.NamedCurves.nistP256);
        string publicKey = Convert.ToBase64String(key.ExportSubjectPublicKeyInfo());
        string otherPublicKey = Convert.ToBase64String(otherKey.ExportSubjectPublicKeyInfo());
        string signed = Sign(manifest, data => key.SignData(data, HashAlgorithmName.SHA256,
            DSASignatureFormat.IeeeP1363FixedFieldConcatenation));

        var actual = ReadSigned(signed, [publicKey]);
        Assert.Equal(manifest.Format, actual.Format);
        Assert.Equal(manifest.Version, actual.Version);
        Assert.Equal<FileEntry>(manifest.Files, actual.Files);
        Assert.Equal<Component>(manifest.Components, actual.Components);

        Assert.Throws<InvalidDataException>(() => ReadSigned(signed, [otherPublicKey]));

        var envelope = Assert.IsType<SignedManifest>(JsonSerializer.Deserialize<SignedManifest>(signed, UpdateComponents.JsonOptions));
        var modified = envelope with { Manifest = Serialize(manifest with { Version = "2.0.1" }) };
        Assert.Throws<InvalidDataException>(() => ReadSigned(Serialize(modified), [publicKey]));

        var garbage = envelope with { Signature = "not base64!" };
        Assert.Throws<InvalidDataException>(() => ReadSigned(Serialize(garbage), [publicKey]));
    }

    [Fact]
    public void ValidateAcceptsAWellFormedManifest() =>
        Validate(CreateManifest(Entry("Winshot.dll", "app", "app"), Entry("Resources/empty.bin", "runtime", "")), IsReleaseDownload);

    [Theory]
    [InlineData("../x")]
    [InlineData("/x")]
    [InlineData("C:/x")]
    [InlineData(@"a\b")]
    [InlineData("a/./b")]
    [InlineData("a/b.")]
    [InlineData("")]
    [InlineData("update-files.json")]
    public void ValidateRejectsUnsafeAndReservedPaths(string path) =>
        AssertInvalid(CreateManifest(Entry(path, "app", "app")));

    [Fact]
    public void ValidateRejectsCaseInsensitiveDuplicatePaths() =>
        AssertInvalid(CreateManifest(Entry("Resources/file.bin", "app", "one"), Entry("resources/FILE.bin", "app", "two")));

    [Fact]
    public void ValidateRejectsFilesInUnlistedComponents()
    {
        var manifest = CreateManifest(Entry("Winshot.dll", "app", "app"));
        AssertInvalid(manifest with { Files = [manifest.Files[0], Entry("model.onnx", "models", "model")] });
    }

    [Theory]
    [InlineData(OtherHost)]
    [InlineData(OtherRepository)]
    [InlineData(InsecureUrl)]
    public void ValidateRejectsPackageUrlsOutsideWinshotReleaseDownloads(string urlBase)
    {
        var manifest = CreateManifest(Entry("Winshot.dll", "app", "app"));
        AssertInvalid(manifest with { Components = [manifest.Components[0] with { Url = urlBase + "app.pkg" }] });
    }

    [Fact]
    public void ValidateRejectsAnIdThatDoesNotMatchItsFiles()
    {
        var manifest = CreateManifest(Entry("Winshot.dll", "app", "app"));
        AssertInvalid(manifest with { Components = [manifest.Components[0] with { Id = ComponentId([]) }] });
    }

    [Fact]
    public void ValidateRejectsComponentsWithNoFiles()
    {
        var manifest = CreateManifest(Entry("Winshot.dll", "app", "app"));
        var emptyComponent = new Component("empty", ComponentId([]), DownloadBase + "empty.pkg", 1, Hash([]));
        AssertInvalid(manifest with { Components = [manifest.Components[0], emptyComponent] });
    }

    [Fact]
    public void ValidateRejectsAnUnknownFormat() =>
        AssertInvalid(CreateManifest(Entry("Winshot.dll", "app", "app")) with { Format = 2 });

    [Theory]
    [InlineData("ABCDEFABCDEFABCDEFABCDEFABCDEFABCDEFABCDEFABCDEFABCDEFABCDEFABCD")]
    [InlineData("abcdef")]
    public void ValidateRejectsMalformedFileAndPackageHashes(string sha256)
    {
        var file = Entry("Winshot.dll", "app", "app");
        AssertInvalid(CreateManifest(file with { Sha256 = sha256 }));

        var manifest = CreateManifest(file);
        AssertInvalid(manifest with { Components = [manifest.Components[0] with { Sha256 = sha256 }] });
    }

    [Fact]
    public void ComponentIdUsesPathSizeAndHashIndependentlyOfInputOrder()
    {
        var first = Entry("Resources/Models/m.onnx", "models", "model");
        var second = Entry("Resources/Models/empty.bin", "models", "");
        string id = ComponentId([first, second]);

        Assert.Equal(id, ComponentId([second, first]));
        Assert.NotEqual(id, ComponentId([first with { Path = "Resources/Models/other.onnx" }, second]));
        Assert.NotEqual(id, ComponentId([first with { Size = first.Size + 1 }, second]));
        Assert.NotEqual(id, ComponentId([first with { Sha256 = Hash([1]) }, second]));
    }

    [Fact]
    public void PlanDownloadsOnlyComponentsWithChangedOrMissingFilesAndListsRemovals()
    {
        using var temp = new UpdateDirectories();
        var runtime = WriteFile(temp.Install, "Runtime/runtime.dll", "runtime", "same");
        var oldApp = WriteFile(temp.Install, "Winshot.dll", "app", "app v1");
        var oldModel = WriteFile(temp.Install, "Resources/Models/old.onnx", "models", "old model");
        WriteInstalledFileList(temp.Install, runtime, oldApp, oldModel);

        var newApp = Entry(oldApp.Path, oldApp.Component, "app v2");
        var newModel = Entry("Resources/Models/m.onnx", "models", "model");
        var manifest = CreateManifest(runtime, newApp, newModel);
        var plan = Plan(manifest, temp.Install);

        Assert.Equal<Component>([manifest.Components[1], manifest.Components[2]], plan.Components);
        Assert.Equal<FileEntry>([newApp, newModel], plan.Files);
        Assert.Equal<string>([oldModel.Path], plan.Removals);
        Assert.Equal(manifest.Components[1].Size + manifest.Components[2].Size, plan.DownloadSize);
    }

    [Fact]
    public void PlanHasNoDownloadsWhenTheInstallMatches()
    {
        using var temp = new UpdateDirectories();
        var app = WriteFile(temp.Install, "Winshot.dll", "app", "app");
        var empty = WriteFile(temp.Install, "Resources/empty.bin", "runtime", "");
        WriteInstalledFileList(temp.Install, app, empty);

        var plan = Plan(CreateManifest(app, empty), temp.Install);

        Assert.Empty(plan.Components);
        Assert.Empty(plan.Files);
        Assert.Empty(plan.Removals);
        Assert.Equal(0, plan.DownloadSize);
    }

    [Fact]
    public void PlanHasNoRemovalsWithoutAnInstalledFileList()
    {
        using var temp = new UpdateDirectories();
        WriteFile(temp.Install, "old.dll", "app", "old");
        var file = Entry("Winshot.dll", "app", "new");
        var plan = Plan(CreateManifest(file), temp.Install);

        Assert.Equal(file, Assert.Single(plan.Files));
        Assert.Empty(plan.Removals);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task StageAsyncWritesChangedFilesMetadataAndTheCorrectApplier(bool updateApplier)
    {
        using var temp = new UpdateDirectories();
        var oldApp = WriteFile(temp.Install, "Winshot.dll", "app", "app v1");
        var oldConfig = WriteFile(temp.Install, "app.config", "app", "same config");
        var oldApplier = WriteFile(temp.Install, ApplierName, "app", "applier v1");
        var oldModel = WriteFile(temp.Install, "Resources/Models/old.onnx", "models", "old model");
        var oldRuntime = WriteFile(temp.Install, "Runtime/runtime.dll", "runtime", "same runtime");
        WriteInstalledFileList(temp.Install, oldApp, oldConfig, oldApplier, oldModel, oldRuntime);

        var app = WriteFile(temp.Publish, oldApp.Path, "app", "app v2");
        var config = WriteFile(temp.Publish, oldConfig.Path, "app", "same config");
        var applier = WriteFile(temp.Publish, ApplierName, "app", updateApplier ? "applier v2" : "applier v1");
        var runtime = WriteFile(temp.Publish, oldRuntime.Path, "runtime", "same runtime");
        var model = WriteFile(temp.Publish, "Resources/Models/m.onnx", "models", "model v2");
        var empty = WriteFile(temp.Publish, "Resources/Models/empty.bin", "models", "");
        var (manifest, packages) = PackageRelease(temp.Publish, app, config, applier, runtime, model, empty);
        Validate(manifest, IsReleaseDownload);
        packages.Remove(DownloadBase + "runtime.pkg");
        var progress = new RecordingProgress();

        string applierPath = await StageAsync(manifest, Plan(manifest, temp.Install), temp.Install, temp.Stage,
            Serve(packages), progress, CancellationToken.None);

        string stagedFiles = Path.Combine(temp.Stage, StagedFilesFolder);
        var expectedPaths = new List<string> { app.Path, model.Path, empty.Path };
        if (updateApplier) expectedPaths.Add(ApplierName);
        foreach (string path in expectedPaths)
            Assert.Equal(File.ReadAllBytes(LocalPath(temp.Publish, path)), File.ReadAllBytes(LocalPath(stagedFiles, path)));
        expectedPaths.Add(FileListName);
        var actualPaths = Directory.EnumerateFiles(stagedFiles, "*", SearchOption.AllDirectories)
            .Select(path => Path.GetRelativePath(stagedFiles, path).Replace('\\', '/'));
        Assert.Equal<string>(expectedPaths.Order(StringComparer.Ordinal), actualPaths.Order(StringComparer.Ordinal));

        var fileList = Assert.IsType<FileList>(ReadFileList(Path.Combine(stagedFiles, FileListName)));
        Assert.Equal(manifest.Format, fileList.Format);
        Assert.Equal(Version, fileList.Version);
        Assert.Equal<FileEntry>(manifest.Files, fileList.Files);

        string removalPath = Path.Combine(temp.Stage, RemovalListName);
        Assert.Equal<byte>([0xEF, 0xBB, 0xBF], File.ReadAllBytes(removalPath).Take(3));
        Assert.Equal<string>([@"Resources\Models\old.onnx"], File.ReadAllLines(removalPath));

        Assert.Equal(Path.Combine(temp.Stage, ApplierName), applierPath);
        string applierSource = Path.Combine(updateApplier ? stagedFiles : temp.Install, ApplierName);
        Assert.Equal(File.ReadAllBytes(applierSource), File.ReadAllBytes(applierPath));
        Assert.Equal(1d, progress.Values.Last());
    }

    [Fact]
    public async Task StageAsyncRejectsAPackageWithAFlippedByte()
    {
        using var temp = new UpdateDirectories();
        var (manifest, packages) = PackageRelease(temp.Publish, WriteFile(temp.Publish, "Winshot.dll", "app", "app"));
        var component = Assert.Single(manifest.Components);
        packages[component.Url][0] ^= 0x01;

        var error = await Assert.ThrowsAsync<InvalidDataException>(() => StageAsync(manifest, Plan(manifest, temp.Install),
            temp.Install, temp.Stage, Serve(packages), null, CancellationToken.None));

        Assert.Contains("part app failed verification", error.Message);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task StageAsyncRejectsPackagesWithTheWrongLength(bool oversized)
    {
        using var temp = new UpdateDirectories();
        var (manifest, packages) = PackageRelease(temp.Publish, WriteFile(temp.Publish, "Winshot.dll", "app", "app"));
        var component = Assert.Single(manifest.Components);
        byte[] package = packages[component.Url];
        Array.Resize(ref package, package.Length + (oversized ? 1 : -1));
        packages[component.Url] = package;

        await Assert.ThrowsAsync<InvalidDataException>(() => StageAsync(manifest, Plan(manifest, temp.Install),
            temp.Install, temp.Stage, Serve(packages), null, CancellationToken.None));
    }

    [Theory]
    [InlineData(false, "failed verification")]
    [InlineData(true, "is missing from its package")]
    public async Task StageAsyncRejectsInvalidFilesEvenWhenThePackageVerifies(bool omitFile, string reason)
    {
        using var temp = new UpdateDirectories();
        var expected = WriteFile(temp.Publish, "Winshot.dll", "app", "good");
        var sibling = WriteFile(temp.Publish, "app.config", "app", "config");
        var manifest = CreateManifest(expected, sibling);
        var modified = WriteFile(temp.Publish, expected.Path, expected.Component, "evil");
        byte[] package = BuildPackage(temp.Publish, omitFile ? [sibling] : [modified, sibling]);
        var component = WithPackageInfo(Assert.Single(manifest.Components), package);
        manifest = manifest with { Components = [component] };
        Validate(manifest, IsReleaseDownload);

        var packages = new Dictionary<string, byte[]> { [component.Url] = package };
        var error = await Assert.ThrowsAsync<InvalidDataException>(() => StageAsync(manifest, Plan(manifest, temp.Install),
            temp.Install, temp.Stage, Serve(packages), null, CancellationToken.None));

        Assert.Contains($"Update file {expected.Path} {reason}", error.Message);
    }

    [Fact]
    public async Task StageAsyncThrowsForACancelledDownload()
    {
        using var temp = new UpdateDirectories();
        var (manifest, packages) = PackageRelease(temp.Publish, WriteFile(temp.Publish, "Winshot.dll", "app", "app"));
        var plan = Plan(manifest, temp.Install);
        using var cancellation = new CancellationTokenSource();
        cancellation.Cancel();

        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => StageAsync(manifest, plan, temp.Install,
            temp.Stage, Serve(packages), null, cancellation.Token));
    }

    [Fact]
    public async Task StageAsyncThrowsForACancelledUpdateWithOnlyRemovals()
    {
        using var temp = new UpdateDirectories();
        var applier = WriteFile(temp.Install, ApplierName, "app", "applier");
        var oldFile = WriteFile(temp.Install, "old.dll", "app", "old");
        WriteInstalledFileList(temp.Install, applier, oldFile);
        var manifest = CreateManifest(applier);
        var plan = Plan(manifest, temp.Install);
        Assert.Empty(plan.Components);
        Assert.Equal(oldFile.Path, Assert.Single(plan.Removals));
        using var cancellation = new CancellationTokenSource();
        cancellation.Cancel();

        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => StageAsync(manifest, plan, temp.Install,
            temp.Stage, Serve(new Dictionary<string, byte[]>()), null, cancellation.Token));
    }

    [Fact]
    public void ExtractPackageIgnoresUnrequestedEntriesIncludingTraversalPaths()
    {
        using var temp = new UpdateDirectories();
        const string contents = "model contents";
        var wanted = Entry("Resources/Models/m.onnx", "models", contents);
        using var compressed = new MemoryStream();
        using (var brotli = new BrotliStream(compressed, CompressionLevel.Fastest, leaveOpen: true))
            brotli.Write(Encoding.UTF8.GetBytes(contents));
        byte[] data = compressed.ToArray();
        using var package = new MemoryStream();
        using (var writer = new TarWriter(package, TarEntryFormat.Pax, leaveOpen: true))
        {
            foreach (string path in new[] { "../evil", "unrequested.txt", wanted.Path })
            {
                using var entryData = new MemoryStream(data, writable: false);
                writer.WriteEntry(new PaxTarEntry(TarEntryType.RegularFile, path) { DataStream = entryData });
            }
        }
        package.Position = 0;

        ExtractPackage(package, temp.Stage, [wanted]);

        string extracted = Assert.Single(Directory.EnumerateFiles(temp.Stage, "*", SearchOption.AllDirectories));
        Assert.Equal(LocalPath(temp.Stage, wanted.Path), extracted);
        Assert.Equal(contents, File.ReadAllText(extracted));
        Assert.False(File.Exists(Path.Combine(temp.Root, "evil")));
    }

    [Fact]
    public void ApplierArgumentsQuoteUnicodePathsAndTrimTheInstallDirectory()
    {
        const string log = @"C:\Users\Яна Test\Winshot Logs\update-install.log";
        const string install = @"C:\Users\Яна Test\Winshot App";
        string arguments = AppController.ApplierArguments(log, install + "\\", Version);

        Assert.Equal($"/SILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER /RELAUNCH=1 \"/LOG={log}\" \"/DIR={install}\" \"/VERSION={Version}\"",
            arguments);
    }

    [Fact]
    public void SignedManifestAssetFindsTheNamedAssetOnTheRepositoryRelease()
    {
        var asset = new AppController.ReleaseAsset(ManifestAssetName, DownloadBase + ManifestAssetName, 500);
        var wrongName = new AppController.ReleaseAsset("other.json", DownloadBase + "other.json", 500);
        var wrongHost = asset with { DownloadUrl = OtherHost + ManifestAssetName };

        Assert.Equal(asset, AppController.SignedManifestAsset(ReleaseWithAssets(wrongName, wrongHost, asset)));
        Assert.Null(AppController.SignedManifestAsset(ReleaseWithAssets(wrongName)));
    }

    [Theory]
    [InlineData(OtherHost)]
    [InlineData(OtherRepository)]
    [InlineData(InsecureUrl)]
    [InlineData("https://github.com/neoyarus/Winshot/releases/tag/v2.0.0/")]
    public void SignedManifestAssetRejectsUrlsOutsideRepositoryReleaseDownloads(string urlBase)
    {
        var asset = new AppController.ReleaseAsset(ManifestAssetName, urlBase + ManifestAssetName, 500);
        Assert.Null(AppController.SignedManifestAsset(ReleaseWithAssets(asset)));
    }

    private static AppController.Release ReleaseWithAssets(params AppController.ReleaseAsset[] assets) =>
        new("v" + Version, "https://github.com/neoyarus/Winshot/releases/tag/v" + Version, false, false, null, [.. assets]);

    private static string Hash(byte[] bytes) => Convert.ToHexStringLower(SHA256.HashData(bytes));

    private static FileEntry Entry(string path, string component, string contents)
    {
        byte[] bytes = Encoding.UTF8.GetBytes(contents);
        return new FileEntry(path, bytes.Length, Hash(bytes), component);
    }

    private static FileEntry WriteFile(string root, string path, string component, string contents)
    {
        string target = Path.Combine(root, path.Replace('/', Path.DirectorySeparatorChar));
        Directory.CreateDirectory(Path.GetDirectoryName(target)!);
        File.WriteAllText(target, contents);
        return Entry(path, component, contents);
    }

    private static Manifest CreateManifest(params FileEntry[] files)
    {
        var components = files.GroupBy(file => file.Component)
            .Select(group => new Component(group.Key, ComponentId(group), DownloadBase + group.Key + ".pkg", 1, Hash([])))
            .ToArray();
        return new Manifest(CurrentFormat, Version, files, components);
    }

    private static void AssertInvalid(Manifest manifest) =>
        Assert.Throws<InvalidDataException>(() => Validate(manifest, IsReleaseDownload));

    private static void WriteInstalledFileList(string install, params FileEntry[] files) =>
        File.WriteAllText(Path.Combine(install, FileListName), Serialize(new FileList(CurrentFormat, "1.0.0", files)));

    private static (Manifest Manifest, Dictionary<string, byte[]> Packages) PackageRelease(string publish, params FileEntry[] files)
    {
        var manifest = CreateManifest(files);
        var packages = new Dictionary<string, byte[]>();
        var components = new List<Component>();
        foreach (var component in manifest.Components)
        {
            byte[] package = BuildPackage(publish, files.Where(file => file.Component == component.Name));
            packages.Add(component.Url, package);
            components.Add(WithPackageInfo(component, package));
        }
        return (manifest with { Components = components }, packages);
    }

    private static byte[] BuildPackage(string publish, IEnumerable<FileEntry> files)
    {
        using var package = new MemoryStream();
        WritePackage(publish, files, package);
        return package.ToArray();
    }

    private static Component WithPackageInfo(Component component, byte[] bytes) =>
        component with { Size = bytes.Length, Sha256 = Hash(bytes) };

    private static Func<string, CancellationToken, Task<Stream>> Serve(IReadOnlyDictionary<string, byte[]> packages) =>
        (url, _) => Task.FromResult<Stream>(new MemoryStream(packages[url], writable: false));

    private sealed class UpdateDirectories : IDisposable
    {
        public string Root { get; } = Directory.CreateDirectory(
            Path.GetFullPath(Path.Combine(Path.GetTempPath(), $"winshot-component-update-{Guid.NewGuid():N}"))).FullName;
        public string Publish => Path.Combine(Root, "publish");
        public string Install => Path.Combine(Root, "install");
        public string Stage => Path.Combine(Root, "stage");

        public void Dispose() => Directory.Delete(Root, recursive: true);
    }

    private sealed class RecordingProgress : IProgress<double>
    {
        public List<double> Values { get; } = [];

        public void Report(double value) => Values.Add(value);
    }
}
