using System.Diagnostics;
using System.Runtime.InteropServices;
using Vortice.MediaFoundation;
using Winshot;
using static Vortice.MediaFoundation.MediaFactory;

namespace Winshot.Tests;

public sealed class RecordingWriterTests
{
    private const int Width = 96, Height = 64, Fps = 30;

    [Fact]
    public async Task StopWhilePausedRemovesThePauseAndCompletesOnlyOnce()
    {
        using var folder = new RecordingTestDirectory();
        string file = folder.FilePath("pause.mp4");
        var pixels = Pattern();
        var anchors = new List<double>();
        using var writer = MP4WriterSession.Make(file, Width, Height, Fps, onSessionStart: anchors.Add, fragmented: true);
        for (int frame = 0; frame < Fps; frame++)
            Assert.True(writer.HandleFrame(pixels, Width * 4, Ticks(100 + frame / (double)Fps)));
        writer.Pause(Ticks(101));
        Assert.False(writer.HandleFrame(pixels, Width * 4, Ticks(200)));
        writer.Resume(100);
        for (int frame = 0; frame < Fps; frame++)
            Assert.True(writer.HandleFrame(pixels, Width * 4, Ticks(201 + frame / (double)Fps)));
        writer.Pause(Ticks(202));
        writer.RequestStop(Ticks(402));
        await Task.WhenAll(writer.Finish(), writer.Finish());
        Assert.Equal(new[] { 100d }, anchors);
        var output = Inspect(file);
        Assert.InRange(output.Duration, Ticks(1.99), Ticks(2.01));
        Assert.Equal(60, output.Frames);
    }

    [Fact]
    public async Task FinishingBeforeTheFirstFrameFailsConsistently()
    {
        using var folder = new RecordingTestDirectory();
        using var writer = MP4WriterSession.Make(folder.FilePath("empty.mp4"), Width, Height, Fps);
        writer.RequestStop(Ticks(21));
        var first = await Assert.ThrowsAsync<InvalidOperationException>(writer.Finish);
        var second = await Assert.ThrowsAsync<InvalidOperationException>(writer.Finish);
        Assert.Same(first, second);
    }

    [Fact]
    public async Task BothAudioTracksAndMixSurviveNativeEncoding()
    {
        using var folder = new RecordingTestDirectory();
        string source = folder.FilePath("two-tracks.mp4");
        string mixed = folder.FilePath("mixed.mp4");
        string transcoded = folder.FilePath("transcoded.mp4");
        var pixels = Pattern();
        using (var writer = MP4WriterSession.Make(source, Width, Height, Fps, recordSystemAudio: true, recordMicAudio: true,
            useHostOrigin: false, fragmented: true))
        {
            for (int frame = 0; frame < Fps * 2; frame++)
            {
                long time = Ticks(frame / (double)Fps);
                Assert.True(writer.HandleFrame(pixels, Width * 4, time));
                writer.HandleMicSample(Sound(time, 1, 330));
                if (frame >= Fps) writer.HandleSystemAudioSample(Sound(time, 2, 880));
            }
            writer.RequestStop(Ticks(2));
            await writer.Finish();
        }
        var original = Inspect(source);
        Assert.Equal(new[] { 1, 2 }, original.ChannelCounts.Order());
        Assert.Equal(60, original.Frames);

        await AudioTrackMixer.Export(source, mixed, [1f, .25f]);
        var combined = Inspect(mixed);
        Assert.Equal(new[] { 2 }, combined.ChannelCounts);
        Assert.Equal(original.Frames, combined.Frames);
        Assert.Equal(DecodedVideoHash(source), DecodedVideoHash(mixed));
        var bytes = File.ReadAllBytes(mixed);
        int movie = bytes.AsSpan().IndexOf("moov"u8);
        Assert.True(movie >= 0 && movie < bytes.AsSpan().IndexOf("mdat"u8));
        Assert.True(Math.Abs(combined.Duration - original.Duration) <= Ticks(.06), $"Source {original.Duration}, mix {combined.Duration}");
        Assert.Equal(new RecordingFrameDuration(1, 30), VideoFrameCadence.ReadDeclaredDuration(mixed));

        await VideoTranscoder.Export(new VideoTranscoder.Request(source, transcoded, Ticks(.5), Ticks(1), 64, 48,
            AudioTracks: []));
        var output = Inspect(transcoded);
        Assert.Equal(30, output.Frames);
        Assert.Empty(output.ChannelCounts);
        Assert.InRange(output.Duration, Ticks(.99), Ticks(1.01));
    }

