using System.Diagnostics;
using System.Text.Json;
using Microsoft.ML.OnnxRuntime;
using Microsoft.ML.OnnxRuntime.Tensors;
using Vortice.DXGI;

namespace Winshot;

/// <summary>A place to run ONNX models: the CPU, or a GPU through DirectML (by DXGI adapter index).</summary>
public sealed record InferenceDevice(string Name, int? Adapter, string Key)
{
    public bool IsGpu => Adapter != null;
}

/// <summary>The features that run models; each gets the device that runs it fastest.</summary>
public enum InferenceWork { Faces, People, Background, Text }

/// <summary>
/// Where Winshot's models run. A GPU is not assumed to be faster: an old discrete card can lose to the CPU, an
/// integrated GPU can beat an old discrete card, and a GPU that barely matches the CPU on the face search can be far
/// faster at background removal, a much larger model. So each feature is timed once on the CPU and on each GPU, and
/// gets the fastest, kept until the GPUs, their drivers or the processor change. Until that is known, and after a GPU
/// fails, models run on the CPU.
/// </summary>
public static class InferenceDevices
{
    public static readonly InferenceDevice Cpu = new("CPU", null, "cpu");
    // A GPU must beat the CPU by this much: it costs more memory and power, and drivers can misbehave.
    internal const double GpuAdvantage = 0.9;
    private const int TimingVersion = 3;
    private static readonly string CachePath = Path.Combine(AppPaths.DataDirectory, "inference-device.json");
    private static readonly InferenceDevice[] preferred = Enum.GetValues<InferenceWork>().Select(_ => Cpu).ToArray();
    private static volatile bool gpuFailed;
    private static int started;

    static InferenceDevices()
    {
        // ONNX Runtime's Windows builds send usage events to Microsoft through Windows diagnostics by default.
        try { OrtEnv.Instance().DisableTelemetryEvents(); }
        catch (Exception error) { Log.Debug($"Could not turn off ONNX Runtime telemetry: {error.GetType().Name}"); }
    }

    /// <summary>The device <paramref name="work"/> runs on now.</summary>
    public static InferenceDevice For(InferenceWork work) => gpuFailed ? Cpu : Volatile.Read(ref preferred[(int)work]);

    /// <summary>Runs every feature on <paramref name="device"/> from now on (for tests and self-tests).</summary>
    internal static void Use(InferenceDevice device)
    {
        for (int i = 0; i < preferred.Length; i++) Volatile.Write(ref preferred[i], device);
    }

    /// <summary>The GPUs DirectML can use: hardware adapters, each listed once (Windows lists an adapter again for
    /// each virtual display driver, such as those of remote desktop tools).</summary>
    public static IReadOnlyList<InferenceDevice> Gpus()
    {
        var gpus = new List<InferenceDevice>();
        try
        {
            using var factory = DXGI.CreateDXGIFactory1<IDXGIFactory1>();
            for (uint index = 0; factory.EnumAdapters1(index, out var adapter).Success; index++)
            {
                using (adapter)
                {
                    var description = adapter.Description1;
                    if ((description.Flags & AdapterFlags.Software) != 0 || description.VendorId == 0x1414) continue;
                    string driver = adapter.CheckInterfaceSupport(typeof(IDXGIDevice).GUID, out long version).Success
                        ? HardwareEncoderPolicy.FormatVersion(version) : "";
                    string key = $"{description.VendorId:x4}:{description.DeviceId:x4}:{description.SubsystemId:x8}:" +
                                 $"{description.Revision}:{driver}";
                    if (gpus.Any(gpu => gpu.Key == key)) continue;
                    gpus.Add(new InferenceDevice(description.Description.Trim(), (int)index, key));
                }
            }
        }
        catch (Exception error) { Log.Debug($"Listing GPUs failed: {error.GetType().Name}"); }
        return gpus;
    }

