using System.Text.Json;

namespace Winshot.Tests;

[Collection(ServicesDefaultsCollection.Name)]
public sealed class HistoryTransactionTests
{
    [Fact]
    public async Task LoadsCommittedRevisionAfterRestartWithBoundedHighDpiCaches()
    {
        using var defaults = new ServicesTestDefaults();
        using var dir = new ServicesTestDirectory();
        var history = new ScreenshotHistory(dir.Root);
        var frozen = ServicesTestImage.Solid(Colors.DarkGoldenrod, 640, 360, 192);
        string? identifier = history.Add(frozen);
        Assert.NotNull(identifier);
        await history.WaitUntilIdle();

        var reloaded = new ScreenshotHistory(dir.Root);
        var entry = Assert.Single(reloaded.Entries);
        Assert.Equal(identifier, entry.Id);
        Assert.False(entry.HasAnnotations);
        Assert.True(File.Exists(dir.At(Path.Combine(entry.Id, entry.Revision!, "image.png"))));
        var original = Assert.IsAssignableFrom<BitmapSource>(reloaded.LoadImage(entry));
        Assert.Equal(640, original.PixelWidth);
        Assert.InRange(original.Width, 319.99, 320.01);
        var thumb = Assert.IsAssignableFrom<BitmapSource>(reloaded.LoadThumbnail(entry));
        Assert.Equal(72, thumb.PixelWidth);
        Assert.InRange(thumb.Width, 35.99, 36.01);
        Assert.Equal(480, reloaded.LoadPreview(entry)!.PixelWidth);
    }

    [Fact]
    public async Task FailedUpdateAndDeletionKeepThePreviouslyPublishedCaptureAndIndex()
    {
        using var defaults = new ServicesTestDefaults();
        using var directory = new ServicesTestDirectory();
        bool fail = false;
        var history = new ScreenshotHistory(directory.Root, beforeIndexPublication: () =>
        {
            if (fail) throw new IOException("Simulated publication failure");
        });
        string id = history.Add(ServicesTestImage.Solid(Colors.Purple))!;
        await history.WaitUntilIdle();
        var entry = Assert.Single(history.Entries);
        string imagePath = history.FileURL(entry);
        string preview = history.SidecarURL(entry, "_preview.png");
        byte[] image = File.ReadAllBytes(imagePath), index = File.ReadAllBytes(directory.At("index.json"));

        fail = true;
        bool? result = null;
        history.UpdateEntry(id, ServicesTestImage.Solid(Colors.Red), null, null, completion: success => result = success);
        await history.WaitUntilIdle();
        Assert.False(result);
        Assert.Equal(entry, Assert.Single(history.Entries));
        Assert.Equal(image, File.ReadAllBytes(imagePath));
        Assert.Equal(index, File.ReadAllBytes(directory.At("index.json")));
        Assert.True(File.Exists(preview));
        Assert.Single(Directory.GetDirectories(directory.At(id)));

        history.RemoveEntry(id);
        await history.WaitUntilIdle();
        Assert.Equal(entry, Assert.Single(history.Entries));
        Assert.True(File.Exists(imagePath));
    }

    [Fact]
    public async Task UpdateFollowedByClearCannotRecreateRowsOrFiles()
    {
        using var defaults = new ServicesTestDefaults();
        using var directory = new ServicesTestDirectory();
        var history = new ScreenshotHistory(directory.Root);
        string id = history.Add(ServicesTestImage.Solid(Colors.DimGray))!;
        history.UpdateEntry(id, ServicesTestImage.Solid(Colors.DarkGray), null, null);
        history.UpdateEntry(id, ServicesTestImage.Solid(Colors.LightGray), null, null);
        history.Clear();
        Assert.False(history.ContainsEntry(id));

        await history.WaitUntilIdle();
        Assert.Empty(history.Entries);
        Assert.Empty(Directory.GetDirectories(directory.Root));
        Assert.True(File.Exists(directory.At("index.json")));
    }

