using System.Runtime.InteropServices;
using Vortice.Direct3D11;
using Vortice.DXGI;

namespace Winshot;

internal static class RecordingSelfTest
{
    [SelfTestCheck("recording.encode")]
    public static string Encode(string outDir)
    {
        const int width = 160, height = 96, fps = 30;
        string mp4 = Path.Combine(outDir, "recording.mp4");
        string gif = Path.Combine(outDir, "recording.gif");
        File.Delete(mp4);
        File.Delete(gif);
        var (device, context) = RecordingMonitorSource.CreateDevice(warp: true);
        using (device)
        using (context)
        using (var source = new SyntheticFrames(device, context, width, height, fps))
        using (var writer = MP4WriterSession.Make(mp4, width, height, fps, recordSystemAudio: true, useHostOrigin: false, fragmented: true))
        {
            var pcm = new byte[48000 / fps * 4];
            int index = 0;
            source.Start((data, stride, ticks) =>
            {
                if (!writer.HandleFrame(data, stride, ticks)) throw new InvalidOperationException("The writer refused a synthetic frame.");
                var stereo = MemoryMarshal.Cast<byte, short>(pcm.AsSpan());
                for (int n = 0; n < stereo.Length / 2; ++n)
                {
                    short sample = (short)(Math.Sin(index++ * Math.PI * 2 * 440 / 48000) * 16000);
                    stereo[2 * n] = stereo[2 * n + 1] = sample;
                }
                writer.HandleSystemAudioSample(new RecordingAudioSample(pcm, ticks));
            }, error => throw error);
            writer.RequestStop(2 * TimeSpan.TicksPerSecond);
            writer.FinishWriting();
        }

        using var reader = new RecordingMediaReader(mp4);
        reader.SelectVideo(false);
        int count = 0;
        while (reader.ReadVideo() is not null) count++;
        if (count != 60 || Math.Abs(reader.Duration - 2 * TimeSpan.TicksPerSecond) > 500_000 || reader.AudioStreams.Count != 1 ||
            VideoFrameCadence.ReadDeclaredDuration(mp4) != new RecordingFrameDuration(1, fps))
            throw new InvalidOperationException($"Unexpected output: {count} frames, {reader.Duration} ticks, {reader.AudioStreams.Count} audio tracks.");
        int audioIndex = reader.AudioStreams[0], totalFrames = 0, peak = 0;
        reader.SelectAudio(audioIndex);
        reader.Seek(0);
        while (reader.ReadAudio(audioIndex, default) is { } audio)
        {
            totalFrames += audio.FrameCount;
            foreach (int sample in MemoryMarshal.Cast<byte, short>(audio.Data)) peak = Math.Max(peak, Math.Abs(sample));
        }
        if (totalFrames < 90000 || peak < 10000) throw new InvalidOperationException("The encoded sine wave could not be read back.");

        RecordingGIFConverter.Convert(mp4, gif, 10, .5).GetAwaiter().GetResult();
        using var stream = File.OpenRead(gif);
        var decoded = new GifBitmapDecoder(stream, BitmapCreateOptions.PreservePixelFormat, BitmapCacheOption.OnLoad);
        foreach (var frame in decoded.Frames) RecordingMediaReader.Pixels(frame);
        int expected = (int)Math.Ceiling(reader.Duration / (TimeSpan.TicksPerSecond / 10d));
        if (decoded.Frames.Count != expected || decoded.Frames[0].PixelWidth != width / 2)
            throw new InvalidOperationException($"Unexpected GIF: {decoded.Frames.Count} frames.");
        return $"{count} video frames, {TimeSpan.FromTicks(reader.Duration).TotalSeconds:F3}s, {totalFrames} stereo PCM frames, {decoded.Frames.Count} GIF frames";
    }

    private sealed class SyntheticFrames(ID3D11Device device, ID3D11DeviceContext context, int width, int height, int fps) : RecordingFrameSource
    {
        public ID3D11Device Device => device;

        public unsafe void Start(RecordingFrameHandler onFrame, Action<Exception> onFailure)
        {
            int stride = width * 4;
            var pixels = new byte[stride * height];
            using var upload = device.CreateTexture2D(new Texture2DDescription(Format.B8G8R8A8_UNorm, (uint)width, (uint)height, 1, 1));
            using var staging = device.CreateTexture2D(new Texture2DDescription(Format.B8G8R8A8_UNorm, (uint)width, (uint)height, 1, 1,
                BindFlags.None, ResourceUsage.Staging, CpuAccessFlags.Read));
            for (int index = 0; index < fps * 2; index++)
            {
                for (int y = 0; y < height; y++)
                    for (int x = 0; x < width; x++)
                    {
                        int i = y * stride + x * 4;
                        pixels[i] = (byte)(x + index * 4);
                        pixels[i + 1] = (byte)(y * 2);
                        pixels[i + 2] = (byte)(index * 3);
                        pixels[i + 3] = 255;
                    }
                context.UpdateSubresource(pixels, upload, 0, (uint)stride, 0);
                context.CopyResource(staging, upload);
                context.Map(staging, 0, MapMode.Read, Vortice.Direct3D11.MapFlags.None, out var map).CheckError();
                try
                {
                    int pitch = (int)map.RowPitch;
                    onFrame(new ReadOnlySpan<byte>((void*)map.DataPointer, pitch * height), pitch,
                        SampleBufferTiming.Ticks((double)index / fps));
                }
                finally { context.Unmap(staging, 0); }
            }
        }

        public void Dispose() { }
    }
}