    /// <summary>A session for the model at <paramref name="path"/> on <paramref name="device"/>. Models whose input
    /// size changes from run to run skip the CPU memory arena, so each run's memory is returned rather than kept.</summary>
    public static InferenceSession CreateSession(string path, InferenceDevice device, bool varyingSizes)
    {
        using var options = new SessionOptions();
        if (device.IsGpu)
        {
            // Adding or removing a GPU can renumber the others since this one was chosen.
            int adapter = Gpus().FirstOrDefault(gpu => gpu.Key == device.Key)?.Adapter
                ?? throw new InvalidOperationException("The GPU is no longer there.");
            // DirectML needs these: it plans memory itself and runs one operator at a time.
            options.EnableMemoryPattern = false;
            options.ExecutionMode = ExecutionMode.ORT_SEQUENTIAL;
            options.AppendExecutionProvider_DML(adapter);
        }
        else if (varyingSizes)
        {
            options.EnableCpuMemArena = false;
        }
        return new InferenceSession(path, options);
    }

    /// <summary>Unloads every model. A loaded model keeps its weights and working memory: about 3 GB of video memory
    /// for all four after a 4K screenshot on an RX 9070 XT. With <paramref name="ifIdle"/>, only
    /// models still unused for <see cref="IdleRelease"/> when their turn comes. True when any was unloaded.</summary>
    public static async Task<bool> ReleaseModelsAsync(bool ifIdle = false)
    {
        var released = await Task.WhenAll(FaceDetection.ReleaseAsync(ifIdle), TextDetection.ReleaseAsync(ifIdle),
            PersonDetector.ReleaseAsync(ifIdle), BackgroundRemover.ReleaseAsync(ifIdle)).ConfigureAwait(false);
        return released.Any(any => any);
    }

    /// <summary>How long models stay loaded unused. Loading them again takes about a second each, the same as
    /// the first use after Winshot starts, and the censor tool loads the face and text models as its options appear.</summary>
    internal static readonly TimeSpan IdleRelease = TimeSpan.FromSeconds(60);
    private static readonly Timer idleRelease = new(_ => _ = ReleaseIdleModelsAsync());
    private static long lastUse;

    /// <summary>Notes that a model is being used or was just used; see <see cref="IdleRelease"/>.</summary>
    internal static void ModelsUsed()
    {
        Volatile.Write(ref lastUse, Stopwatch.GetTimestamp());
        idleRelease.Change(IdleRelease, Timeout.InfiniteTimeSpan);
    }

    /// <summary>Whether no model has been used for <see cref="IdleRelease"/>.</summary>
    internal static bool ModelsIdle => Stopwatch.GetElapsedTime(Volatile.Read(ref lastUse)) >= IdleRelease;

    private static async Task ReleaseIdleModelsAsync()
    {
        var idle = Stopwatch.GetElapsedTime(Volatile.Read(ref lastUse));
        if (idle < IdleRelease)
        {
            idleRelease.Change(IdleRelease - idle, Timeout.InfiniteTimeSpan);
            return;
        }
        try
        {
            // The censor tool's options may be open, waiting for a click.
            if (Application.Current?.Dispatcher is { } dispatcher &&
                await dispatcher.InvokeAsync(() => VideoMemoryTrim.Busy?.Invoke() == true))
            {
                idleRelease.Change(IdleRelease, Timeout.InfiniteTimeSpan);
                return;
            }
            if (!await ReleaseModelsAsync(ifIdle: true).ConfigureAwait(false)) return;
            Log.Info($"Unloaded the models after {IdleRelease.TotalSeconds:0} s unused");
            // Their input tensors are managed arrays of up to hundreds of MB.
            VideoMemoryTrim.Schedule();
        }
        catch (Exception error) { Log.Debug($"Unloading the models failed: {error.GetType().Name}: {error.Message}"); }
    }

    /// <summary>After a GPU error, models run on the CPU until Winshot restarts.</summary>
    public static void GpuFailed(InferenceDevice device, Exception error)
    {
        if (gpuFailed) return;
        gpuFailed = true;
        Log.Warn($"{device.Name} failed ({error.GetType().Name}: {error.Message}); models run on the CPU until Winshot restarts");
    }

