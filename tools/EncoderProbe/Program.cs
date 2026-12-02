// EncoderProbe — finds which Media Foundation H.264 encode configurations fault on this machine.
// Usage:  EncoderProbe            → runs every variant N times, each in its own child process, prints a table
//         EncoderProbe <variant>  → runs one variant in-process (exit 0 = OK)
using System.Diagnostics;
using System.Runtime.InteropServices;
using SharpGen.Runtime;
using Vortice.Direct3D;
using Vortice.Direct3D11;
using Vortice.DXGI;
using Vortice.MediaFoundation;
using static Vortice.MediaFoundation.MediaFactory;
using static Vortice.MediaFoundation.MediaTypeAttributeKeys;

internal static class Program
{
    // name, width, height, frames source, hardware transforms, D3D manager, audio, stride padding
    private sealed record Variant(string Name, int Width, int Height, string Source, bool Hardware, bool Manager, bool Audio, int StrideAlign = 0, bool LowLatency = true, int Parallel = 1, int Sequential = 1, bool Hevc = false, bool KeepAlive = false, int Frames = 60);

    private static readonly Variant[] Variants =
    [
        new("studio-exact (cpu nv12 348x208 hw+mgr+aac)", 348, 208, "cpu", true, true, true),
        new("cpu 348x208 hw+mgr no-audio", 348, 208, "cpu", true, true, false),
        new("cpu 352x208 hw+mgr+aac (16-aligned)", 352, 208, "cpu", true, true, true),
        new("cpu 348x208 stride 384 hw+mgr+aac", 348, 208, "cpu", true, true, true, StrideAlign: 64),
        new("cpu 1920x1080 hw+mgr+aac", 1920, 1080, "cpu", true, true, true),
        new("cpu 348x208 hw no-mgr +aac", 348, 208, "cpu", true, false, true),
        new("cpu 348x208 hw+mgr+aac no-lowlatency", 348, 208, "cpu", true, true, true, LowLatency: false),
        new("gpu nv12 texture 348x208 hw+mgr+aac", 348, 208, "gpu", true, true, true),
        new("gpu nv12 texture 1920x1080 hw+mgr+aac", 1920, 1080, "gpu", true, true, true),
        new("software encoder 348x208 +aac", 348, 208, "cpu", false, false, true),
        new("8 sequential cpu encodes in one process", 348, 208, "cpu", true, true, true, Sequential: 8),
        new("4 parallel cpu encodes (own devices)", 348, 208, "cpu", true, true, true, Parallel: 4),
        new("8 parallel cpu encodes 1080p", 1920, 1080, "cpu", true, true, true, Parallel: 8),
        new("4 parallel gpu encodes (own devices)", 1920, 1080, "gpu", true, true, true, Parallel: 4),
        new("hevc gpu 1080p hw+mgr (8 sequential)", 1920, 1080, "gpu", true, true, true, Sequential: 8, Hevc: true),
        new("h264 gpu 1080p 8 sequential + keep-alive", 1920, 1080, "gpu", true, true, true, Sequential: 8, KeepAlive: true),
        new("h264 gpu 1080p 8 sequential", 1920, 1080, "gpu", true, true, true, Sequential: 8),
        new("software h264 4K speed", 3840, 2160, "cpu", false, false, false, Frames: 180),
        new("software h264 1440p speed", 2560, 1440, "cpu", false, false, false, Frames: 180),
        new("hardware h264 4K speed", 3840, 2160, "gpu", true, true, false, Frames: 180),
    ];

