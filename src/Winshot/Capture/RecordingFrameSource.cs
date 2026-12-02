using System.Runtime.InteropServices;
using Vortice.Direct3D;
using Vortice.Direct3D11;
using Vortice.DXGI;
using Vortice.Mathematics;
using Windows.Foundation.Metadata;
using Windows.Graphics.Capture;
using Windows.Graphics.DirectX;
using Windows.Graphics.DirectX.Direct3D11;
using WinRT;

namespace Winshot;

public delegate void RecordingFrameHandler(ReadOnlySpan<byte> bgra, int stride, long presentationTime);

public interface RecordingFrameSource : IDisposable
{
    ID3D11Device? Device { get; }
    void Start(RecordingFrameHandler onFrame, Action<Exception> onFailure);
}

internal sealed class RecordingMonitorSource : RecordingFrameSource
{
    private readonly object _gate = new();
    private readonly GraphicsCaptureItem _item;
    private readonly IDirect3DDevice _winrtDevice;
    private readonly ID3D11DeviceContext _context;
    private readonly RecordingConfiguration _configuration;
    private readonly ID3D11Texture2D _crop;
    private ID3D11Texture2D? _gpuCrop;
    internal Func<ID3D11Texture2D, long, bool>? GpuFrame { get; set; }
    private Direct3D11CaptureFramePool? _pool;
    private GraphicsCaptureSession? _session;
    private bool _captureStopped;
    private int _disposed;
    private long _nextFrame;
    private RecordingFrameHandler? _onFrame;
    private Action<Exception>? _onFailure;

    public ID3D11Device Device { get; }

    internal RecordingMonitorSource(RecordingConfiguration configuration)
    {
        if (!GraphicsCaptureSession.IsSupported())
            throw new InvalidOperationException(L("Could not find the screen to record."));

        _configuration = configuration;
        _item = CreateItem(configuration.DisplayID);
        (Device, _context) = CreateDevice();
        try
        {
            _winrtDevice = CreateWinrtDevice(Device);
            _crop = Device.CreateTexture2D(new Texture2DDescription(Format.B8G8R8A8_UNorm,
                (uint)configuration.PixelWidth, (uint)configuration.PixelHeight, 1, 1,
                BindFlags.None, ResourceUsage.Staging, CpuAccessFlags.Read));
        }
        catch
        {
            (_winrtDevice as IDisposable)?.Dispose();
            _context.Dispose();
            Device.Dispose();
            throw;
        }
    }

    internal static async Task<bool> RequestBorderless()
    {
        if (!ApiInformation.IsPropertyPresent("Windows.Graphics.Capture.GraphicsCaptureSession", "IsBorderRequired"))
            return false;
        try
        {
            var result = await GraphicsCaptureAccess.RequestAccessAsync(GraphicsCaptureAccessKind.Borderless);
            return result == Windows.Security.Authorization.AppCapabilityAccess.AppCapabilityAccessStatus.Allowed;
        }
        catch (Exception ex)
        {
            Log.Debug($"Borderless screen capture unavailable: {ex.Message}");
            return false;
        }
    }

    internal bool Borderless { get; set; }

    public void Start(RecordingFrameHandler onFrame, Action<Exception> onFailure)
    {
        _onFrame = onFrame;
        _onFailure = onFailure;
        if (GpuFrame is not null)
        {
            try
            {
                _gpuCrop = Device.CreateTexture2D(new Texture2DDescription(Format.B8G8R8A8_UNorm,
                    (uint)_configuration.PixelWidth, (uint)_configuration.PixelHeight, 1, 1,
                    BindFlags.ShaderResource | BindFlags.RenderTarget));
            }
            catch (Exception ex) { Log.Debug($"GPU encoder crop unavailable: {ex.Message}"); }
        }
        _item.Closed += ItemClosed;
        _pool = Direct3D11CaptureFramePool.CreateFreeThreaded(_winrtDevice, DirectXPixelFormat.B8G8R8A8UIntNormalized, 2, _item.Size);
        _pool.FrameArrived += FrameArrived;
        _session = _pool.CreateCaptureSession(_item);
        _session.IsCursorCaptureEnabled = !_configuration.HidesCursor;
        if (Borderless) _session.IsBorderRequired = false;

        SetMinimumUpdateInterval(_session, TimeSpan.TicksPerSecond / _configuration.FrameRate);

        _session.StartCapture();
    }

    internal void ShowCursor()
    {
        lock (_gate)
        {
            if (_captureStopped || _session is null) return;
            try { _session.IsCursorCaptureEnabled = true; }
            catch (Exception ex) { Log.Warn($"Could not restore the system cursor in the recording: {ex.Message}"); }
        }
    }

    private void ItemClosed(GraphicsCaptureItem sender, object args) =>
        _onFailure?.Invoke(new InvalidOperationException(L("Could not find the screen to record.")));