    /// <summary>Picks the devices in the background: the remembered ones, or the fastest after timing each.</summary>
    public static void Start()
    {
        if (Interlocked.Exchange(ref started, 1) == 1) return;
        var thread = new Thread(() =>
        {
            try { Choose(); }
            catch (Exception error) { Log.Warn($"Choosing where models run failed: {error.GetType().Name}: {error.Message}"); }
        }) { IsBackground = true, Priority = ThreadPriority.BelowNormal, Name = "Model device timing" };
        thread.Start();
    }

    private sealed record Choice(string Signature, Dictionary<string, string>? Devices, string Timings);

    private static void Choose()
    {
        var gpus = Gpus();
        if (gpus.Count == 0) return;
        string signature = Signature(gpus);
        if (Read() is { Devices: { } devices } remembered && remembered.Signature == signature)
        {
            foreach (var work in Enum.GetValues<InferenceWork>())
                if (devices.TryGetValue(work.ToString(), out var key))
                    Volatile.Write(ref preferred[(int)work], gpus.FirstOrDefault(gpu => gpu.Key == key) ?? Cpu);
            Log.Info($"Models run on: {Summary()} ({remembered.Timings})");
            DevicesChanged();
            return;
        }

        var chosen = new Dictionary<string, string>();
        var timings = new List<string>();
        foreach (var work in Enum.GetValues<InferenceWork>())
        {
            var times = Time(work, gpus.Prepend(Cpu));
            if (times.Count == 0) continue;
            var fastest = Fastest(times);
            Volatile.Write(ref preferred[(int)work], fastest);
            chosen[work.ToString()] = fastest.Key;
            timings.Add($"{Label(work)}: {Describe(times)}");
        }
        Write(new Choice(signature, chosen, string.Join("; ", timings)));
        Log.Info($"Models run on: {Summary()} ({string.Join("; ", timings)})");
        DevicesChanged();
    }

    /// <summary>Models prepared on the CPU before the choice are prepared again on a chosen GPU.</summary>
    private static void DevicesChanged()
    {
        if (For(InferenceWork.Faces).IsGpu) FaceDetection.DeviceChanged();
        if (For(InferenceWork.Text).IsGpu) TextDetection.DeviceChanged();
    }

    private static string Summary() =>
        string.Join(", ", Enum.GetValues<InferenceWork>().Select(work => $"{Label(work)} {For(work).Name}"));

    internal static string Label(InferenceWork work) => work switch
    {
        InferenceWork.Faces => "face search",
        InferenceWork.People => "people",
        InferenceWork.Text => "text",
        _ => "background removal",
    };

    /// <summary>Each device's time for <paramref name="work"/>, leaving out devices that fail and features whose
    /// model is absent.</summary>
    public static List<(InferenceDevice Device, double Milliseconds)> Time(InferenceWork work, IEnumerable<InferenceDevice> devices)
    {
        var times = new List<(InferenceDevice Device, double Milliseconds)>();
        foreach (var device in devices)
        {
            try
            {
                if (Benchmark(work, device) is double milliseconds) times.Add((device, milliseconds));
            }
            catch (Exception error)
            {
                Log.Info($"{device.Name} can't run {Label(work)}: {error.GetType().Name}: {error.Message}");
            }
        }
        return times;
    }

    /// <summary>Milliseconds for <paramref name="work"/> on <paramref name="device"/>: a face search of a 1920×1080
    /// image, or one run of the people, background or text model at its input size (for text, a screen-sized tile).
    /// Null when the model is absent.</summary>
    internal static double? Benchmark(InferenceWork work, InferenceDevice device) => work switch
    {
        InferenceWork.Faces => FaceDetection.IsAvailable ? FaceDetection.Benchmark(device) : null,
        InferenceWork.People => TimeModel(PersonDetector.ModelPath, device, [1, 3, PersonDetector.InputSize, PersonDetector.InputSize]),
        InferenceWork.Text => TimeModel(TextDetection.ModelPath, device, [1, 3, FaceDetection.GpuTileHeight, FaceDetection.GpuTileWidth], varyingSizes: true),
        _ => TimeModel(BackgroundRemover.ModelPath, device, [1, 3, BackgroundRemover.InputSize, BackgroundRemover.InputSize]),
    };

