using System.Windows;
using Winshot;

namespace Winshot.Tests;

public sealed class RecordingLogicTests
{
    [Fact]
    public void StopDuringPreparationCannotBeOverriddenByLateStartup()
    {
        var lifecycle = new RecordingLifecycle();
        Guid first = lifecycle.Begin()!.Value;
        Assert.Equal(first, lifecycle.RequestStop());
        Assert.False(lifecycle.DidStart(first));
        Assert.Null(lifecycle.RequestStop());
        Assert.True(lifecycle.Finish(first));

        Guid second = lifecycle.Begin()!.Value;
        Assert.NotEqual(first, second);
        Assert.False(lifecycle.IsCurrent(first));
        Assert.False(lifecycle.Finish(first));
        Assert.False(lifecycle.Pause());
        Assert.True(lifecycle.DidStart(second));
        Assert.True(lifecycle.Pause());
        Assert.False(lifecycle.Pause());
        Assert.True(lifecycle.Resume());
        Assert.False(lifecycle.Resume());
        Assert.Equal(second, lifecycle.RequestStop());
        Assert.False(lifecycle.Pause());
        Assert.True(lifecycle.Finish(second));
        Assert.False(lifecycle.Finish(second));
    }

    [Fact]
    public void ElapsedTimeDoesNotDependOnTimerDelivery()
    {
        var clock = new RecordingClock();
        clock.Start(100);
        Assert.Equal(49.5, clock.Elapsed(149.5));
        clock.Pause(150);
        clock.Pause(160);
        Assert.Equal(50, clock.Elapsed(180));
        Assert.Equal(30, clock.Resume(180));
        Assert.Equal(0, clock.Resume(200));
        Assert.Equal(28800, clock.Elapsed(28930));
        clock.Start(29000);
        Assert.Equal(.5, clock.Elapsed(29000.5));
        Assert.Equal(0, clock.Elapsed(double.NaN));
    }

    [Theory]
    [InlineData(-1920, 0, -1720, 60, 200, 60)]
    [InlineData(0, -1080, 17, -1032, 17, 48)]
    [InlineData(1920, 0, 1920, 0, 0, 0)]
    [InlineData(0, 0, 50, 800, 50, 800)]
    public void CropUsesTopLeftPhysicalMonitorCoordinates(double displayX, double displayY, double x,
        double y, double expectedX, double expectedY)
    {
        var crop = RecordingEngine.CropRect(new Rect(x, y, 640, 240), new Rect(displayX, displayY, 1920, 1080));
        Assert.Equal(new Rect(expectedX, expectedY, 640, 240), crop);
    }

    [Fact]
    public void ConfigurationFreezesAudioChoicesAndRoundsOnlyEncoderDimensions()
    {
        nint[] exclusion = [17, 28];
        var configuration = new RecordingConfiguration(123, new Rect(-950, 55, 239.6, 201.5),
            new Rect(-1000, 0, 1000, 800), 1.5, 120, true, false, "mic", exclusion, "Take");
        exclusion[0] = 90;
        Assert.Equal(new Rect(75, 82.5, 239.6 * 1.5, 201.5 * 1.5), configuration.SourceRect);
        Assert.Equal(358, configuration.PixelWidth);
        Assert.Equal(302, configuration.PixelHeight);
        Assert.Equal(120, configuration.FrameRate);
        Assert.True(configuration.Microphone);
        Assert.False(configuration.SystemAudio);
        Assert.Equal("mic", configuration.MicrophoneDeviceID);
        Assert.Equal(new nint[] { 17, 28 }, configuration.ExcludedWindows);
    }

    [Theory]
    [InlineData(0, 120)]
    [InlineData(1, 0)]
    [InlineData(1, 121)]
    [InlineData(double.NaN, 30)]
    [InlineData(double.PositiveInfinity, 30)]
    public void InvalidConfigurationFailsBeforeEncoding(double scale, int fps) =>
        Assert.Throws<ArgumentException>(() => new RecordingConfiguration(1, new Rect(20, 30, 200, 200),
            new Rect(0, 0, 1920, 1080), scale, fps, false, false, null, [], "Take"));

    [Fact]
    public void ConfigurationRejectsOutOfDisplayAndSubPixelRegions()
    {
        Rect bounds = new(0, 0, 1920, 1080);
        Assert.Throws<ArgumentException>(() => new RecordingConfiguration(1, new Rect(1910, 0, 100, 30), bounds,
            1, 30, false, false, null, [], "Take"));
        Assert.Throws<ArgumentException>(() => new RecordingConfiguration(1, new Rect(0, 0, 1, 30), bounds,
            1, 30, false, false, null, [], "Take"));
    }