    private static int Main(string[] args)
    {
        if (args.Length >= 1 && int.TryParse(args[0], out int index))
            return RunOne(Variants[index]);

        int repeats = args.Length >= 2 && args[0] == "--repeat" ? int.Parse(args[1]) : 4;
        Console.WriteLine($"{"variant",-48} results ({repeats} runs; 0=ok, AV=access violation)   encoder module");
        for (int i = 0; i < Variants.Length; i++)
        {
            var results = new List<string>();
            string module = "";
            for (int r = 0; r < repeats; r++)
            {
                var psi = new ProcessStartInfo(Environment.ProcessPath!, i.ToString()) { RedirectStandardOutput = true, UseShellExecute = false };
                using var p = Process.Start(psi)!;
                string output = p.StandardOutput.ReadToEnd();
                if (!p.WaitForExit(60_000)) { p.Kill(); results.Add("HANG"); continue; }
                results.Add(p.ExitCode switch { 0 => "0", unchecked((int)0xC0000005) => "AV", var c => $"0x{c:X8}" });
                var line = output.Split('\n').FirstOrDefault(l => l.StartsWith("module:"));
                if (line != null) module = line[7..].Trim();
            }
            Console.WriteLine($"{Variants[i].Name,-48} {string.Join(" ", results),-24} {module}");
        }
        return 0;
    }

    private static int RunOne(Variant v)
    {
        MFStartup().CheckError();
        IMFSinkWriter? keepAlive = null;
        if (v.KeepAlive) keepAlive = CreateIdleEncoder(v);
        int failures = 0;
        for (int round = 0; round < v.Sequential; round++)
        {
            var tasks = Enumerable.Range(0, v.Parallel).Select(_ => Task.Run(() => EncodeOnce(v))).ToArray();
            Task.WaitAll(tasks);
            failures += tasks.Count(t => t.Result != 0);
        }
        var module = Process.GetCurrentProcess().Modules.Cast<ProcessModule>()
            .Select(m => m.ModuleName).FirstOrDefault(n => n.Contains("h264enc", StringComparison.OrdinalIgnoreCase) || n.Contains("hevcenc", StringComparison.OrdinalIgnoreCase)) ?? "(none)";
        Console.WriteLine($"module: {module}{(failures > 0 ? $" ({failures} encodes failed)" : "")}");
        keepAlive?.Dispose();
        return failures > 0 ? 2 : 0;
    }

    /// <summary>An encoder instance that stays loaded for the whole process (never written to).</summary>
    private static IMFSinkWriter CreateIdleEncoder(Variant v)
    {
        var device = D3D11.D3D11CreateDevice(DriverType.Hardware, DeviceCreationFlags.BgraSupport | DeviceCreationFlags.VideoSupport);
        using (var mt = device.ImmediateContext.QueryInterfaceOrNull<ID3D11Multithread>()) mt?.SetMultithreadProtected(true);
        var manager = MFCreateDXGIDeviceManager();
        manager.ResetDevice(device).CheckError();
        using var attributes = MFCreateAttributes(4);
        attributes.Set(SinkWriterAttributeKeys.ReadwriteEnableHardwareTransforms, true).CheckError();
        attributes.Set(SinkWriterAttributeKeys.D3DManager, manager).CheckError();
        var writer = MFCreateSinkWriterFromURL(Path.Combine(Path.GetTempPath(), $"encprobe-keepalive-{Guid.NewGuid():N}.mp4"), null!, attributes);
        using var output = VideoType(VideoFormatGuids.H264, v.Width, v.Height);
        output.Set(AvgBitrate, 4_000_000u).CheckError();
        int video = writer.AddStream(output);
        using var input = VideoType(VideoFormatGuids.NV12, v.Width, v.Height);
        writer.SetInputMediaType(video, input, null!);
        writer.BeginWriting();
        return writer;
    }

    private static readonly object PhaseLock = new();
    private static void Phase(string text)
    {
        lock (PhaseLock)
        {
            using var f = new FileStream(Path.Combine(Path.GetTempPath(), $"encprobe-phase-{Environment.ProcessId}.log"), FileMode.Append, FileAccess.Write, FileShare.ReadWrite, 1, FileOptions.WriteThrough);
            var b = System.Text.Encoding.UTF8.GetBytes($"{DateTime.Now:HH:mm:ss.fff} t{Environment.CurrentManagedThreadId} {text}" + Environment.NewLine);
            f.Write(b);
        }
    }