    private static double? TimeModel(string path, InferenceDevice device, int[] shape, bool varyingSizes = false)
    {
        if (!File.Exists(path)) return null;
        using var session = CreateSession(path, device, varyingSizes);
        var input = new DenseTensor<float>(shape);
        var name = session.InputMetadata.Keys.First();
        return Timed(() =>
        {
            using var _ = session.Run([NamedOnnxValue.CreateFromTensor(name, input)]);
        });
    }

    /// <summary>The fastest device; a GPU only when it beats the CPU by <see cref="GpuAdvantage"/>.</summary>
    internal static InferenceDevice Fastest(IReadOnlyList<(InferenceDevice Device, double Milliseconds)> times)
    {
        var cpu = times.Where(time => !time.Device.IsGpu).Select(time => (double?)time.Milliseconds).FirstOrDefault();
        var gpu = times.Where(time => time.Device.IsGpu).OrderBy(time => time.Milliseconds).FirstOrDefault();
        if (gpu.Device == null) return Cpu;
        return cpu == null || gpu.Milliseconds < cpu.Value * GpuAdvantage ? gpu.Device : Cpu;
    }

    internal static string Describe(IEnumerable<(InferenceDevice Device, double Milliseconds)> times) =>
        string.Join(", ", times.Select(time => $"{time.Device.Name} {time.Milliseconds:0} ms"));

    private static string Signature(IEnumerable<InferenceDevice> gpus) =>
        string.Join("|", gpus.Select(gpu => gpu.Key)) + $"|cpu {Environment.ProcessorCount}|ort {OrtEnv.Instance().GetVersionString()}|v{TimingVersion}";

    private static Choice? Read()
    {
        try { return File.Exists(CachePath) ? JsonSerializer.Deserialize<Choice>(File.ReadAllText(CachePath)) : null; }
        catch (Exception error) { Log.Debug($"Reading {CachePath} failed: {error.GetType().Name}"); return null; }
    }

    private static void Write(Choice choice)
    {
        try { File.WriteAllText(CachePath, JsonSerializer.Serialize(choice)); }
        catch (Exception error) { Log.Debug($"Writing {CachePath} failed: {error.GetType().Name}"); }
    }

    /// <summary>Milliseconds for <paramref name="run"/> after one untimed run (which builds a GPU's work).</summary>
    internal static double Timed(Action run)
    {
        run();
        var watch = Stopwatch.StartNew();
        run();
        return watch.Elapsed.TotalMilliseconds;
    }
}

/// <summary>One model's session on the device its feature runs on: created again when that changes, and on the CPU
/// after the GPU fails. Callers serialize their runs.</summary>
internal sealed class DeviceSession(string path, InferenceWork work, bool varyingSizes = false)
{
    private InferenceDevice? device;
    private InferenceSession? session;

    /// <summary>Runs <paramref name="run"/> on the feature's device, and again on the CPU if the GPU fails.</summary>
    public T Run<T>(Func<InferenceSession, T> run)
    {
        var target = InferenceDevices.For(work);
        InferenceDevices.ModelsUsed();
        try { return run(For(target)); }
        catch (Exception error) when (target.IsGpu && error is not OperationCanceledException)
        {
            InferenceDevices.GpuFailed(target, error);
            return run(For(InferenceDevices.Cpu));
        }
        finally { InferenceDevices.ModelsUsed(); }
    }

    private InferenceSession For(InferenceDevice target)
    {
        if (session != null && device == target) return session;
        session?.Dispose();
        session = null;
        session = InferenceDevices.CreateSession(path, target, varyingSizes);
        device = target;
        return session;
    }

    /// <summary>Unloads the session (with <paramref name="ifIdle"/>, only if no model has been used for a while); the
    /// next run loads it again. Callers serialize this with their runs.</summary>
    public bool Release(bool ifIdle = false)
    {
        if (session == null || ifIdle && !InferenceDevices.ModelsIdle) return false;
        session.Dispose();
        session = null;
        device = null;
        return true;
    }
}
