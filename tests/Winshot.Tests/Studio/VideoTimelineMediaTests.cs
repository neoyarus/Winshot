using System.Buffers.Binary;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Vortice.MediaFoundation;

namespace Winshot.Tests.Studio;

public sealed class VideoTimelineMediaTests
{
    [Fact]
    public async Task CutsSpeedAndFreezeRoundTripWithCameraAndTwoAudioTracks()
    {
        using var folder = new TestFolder();
        string path = folder.PathFor("source.mp4");
        string camera = folder.PathFor("camera.mp4");
        WriteMovie(path, 2, frame => 20 + frame * 7);
        WriteMovie(camera, 0, frame => 230 - frame * 7);
        using var source = VideoSourceSnapshot.Prepare(path, workspaceRoot: folder.PathFor("sources"));
        var prepared = await PreparedVideoSource.Load(source);
        Assert.Equal(2, prepared.AudioTrackCount);
        Assert.Equal(0.1, prepared.FrameDuration, 5);
        var project = new VideoProject(prepared.Duration, new VideoLook()) { TrimEnd = 2 };
        project.Cuts.Add(new(0.4, 0.8));
        project.Speeds.Add(new(1, 1.6, 2));
        project.Freezes.Add(new(1.2, 0.6));
        project.Look.Camera.ShrinkOnZoom = false;
        var planner = new VideoRenderPlanner(prepared, cameraURL: camera);
        var processed = planner.Processed(project, 0, project.TrimEnd, true);
        Assert.Equal(1.9, processed.Duration, 8);
        var composition = planner.VideoComposition(project, processed, new());
        using (var compositor = new EffectsVideoCompositor(composition))
        {
            (double Time, int Frame)[] points = [ (0.1, 1), (0.4, 8), (0.65, 11), (0.8, 12), (1.29, 12), (1.35, 13) ];
            foreach (var point in points)
            {
                var image = compositor.Render(point.Time);
                var bubble = VideoSceneRenderer.WebcamRect(project.Look.Camera, null, composition.Scene.Layout, 1, point.Time);
                int screen = Pixel(image, 45, 40);
                int face = Pixel(image, (int)(bubble.X + bubble.Width / 2), (int)(bubble.Y + bubble.Height / 2));
                Assert.InRange(screen, 20 + 7 * point.Frame - 3, 20 + 7 * point.Frame + 3);
                Assert.InRange(face, 230 - 7 * point.Frame - 3, 230 - 7 * point.Frame + 3);
            }
        }

        using (var audio = new StudioTimelineAudio(processed))
        {
            Assert.Equal(2, audio.TrackCount);
            var pcm = new short[480 * 2];
            audio.Read(0, (long)(0.95 * MediaExportPump.AudioSampleRate), pcm, CancellationToken.None);
            Assert.All(pcm, value => Assert.Equal((short)0, value));
            audio.Read(1, (long)(0.62 * MediaExportPump.AudioSampleRate), pcm, CancellationToken.None);
            Assert.Contains(pcm, value => Math.Abs(value) > 500);
        }

        string destination = folder.PathFor("export.mp4");
        using (var job = new VideoEditorExporter(planner).Mp4Job(project, new VideoExportSettings()))
            await job.Export(destination);
        using (var file = File.OpenRead(destination))
        {
            var atoms = StudioMovieOrientation.Boxes(file, 0, file.Length).ToArray();
            Assert.True(atoms.Single(a => a.Kind == 0x6D6F6F76).Start < atoms.Single(a => a.Kind == 0x6D646174).Start);
        }
        var movie = StudioMedia.ReadMetadata(destination);
        Assert.InRange(movie.Duration, 1.88, 1.94);
        Assert.Equal(VideoFormatGuids.H264, movie.Source.Codec);
        Assert.Equal(2, movie.AudioStreams.Length);
        using var reloaded = new StudioFrameReader(destination);
        Assert.InRange(Pixel(reloaded.Frame(1.1), 45, 40), 101, 106);

        var thumbnail = await PreparedVideoSource.Thumbnail(source, 0.4, new Size(80, 80));
        Assert.Equal(80, thumbnail!.PixelWidth);
        Assert.Equal(48, thumbnail.PixelHeight);
        var peaks = await PreparedVideoSource.WaveformPeaks(source, prepared.Duration, 120);
        Assert.Equal(120, peaks.Length);
        Assert.Contains(peaks, peak => peak > 0.1);
    }

