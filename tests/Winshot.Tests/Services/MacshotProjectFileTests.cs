using System.IO.Compression;
using System.Text.Json.Nodes;

namespace Winshot.Tests;

public sealed class MacshotProjectFileTests
{
    [Fact]
    public async Task ProjectRoundTripsExactRawPixelsAndSeparateFlattenedImage()
    {
        using var dir = new ServicesTestDirectory();
        var raw = ServicesTestImage.Solid(Colors.PaleVioletRed, 72, 48, 192);
        var flattened = ServicesTestImage.Solid(Colors.SlateGray, 100, 76, 192);
        var snapshot = new MacshotProjectFile.Snapshot(raw, flattened, [], null);
        string path = dir.At("save.WINSHOT");
        var finished = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
        MacshotProjectFile.Write(snapshot, path, (saved, error) =>
        {
            if (error is not null) finished.SetException(error);
            else finished.SetResult(saved!);
        });
        Assert.Equal(path, await finished.Task);
        await MediaExportCoordinator.Shared.WaitUntilIdle();
        Assert.True(MacshotProjectFile.IsProjectURL(path));
        var decoded = await MacshotProjectFile.DecodeAsync(path);
        var project = Assert.IsType<MacshotProjectFile.Contents.Editable>(MacshotProjectFile.ContentsOf(decoded));
        Assert.Equal(new Size(36, 24), decoded.ImagePointSize);
        Assert.Equal(new Size(50, 38), decoded.FlattenedPointSize);
        Assert.Equal(Colors.PaleVioletRed, BitmapUtil.PixelAt(project.RawImage, 0, 0));
        Assert.Equal(Colors.SlateGray, BitmapUtil.PixelAt(decoded.Flattened!, 0, 0));
        Assert.Empty(project.Annotations);
        Assert.Null(project.EditState);
    }

    [Theory]
    [InlineData("annotations.json")]
    [InlineData("edit.json")]
    public void PresentCorruptSidecarFallsBackToFlattenedCopy(string entry)
    {
        var raw = ServicesTestImage.Solid(Colors.Red);
        var flattened = ServicesTestImage.Solid(Colors.Black, 52, 44);
        byte[] data = Alter(new MacshotProjectFile.Snapshot(raw, flattened, [], null).Encoded(), archive => Replace(archive, entry, "{broken"));
        var result = Assert.IsType<MacshotProjectFile.Contents.Flattened>(
            MacshotProjectFile.ContentsOf(MacshotProjectFile.Decode(data)));
        Assert.Equal(52, result.Image.PixelWidth);
        Assert.Equal(Colors.Black, BitmapUtil.PixelAt(result.Image, 0, 0));
    }

    [Fact]
    public void ACorruptSidecarWithoutFlattenedCopyCannotExposeRawPixels()
    {
        var raw = ServicesTestImage.Solid(Colors.MediumPurple);
        byte[] data = Alter(new MacshotProjectFile.Snapshot(raw, null, [], null).Encoded(),
            archive => Replace(archive, "annotations.json", "{broken"));
        var error = Assert.Throws<MacshotProjectFile.ProjectError>(() => MacshotProjectFile.ContentsOf(MacshotProjectFile.Decode(data)));
        Assert.Equal(MacshotProjectFile.ErrorKind.NotAProject, error.Kind);
    }

    [Fact]
    public void UnknownManifestFieldsAndNewerVersionsOpenAndImpossiblePointsFallBackToPixels()
    {
        var raw = ServicesTestImage.Solid(Colors.DarkBlue, 110, 70, 192);
        byte[] data = Alter(new MacshotProjectFile.Snapshot(raw, null, [], null).Encoded(), archive =>
        {
            Replace(archive, "manifest.json", new JsonObject
            {
                ["format"] = MacshotProjectFile.FormatIdentifier,
                ["version"] = 90210,
                ["extra"] = true,
                ["imagePointWidth"] = 0.125,
                ["imagePointHeight"] = 999999
            }.ToJsonString());
        });
        var project = MacshotProjectFile.Decode(data);
        Assert.Equal(new Size(110, 70), project.ImagePointSize);
    }

    [Fact]
    public void RejectsOtherContainersAndInvalidImages()
    {
        Assert.Equal(MacshotProjectFile.ErrorKind.NotAProject,
            Assert.Throws<MacshotProjectFile.ProjectError>(() => MacshotProjectFile.Decode(new byte[] { 1, 2, 3 })).Kind);
        var raw = ServicesTestImage.Solid(Colors.LightBlue);
        byte[] data = Alter(new MacshotProjectFile.Snapshot(raw, null, [], null).Encoded(),
            archive => Replace(archive, "image.png", "not a png"));
        Assert.Equal(MacshotProjectFile.ErrorKind.InvalidImage,
            Assert.Throws<MacshotProjectFile.ProjectError>(() => MacshotProjectFile.Decode(data)).Kind);
    }

    private static byte[] Alter(byte[] data, Action<ZipArchive> update)
    {
        using var buffer = new MemoryStream();
        buffer.Write(data);
        buffer.Position = 0;
        using (var archive = new ZipArchive(buffer, ZipArchiveMode.Update, leaveOpen: true)) update(archive);
        return buffer.ToArray();
    }

    private static void Replace(ZipArchive archive, string name, string data)
    {
        archive.GetEntry(name)?.Delete();
        using var writer = new StreamWriter(archive.CreateEntry(name).Open());
        writer.Write(data);
    }
}
