using System.Text.Json;

namespace Winshot.Tests;

[Collection(ServicesDefaultsCollection.Name)]
public sealed class ScreenshotHistoryTests
{
    [Fact]
    public void SalvagesLegacyRowsDropsDuplicatesAndNeverTreatsBadRevisionAsFlat()
    {
        using var defaults = new ServicesTestDefaults();
        using var dir = new ServicesTestDirectory();
        var png = BitmapUtil.EncodePng(ServicesTestImage.Solid(Colors.Coral));
        string id = Guid.NewGuid().ToString(), invalidRevision = Guid.NewGuid().ToString(), missingImage = Guid.NewGuid().ToString();
        string candidate = Guid.NewGuid() + "_preview.png";
        File.WriteAllBytes(dir.At(id + ".png"), png);
        File.WriteAllBytes(dir.At(invalidRevision + ".png"), png);
        File.WriteAllBytes(dir.At(candidate), png);
        File.SetLastWriteTimeUtc(dir.At(candidate), DateTime.UtcNow.AddDays(-2));
        File.WriteAllText(dir.At("index.json"), JsonSerializer.Serialize(new object[]
        {
            new { id, timestamp = "invalid", pixelWidth = -3, fileExtension = "png" },
            new { id = id.ToUpperInvariant(), timestamp = "invalid" },
            new { id = "bad UUID" },
            new { id = invalidRevision, revision = "../../cannot-escape" },
            new { id = missingImage },
            new { id = Guid.NewGuid(), fileExtension = "png/../../others" },
            false
        }));

        var history = new ScreenshotHistory(dir.Root);
        var row = Assert.Single(history.Entries);
        Assert.Equal(id, row.Id);
        Assert.Equal(DateTimeOffset.UnixEpoch, row.Timestamp);
        Assert.Equal(0, row.PixelWidth);
        Assert.NotNull(history.LoadImage(row));
        Assert.True(File.Exists(dir.At(candidate)));
    }

    [Fact]
    public void AnImageOpenedOnOneThreadIsWrittenOnAnother()
    {
        // History opens images on a worker and writes on another. A decoded frame's decoder belongs to the thread
        // that decoded it, so writing that frame elsewhere threw "a different thread owns it".
        using var dir = new ServicesTestDirectory();
        var png = BitmapUtil.EncodePng(ServicesTestImage.Solid(Colors.Coral));
        BitmapSource? loaded = null;
        var reader = new Thread(() => loaded = BitmapUtil.LoadFromBytes(png));
        reader.Start();
        reader.Join();

        Exception? failure = null;
        var writer = new Thread(() =>
        {
            try
            {
                new HistoryImageSnapshot.Image(loaded!).WritePNG(dir.At("full.png"));
                new HistoryImageSnapshot.Image(loaded!).WritePNG(dir.At("small.png"), 8);
            }
            catch (Exception ex) { failure = ex; }
        });
        writer.Start();
        writer.Join();

        Assert.Null(failure);
        Assert.Equal(png, BitmapUtil.EncodePng(BitmapUtil.Load(dir.At("full.png"))));
    }

    [Fact]
    public void CorruptIndexAndCorruptOptionalSidecarsKeepTheFlattenedImage()
    {
        using var defaults = new ServicesTestDefaults();
        using var dir = new ServicesTestDirectory();
        string id = Guid.NewGuid().ToString();
        var png = BitmapUtil.EncodePng(ServicesTestImage.Solid(Colors.Lavender));
        string full = dir.At(id + ".png");
        File.WriteAllBytes(full, png);
        File.WriteAllBytes(dir.At(id + "_raw.png"), png);
        File.WriteAllText(dir.At(id + "_annotations.json"), "{unreadable");
        File.WriteAllText(dir.At("index.json"), JsonSerializer.Serialize(new[] { new { id, hasAnnotations = true } }));

        var history = new ScreenshotHistory(dir.Root);
        var entry = Assert.Single(history.Entries);
        Assert.NotNull(history.LoadRawImage(entry));
        Assert.Null(history.LoadEditableCapture(entry));
        Assert.NotNull(history.LoadImage(entry));

        File.Delete(dir.At(id + "_annotations.json"));
        Assert.Null(history.LoadEditableCapture(entry));
        File.WriteAllText(dir.At(id + "_edit.json"), "{unreadable");
        Assert.Null(history.LoadEditableCapture(entry));
        File.WriteAllText(dir.At("index.json"), "[{broken");
        Assert.Empty(new ScreenshotHistory(dir.Root).Entries);
        Assert.Equal(png, File.ReadAllBytes(full));
    }

    [Fact]
    public void CleanupRemovesOnlyOldUnreferencedDerivedCachesWithACompleteIndex()
    {
        using var dir = new ServicesTestDirectory();
        var now = DateTimeOffset.Now;
        var old = now.AddDays(-2).UtcDateTime;
        string known = Guid.NewGuid().ToString(), unknown = Guid.NewGuid().ToString();
        string[] keep = [known + "_thumb.png", unknown + ".png", unknown + "_raw.png", unknown + "_edit.json", "bad_thumb.png"];
        string[] remove = [unknown + "_thumb.png", unknown + "_preview.png"];
        foreach (string path in keep.Concat(remove))
        {
            File.WriteAllBytes(dir.At(path), [1, 2, 3]);
            File.SetLastWriteTimeUtc(dir.At(path), old);
        }
        string newer = dir.At(Guid.NewGuid() + "_preview.png");
        File.WriteAllBytes(newer, [4, 5]);
        Assert.Equal(0, HistoryFileCleanup.Sweep(dir.Root, null, now).Removed);
        var result = HistoryFileCleanup.Sweep(dir.Root, [known.ToUpperInvariant()], now);
        Assert.Equal(2, result.Removed);
        Assert.Equal(6, result.BytesFreed);
        Assert.True(File.Exists(newer));
        Assert.All(keep, path => Assert.True(File.Exists(dir.At(path))));
        Assert.All(remove, path => Assert.False(File.Exists(dir.At(path))));
    }

    [Theory]
    [InlineData(1, "just now")]
    [InlineData(12, "12s ago")]
    [InlineData(90, "1m ago")]
    [InlineData(86300, "23h ago")]
    public void RelativeTimeLabelsHandleSeveralScales(int seconds, string expected)
    {
        var entry = new HistoryEntry(Guid.NewGuid().ToString(), "png", DateTimeOffset.Now.AddSeconds(-seconds), 1, 1);
        Assert.Equal(expected, entry.TimeAgoString);
    }
}
