using Vortice.MediaFoundation;
using Windows.Devices.Enumeration;
using Windows.Graphics.Imaging;
using Windows.Media.Capture;
using Windows.Media.Capture.Frames;
using Windows.Media.MediaProperties;
using Windows.Security.Cryptography;

namespace Winshot;

public sealed class WebcamOverlay : Window, RecordingCameraSource
{
    private ScreenInfo _screen;
    private readonly BubbleView _view = new();
    private readonly object _captureGate = new();
    private readonly DispatcherTimer _hide;
    private Rect _constraint = new(0, 0, 120, 120), _frame = new(0, 0, 120, 120);
    private bool _draggable = true;
    private Vector? _offset;
    private WebcamPlacement.ResizeGesture? _resize;
    private Task _previewTask = Task.CompletedTask;
    private CancellationTokenSource? _preview;
    private Action<BitmapSource, double>? _tap;
    private BitmapSource? _latestImage;
    private int _renderQueued;

    public Action<Rect>? OnFrameChanged { get; set; }
    public Action<Exception>? OnPreviewFailure { get; set; }
    public Task PreviewReady { get; private set; } = Task.CompletedTask;

    public WebcamOverlay(ScreenInfo screen)
    {
        _screen = screen;
        RecordingOverlayWindow.Configure(this, false);
        Width = Height = 120;
        Content = _view;
        _hide = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1.5) };
        _hide.Tick += (_, _) => { _hide.Stop(); SetHandle(false); };
        _view.MouseEnter += (_, _) => { _hide.Stop(); SetHandle(_draggable); };
        _view.MouseLeave += (_, _) => { if (_offset is null && _resize is null) _hide.Start(); };
        _view.MouseLeftButtonDown += StartGesture;
        _view.MouseMove += UpdateGesture;
        _view.MouseLeftButtonUp += FinishGesture;
        _view.LostMouseCapture += (_, _) =>
        {
            if (_resize is null && _offset is null) return;
            _resize = null;
            _offset = null;
            PersistPlacement();
            if (!_view.IsMouseOver) _hide.Start();
        };
        _view.MouseWheel += (_, e) =>
        {
            if (!_draggable || !Keyboard.Modifiers.HasFlag(ModifierKeys.Alt)) return;
            Scale(e.Delta / 120d * 8);
            e.Handled = true;
        };
        _view.IsManipulationEnabled = true;
        _view.ManipulationDelta += (_, e) =>
        {
            if (!_draggable) return;
            Scale(_frame.Width * (e.DeltaManipulation.Scale.X - 1));
            e.Handled = true;
        };
        Closed += (_, _) => { _hide.Stop(); StopPreview(); };
    }

    /// <summary>The recording bounds and reported placement are in global physical pixels.</summary>
    public void Configure(WebcamPosition position, double size, WebcamShape shape, Rect recordingRect, Point? freeCenter = null)
    {
        _constraint = _screen.GlobalPixelToLocal(recordingRect);
        _view.Shape = shape;
        double side = WebcamPlacement.FittedSize(size, _constraint);
        var frame = freeCenter is Point normalized
            ? WebcamPlacement.Frame(WebcamPlacement.Center(normalized, _constraint), side, _constraint)
            : WebcamPlacement.CornerFrame(position, side, _constraint);
        Apply(frame, notify: false);
    }

    public void PlaceInsideSelection(Rect globalPixelRect, ScreenInfo screen)
    {
        _screen = screen;
        var shape = Enum.TryParse<WebcamShape>(Defaults.String("webcamShape"), true, out var saved) ? saved : WebcamShape.Circle;
        Configure(WebcamPlacement.SavedPosition, WebcamSizeExtensions.SavedPoints, shape, globalPixelRect,
            WebcamPlacement.SavedFreeCenter);
    }

    public void SetDraggable(bool draggable)
    {
        _draggable = draggable;
        this.SetExStyle(Native.WS_EX_TRANSPARENT, !draggable);
        if (draggable) this.ExcludeFromCapture(false);
        if (!draggable)
        {
            _view.ReleaseMouseCapture();
            SetHandle(false);
        }
    }

    private void Apply(Rect frame, bool notify = true)
    {
        _frame = frame;
        _view.Direction = WebcamPlacement.HandleDirection(frame, _constraint);
        var pixels = _screen.LocalToGlobalPixel(frame);
        this.SetPixelBounds(RecordingOverlayWindow.Pixels(pixels.Location, pixels.Width, pixels.Height));
        _view.InvalidateVisual();
        if (notify) OnFrameChanged?.Invoke(pixels);
    }

    private void StartGesture(object sender, MouseButtonEventArgs e)
    {
        if (!_draggable) return;
        _hide.Stop();
        var mouse = _screen.GlobalPixelToLocal(ScreenInfo.CursorGlobalPixel);
        if (_view.HandleVisible && _view.HandleBounds.Contains(e.GetPosition(_view)))
            _resize = new WebcamPlacement.ResizeGesture(_frame, mouse, _constraint);
        else _offset = mouse - _frame.Location;
        _view.CaptureMouse();
        e.Handled = true;
    }

    private void UpdateGesture(object sender, MouseEventArgs e)
    {
        var mouse = _screen.GlobalPixelToLocal(ScreenInfo.CursorGlobalPixel);
        if (_resize is { } resize) Apply(resize.Frame(mouse, _constraint));
        else if (_offset is Vector offset) Apply(WebcamPlacement.Clamped(new Rect(mouse - offset, _frame.Size), _constraint));
        else _view.Cursor = _view.HandleVisible && _view.HandleBounds.Contains(e.GetPosition(_view))
            ? (_view.Direction.X == _view.Direction.Y ? Cursors.SizeNWSE : Cursors.SizeNESW) : Cursors.Hand;
    }

    private void FinishGesture(object sender, MouseButtonEventArgs e)
    {
        if (_resize is null && _offset is null) return;
        if (_offset is not null && WebcamPlacement.SnapsToCorners && WebcamPlacement.SnapCorner(_frame, _constraint) is { } corner)
            Apply(WebcamPlacement.CornerFrame(corner, _frame.Width, _constraint));
        _offset = null;
        _resize = null;
        _view.ReleaseMouseCapture();
        PersistPlacement();
        if (!_view.IsMouseOver) _hide.Start();
        e.Handled = true;
    }

    private void Scale(double delta)
    {
        if (!double.IsFinite(delta) || delta == 0) return;
        Apply(WebcamPlacement.Frame(new Point(_frame.Left + _frame.Width / 2, _frame.Top + _frame.Height / 2),
            _frame.Width + delta, _constraint));
        PersistPlacement();
    }

    private void PersistPlacement()
    {
        WebcamSizeExtensions.Save(_frame.Width);
        if (WebcamPlacement.SnapCorner(_frame, _constraint, .5) is { } corner) WebcamPlacement.SaveCorner(corner);
        else if (WebcamPlacement.NormalizedCenter(_frame, _constraint) is Point free) WebcamPlacement.SaveFreeCenter(free);
    }

    private void SetHandle(bool visible)
    {
        _view.HandleVisible = visible;
        _view.InvalidateVisual();
    }

    public void StartPreview(string? deviceUID)
    {
        StopPreview();
        var previous = _previewTask;
        var generation = new CancellationTokenSource();
        var ready = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        PreviewReady = ready.Task;
        _view.SetLoading(true);
        lock (_captureGate) _preview = generation;
        _previewTask = Task.Run(async () =>
        {
            await previous.ConfigureAwait(false);
            try
            {
                var token = generation.Token;
                token.ThrowIfCancellationRequested();
                var devices = await DeviceInformation.FindAllAsync(DeviceClass.VideoCapture);
                string? id = devices.FirstOrDefault(device => device.Id.Equals(deviceUID, StringComparison.OrdinalIgnoreCase))?.Id;
                using var capture = await Dispatcher.InvokeAsync(async () =>
                {
                    token.ThrowIfCancellationRequested();
                    var instance = new MediaCapture();
                    try
                    {
                        await instance.InitializeAsync(new MediaCaptureInitializationSettings
                        {
                            StreamingCaptureMode = StreamingCaptureMode.Video, MemoryPreference = MediaCaptureMemoryPreference.Cpu,
                            SharingMode = MediaCaptureSharingMode.SharedReadOnly, VideoDeviceId = id ?? "",
                        });
                        return instance;
                    }
                    catch { instance.Dispose(); throw; }
                }).Task.Unwrap();
                token.ThrowIfCancellationRequested();
                var source = capture.FrameSources.Values.FirstOrDefault(s => s.Info.SourceKind == MediaFrameSourceKind.Color)
                    ?? throw new InvalidOperationException(L("No Camera"));
                using var reader = await capture.CreateFrameReaderAsync(source, MediaEncodingSubtypes.Bgra8);
                reader.AcquisitionMode = MediaFrameReaderAcquisitionMode.Realtime;
                var deviceFailure = new TaskCompletionSource<Exception>(TaskCreationOptions.RunContinuationsAsynchronously);
                void OnFailure(MediaCapture sender, MediaCaptureFailedEventArgs e) =>
                    deviceFailure.TrySetResult(new IOException(e.Message));
                void Arrived(MediaFrameReader sender, MediaFrameArrivedEventArgs _) => ReceiveFrame(sender, generation, deviceFailure);
                capture.Failed += OnFailure;
                reader.FrameArrived += Arrived;
                try
                {
                    var status = await reader.StartAsync();
                    if (status != MediaFrameReaderStartStatus.Success) throw new InvalidOperationException(status.ToString());
                    ready.TrySetResult();
                    Task cancelled = Task.Delay(Timeout.Infinite, token);
                    if (await Task.WhenAny(cancelled, deviceFailure.Task) == deviceFailure.Task) throw await deviceFailure.Task;
                }
                finally
                {
                    reader.FrameArrived -= Arrived;
                    capture.Failed -= OnFailure;
                    await reader.StopAsync();
                }
            }
            catch (OperationCanceledException) when (generation.IsCancellationRequested) { }
            catch (Exception ex)
            {
                if (!generation.IsCancellationRequested)
                {
                    Log.Warn($"Webcam preview unavailable: {ex.Message}");
                    _ = Dispatcher.BeginInvoke(() =>
                    {
                        lock (_captureGate)
                        {
                            if (_preview != generation) return;
                            _preview = null;
                            _tap = null;
                        }
                        generation.Dispose();
                        _view.SetLoading(false);
                        OnPreviewFailure?.Invoke(ex);
                    });
                }
            }
            finally
            {
                ready.TrySetResult();
                // StopPreview may still be about to call Cancel on this generation.
            }
        });
    }

    private void ReceiveFrame(MediaFrameReader reader, CancellationTokenSource generation, TaskCompletionSource<Exception> failure)
    {
        try
        {
            if (generation.IsCancellationRequested) return;
            using var frame = reader.TryAcquireLatestFrame();
            using var source = frame?.VideoMediaFrame?.SoftwareBitmap;
            if (source is null) return;
            using var converted = source.BitmapPixelFormat == BitmapPixelFormat.Bgra8 ? null :
                SoftwareBitmap.Convert(source, BitmapPixelFormat.Bgra8, BitmapAlphaMode.Ignore);
            var image = converted ?? source;
            int stride = checked(image.PixelWidth * 4);
            var buffer = new Windows.Storage.Streams.Buffer((uint)checked(stride * image.PixelHeight));
            image.CopyToBuffer(buffer);
            CryptographicBuffer.CopyToByteArray(buffer, out var bytes);
            var bitmap = BitmapSource.Create(image.PixelWidth, image.PixelHeight, 96, 96, PixelFormats.Bgr32, null, bytes, stride);
            bitmap.Freeze();
            double time = frame?.SystemRelativeTime?.TotalSeconds ?? RecordingClock.Now;
            Action<BitmapSource, double>? tap;
            lock (_captureGate)
            {
                if (_preview != generation) return;
                tap = _tap;
                _latestImage = bitmap;
            }
            if (Interlocked.Exchange(ref _renderQueued, 1) == 0)
                Dispatcher.BeginInvoke(() =>
                {
                    Interlocked.Exchange(ref _renderQueued, 0);
                    lock (_captureGate)
                    {
                        if (_preview != generation) return;
                        _view.Image = _latestImage;
                    }
                    _view.SetLoading(false);
                    _view.InvalidateVisual();
                });
            tap?.Invoke(bitmap, time);
        }
        catch (Exception ex) { failure.TrySetResult(ex); }
    }

    public void StopPreview()
    {
        CancellationTokenSource? generation;
        lock (_captureGate)
        {
            generation = _preview;
            _preview = null;
            _tap = null;
            _latestImage = null;
        }
        if (generation is not null)
        {
            generation.Cancel();
            _ = _previewTask.ContinueWith(_ => generation.Dispose(), TaskScheduler.Default);
        }
        _view.Image = null;
        _view.SetLoading(false);
        _view.InvalidateVisual();
    }

    public bool StartFrameTap(Action<BitmapSource, double> handler)
    {
        lock (_captureGate)
        {
            if (_preview is null || _tap is not null) return false;
            _tap = handler;
            return true;
        }
    }

    public void StopFrameTap()
    {
        lock (_captureGate) _tap = null;
    }

    public static IReadOnlyList<(string LocalizedName, string UniqueID)> AvailableCameras
    {
        get
        {
            try
            {
                using var media = new RecordingMediaFoundation();
                using var devices = MediaFactory.MFEnumVideoDeviceSources();
                var found = new List<(string LocalizedName, string UniqueID)>();
                foreach (var device in devices)
                {
                    string? id = device.GetAllocatedString(CaptureDeviceAttributeKeys.SourceTypeVidcapSymbolicLink);
                    if (!string.IsNullOrEmpty(id))
                        found.Add((device.GetAllocatedString(CaptureDeviceAttributeKeys.FriendlyName) ?? id, id));
                }
                return found;
            }
            catch (Exception ex)
            {
                Log.Debug($"Could not enumerate webcams: {ex.Message}");
                return [];
            }
        }
    }

    internal static FrameworkElement Snapshot(BitmapSource? image, WebcamShape shape) =>
        new BubbleView { Image = image, Shape = shape, HandleVisible = true, Direction = new Vector(-1, -1) };

    private sealed class BubbleView : FrameworkElement
    {
        private readonly DispatcherTimer _spinner;
        public BitmapSource? Image;
        public WebcamShape Shape;
        public bool HandleVisible;
        public Vector Direction;
        public Rect HandleBounds => new(ActualWidth / 2 + ActualWidth * .31 * Direction.X - 8,
            ActualHeight / 2 + ActualHeight * .31 * Direction.Y - 8, 16, 16);

        public BubbleView()
        {
            RenderOptions.SetBitmapScalingMode(this, BitmapScalingMode.HighQuality);
            _spinner = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(80) };
            _spinner.Tick += (_, _) => InvalidateVisual();
        }

        public void SetLoading(bool loading)
        {
            if (loading) _spinner.Start();
            else _spinner.Stop();
            InvalidateVisual();
        }

        protected override void OnRender(DrawingContext dc)
        {
            double side = Math.Min(ActualWidth, ActualHeight);
            if (side <= 1) return;
            var bounds = new Rect(0, 0, side, side);
            double radius = Shape == WebcamShape.Circle ? side / 2 : side / 5;
            var mask = new RectangleGeometry(bounds, radius, radius);
            dc.PushClip(mask);
            dc.DrawGeometry(Brushes.Black, null, mask);
            if (Image is { } image)
            {
                double scale = Math.Max(side / image.PixelWidth, side / image.PixelHeight);
                double width = image.PixelWidth * scale, height = image.PixelHeight * scale;
                dc.DrawImage(image, new Rect((side - width) / 2, (side - height) / 2, width, height));
            }
            else if (_spinner.IsEnabled)
            {
                int phase = (int)(RecordingClock.Now / .08 % 12);
                for (int i = 0; i < 12; i++)
                {
                    double angle = i * Math.PI / 6;
                    var delta = new Vector(Math.Cos(angle), Math.Sin(angle));
                    var center = new Point(side / 2, side / 2);
                    dc.DrawLine(RecordingOverlayWindow.Pen(Colors.White.WithAlpha(.15 + .07 * ((i - phase + 12) % 12)), 1.5),
                        center + delta * 4, center + delta * 7);
                }
            }
            dc.DrawGeometry(null, RecordingOverlayWindow.Pen(Colors.White.WithAlpha(.5), 2), mask);
            if (HandleVisible)
            {
                var handle = HandleBounds;
                dc.DrawEllipse(Brushes.White, RecordingOverlayWindow.Pen(Colors.Black.WithAlpha(.35), 1),
                    new Point(handle.X + 8, handle.Y + 8), 6, 6);
            }
            dc.Pop();
        }
    }
}