    [Fact]
    public async Task RenderedFractionalTrimKeepsCadenceAndTheLastFrame()
    {
        using var folder = new TestFolder();
        string path = folder.PathFor("ntsc.mp4");
        const double cadence = 1001d / 30000;
        WriteMovie(path, 0, i => 20 + i * 7, cadence);
        using var snapshot = VideoSourceSnapshot.Prepare(path, workspaceRoot: folder.PathFor("sources"));
        var source = await PreparedVideoSource.Load(snapshot);
        Assert.Equal(cadence, source.FrameDuration, 8);
        var project = new VideoProject(source.Duration, new VideoLook())
        {
            TrimStart = 0.11, TrimEnd = 0.553
        };
        project.Cuts.Add(new(0.27, 0.312));
        var planner = new VideoRenderPlanner(source);
        var clip = planner.Processed(project, project.TrimStart, project.TrimEnd, false);
        Assert.Equal(0.401, clip.Duration, 8);
        var instruction = planner.VideoComposition(project, clip, new());
        using var gifFrames = new VideoProcessedFrameSource(instruction);
        var frames = gifFrames.ReadRecordingFrames(CancellationToken.None).ToArray();
        Assert.Equal(13, frames.Length);
        Assert.InRange(frames[^1].PresentationTime + frames[^1].Duration, StudioMedia.Ticks(0.401) - 1, StudioMedia.Ticks(0.401) + 1);
        string output = folder.PathFor("export.mp4");
        using var job = new VideoEditorExporter(planner).Mp4Job(project, new VideoExportSettings());
        await job.Export(output);
        var metadata = StudioMedia.ReadMetadata(output);
        Assert.Equal(cadence, metadata.Source.EffectiveFrameDuration, 7);
        Assert.InRange(metadata.Duration, 0.398, 0.405);
        using var reader = new StudioFrameReader(output);
        Assert.InRange(Pixel(reader.Frame(0.399), 45, 40), 123, 139);
    }

    [Fact]
    public async Task GifExportUsesTheProcessedTimelineAndOutputScale()
    {
        using var folder = new TestFolder();
        string input = folder.PathFor("source.mp4");
        WriteMovie(input, 0, n => 20 + n * 7);
        using var snapshot = VideoSourceSnapshot.Prepare(input, workspaceRoot: folder.PathFor("sources"));
        var source = await PreparedVideoSource.Load(snapshot);
        var project = new VideoProject(source.Duration, new VideoLook());
        project.Cuts.Add(new(0, 0.8));

        var exporter = new VideoEditorExporter(new VideoRenderPlanner(source));
        var settings = new VideoExportSettings { Format = VideoExportFormat.Gif, GifFPS = 10, Scale = 0.5 };
        string output = folder.PathFor("export.gif");
        using (var job = exporter.GifJob(project, settings)) await job.Export(output);

        using var file = File.OpenRead(output);
        var gif = new GifBitmapDecoder(file, BitmapCreateOptions.PreservePixelFormat, BitmapCacheOption.OnLoad);
        Assert.Equal(12, gif.Frames.Count);
        var first = new FormatConvertedBitmap(gif.Frames[0], PixelFormats.Bgr32, null, 0);
        Assert.Equal(80, first.PixelWidth);
        Assert.Equal(48, first.PixelHeight);
        Assert.InRange(Pixel(first, 40, 24), 73, 79);
    }