    [Theory]
    [InlineData("", "default")]
    [InlineData("CADefaultDeviceAggregate-was-mac", "default")]
    [InlineData("connected", "connected")]
    [InlineData("disconnected", null)]
    public void MicrophoneSelectionOnlyFallsBackForDefaultAliases(string id, string? expected)
    {
        Assert.Equal(expected, MicrophoneDeviceSelection.Resolve(id, key => key == "connected" ? key : null, () => "default"));
    }

    [Fact]
    public void RecordingSampleValidationOwnsAudioAndPreservesExactTrim()
    {
        var data = new byte[24];
        for (int i = 0; i < data.Length; i++) data[i] = (byte)i;
        var source = new RecordingAudioSample(data, 20000, 1000, 2);
        var copy = RecordingSampleValidation.OwnedCopy(source);
        source.Data[0] = 100;
        Assert.Equal(0, copy.Data[0]);
        var trimmed = RecordingSampleValidation.Audio(source, 40000, 70000)!;
        Assert.Equal(40000, trimmed.PresentationTime);
        Assert.Equal(3, trimmed.FrameCount);
        Assert.Equal(30000, trimmed.Duration);
        Assert.Equal(data[8..20], trimmed.Data);
        Assert.Null(RecordingSampleValidation.Audio(source, source.End));
        Assert.False(RecordingSampleValidation.IsValidAudio(source with { SampleRate = 0 }));
        Assert.False(RecordingSampleValidation.IsValidAudio(source with { Data = new byte[3] }));
        Assert.True(RecordingSampleValidation.IsCompleteFrame(4, 2, 20, 36));
        Assert.False(RecordingSampleValidation.IsCompleteFrame(4, 2, 20, 35));
    }

    [Fact]
    public void QueueAndSilenceAreBoundedByAudioDuration()
    {
        var queue = new RecordingAudioQueue();
        var audio = new RecordingAudioSample(new byte[4800 * 4], 0);
        Assert.True(queue.Append(audio));
        Assert.True(queue.Append(audio));
        Assert.Equal(.2, queue.BufferedSeconds, 8);
        Assert.Same(audio, queue.RemoveFirst());
        Assert.Equal(.1, queue.BufferedSeconds, 8);
        Assert.Null(RecordingAudioSilence.Target(0, 5_000_000, true, true));
        Assert.Null(RecordingAudioSilence.Target(0, 5_000_000, false, false));
        Assert.Null(RecordingAudioSilence.Target(0, 2_000_000, false, true));
        Assert.Equal(4_000_000, RecordingAudioSilence.Target(0, 5_000_000, false, true));
        var silence = RecordingAudioSilence.Buffer(100, TimeSpan.FromHours(8).Ticks)!;
        Assert.Equal(4800, silence.FrameCount);
        Assert.All(silence.Data, sample => Assert.Equal(0, sample));
        Assert.Equal(96, RecordingAudioSilence.Buffer(0, 20_000)!.FrameCount);
    }

    [Fact]
    public void RetimingShiftsBothClockValuesWithoutChangingSampleDuration()
    {
        long offset = TimeSpan.FromHours(8).Ticks;
        var first = new RecordingSampleTiming(offset + 10, 208, offset + 3);
        Assert.Equal(new RecordingSampleTiming(10, 208, 3), SampleBufferTiming.Shifted(first, -offset));
        Assert.Equal(new RecordingSampleTiming(offset + 20, 208, offset + 13), SampleBufferTiming.Retimed(first, offset + 20));
        Assert.Null(SampleBufferTiming.Shifted(new(10, 20), 10).DecodeTime);
        Assert.Throws<OverflowException>(() => SampleBufferTiming.Ticks(double.NaN));
    }

    [Fact]
    public void ReducedAndNearlyStaticCadenceRejectShortTails()
    {
        var ntsc = new RecordingFrameDuration(1001, 30000);
        var measured = new RecordingFrameDuration(333667, 10_000_000);
        Assert.Equal(ntsc, VideoFrameCadence.RepresentativeDuration(
            [new(1, 945), measured, measured, measured, new(1, 2), new(1, 2)], default, 10));
        Assert.Equal(ntsc, VideoFrameCadence.Duration(default, 30000d / 1001));
        Assert.Equal(new RecordingFrameDuration(1, 30), VideoFrameCadence.Duration(default, double.NaN));
        Assert.Equal(ntsc, VideoFrameCadence.DeclaredDuration(["other", "macshot; frame-duration=0/30", VideoFrameCadence.Metadata(ntsc)!]));
        Assert.Null(VideoFrameCadence.DeclaredDuration(["macshot; frame-duration=1/1001", "macshot; frame-duration=2/1"]));
        int scale = VideoFrameCadence.MediaTimeScale(ntsc, 28800);
        Assert.Equal(0, scale % 30000);
        Assert.True(28800L * scale <= int.MaxValue);
    }

