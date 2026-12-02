using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace Winshot;

internal sealed class RecordingPowerRequest : IDisposable
{
    private readonly SafeFileHandle _handle;
    private const int SystemRequired = 1;

    internal RecordingPowerRequest()
    {
        nint reason = Marshal.StringToHGlobalUni(L("Screen recording"));
        try
        {
            var context = new RecordingNative.PowerReasonContext { Flags = 1, Reason = reason };
            _handle = RecordingNative.PowerCreateRequest(in context);
            if (!_handle.IsInvalid && !RecordingNative.PowerSetRequest(_handle, SystemRequired))
                Log.Debug("The recording could not set the system idle-sleep request.");
        }
        finally { Marshal.FreeHGlobal(reason); }
    }

    public void Dispose()
    {
        if (!_handle.IsInvalid && !_handle.IsClosed) RecordingNative.PowerClearRequest(_handle, SystemRequired);
        _handle.Dispose();
    }
}

internal static partial class RecordingNative
{
    // REASON_CONTEXT's union includes a larger detailed-reason layout.
    [StructLayout(LayoutKind.Explicit, Size = 32)]
    internal struct PowerReasonContext
    {
        [FieldOffset(0)] public uint Version;
        [FieldOffset(4)] public uint Flags;
        [FieldOffset(8)] public nint Reason;
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    internal static extern SafeFileHandle PowerCreateRequest(in PowerReasonContext context);
    [DllImport("kernel32.dll", SetLastError = true)]
    internal static extern bool PowerSetRequest(SafeFileHandle handle, int request);
    [DllImport("kernel32.dll", SetLastError = true)]
    internal static extern bool PowerClearRequest(SafeFileHandle handle, int request);
}
