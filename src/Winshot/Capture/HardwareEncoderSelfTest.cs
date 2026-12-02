using Vortice.Direct3D11;
using Vortice.DXGI;

namespace Winshot;

internal static class HardwareEncoderSelfTest
{
    /// <summary>
    /// Real recording path with a hardware D3D11 device: GPU BGRA frames → D3D11 video processor (NV12) →
    /// hardware encoder, or GPU readback → software encoder when <see cref="HardwareEncoderPolicy"/> blocks the
    /// driver's encoder.
    /// </summary>
    [SelfTestCheck("recording.gpuencode")]
    public static string GpuEncode(string outDir)
    {
        const int width = 640, height = 360, fps = 30, frames = 60;
        string mp4 = Path.Combine(outDir, "recording-gpu.mp4");
        File.Delete(mp4);
        var (device, context) = RecordingMonitorSource.CreateDevice(warp: false);
        string identity = HardwareEncoderPolicy.DriverIdentity(device) ?? "unknown";
        bool hardware = HardwareEncoderPolicy.AllowsHardwareEncoding(device);
        using (device)
        using (context)
        {
            using var texture = device.CreateTexture2D(new Texture2DDescription(Format.B8G8R8A8_UNorm, width, height, 1, 1,
                BindFlags.ShaderResource | BindFlags.RenderTarget));
            var pixels = new byte[width * height * 4];
            using (var writer = MP4WriterSession.Make(mp4, width, height, fps, useHostOrigin: false, fragmented: true, device: device))
            {
                if (!writer.AcceptsGpuFrames) throw new InvalidOperationException("The writer did not accept GPU frames.");
                for (int i = 0; i < frames; i++)
                {
                    // Solid frames cycling red → green → blue so a decoded frame can be checked.
                    (byte b, byte g, byte r) = (i % 3) switch { 0 => ((byte)0, (byte)0, (byte)255), 1 => ((byte)0, (byte)255, (byte)0), _ => ((byte)255, (byte)0, (byte)0) };
                    for (int p = 0; p < pixels.Length; p += 4) { pixels[p] = b; pixels[p + 1] = g; pixels[p + 2] = r; pixels[p + 3] = 255; }
                    context.UpdateSubresource(pixels, texture, 0, (uint)(width * 4), 0);
                    long ticks = i * TimeSpan.TicksPerSecond / fps;
                    if (!writer.HandleGpuFrame(texture, ticks)) throw new InvalidOperationException("The GPU converter refused a frame.");
                }
                writer.RequestStop(frames * TimeSpan.TicksPerSecond / fps);
                writer.FinishWriting();
            }
        }
        using var reader = new RecordingMediaReader(mp4);
        reader.SelectVideo(false);
        int count = 0;
        while (reader.ReadVideo() is not null) count++;
        if (count != frames)
            throw new InvalidOperationException($"Expected {frames} frames, decoded {count}.");
        return $"{identity}: {(hardware ? "hardware" : "software (blocked driver, GPU NV12 readback)")} encoder, {count} frames decoded";
    }
}