    private unsafe void FrameArrived(Direct3D11CaptureFramePool sender, object args)
    {
        lock (_gate)
        {
            if (_captureStopped) return;
            try
            {
                using var frame = sender.TryGetNextFrame();
                if (frame is null) return;
                long time = frame.SystemRelativeTime.Ticks;
                long interval = TimeSpan.TicksPerSecond / _configuration.FrameRate;
                if (time + interval / 20 < _nextFrame) return;

                var cfg = _configuration;
                int x = Math.Max(0, SafeNumerics.Int(cfg.SourceRect.X));
                int y = Math.Max(0, SafeNumerics.Int(cfg.SourceRect.Y));
                if (x + cfg.PixelWidth > frame.ContentSize.Width || y + cfg.PixelHeight > frame.ContentSize.Height)
                    throw new InvalidOperationException(L("The recording area or frame rate is invalid. Select an area on the current display and try again."));
                using var texture = GetTexture(frame.Surface);
                if (x + cfg.PixelWidth > texture.Description.Width || y + cfg.PixelHeight > texture.Description.Height)
                    throw new InvalidOperationException(L("Could not find the screen to record."));
                var box = new Box(x, y, 0, x + cfg.PixelWidth, y + cfg.PixelHeight, 1);
                _nextFrame = Math.Max(_nextFrame + interval, time + interval * 19 / 20);
                if (_gpuCrop is { } gpu)
                {
                    _context.CopySubresourceRegion(gpu, 0, 0, 0, 0, texture, 0, box);
                    if (GpuFrame?.Invoke(gpu, time) == true) return;
                    _gpuCrop = null;
                    gpu.Dispose();
                }

                _context.CopySubresourceRegion(_crop, 0, 0, 0, 0, texture, 0, box);
                _context.Map(_crop, 0, MapMode.Read, Vortice.Direct3D11.MapFlags.None, out var map).CheckError();
                try
                {
                    int stride = checked((int)map.RowPitch);
                    _onFrame?.Invoke(new ReadOnlySpan<byte>((void*)map.DataPointer, checked(stride * cfg.PixelHeight)), stride, time);
                }
                finally { _context.Unmap(_crop, 0); }
            }
            catch (Exception ex) { _onFailure?.Invoke(ex); }
        }
    }

    private static unsafe void SetMinimumUpdateInterval(GraphicsCaptureSession session, long interval)
    {
        // IGraphicsCaptureSession5 was introduced in SDK 26100. The app targets
        // 22621, so query the optional WinRT interface directly.
        var iid = new Guid("67c0ea62-1f85-5061-925a-239be0ac09cb");
        nint unknown = ((IWinRTObject)session).NativeObject.ThisPtr;
        if (Marshal.QueryInterface(unknown, in iid, out var session5) < 0) return;
        try
        {
            var set = (delegate* unmanaged[Stdcall]<nint, long, int>)(*(nint**)session5)[7];
            int status = set(session5, interval);
            if (status < 0) Log.Warn($"Windows rejected the capture interval (0x{status:X8}).");
        }
        finally { Marshal.Release(session5); }
    }

    private static GraphicsCaptureItem CreateItem(nint monitor)
    {
        var factory = ActivationFactory.Get("Windows.Graphics.Capture.GraphicsCaptureItem");
        var interop = factory.AsInterface<RecordingNative.GraphicsCaptureItemInterop>();
        var iid = new Guid("79c3f95b-31f7-4ec2-a464-632ef5d30760");
        Marshal.ThrowExceptionForHR(interop.CreateForMonitor(monitor, ref iid, out var item));
        try { return GraphicsCaptureItem.FromAbi(item); }
        finally { Marshal.Release(item); }
    }

    private static IDirect3DDevice CreateWinrtDevice(ID3D11Device device)
    {
        using var dxgi = device.QueryInterface<IDXGIDevice>();
        Marshal.ThrowExceptionForHR(RecordingNative.CreateDirect3D11DeviceFromDXGIDevice(dxgi.NativePointer, out var ptr));
        try { return MarshalInterface<IDirect3DDevice>.FromAbi(ptr); }
        finally { Marshal.Release(ptr); }
    }

    private static unsafe ID3D11Texture2D GetTexture(IDirect3DSurface surface)
    {
        using var surfaceReference = MarshalInterface<IDirect3DSurface>.CreateMarshaler(surface);
        var accessIid = typeof(RecordingNative.Direct3DDxgiInterfaceAccess).GUID;
        Marshal.ThrowExceptionForHR(Marshal.QueryInterface(MarshalInterface<IDirect3DSurface>.GetAbi(surfaceReference), in accessIid, out var access));
        try
        {
            var iid = typeof(ID3D11Texture2D).GUID;
            nint ptr = 0;
            var getInterface = (delegate* unmanaged[Stdcall]<nint, Guid*, nint*, int>)(*(nint**)access)[3];
            Marshal.ThrowExceptionForHR(getInterface(access, &iid, &ptr));
            return new ID3D11Texture2D(ptr);
        }
        finally { Marshal.Release(access); }
    }

    internal static (ID3D11Device Device, ID3D11DeviceContext Context) CreateDevice(bool warp = false)
    {
        D3D11.D3D11CreateDevice(null, warp ? DriverType.Warp : DriverType.Hardware, DeviceCreationFlags.BgraSupport |
            (warp ? DeviceCreationFlags.None : DeviceCreationFlags.VideoSupport), [FeatureLevel.Level_11_1, FeatureLevel.Level_11_0], out var device, out _, out var context).CheckError();
        using var multi = device.QueryInterface<ID3D11Multithread>();
        multi.SetMultithreadProtected(true);
        return (device, context);
    }

    internal void StopCapture()
    {
        lock (_gate)
        {
            if (_captureStopped) return;
            _captureStopped = true;
        }
        _item.Closed -= ItemClosed;
        if (_pool is not null) _pool.FrameArrived -= FrameArrived;
        try { _session?.Dispose(); }
        finally { _pool?.Dispose(); }
    }

    public void Dispose()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        try { StopCapture(); }
        finally
        {
            _crop.Dispose();
            _gpuCrop?.Dispose();
            (_winrtDevice as IDisposable)?.Dispose();
            _context.Dispose();
            Device.Dispose();
        }
    }
}
