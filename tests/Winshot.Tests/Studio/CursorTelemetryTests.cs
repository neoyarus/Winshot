using System.Text;
using System.Windows;

namespace Winshot.Tests.Studio;

public class CursorTelemetryTests
{
    private static readonly CursorTelemetry.Header Header = new(new Size(100, 50), new Size(200, 100), 30,
        new DateTimeOffset(2025, 2, 1, 10, 0, 0, TimeSpan.Zero), true, true);

    private static byte[] Encode(params CursorTelemetry.Event[] events)
    {
        using var stream = new MemoryStream();
        stream.Write(CursorTelemetry.EncodeHeader(Header));
        foreach (var item in events) CursorTelemetry.Encode(item, stream);
        return stream.ToArray();
    }

    [Fact]
    public void RecorderWritesAnMstlSidecarStudioCanLoadAndToleratesAHeaderCutShort()
    {
        using var folder = new VideoTimelineMediaTests.TestFolder();
        string path = folder.PathFor(CursorTelemetry.Filename);
        var recorder = new CursorTelemetryRecorder(path, new Rect(0, 0, 200, 100), Header);
        try
        {
            // Mark the first frame without starting pointer polling or installing input hooks.
            recorder.MarkStart(CursorTelemetryRecorder.HostNow());
            recorder.RecordKey(true, 0x53, KeystrokeTimeline.ControlMask, "s");
            Assert.False(File.Exists(path));
        }
        finally { recorder.Stop(); }

        var recording = Assert.IsType<CursorRecording>(CursorRecording.Load(path));
        Assert.False(File.Exists(path + ".partial"));
        Assert.Equal(Header, recording.Header);
        Assert.True(recording.HasStartAnchor);
        Assert.Equal("Ctrl S", Assert.Single(KeystrokeTimeline.Labels(recording.Keys, shortcutsOnly: true)).Text);

        File.WriteAllBytes(path, File.ReadAllBytes(path)[..7]);
        Assert.Null(CursorRecording.Load(path));
    }

