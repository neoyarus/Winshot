using Vortice.Direct3D11;
using Vortice.DXGI;

namespace Winshot;

/// <summary>Converts cropped screen textures to the encoder's NV12 format without a GPU readback.</summary>
internal sealed class RecordingVideoProcessor : IDisposable
{
    private readonly ID3D11Device _device;
    private readonly ID3D11VideoDevice _video;
    private readonly ID3D11VideoContext _context;
    private readonly ID3D11VideoProcessorEnumerator _formats;
    private readonly ID3D11VideoProcessor _processor;
    private readonly Texture2DDescription _output;
    private readonly VideoProcessorStream[] _streams = new VideoProcessorStream[1];

    internal RecordingVideoProcessor(ID3D11Device device, int width, int height, int fps)
    {
        _device = device;
        _video = device.QueryInterface<ID3D11VideoDevice>();
        try
        {
            _context = device.ImmediateContext.QueryInterface<ID3D11VideoContext>();
            _formats = _video.CreateVideoProcessorEnumerator(new VideoProcessorContentDescription
            {
                InputFrameFormat = VideoFrameFormat.Progressive,
                InputWidth = (uint)width, InputHeight = (uint)height, InputFrameRate = new Rational((uint)fps, 1),
                OutputWidth = (uint)width, OutputHeight = (uint)height, OutputFrameRate = new Rational((uint)fps, 1),
                Usage = VideoUsage.PlaybackNormal
            });
            _processor = _video.CreateVideoProcessor(_formats, 0);
            _output = new Texture2DDescription(Format.NV12, (uint)width, (uint)height, 1, 1, BindFlags.RenderTarget);
            _context.VideoProcessorSetStreamFrameFormat(_processor, 0, VideoFrameFormat.Progressive);
            _context.VideoProcessorSetStreamAutoProcessingMode(_processor, 0, false);
            _context.VideoProcessorSetStreamColorSpace(_processor, 0, new VideoProcessorColorSpace { Nominal_Range = 2 });
            _context.VideoProcessorSetOutputColorSpace(_processor, new VideoProcessorColorSpace { YCbCr_Matrix = 1, Nominal_Range = 1 });
        }
        catch { Dispose(); throw; }
    }

    internal ID3D11Texture2D Convert(ID3D11Texture2D frame)
    {
        using var input = _video.CreateVideoProcessorInputView(frame, _formats, new VideoProcessorInputViewDescription
        {
            ViewDimension = VideoProcessorInputViewDimension.Texture2D
        });
        var texture = _device.CreateTexture2D(_output);
        try
        {
            using var output = _video.CreateVideoProcessorOutputView(texture, _formats, new VideoProcessorOutputViewDescription
            {
                ViewDimension = VideoProcessorOutputViewDimension.Texture2D
            });
            _streams[0] = new VideoProcessorStream { Enable = true, InputSurface = input };
            _context.VideoProcessorBlt(_processor, output, 0, _streams).CheckError();
            return texture;
        }
        catch { texture.Dispose(); throw; }
        finally { _streams[0] = default; }
    }

    public void Dispose()
    {
        _processor?.Dispose();
        _formats?.Dispose();
        _context?.Dispose();
        _video.Dispose();
    }
}
