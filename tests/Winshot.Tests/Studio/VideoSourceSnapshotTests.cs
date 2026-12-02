using VideoFolder = Winshot.Tests.Studio.VideoTimelineMediaTests.TestFolder;

namespace Winshot.Tests.Studio;

public sealed class VideoSourceSnapshotTests
{
    [Fact]
    public void ReplacementLeavesPrivateCopiesStableAndLeaseRetainsAWorkingFile()
    {
        using var folder = new VideoFolder();
        var input = folder.PathFor("input.mp4");
        File.WriteAllText(input, "first");
        var workDirectory = folder.PathFor("studio");
        using var first = VideoSourceSnapshot.Prepare(input, workspaceRoot: workDirectory);
        using var lease = first.Retain();
        File.WriteAllText(input, "second");
        using var second = VideoSourceSnapshot.Prepare(input, workspaceRoot: workDirectory);
        Assert.Equal("first", File.ReadAllText(first.MediaURL));
        Assert.Equal("second", File.ReadAllText(second.MediaURL));
        first.Dispose();
        Assert.True(File.Exists(lease.MediaURL));
        lease.Dispose();
        Assert.False(File.Exists(lease.MediaURL));
        Assert.Equal("second", File.ReadAllText(input));
    }

    [Fact]
    public void SavingOverAnOwnedTakePreservesItsOriginalBytes()
    {
        using var folder = new VideoFolder();
        var recordingRoot = folder.PathFor("recordings");
        Directory.CreateDirectory(recordingRoot);
        string original = Path.Combine(recordingRoot, "take.mp4");
        File.WriteAllText(original, "unedited");
        var snapshot = VideoSourceSnapshot.Prepare(original, deleteOnClose: true, recordingRoot: recordingRoot);
        File.WriteAllText(original, "exported");
        snapshot.DidSave(original);
        snapshot.Dispose();
        Assert.Equal("unedited", File.ReadAllText(snapshot.MediaURL));
        Assert.Equal("exported", File.ReadAllText(original));
    }

    [Fact]
    public void AbandonedSweepProtectsOpenAndFreshCopiesAndCleansOldDirectories()
    {
        using var folder = new VideoFolder();
        string input = folder.PathFor("video.mp4");
        File.WriteAllText(input, "video");
        var workspace = folder.PathFor("preview");
        using var snapshot = VideoSourceSnapshot.Prepare(input, workspaceRoot: workspace);
        string open = Path.GetDirectoryName(snapshot.MediaURL)!;
        string abandoned = Path.Combine(workspace, Guid.NewGuid().ToString());
        string fresh = Path.Combine(workspace, Guid.NewGuid().ToString());
        Directory.CreateDirectory(abandoned);
        Directory.CreateDirectory(fresh);
        File.WriteAllText(Path.Combine(abandoned, ".readers"), "");
        Directory.SetLastWriteTimeUtc(abandoned, DateTime.UtcNow.AddDays(-2));
        Directory.SetLastWriteTimeUtc(open, DateTime.UtcNow.AddDays(-2));
        Assert.Equal(1, VideoSourceSnapshot.RemoveAbandonedTemporaryCopies(workspace));
        Assert.False(Directory.Exists(abandoned));
        Assert.True(Directory.Exists(fresh));
        Assert.True(File.Exists(snapshot.MediaURL));
    }

    [Fact]
    public void CancelledPreparationKeepsThePublicInput()
    {
        using var folder = new VideoFolder();
        string input = folder.PathFor("video.mp4");
        File.WriteAllBytes(input, new byte[2 * 1024 * 1024]);
        using var cancellation = new CancellationTokenSource();
        string workspace = folder.PathFor("studio");
        Assert.Throws<OperationCanceledException>(() => VideoSourceSnapshot.Prepare(input, deleteOnClose: true,
            workspaceRoot: workspace, cancellationToken: cancellation.Token, progress: new InlineProgress(_ => cancellation.Cancel())));
        Assert.True(File.Exists(input));
        Assert.Empty(Directory.EnumerateFileSystemEntries(workspace));
    }

    private sealed class InlineProgress(Action<double> callback) : IProgress<double>
    {
        public void Report(double value) => callback(value);
    }
}