    [Fact]
    public async Task ExportRetainsThePreparedSourceAndFailsSafelyBeforePublication()
    {
        using var folder = new TestFolder();
        string source = folder.PathFor("take.mp4");
        WriteMovie(source, 0, n => 20 + n * 7);
        using var snapshot = VideoSourceSnapshot.Prepare(source, workspaceRoot: folder.PathFor("sources"));
        var prepared = await PreparedVideoSource.Load(snapshot);
        var project = new VideoProject(prepared.Duration, new VideoLook());
        project.Cuts.Add(new(0.2, 0.4));
        var exporter = new VideoEditorExporter(new VideoRenderPlanner(prepared));
        using var success = exporter.Mp4Job(project, new VideoExportSettings());
        using var cancelled = exporter.Mp4Job(project, new VideoExportSettings());
        using var existing = exporter.Mp4Job(project, new VideoExportSettings());
        using var malformed = exporter.Mp4Job(project, new VideoExportSettings());
        snapshot.Dispose();
        string destination = folder.PathFor("original.mp4");
        File.WriteAllText(destination, "old contents");
        using var token = new CancellationTokenSource();
        token.Cancel();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => cancelled.Export(destination, cancellationToken: token.Token));
        await Assert.ThrowsAsync<IOException>(() => existing.Export(destination));
        Assert.Equal("old contents", File.ReadAllText(destination));
        await success.Export(destination, overwrite: true);
        Assert.NotEqual("old contents", File.ReadAllText(destination));
        Assert.Throws<InvalidOperationException>(() => { _ = success.Export(folder.PathFor("two.mp4")); });
        project.Cuts.Add(new(0, project.SourceDuration));
        Assert.Throws<InvalidOperationException>(() => exporter.Mp4Job(project, new VideoExportSettings()));
        Assert.True(File.Exists(snapshot.MediaURL)); // The other prepared job still holds a lease.
        malformed.Dispose();
        Assert.False(File.Exists(snapshot.MediaURL));
    }

    [Fact]
    public void DisplayMatrixRotatesAndMirrorsDecodedFrameBeforeComposition()
    {
        using var folder = new TestFolder();
        var path = folder.PathFor("rotated.mp4");
        StudioRenderSelfTest.WriteFixture(path, 192, 108, 10);
        using (var file = File.Open(path, FileMode.Open, FileAccess.ReadWrite, FileShare.None))
        {
            var movie = StudioMovieOrientation.Boxes(file, 0, file.Length).Single(b => b.Kind == 0x6D6F6F76);
            var track = StudioMovieOrientation.Boxes(file, movie.Payload, movie.End).First(b => b.Kind == 0x7472616B);
            var header = StudioMovieOrientation.Boxes(file, track.Payload, track.End).Single(b => b.Kind == 0x746B6864);
            Assert.NotNull(StudioMovieOrientation.ReadMatrix(file, header, out long matrixOffset));
            Span<byte> matrix = stackalloc byte[36];
            matrix.Clear();
            BinaryPrimitives.WriteInt32BigEndian(matrix[4..], 1 << 16);
            BinaryPrimitives.WriteInt32BigEndian(matrix[12..], 1 << 16);
            BinaryPrimitives.WriteInt32BigEndian(matrix[32..], 1 << 30);
            file.Position = matrixOffset;
            file.Write(matrix);
        }
        Assert.Equal(new Matrix(0, 1, 1, 0, 0, 0), StudioMovieOrientation.Read(path));
        var info = StudioMedia.ReadMetadata(path, inspectCadence: false);
        Assert.Equal(new Size(108, 192), info.Size);
        using var reader = new StudioFrameReader(path);
        var image = reader.Frame(0.15);
        Assert.Equal(108, image.PixelWidth);
        Assert.Equal(192, image.PixelHeight);
        Assert.True(Pixel(image, 15, 20) + 60 < Pixel(image, 95, 20));
    }

    private static byte Pixel(BitmapSource image, int x, int y)
    {
        var pixel = new byte[4];
        image.CopyPixels(new Int32Rect(x, y, 1, 1), pixel, 4, 0);
        return pixel[0];
    }

    internal static void WriteMovie(string path, int audioTracks, Func<int, int> luminance, double cadence = 0.1)
    {
        var plan = new VideoExportEncodingPlan(160, 96, (int)Math.Round(1 / cadence), 1_000_000, VideoQuality.High, false);
        using var writer = new StudioMp4Writer(path, plan, audioTracks, cadence);
        var pixels = new byte[plan.Width * plan.Height * 4];
        const int rate = MediaExportPump.AudioSampleRate;
        for (int frame = 0; frame < 20; frame++)
        {
            byte light = checked((byte)luminance(frame));
            for (int i = 0; i < pixels.Length; i += 4)
            {
                pixels[i] = pixels[i + 1] = pixels[i + 2] = light;
                pixels[i + 3] = 255;
            }
            long start = StudioMedia.Ticks(frame * cadence), end = StudioMedia.Ticks((frame + 1) * cadence);
            writer.WriteVideo(pixels, start, end - start);
            for (int track = 0; track < audioTracks; track++)
            {
                long audioStart = (long)Math.Round(frame * cadence * rate);
                int count = (int)((long)Math.Round((frame + 1) * cadence * rate) - audioStart);
                var pcm = new short[count * 2];
                for (int i = 0; i < count; i++)
                {
                    short value = (short)(Math.Sin((audioStart + i) * 2 * Math.PI * (220 + track * 110) / rate) * 6000);
                    pcm[i * 2] = pcm[i * 2 + 1] = value;
                }
                writer.WriteAudio(track, MemoryMarshal.AsBytes(pcm.AsSpan()), audioStart, count);
            }
        }
        writer.Complete();
    }

    internal sealed class TestFolder : IDisposable
    {
        private readonly string root = Path.Combine(Path.GetTempPath(), "winshot-studio-tests", Guid.NewGuid().ToString("N"));

        public TestFolder() => Directory.CreateDirectory(root);
        public string PathFor(string name) => Path.Combine(root, name);
        public void Dispose() => Directory.Delete(root, recursive: true);
    }
}