    private static int EncodeOnce(Variant v)
    {
        Phase("setup");
        ID3D11Device? device = null;
        IMFDXGIDeviceManager? manager = null;
        if (v.Manager || v.Source == "gpu")
        {
            device = D3D11.D3D11CreateDevice(DriverType.Hardware, DeviceCreationFlags.BgraSupport | DeviceCreationFlags.VideoSupport);
            using (var mt = device.ImmediateContext.QueryInterfaceOrNull<ID3D11Multithread>()) mt?.SetMultithreadProtected(true);
            manager = MFCreateDXGIDeviceManager();
            manager.ResetDevice(device).CheckError();
        }
        string path = Path.Combine(Path.GetTempPath(), $"encprobe-{Guid.NewGuid():N}.mp4");
        try
        {
            using var attributes = MFCreateAttributes(6);
            attributes.Set(SinkWriterAttributeKeys.ReadwriteEnableHardwareTransforms, v.Hardware).CheckError();
            if (manager != null) attributes.Set(SinkWriterAttributeKeys.D3DManager, manager).CheckError();
            attributes.Set(SinkWriterAttributeKeys.DisableThrottling, true).CheckError();
            attributes.Set(SinkWriterAttributeKeys.LowLatency, v.LowLatency).CheckError();
            using var writer = MFCreateSinkWriterFromURL(path, null!, attributes);

            using var output = VideoType(v.Hevc ? VideoFormatGuids.Hevc : VideoFormatGuids.H264, v.Width, v.Height);
            output.Set(AvgBitrate, 4_000_000u).CheckError();
            if (!v.Hevc) output.Set(Mpeg2Profile, 100u).CheckError();
            int video = writer.AddStream(output);
            int stride = v.StrideAlign > 0 ? (v.Width + v.StrideAlign - 1) / v.StrideAlign * v.StrideAlign : v.Width;
            using var input = VideoType(VideoFormatGuids.NV12, v.Width, v.Height);
            input.Set(DefaultStride, (uint)stride).CheckError();
            using var enc = MFCreateAttributes(3);
            enc.Set(new Guid("95f31b26-95a4-41aa-9303-246a7fc6eef1"), 30u).CheckError();
            enc.Set(new Guid("8d390aac-dc5c-4200-b57f-814d04babab2"), 0u).CheckError();
            if (!v.Hevc) enc.Set(new Guid("ee6cad62-d305-4248-a50e-e1b255f7caf8"), 1u).CheckError();
            writer.SetInputMediaType(video, input, enc);
            int audio = -1;
            if (v.Audio)
            {
                using var aac = AudioType(AudioFormatGuids.Aac);
                using var pcm = AudioType(AudioFormatGuids.Pcm);
                audio = writer.AddStream(aac);
                writer.SetInputMediaType(audio, pcm, null!);
            }
            writer.BeginWriting();
            Phase("writing");

            int frames = v.Frames;
            var encodeClock = Stopwatch.StartNew();
            long frameTicks = 10_000_000 / 30;
            var nv12 = new byte[stride * v.Height * 3 / 2];
            ID3D11Texture2D? texture = null;
            if (v.Source == "gpu")
                texture = device!.CreateTexture2D(new Texture2DDescription
                {
                    Width = (uint)v.Width, Height = (uint)v.Height, MipLevels = 1, ArraySize = 1, Format = Format.NV12,
                    SampleDescription = new SampleDescription(1, 0), Usage = ResourceUsage.Default, BindFlags = BindFlags.RenderTarget | BindFlags.ShaderResource,
                });
            var pcmBuf = new short[48000 / 30 * 2];
            for (int f = 0; f < frames; f++)
            {
                Fill(nv12, stride, v.Width, v.Height, f);
                IMFMediaBuffer buffer;
                if (texture != null)
                {
                    device!.ImmediateContext.UpdateSubresource(nv12, texture, 0, (uint)stride, 0);
                    buffer = MFCreateDXGISurfaceBuffer(typeof(ID3D11Texture2D).GUID, texture, 0, false);
                    buffer.CurrentLength = v.Width * v.Height * 3 / 2;
                }
                else
                {
                    buffer = MFCreateMemoryBuffer(nv12.Length);
                    buffer.Lock(out IntPtr ptr, out _, out _);
                    Marshal.Copy(nv12, 0, ptr, nv12.Length);
                    buffer.Unlock();
                    buffer.CurrentLength = nv12.Length;
                }
                using (buffer)
                using (var sample = MFCreateSample())
                {
                    sample.AddBuffer(buffer);
                    sample.SampleTime = f * frameTicks;
                    sample.SampleDuration = frameTicks;
                    writer.WriteSample(video, sample);
                }
                if (audio >= 0)
                {
                    for (int i = 0; i < pcmBuf.Length; i += 2) pcmBuf[i] = pcmBuf[i + 1] = (short)(Math.Sin((f * pcmBuf.Length / 2 + i / 2) * 2 * Math.PI * 440 / 48000) * 8000);
                    var bytes = MemoryMarshal.AsBytes(pcmBuf.AsSpan()).ToArray();
                    using var ab = MFCreateMemoryBuffer(bytes.Length);
                    ab.Lock(out IntPtr ap, out _, out _);
                    Marshal.Copy(bytes, 0, ap, bytes.Length);
                    ab.Unlock();
                    ab.CurrentLength = bytes.Length;
                    using var asample = MFCreateSample();
                    asample.AddBuffer(ab);
                    asample.SampleTime = f * frameTicks;
                    asample.SampleDuration = frameTicks;
                    writer.WriteSample(audio, asample);
                }
            }
            Phase("finalize");
            writer.Finalize();
            Console.WriteLine($"speed: {frames} frames {v.Width}x{v.Height} in {encodeClock.ElapsedMilliseconds} ms = {frames * 1000.0 / Math.Max(1, encodeClock.ElapsedMilliseconds):0.0} fps (incl. frame fill)");
            Phase("finalized");
            texture?.Dispose();
            Phase("release-writer");
            return 0;
        }
        catch (SharpGenException e)
        {
            Console.Error.WriteLine(e);
            return 2;
        }
        finally
        {
            Phase("release-device");
            manager?.Dispose();
            device?.Dispose();
            Phase("done");
            try { File.Delete(path); } catch { }
        }
    }