    [Fact]
    public void FailedTakeNeverPublishesItsReadableTelemetryPrefix()
    {
        using var folder = new VideoTimelineMediaTests.TestFolder();
        var path = folder.PathFor(CursorTelemetry.Filename);
        var recorder = new CursorTelemetryRecorder(path, new Rect(0, 0, 200, 100), Header);
        int failures = 0;
        recorder.OnFailure = () => failures++;
        recorder.MarkStart(CursorTelemetryRecorder.HostNow());

        // Hold the partial file open without delete sharing so the failure cannot remove it.
        using var prefix = new FileStream(path + ".partial", FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
        recorder.Fail(new IOException("Telemetry write failed."));
        recorder.Stop();

        var (header, events) = CursorTelemetry.Decode(prefix);
        Assert.True(header.CursorHiddenInVideo);
        Assert.Contains(events, sample => sample is CursorTelemetry.Event.Move);
        Assert.Equal(1, failures);
        Assert.Null(CursorRecording.Load(path));
    }

    [Fact]
    public void AllRecordTypesUseLittleEndianAndTruncationKeepsTheCompletePrefix()
    {
        CursorTelemetry.Event[] events =
        [
            new CursorTelemetry.Event.Start(42),
            new CursorTelemetry.Event.Move(42.25, 0.3f, 0.7f),
            new CursorTelemetry.Event.ButtonEvent(42.4, CursorTelemetry.Button.Right, true, 0.4f, 0.6f),
            new CursorTelemetry.Event.ShapeDefinition(new CursorTelemetry.Shape(7, new Point(2, 3), new Size(8, 9), [1, 2, 3])),
            new CursorTelemetry.Event.ShapeEvent(42.6, 7),
            new CursorTelemetry.Event.Key(42.8, true, 3, 8, "👋"),
            new CursorTelemetry.Event.Pause(43),
            new CursorTelemetry.Event.Resume(53, 10)
        ];
        byte[] bytes = Encode(events);
        Assert.Equal("MSTL", Encoding.ASCII.GetString(bytes, 0, 4));
        Assert.Equal(1u, System.Buffers.Binary.BinaryPrimitives.ReadUInt32LittleEndian(bytes.AsSpan(4)));
        var (header, decoded) = CursorTelemetry.Decode(bytes);
        Assert.Equal(Header, header);
        Assert.Equal(events.Length, decoded.Count);
        Assert.Equal(events[1], decoded[1]);
        Assert.Equal((uint)7, Assert.IsType<CursorTelemetry.Event.ShapeDefinition>(decoded[3]).Value.Id);
        Assert.Equal(new byte[] { 1, 2, 3 }, Assert.IsType<CursorTelemetry.Event.ShapeDefinition>(decoded[3]).Value.Png);
        Assert.Equal(events[7], decoded[7]);
        int[] recordEnds = Enumerable.Range(0, events.Length + 1).Select(i => Encode(events[..i]).Length).ToArray();
        for (int length = recordEnds[0]; length <= bytes.Length; length++)
        {
            int retained = recordEnds.Count(end => end <= length) - 1;
            Assert.Equal(retained, CursorTelemetry.Decode(bytes[..length]).Events.Count);
        }
        Assert.Throws<InvalidDataException>(() => CursorTelemetry.Decode(bytes[..7]));
        var invalidVersion = (byte[])bytes.Clone();
        invalidVersion[4] = 11;
        Assert.Throws<InvalidDataException>(() => CursorTelemetry.Decode(invalidVersion));
        var unknown = (byte[])bytes.Clone();
        unknown[recordEnds[2]] = 255;
        Assert.Equal(2, CursorTelemetry.Decode(unknown).Events.Count);
    }

    [Fact]
    public void HeaderUsesSwiftArrayGeometryAndReferenceDateAndKeysPreserveGraphemes()
    {
        string text = new string('a', 60) + "👩‍💻";
        var bytes = Encode(new CursorTelemetry.Event.Key(2, true, 1, 0, text));
        uint size = System.Buffers.Binary.BinaryPrimitives.ReadUInt32LittleEndian(bytes.AsSpan(8));
        using var header = System.Text.Json.JsonDocument.Parse(bytes.AsMemory(12, (int)size));
        Assert.Equal(100, header.RootElement.GetProperty("sourcePointSize")[0].GetInt32());
        Assert.Equal((Header.CreatedAt - new DateTimeOffset(2001, 1, 1, 0, 0, 0, TimeSpan.Zero)).TotalSeconds,
            header.RootElement.GetProperty("createdAt").GetDouble());
        Assert.Equal(new string('a', 60), Assert.IsType<CursorTelemetry.Event.Key>(Assert.Single(CursorTelemetry.Decode(bytes).Events)).Characters);
    }

    [Fact]
    public void AnchorsAndPausesProduceMediaClockAndClicksKeepReleaseTime()
    {
        var recording = new CursorRecording(Header,
        [
            new CursorTelemetry.Event.Move(90, 0.1f, 0.2f),
            new CursorTelemetry.Event.Start(100),
            new CursorTelemetry.Event.Move(100, 0.25f, 0.6f),
            new CursorTelemetry.Event.ShapeEvent(100, 1),
            new CursorTelemetry.Event.ButtonEvent(100.5, CursorTelemetry.Button.Left, true, 0.5f, 0.5f),
            new CursorTelemetry.Event.Pause(101),
            new CursorTelemetry.Event.Move(102, 0, 0),
            new CursorTelemetry.Event.Resume(105, 4),
            new CursorTelemetry.Event.ButtonEvent(105.25, CursorTelemetry.Button.Left, false, 0.75f, 0.75f),
            new CursorTelemetry.Event.Key(105.5, true, 1, 0, "c"),
            new CursorTelemetry.Event.ShapeEvent(105.5, 2)
        ]);
        Assert.True(recording.HasStartAnchor);
        Assert.Equal(new double[] { 0, 0.5, 1.25 }, recording.Times);
        Assert.Equal(1.25, Assert.Single(recording.Clicks).UpTime);
        Assert.Equal(1.5, Assert.Single(recording.Keys).Time);
        Assert.Equal(2, recording.PixelsPerPoint);
        Assert.Equal(0.375, recording.RawPosition(0.25)!.Value.X, 6);
        Assert.Equal((uint)1, recording.ShapeID(1.4));
        Assert.Equal((uint)2, recording.ShapeID(1.5));
        var unanchored = new CursorRecording(Header, [new CursorTelemetry.Event.Move(300, 0, 0), new CursorTelemetry.Event.Move(301, 1, 1)]);
        Assert.False(unanchored.HasStartAnchor);
        Assert.Equal(new double[] { 0, 1 }, unanchored.Times);
    }

    [Fact]
    public void SmoothingAndIdleTypingSwayArePureFunctionsOfTime()
    {
        var recording = new CursorRecording(Header, [
            new CursorTelemetry.Event.Start(0),
            new CursorTelemetry.Event.Move(0, 0.2f, 0.3f),
            new CursorTelemetry.Event.Move(0.1, 0.8f, 0.3f),
            new CursorTelemetry.Event.Move(2, 0.8f, 0.3f),
            new CursorTelemetry.Event.Move(3, 0.9f, 0.3f)
        ]);
        var raw = CursorMotion.BuildTrack(recording, 0);
        var track = CursorMotion.BuildTrack(recording, 0.5);
        Assert.Equal(recording.RawPosition(0.06), raw.Position(0.06));
        Assert.True(track.Position(0.1)!.Value.X < raw.Position(0.1)!.Value.X);
        Assert.InRange(track.Position(5)!.Value.X, 0.899, 0.901);
        var before = track.Position(0.08);
        _ = track.Position(10);
        Assert.Equal(before, track.Position(0.08));
        Assert.Equal(0, track.IdleOpacity(1.9, 0.5));
        Assert.Equal(1, track.IdleOpacity(2.6, 0.5));
        Assert.Equal(0, CursorMotion.TypingOpacity(1, [0.5], track));
        Assert.Equal(1, CursorMotion.TypingOpacity(2.9, [0.5], track));
        Assert.True(CursorSway.Angle(0.1, track, 1, 1) < 0);
        Assert.Equal(0, CursorSway.Angle(5, track, 1, 1), 7);
        using var stopped = new CancellationTokenSource();
        stopped.Cancel();
        Assert.Throws<OperationCanceledException>(() => CursorMotion.BuildTrack(recording, 0.5, stopped.Token));
    }

    [Fact]
    public void ClickAndKeyTimelinesKeepPulseAndTypingContinuity()
    {
        var click = new CursorRecording.Click(1, 1.2, CursorTelemetry.Button.Left, new Point(0.2, 0.3));
        Assert.Equal(0.5, CursorClickEffect.ActiveClick(1.25, [click])!.Value.Progress, 8);
        Assert.Null(CursorClickEffect.ActiveClick(1.5, [click]));
        Assert.Equal(0.82, CursorClickEffect.PressScale(1.1, [click]), 8);
        CursorRecording.Key[] keys = [new(0, 1, 0, "h"), new(0.1, 2, 0, "i"),
            new(0.3, 3, KeystrokeTimeline.ControlMask, "s"), new(2, 4, 0, "↩")];
        var labels = KeystrokeTimeline.Labels(keys, false);
        Assert.Equal(new[] { "h", "hi", "Ctrl S", "↩" }, labels.Select(x => x.Text));
        Assert.Equal(1, KeystrokeTimeline.Active(0.1, labels)!.Value.Opacity);
        Assert.Equal("Ctrl S", Assert.Single(KeystrokeTimeline.Labels(keys, true)).Text);
        Assert.Null(KeystrokeTimeline.Active(50, labels));
    }

    [Fact]
    public void CaptionsSplitByGapPunctuationAndWordLimitAndMapToSubRip()
    {
        var captions = CaptionTimeline.Segments([
            new("one", 1, 1.1), new("two", 1.12, 1.2), new("three.", 1.25, 1.32),
            new("four", 2.7, 2.85), new("five", 2.9, 3)
        ], 2);
        Assert.Equal(new[] { "one two", "three.", "four five" }, captions.Select(x => x.Text));
        Assert.Equal(1.25, captions[0].EndTime);
        Assert.Contains("00:00:00,500 --> 00:00:00,625", CaptionTimeline.Srt(captions, t => t / 2));
        Assert.Equal("four five", CaptionTimeline.Active(2.85, captions)!.Value.Caption.Text);
    }
}