    [Fact]
    public async Task ANewScreenImageJustBehindAHeartbeatIsRetained()
    {
        using var folder = new RecordingTestDirectory();
        string path = folder.FilePath("idle.mp4");
        var pixels = Pattern();
        using var writer = MP4WriterSession.Make(path, Width, Height, Fps, fragmented: true);
        Assert.True(writer.HandleFrame(pixels, Width * 4, Ticks(1)));
        Assert.True(writer.HandleHeartbeat(Ticks(2.1)));
        pixels[0] = 0xFF;
        Assert.True(writer.HandleFrame(pixels, Width * 4, Ticks(2.08)));
        Assert.False(writer.HandleFrame(pixels, Width * 4, Ticks(2.05)));
        writer.RequestStop(Ticks(3.5));
        await writer.Finish();
        var output = Inspect(path);
        Assert.Equal(3, output.Frames);
        Assert.InRange(output.Duration, Ticks(2.49), Ticks(2.51));
    }

    [Fact]
    public async Task FragmentedCaptureWritesRecoverableVideoBeforeFinalize()
    {
        using var folder = new RecordingTestDirectory();
        string path = folder.FilePath("live.mp4");
        string checkpoint = folder.FilePath("checkpoint.mp4");
        using var writer = MP4WriterSession.Make(path, Width, Height, Fps, fragmented: true, useHostOrigin: false);
        var pixels = Pattern();
        for (int frame = 0; frame < Fps * 22; frame++)
            Assert.True(writer.HandleFrame(pixels, Width * 4, Ticks(frame / (double)Fps)));

        // The sink can still be writing the first fragment after accepting the samples.
        var wait = Stopwatch.StartNew();
        while (true)
        {
            using (var input = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite))
            using (var output = File.Create(checkpoint))
                input.CopyTo(output);
            try
            {
                if (Inspect(checkpoint).Frames > 0) break;
            }
            catch (SharpGen.Runtime.SharpGenException ex) when (ex.ResultCode.Code == unchecked((int)0xC00D36C4)) { }
            Assert.True(wait.Elapsed < TimeSpan.FromSeconds(5), "No readable fragment was written before finalization.");
            await Task.Delay(25);
        }