    private static void Fill(byte[] nv12, int stride, int w, int h, int f)
    {
        for (int y = 0; y < h; y++)
            for (int x = 0; x < w; x++)
                nv12[y * stride + x] = (byte)(16 + ((x + y + f * 4) & 0xBF));
        int uv = stride * h;
        for (int y = 0; y < h / 2; y++)
            for (int x = 0; x < w; x += 2)
            {
                nv12[uv + y * stride + x] = (byte)(128 + ((x - f) & 0x3F) - 32);
                nv12[uv + y * stride + x + 1] = (byte)(128 + ((y + f) & 0x3F) - 32);
            }
    }

    private static IMFMediaType VideoType(Guid subtype, int w, int h)
    {
        var t = MFCreateMediaType();
        t.Set(MajorType, MediaTypeGuids.Video).CheckError();
        t.Set(Subtype, subtype).CheckError();
        t.Set(FrameSize, ((ulong)(uint)w << 32) | (uint)h).CheckError();
        t.Set(FrameRate, (30UL << 32) | 1).CheckError();
        t.Set(PixelAspectRatio, (1UL << 32) | 1).CheckError();
        t.Set(InterlaceMode, 2u).CheckError();
        t.Set(YuvMatrix, 1u).CheckError();
        t.Set(VideoNominalRange, 2u).CheckError();
        return t;
    }

    private static IMFMediaType AudioType(Guid subtype)
    {
        var t = MFCreateMediaType();
        t.Set(MajorType, MediaTypeGuids.Audio).CheckError();
        t.Set(Subtype, subtype).CheckError();
        t.Set(AudioNumChannels, 2u).CheckError();
        t.Set(AudioSamplesPerSecond, 48000u).CheckError();
        t.Set(AudioBitsPerSample, 16u).CheckError();
        bool pcm = subtype == AudioFormatGuids.Pcm;
        t.Set(AudioAvgBytesPerSecond, pcm ? 192000u : 16000u).CheckError();
        t.Set(AudioBlockAlignment, pcm ? 4u : 1u).CheckError();
        if (!pcm) t.Set(AacPayloadType, 0u).CheckError();
        return t;
    }
}