    [Fact]
    public async Task SnapshotBudgetReleasesReservationsBeforeCallbacksIncludingOnFailure()
    {
        using var defaults = new ServicesTestDefaults();
        using var directory = new ServicesTestDirectory();
        var queued = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var release = new ManualResetEventSlim();
        bool fail = true;
        var history = new ScreenshotHistory(directory.Root, maximumPendingBytes: 1, maximumPendingSaves: 1,
            beforeIndexPublication: () =>
            {
                if (!fail) return;
                queued.TrySetResult();
                Assert.True(release.Wait(TimeSpan.FromSeconds(15)));
                throw new IOException("Publication failed");
            });
        var image = ServicesTestImage.Solid(Colors.Red);
        long? observed = null;
        bool? result = null;
        Assert.NotNull(history.Add(image, completion: ok =>
        {
            observed = history.PendingSnapshotBytes;
            result = ok;
        }));
        try
        {
            await queued.Task.WaitAsync(TimeSpan.FromSeconds(15));
            Assert.Equal(32 * 24 * 4, history.PendingSnapshotBytes);
            Assert.Null(history.Add(image));
            Assert.Empty(history.Entries);
        }
        finally { release.Set(); }

        await history.WaitUntilIdle();
        Assert.Equal(0L, observed);
        Assert.False(result);
        Assert.Empty(history.Entries);
        Assert.False(File.Exists(directory.At("index.json")));

        fail = false;
        Assert.NotNull(history.Add(image));
        await history.WaitUntilIdle();
        Assert.Single(history.Entries);
    }

    [Fact]
    public async Task AHistoryLimitPrunesOldRevisionsAndOrdersByLastEdit()
    {
        using var defaults = new ServicesTestDefaults();
        using var directory = new ServicesTestDirectory();
        Defaults.Set("historySize", 2);
        var history = new ScreenshotHistory(directory.Root);
        string first = history.Add(ServicesTestImage.Solid(Colors.Azure))!;
        string second = history.Add(ServicesTestImage.Solid(Colors.Beige))!;
        history.UpdateEntry(first, ServicesTestImage.Solid(Colors.Crimson), null, null);
        await history.WaitUntilIdle();
        Assert.Equal(new[] { first, second }, history.Entries.Select(e => e.Id));
        Assert.Equal(Colors.Crimson, BitmapUtil.PixelAt(history.LoadImage(history.Entries[0])!, 0, 0));

        Defaults.Set("historyOrderByLastEdit", false);
        string third = history.Add(ServicesTestImage.Solid(Colors.Brown))!;
        await history.WaitUntilIdle();
        Assert.Equal(new[] { third, second }, history.Entries.Select(e => e.Id));
        Assert.False(Directory.Exists(directory.At(first)));

        Defaults.Set("historySize", 0);
        Assert.Null(history.Add(ServicesTestImage.Solid(Colors.Red)));
        history.PruneToMax();
        await history.WaitUntilIdle();
        Assert.Empty(history.Entries);
    }

    [Fact]
    public async Task LegacyImageIsDownsampledAndMigratesOnlyAfterAnEdit()
    {
        using var defaults = new ServicesTestDefaults();
        using var directory = new ServicesTestDirectory();
        string id = Guid.NewGuid().ToString();
        string legacy = directory.At(id + ".png");
        File.WriteAllBytes(legacy, BitmapUtil.EncodePng(ServicesTestImage.Solid(Colors.Gold, 1024, 512)));
        File.WriteAllText(directory.At("index.json"), JsonSerializer.Serialize(new[] { new { id, timestamp = 700123456 } }));
        var history = new ScreenshotHistory(directory.Root);
        var row = Assert.Single(history.Entries);
        Assert.Null(row.Revision);
        Assert.Equal("png", row.FileExtension);
        Assert.Equal(480, history.LoadPreview(row)!.PixelWidth);
        Assert.Equal(240, history.LoadPreview(row)!.PixelHeight);
        Assert.True(File.Exists(legacy));

        history.UpdateEntry(id, ServicesTestImage.Solid(Colors.PapayaWhip), null, null);
        await history.WaitUntilIdle();
        var edited = Assert.Single(history.Entries);
        Assert.Equal(id, edited.Id);
        Assert.Equal(row.Timestamp, edited.Timestamp);
        Assert.NotNull(edited.Revision);
        Assert.False(File.Exists(legacy));
        Assert.True(File.Exists(history.FileURL(edited)));
    }

    [Fact]
    public async Task MutableInputIsCopiedBeforeTheHistoryWorkerWritesIt()
    {
        using var defaults = new ServicesTestDefaults();
        using var directory = new ServicesTestDirectory();
        var source = new WriteableBitmap(2, 2, 96, 96, PixelFormats.Bgra32, null);
        var pixels = new byte[] { 5, 10, 225, 255, 5, 10, 225, 255, 5, 10, 225, 255, 5, 10, 225, 255 };
        var rect = new Int32Rect(0, 0, 2, 2);
        source.WritePixels(rect, pixels, 8, 0);
        var history = new ScreenshotHistory(directory.Root);
        Assert.NotNull(history.Add(source));
        source.WritePixels(rect, new byte[16], 8, 0);
        await history.WaitUntilIdle();
        Assert.Equal(Color.FromRgb(225, 10, 5), BitmapUtil.PixelAt(history.LoadImage(Assert.Single(history.Entries))!, 0, 0));
    }
}