    [Fact]
    public void NativeEncodingOptionsPreserveCaptureLimits()
    {
        Assert.Equal((302, 100), VideoEncodingSettings.EvenDimensions(301.6, 101.1));
        Assert.Equal((2, 2), VideoEncodingSettings.EvenDimensions(0, 1.3));
        Assert.Equal(10_000_000, VideoEncodingSettings.Bitrate(0, 0, 0, VideoCodec.H264, VideoQuality.High));
        Assert.Equal(80_000_000, VideoEncodingSettings.Bitrate(7680, 4320, 120, VideoCodec.H264, VideoQuality.High));
        Assert.True(VideoEncodingSettings.Bitrate(2560, 1440, 60, VideoCodec.H264, VideoQuality.Medium) >
            VideoEncodingSettings.Bitrate(1920, 1080, 30, VideoCodec.H264, VideoQuality.Medium));
        Assert.Equal(VideoCodec.H264, VideoEncodingSettings.PreferredCodec(VideoContainer.Mp4));
        Assert.Equal(30, SafeNumerics.FrameRate(float.NaN));
        Assert.Equal(int.MaxValue, SafeNumerics.Int(double.MaxValue));
        Assert.Equal(-2, SafeNumerics.Int(-1.5));
    }

    [Fact]
    public void WebcamPlacementClampsSnapsAndKeepsTheOppositeResizeCorner()
    {
        var area = new Rect(10, 20, 640, 480);
        var bottomRight = WebcamPlacement.CornerFrame(WebcamPosition.BottomRight, 120, area);
        Assert.Equal(new Rect(518, 368, 120, 120), bottomRight);
        Assert.Equal(WebcamPosition.BottomRight, WebcamPlacement.SnapCorner(new Rect(508, 358, 120, 120), area));
        var center = WebcamPlacement.NormalizedCenter(bottomRight, area)!.Value;
        Assert.Equal(new Point(578, 428), WebcamPlacement.Center(center, area));
        var gesture = new WebcamPlacement.ResizeGesture(bottomRight, new Point(544, 394), area);
        var frame = gesture.Frame(new Point(504, 354), area);
        Assert.Equal(bottomRight.BottomRight, frame.BottomRight);
        Assert.Equal(160, frame.Width);
        Assert.Equal(10, WebcamPlacement.FittedSize(300, new Rect(0, 0, 34, 90)));
    }

    [Fact]
    public void PointerHoldsAfterIdleWithoutWritingStationaryPolls()
    {
        var sampler = new PointerSampler();
        Assert.Single(sampler.Sample(.100, .3f, .4f, [false, false, false]));
        Assert.Empty(sampler.Sample(.110, .3f, .4f, [false, false, false]));
        var events = sampler.Sample(.150, .3f, .4f, [true, false, false]);
        Assert.Collection(events, item =>
        {
            var hold = Assert.IsType<CursorTelemetry.Event.Move>(item);
            Assert.Equal(.142, hold.Time, 9);
        }, item =>
        {
            var press = Assert.IsType<CursorTelemetry.Event.ButtonEvent>(item);
            Assert.True(press.Down);
            Assert.Equal(CursorTelemetry.Button.Left, press.Button);
        });
    }

    [Fact]
    public void SessionStoreProtectsOriginalsAndRejectsSiblingPaths()
    {
        using var folder = new RecordingTestDirectory();
        var first = new RecordingSessionStore("../unsafe", folder.Root);
        var second = new RecordingSessionStore("../unsafe", folder.Root);
        Assert.NotEqual(first.DirectoryURL, second.DirectoryURL);
        Assert.True(RecordingSessionStore.Owns(first.MediaURL, folder.Root));
        Assert.False(RecordingSessionStore.Owns(folder.Root + "-other/file.mp4", folder.Root));

        File.WriteAllBytes(first.MediaURL, [1, 2, 3]);
        first.Update("interrupted", new IOException("failure"));
        first.RemoveIfEmpty();
        Assert.True(File.Exists(first.MediaURL));
        Assert.Contains("interrupted", File.ReadAllText(Path.Combine(first.DirectoryURL, "session.json")));
        second.RemoveIfEmpty();
        Assert.False(Directory.Exists(second.DirectoryURL));
    }
}

internal sealed class RecordingTestDirectory : IDisposable
{
    internal string Root { get; } = Directory.CreateTempSubdirectory("winshot-recording-tests-").FullName;
    internal string FilePath(string name) => Path.Combine(Root, name);
    public void Dispose() => Directory.Delete(Root, recursive: true);
}
