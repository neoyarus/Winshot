using NAudio.CoreAudioApi;

namespace Winshot;

public static class MicrophoneDeviceSelection
{
    public static bool IsTemporaryDefaultDevice(string id) => id.StartsWith("CADefaultDeviceAggregate", StringComparison.Ordinal);
    public static string? PersistentDeviceID(string? id) => string.IsNullOrEmpty(id) || IsTemporaryDefaultDevice(id) ? null : id;

    public static Device? Resolve<Device>(string? savedID, Func<string, Device?> lookup, Func<Device?> defaultDevice)
        where Device : class => PersistentDeviceID(savedID) is { } id ? lookup(id) : defaultDevice();

    public static MMDevice? CaptureDevice(string? savedID)
    {
        using var devices = new MMDeviceEnumerator();
        return Resolve(savedID, id =>
        {
            var device = devices.GetDevice(id);
            if (device.State == DeviceState.Active && device.DataFlow == DataFlow.Capture) return device;
            device.Dispose();
            return null;
        }, () => devices.GetDefaultAudioEndpoint(DataFlow.Capture, Role.Multimedia));
    }

    public static IReadOnlyList<(string ID, string Name)> Devices()
    {
        using var devices = new MMDeviceEnumerator();
        return devices.EnumerateAudioEndPoints(DataFlow.Capture, DeviceState.Active).Select(device =>
        {
            using (device) return (device.ID, device.FriendlyName);
        }).ToArray();
    }

    public static void RepairLegacyPreference()
    {
        if (Defaults.String("selectedMicDeviceUID") is { } id && IsTemporaryDefaultDevice(id))
            Defaults.Remove("selectedMicDeviceUID");
    }

    public static MicrophoneCapture ConfigureLevelMeter(string? savedID, Action<float> onLevel)
    {
        var capture = new MicrophoneCapture();
        capture.Start(savedID, sample =>
        {
            var pcm = System.Runtime.InteropServices.MemoryMarshal.Cast<byte, short>(sample.Data);
            float peak = 0;
            foreach (int value in pcm) peak = Math.Max(peak, Math.Abs(value) / 32768f);
            onLevel(peak);
        });
        return capture;
    }
}
