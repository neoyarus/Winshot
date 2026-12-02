namespace Winshot.Tests;

public sealed class VideoEditorDocumentTests
{
    [Fact]
    public void NestedGesturesCommitOneSnapshotAndRedoRestoresIt()
    {
        using var fixture = new Fixture();
        var document = fixture.Document;
        document.BeginGesture();
        document.Edit(VideoEditChange.Render, p => p.Look.Frame.Padding = .15);
        document.BeginGesture();
        document.Edit(VideoEditChange.Render, p => p.Look.Frame.Padding = .25);
        document.EndGesture();

        Assert.False(document.CanUndo);
        document.Undo();
        Assert.Equal(.25, document.Project.Look.Frame.Padding);

        document.EndGesture();
        document.Undo();
        Assert.Equal(.08, document.Project.Look.Frame.Padding);
        Assert.False(document.CanUndo);
        Assert.True(document.CanRedo);

        document.Redo();
        Assert.Equal(.25, document.Project.Look.Frame.Padding);
        Assert.False(document.CanRedo);
    }

    [Fact]
    public void NoOpGesturePreservesRedoAndNewEditClearsIt()
    {
        using var fixture = new Fixture();
        var document = fixture.Document;
        document.Edit(VideoEditChange.Timing, p => p.TrimStart = 2);
        document.Undo();
        document.BeginGesture();
        document.Edit(VideoEditChange.Timing, p => p.TrimStart = 1);
        document.Edit(VideoEditChange.Timing, p => p.TrimStart = 0);
        document.EndGesture();
        Assert.True(document.CanRedo);
        Assert.False(document.CanUndo);

        document.Edit(VideoEditChange.Render, p => p.Muted = true);
        Assert.False(document.CanRedo);
        document.Undo();
        Assert.False(document.Project.Muted);
    }

    [Fact]
    public void UndoRestoresAnIndependentProjectAndClearsMissingSelection()
    {
        using var fixture = new Fixture();
        var document = fixture.Document;
        var item = new VideoCutSegment(1, 2);
        var selection = new VideoSelection.Cut(item.Id);
        document.Edit(VideoEditChange.Segments, p => p.Cuts.Add(item));
        document.Select(selection);
        document.Edit(VideoEditChange.Timing, _ => item.EndTime = 3);

        document.Undo();
        Assert.Equal(2, Assert.Single(document.Project.Cuts).EndTime);
        Assert.Equal(selection, document.Selection);

        document.Undo();
        Assert.Empty(document.Project.Cuts);
        Assert.Null(document.Selection);
        document.Redo();
        Assert.Equal(2, Assert.Single(document.Project.Cuts).EndTime);
    }

    [Fact]
    public void ClosingFlushesLatestSnapshotAfterAnEarlierSaveWasQueued()
    {
        using var fixture = new Fixture();
        var document = fixture.Document;
        document.SaveNow(synchronously: true);
        Assert.False(Directory.Exists(document.ProjectDirectory));
        document.Edit(VideoEditChange.Timing, p => p.TrimStart = 1);
        document.SaveNow();
        document.Undo();
        document.SaveNow(synchronously: true);

        var path = Assert.Single(Directory.GetFiles(document.ProjectDirectory!, "*.project.json"));
        Assert.Equal(0, VideoProject.Decode(File.ReadAllBytes(path))!.TrimStart);
        Assert.False(document.IsDirty);
    }

    private sealed class Fixture : IDisposable
    {
        private readonly DirectoryInfo directory = Directory.CreateTempSubdirectory("winshot-studio-tests-");
        public VideoEditorDocument Document { get; }

        public Fixture()
        {
            string path = Path.Combine(directory.FullName, "Fixture.mp4");
            File.WriteAllBytes(path, [0]);
            var snapshot = VideoSourceSnapshot.Prepare(path, workspaceRoot: directory.FullName);
            Document = new VideoEditorDocument(new PreparedVideoSource(snapshot, new Size(1920, 1080), 10, 1, null, 0));
        }

        public void Dispose()
        {
            Document.Dispose();
            if (Document.ProjectDirectory is { } project && Directory.Exists(project))
            {
                string path = Path.Combine(project, "Fixture.project.json");
                if (File.Exists(path)) File.Delete(path);
                Directory.Delete(project);
            }
            File.Delete(Path.Combine(directory.FullName, "Fixture.mp4"));
            Directory.Delete(directory.FullName);
        }
    }
}
