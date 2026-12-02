using System.Diagnostics;
using System.Runtime.InteropServices;
using Vortice.MediaFoundation;

[assembly: System.Runtime.CompilerServices.InternalsVisibleTo("Winshot.Tests")]

namespace Winshot;

internal static class StudioRenderSelfTest
{
    [SelfTestCheck("studio.render")]
    public static string Render(string outDir)
    {
        const int width = 320, height = 180, fps = 30;
        string fixture = Path.Combine(outDir, "studio-fixture.mp4");
        string export = Path.Combine(outDir, "studio-export.mp4");
        File.Delete(fixture);
        var watch = Stopwatch.StartNew();
        WriteFixture(fixture, width, height, fps);
        long fixtureMs = watch.ElapsedMilliseconds;
        watch.Restart();
        using var snapshot = VideoSourceSnapshot.Prepare(fixture, workspaceRoot: Path.Combine(outDir, "sources"));
        var source = PreparedVideoSource.Load(snapshot).GetAwaiter().GetResult();
        if (source is not { PixelSize: not null, AudioTrackCount: 1 } || Math.Abs(source.Duration - 2.5) > 0.1)
            throw new InvalidDataException($"Unexpected fixture metadata: {source}");
        long decodeMs = watch.ElapsedMilliseconds;

        var look = VideoLook.RecordingDefault;
        look.Frame.Background.GradientID = "mesh-0";
        look.Frame.Border = true;
        look.Frame.Background.Blur = 0.15;
        var project = new VideoProject(source.Duration, look) { TrimEnd = 2.5 };
        project.Cuts.Add(new(1.5, 2));
        project.Zooms.Add(new(0.15, 1.35, 2.1, new Point(0.38, 0.32)));
        project.Texts.Add(new(0.05, 1.45, new Rect(0.08, 0.1, 0.84, 0.22), "Studio", fontSize: 75,
            outlineEnabled: true, fadeIn: 0, fadeOut: 0));
        project.Censors.Add(new(0.1, 1.45, new Rect(0.65, 0.45, 0.2, 0.3), VideoCensorStyle.Pixelate));
        project.Censors.Add(new(0.1, 1.45, new Rect(0.15, 0.5, 0.1, 0.2), VideoCensorStyle.Blur));
        project.Captions.Add(new(0.2, 0.95, "Studio caption"));
        var header = new CursorTelemetry.Header(new Size(width, height), new Size(width, height), fps, true, true);
        using var telemetry = new MemoryStream();
        telemetry.Write(CursorTelemetry.EncodeHeader(header));
        CursorTelemetry.Encode(new CursorTelemetry.Event.Start(20), telemetry);
        CursorTelemetry.Encode(new CursorTelemetry.Event.Move(20.1, 0.45f, 0.4f), telemetry);
        CursorTelemetry.Encode(new CursorTelemetry.Event.ButtonEvent(20.38, CursorTelemetry.Button.Left, true, 0.4f, 0.4f), telemetry);
        CursorTelemetry.Encode(new CursorTelemetry.Event.ButtonEvent(20.48, CursorTelemetry.Button.Left, false, 0.4f, 0.4f), telemetry);
        CursorTelemetry.Encode(new CursorTelemetry.Event.Key(20.5, true, 0, KeystrokeTimeline.ControlMask, "A"), telemetry);
        CursorTelemetry.Encode(new CursorTelemetry.Event.Move(20.81, 0.85f, 0.7f), telemetry);
        telemetry.Position = 0;
        var (decoded, events) = CursorTelemetry.Decode(telemetry);
        var recording = new CursorRecording(decoded, events);

        var planner = new VideoRenderPlanner(source, recording);
        var processed = planner.Processed(project, 0, project.TrimEnd, true);
        var composition = planner.VideoComposition(project, processed, new());
        watch.Restart();
        using (var compositor = new EffectsVideoCompositor(composition))
        {
            double[] times = [0.05, 0.52, 1.0, 1.75];
            for (int i = 0; i < times.Length; i++)
                SelfTest.SavePng(compositor.Render(times[i]), Path.Combine(outDir, $"studio-frame-{i + 1}.png"));
        }
        long renderMs = watch.ElapsedMilliseconds;
        watch.Restart();
        var exporter = new VideoEditorExporter(planner);
        using (var job = exporter.Mp4Job(project, new VideoExportSettings()))
            job.Export(export, overwrite: true).GetAwaiter().GetResult();
        long exportMs = watch.ElapsedMilliseconds;
        var result = StudioMedia.ReadMetadata(export, inspectCadence: false);
        if (Math.Abs(result.Duration - 2) > 0.07 || result.AudioStreams.Length != 1 ||
            result.Size != composition.Scene.Layout.CanvasSize || result.Source.Codec != VideoFormatGuids.H264)
            throw new InvalidDataException($"Unexpected exported MP4: {result}");
        using (var rereader = new StudioFrameReader(export))
            SelfTest.SavePng(rereader.Frame(0.52), Path.Combine(outDir, "studio-export-frame.png"));
        return $"Fixture {fixtureMs} ms, source metadata {decodeMs} ms, four PNGs {renderMs} ms, " +
            $"2-second H.264/AAC export {exportMs} ms ({result.Size.Width}×{result.Size.Height})";
    }

    internal static void WriteFixture(string destination, int width, int height, int fps)
    {
        var plan = new VideoExportEncodingPlan(width, height, fps, 1_500_000, VideoQuality.High, false);
        using var writer = new StudioMp4Writer(destination, plan, 1);
        var pixels = new byte[width * height * 4];
        int audioFrame = 0;
        var audio = new short[MediaExportPump.AudioSampleRate / fps * 2];
        for (int n = 0; n < (int)(fps * 2.5); n++)
        {
            for (int y = 0; y < height; y++)
            for (int x = 0; x < width; x++)
            {
                int i = (y * width + x) * 4;
                pixels[i] = (byte)(y < height / 2 ? 54 : 200);
                pixels[i + 1] = (byte)(x < width / 2 ? 95 : 190);
                pixels[i + 2] = (byte)((x / 16 + y / 16 + n / 4) % 2 == 0 ? 72 : 178);
                pixels[i + 3] = 255;
            }
            long start = StudioMedia.Ticks((double)n / fps);
            writer.WriteVideo(pixels, start, StudioMedia.Ticks((n + 1d) / fps) - start);
            for (int i = 0; i < audio.Length / 2; i++)
            {
                short tone = (short)(Math.Sin((audioFrame + i) * 2 * Math.PI * 440 / MediaExportPump.AudioSampleRate) * 4000);
                audio[i * 2] = audio[i * 2 + 1] = tone;
            }
            writer.WriteAudio(0, MemoryMarshal.AsBytes(audio.AsSpan()), audioFrame, audio.Length / 2);
            audioFrame += audio.Length / 2;
        }
        writer.Complete();
    }
}
