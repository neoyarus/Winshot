namespace Winshot.Tests;

[Collection(ServicesDefaultsCollection.Name)]
public sealed class ImageSaveServiceTests
{
    [Fact]
    public async Task ConcurrentSavesNeverReplaceAFileWithTheSameName()
    {
        using var prefs = new ServicesTestDefaults();
        using var directory = new ServicesTestDirectory();
        var colors = Enumerable.Range(20, 14).Select(value => Color.FromRgb((byte)value, 110, 145)).ToArray();
        await Task.WhenAll(colors.Select(color =>
        {
            var result = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
            ImageSaveService.WriteImageForTesting(ServicesTestImage.Solid(color), directory.Root, "shot.png",
                copyPathToClipboard: false, completion: value => result.SetResult(value));
            return result.Task;
        })).ContinueWith(task => Assert.All(task.GetAwaiter().GetResult(), Assert.True), TaskScheduler.Default);
        await MediaExportCoordinator.Shared.WaitUntilIdle();
        var savedColors = Directory.GetFiles(directory.Root, "*.png").Select(path =>
            BitmapUtil.PixelAt(BitmapUtil.Load(path), 0, 0)).OrderBy(color => color.R);
        Assert.Equal(colors, savedColors);
        Assert.True(File.Exists(directory.At("shot (2).png")));
    }

    [Fact]
    public async Task FailedWriteDoesNotCreateTheMissingSaveDirectory()
    {
        using var prefs = new ServicesTestDefaults();
        using var directory = new ServicesTestDirectory();
        var messages = new List<string>();
        var previous = ImageSaveService.OnFailure;
        ImageSaveService.OnFailure = message => messages.Add(message);
        try
        {
            var result = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
            ImageSaveService.WriteImageForTesting(ServicesTestImage.Solid(Colors.Green), directory.At("missing"),
                "shot.png", false, completed => result.SetResult(completed));
            Assert.False(await result.Task);
            await MediaExportCoordinator.Shared.WaitUntilIdle();
            Assert.Single(messages);
            Assert.False(Directory.Exists(directory.At("missing")));
        }
        finally { ImageSaveService.OnFailure = previous; }
    }

    [Fact]
    public async Task MissingOptionalCodecSavesPngAndReportsTheFailure()
    {
        using var prefs = new ServicesTestDefaults();
        using var directory = new ServicesTestDirectory();
        var missing = Enum.GetValues<ImageEncoder.Format>().Where(format => !ImageEncoder.IsFormatAvailable(format)).ToList();
        if (missing.Count == 0) return;
        var format = missing[0];
        var messages = new List<string>();
        var old = ImageSaveService.OnFailure;
        ImageSaveService.OnFailure = messages.Add;
        try
        {
            string requested = directory.At("capture." + format.FileExtension);
            File.WriteAllText(requested, "Previously saved");
            var result = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
            ImageSaveService.WritePreparedImage(new(ServicesTestImage.Solid(Colors.OrangeRed), format),
                requested, false, copyPathToClipboard: false, completion: ok => result.SetResult(ok));
            Assert.True(await result.Task);
            await MediaExportCoordinator.Shared.WaitUntilIdle();
            Assert.Single(messages);
            Assert.Equal("Previously saved", File.ReadAllText(requested));
            Assert.Equal(Colors.OrangeRed, BitmapUtil.PixelAt(BitmapUtil.Load(directory.At("capture.png")), 0, 0));
        }
        finally { ImageSaveService.OnFailure = old; }
    }

    [Fact]
    public void OnlyTemplateSubfoldersAreCreatedAndExistingFoldersAreUsed()
    {
        using var directory = new ServicesTestDirectory();
        string capture = directory.At(Path.Combine("2026", "02", "shot.png"));
        ImageSaveService.CreateSubfolders(capture, directory.Root);
        Assert.True(Directory.Exists(Path.GetDirectoryName(capture)));
        ImageSaveService.CreateSubfolders(capture, directory.Root);
        string missing = directory.At("missing");
        ImageSaveService.CreateSubfolders(Path.Combine(missing, "subfolder", "shot.png"), missing);
        Assert.False(Directory.Exists(missing));
        ImageSaveService.CreateSubfolders(directory.At(Path.Combine("other", "outside.png")), directory.At("2026"));
        Assert.False(Directory.Exists(directory.At("other")));
    }

    [Fact]
    public void QuickCaptureDeliveryKeepsTheExplicitCopyActionFromCopyingAPath()
    {
        using var defaults = new ServicesTestDefaults();
        Assert.Equal(QuickCaptureMode.CopyImage, QuickCaptureMode.Current);
        // Read a persisted unknown value through the existing foundation extensions.
        Defaults.SetNode("quickCaptureMode", System.Text.Json.Nodes.JsonNode.Parse("45"));
        Assert.Equal(QuickCaptureMode.CopyImage, QuickCaptureMode.Current);
        Assert.Equal(SaveActionPreference.SaveToFolder, SaveActionPreference.Current);
        Assert.False(ImageSaveService.CopyPathAfterSave);
        Assert.Equal((false, true, (bool?)true), QuickCaptureMode.SaveAndCopyPath.ScrollCaptureDelivery(false));
        Assert.Equal((true, true, (bool?)false), QuickCaptureMode.SaveAndCopyPath.ScrollCaptureDelivery(true));
        Assert.Equal((true, false, (bool?)null), QuickCaptureMode.DoNothing.ScrollCaptureDelivery(true));
    }
}
