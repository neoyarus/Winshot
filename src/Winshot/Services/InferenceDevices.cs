using System.Diagnostics;
using System.Text.Json;
using Microsoft.ML.OnnxRuntime;
using Vortice.DXGI;

namespace Winshot;

/// <summary>A place to run ONNX models: the CPU, or a GPU through DirectML (by DXGI adapter index).</summary>
public sealed record InferenceDevice(string Name, int? Adapter, string Key)
{
    public bool IsGpu => Adapter != null;
}

/// <summary>
/// Where Winshot's models run. A GPU is not assumed to be faster: an old discrete card can lose to the CPU, and an
/// integrated GPU can beat an old discrete card. So the CPU and each GPU are timed once on the face search, the
/// heaviest everyday use, and the fastest is kept until the GPUs, their drivers or the processor change. Until that
/// is known, and after a GPU fails, models run on the CPU.
/// </summary>
public static class InferenceDevices
{
    public static readonly InferenceDevice Cpu = new("CPU", null, "cpu");
    // A GPU must beat the CPU by this much: it costs more memory and power, and drivers can misbehave.
    internal const double GpuAdvantage = 0.9;
    private const int TimingVersion = 1;
    private static readonly string CachePath = Path.Combine(AppPaths.DataDirectory, "inference-device.json");
    private static volatile InferenceDevice preferred = Cpu;
    private static volatile bool gpuFailed;
    private static int started;

    static InferenceDevices()
    {
        // ONNX Runtime's Windows builds send usage events to Microsoft through Windows diagnostics by default.
        try { OrtEnv.Instance().DisableTelemetryEvents(); }
        catch (Exception error) { Log.Debug($"Could not turn off ONNX Runtime telemetry: {error.GetType().Name}"); }
    }

    /// <summary>The device models run on now.</summary>
    public static InferenceDevice Preferred => gpuFailed ? Cpu : preferred;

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
        if (device.Adapter is int adapter)
        {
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

    /// <summary>Runs models on <paramref name="device"/> from now on (for tests and self-tests).</summary>
    internal static void Use(InferenceDevice device) => preferred = device;

    /// <summary>After a GPU error, models run on the CPU until Winshot restarts.</summary>
    public static void GpuFailed(InferenceDevice device, Exception error)
    {
        if (gpuFailed) return;
        gpuFailed = true;
        Log.Warn($"{device.Name} failed ({error.GetType().Name}: {error.Message}); models run on the CPU until Winshot restarts");
    }

    /// <summary>Picks the device in the background: the remembered one, or the fastest after timing each.</summary>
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

    private sealed record Choice(string Signature, string Device, string Timings);

    private static void Choose()
    {
        if (!FaceDetection.IsAvailable) return;
        var gpus = Gpus();
        if (gpus.Count == 0) return;
        string signature = Signature(gpus);
        if (Read() is { } remembered && remembered.Signature == signature)
        {
            preferred = gpus.FirstOrDefault(gpu => gpu.Key == remembered.Device) ?? Cpu;
            Log.Info($"Models run on {preferred.Name} (face search: {remembered.Timings})");
            if (preferred.IsGpu) FaceDetection.DeviceChanged();
            return;
        }
        var times = Time(gpus.Prepend(Cpu));
        if (times.Count == 0) return;
        preferred = Fastest(times);
        string timings = Describe(times);
        Write(new Choice(signature, preferred.Key, timings));
        Log.Info($"Models run on {preferred.Name} (face search on a 1920×1080 image: {timings})");
        if (preferred.IsGpu) FaceDetection.DeviceChanged();
    }

    /// <summary>Each device's face search time on a 1920×1080 image, leaving out devices that fail.</summary>
    public static List<(InferenceDevice Device, double Milliseconds)> Time(IEnumerable<InferenceDevice> devices)
    {
        var times = new List<(InferenceDevice Device, double Milliseconds)>();
        foreach (var device in devices)
        {
            try { times.Add((device, FaceDetection.Benchmark(device))); }
            catch (Exception error) { Log.Info($"{device.Name} can't run Winshot's models: {error.GetType().Name}: {error.Message}"); }
        }
        return times;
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

/// <summary>One model's session on the preferred device: created again when that changes, and on the CPU after the
/// GPU fails. Callers serialize their runs.</summary>
internal sealed class DeviceSession(string path, bool varyingSizes = false)
{
    private InferenceDevice? device;
    private InferenceSession? session;

    /// <summary>Runs <paramref name="work"/> on the preferred device, and again on the CPU if the GPU fails.</summary>
    public T Run<T>(Func<InferenceSession, T> work)
    {
        var target = InferenceDevices.Preferred;
        try { return work(For(target)); }
        catch (Exception error) when (target.IsGpu && error is not OperationCanceledException)
        {
            InferenceDevices.GpuFailed(target, error);
            return work(For(InferenceDevices.Cpu));
        }
    }

    public InferenceSession For(InferenceDevice target)
    {
        if (session != null && device == target) return session;
        session?.Dispose();
        session = null;
        session = InferenceDevices.CreateSession(path, target, varyingSizes);
        device = target;
        return session;
    }
}