        writer.RequestStop(Ticks(22));
        await writer.Finish();
        Assert.Equal(Fps * 22, Inspect(path).Frames);
    }

    [Fact]
    public async Task AStaticEightHourTailRemainsDecodableWithoutUnboundedFrames()
    {
        using var folder = new RecordingTestDirectory();
        string path = folder.FilePath("static.mp4");
        using var writer = MP4WriterSession.Make(path, Width, Height, Fps, fragmented: true, useHostOrigin: false);
        Assert.True(writer.HandleFrame(Pattern(), Width * 4, 0));
        writer.RequestStop(Ticks(8 * 3600));
        await writer.Finish();
        var media = Inspect(path);
        Assert.InRange(media.Duration, Ticks(28799.9), Ticks(28800.1));
        Assert.InRange(media.Frames, 1, 481);
    }

    [Fact]
    public async Task FormatChangeIsReportedOnce()
    {
        using var folder = new RecordingTestDirectory();
        var errors = new List<Exception>();
        using var writer = MP4WriterSession.Make(folder.FilePath("invalid.mp4"), Width, Height, Fps,
            recordMicAudio: true, onFailure: errors.Add);
        Assert.True(writer.HandleFrame(Pattern(), Width * 4, Ticks(1)));
        writer.HandleMicSample(new RecordingAudioSample(new byte[4800], Ticks(1.05), 44100, 1));
        writer.HandleMicSample(new RecordingAudioSample(new byte[4800], Ticks(1.06), 44100, 1));
        Assert.IsType<InvalidDataException>(Assert.Single(errors));
        writer.RequestStop(Ticks(1.1));
        await writer.Finish();
    }

    private static long Ticks(double seconds) => SampleBufferTiming.Ticks(seconds);

    private static byte[] Pattern()
    {
        var pixels = new byte[Width * Height * 4];
        for (int i = 0; i < pixels.Length; i += 4)
        {
            pixels[i] = (byte)i;
            pixels[i + 1] = (byte)(i / 16);
            pixels[i + 2] = 100;
            pixels[i + 3] = 255;
        }
        return pixels;
    }

    private static RecordingAudioSample Sound(long time, int channels, int frequency)
    {
        var bytes = new byte[48000 / Fps * channels * sizeof(short)];
        var samples = MemoryMarshal.Cast<byte, short>(bytes.AsSpan());
        double start = TimeSpan.FromTicks(time).TotalSeconds;
        for (int i = 0; i < samples.Length / channels; i++)
        {
            short value = (short)(12000 * Math.Sin(2 * Math.PI * frequency * (start + i / 48000d)));
            for (int channel = 0; channel < channels; channel++) samples[i * channels + channel] = value;
        }
        return new RecordingAudioSample(bytes, time, 48000, channels);
    }

    private static byte[] DecodedVideoHash(string url)
    {
        MFStartup().CheckError();
        try
        {
            using var options = MFCreateAttributes(1);
            options.Set(SourceReaderAttributeKeys.EnableAdvancedVideoProcessing, 1u);
            using var reader = MFCreateSourceReaderFromURL(url, options);
            using var decoded = MFCreateMediaType();
            decoded.Set(MediaTypeAttributeKeys.MajorType, MediaTypeGuids.Video);
            decoded.Set(MediaTypeAttributeKeys.Subtype, VideoFormatGuids.Rgb32);
            reader.SetCurrentMediaType(SourceReaderIndex.FirstVideoStream, decoded);
            using var hash = System.Security.Cryptography.IncrementalHash.CreateHash(System.Security.Cryptography.HashAlgorithmName.SHA256);
            while (true)
            {
                using var sample = reader.ReadSample(SourceReaderIndex.FirstVideoStream, SourceReaderControlFlag.None, out _, out var flags, out _);
                if ((flags & SourceReaderFlag.EndOfStream) != 0) return hash.GetHashAndReset();
                if ((flags & SourceReaderFlag.Error) != 0) throw new IOException("Could not decode video.");
                if (sample is null) continue;
                using var buffer = sample.ConvertToContiguousBuffer();
                buffer.Lock(out var address, out _, out int length);
                try
                {
                    var pixels = new byte[length];
                    Marshal.Copy(address, pixels, 0, length);
                    hash.AppendData(pixels);
                }
                finally { buffer.Unlock(); }
            }
        }
        finally { MFShutdown().CheckError(); }
    }

    private static (long Duration, int Frames, int[] ChannelCounts) Inspect(string url)
    {
        MFStartup().CheckError();
        try
        {
            using var reader = MFCreateSourceReaderFromURL(url, null);
            long duration = 0;
            try { duration = Convert.ToInt64(reader.GetPresentationAttribute(SourceReaderIndex.MediaSource, PresentationDescriptionAttributeKeys.Duration).Value); }
            catch (SharpGen.Runtime.SharpGenException ex) when ((uint)ex.HResult == 0xC00D36E6u) { }
            var channels = new List<int>();
            for (int i = 0; i < 6; i++)
            {
                try
                {
                    using var type = reader.GetNativeMediaType(i, 0);
                    if (type.GetGUID(MediaTypeAttributeKeys.MajorType) == MediaTypeGuids.Audio)
                        channels.Add((int)type.GetUInt32(MediaTypeAttributeKeys.AudioNumChannels));
                }
                catch (SharpGen.Runtime.SharpGenException ex) when ((uint)ex.HResult == 0xC00D36B3u) { break; }
            }
            int count = 0;
            while (true)
            {
                using var sample = reader.ReadSample(SourceReaderIndex.FirstVideoStream, SourceReaderControlFlag.None, out _, out var flags, out _);
                if ((flags & SourceReaderFlag.Error) != 0) throw new IOException("Media Foundation failed to decode the source.");
                if ((flags & SourceReaderFlag.EndOfStream) != 0) break;
                if (sample is null) continue;
                count++;
                duration = Math.Max(duration, sample.SampleTime + sample.SampleDuration);
            }
            return (duration, count, channels.ToArray());
        }
        finally { MFShutdown().CheckError(); }
    }
}
