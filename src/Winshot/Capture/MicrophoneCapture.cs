using System.Runtime.InteropServices;
using NAudio.CoreAudioApi;
using NAudio.Wave;

namespace Winshot;

public sealed class MicrophoneCapture : IDisposable
{
    private RecordingWasapiCapture? _input;

    public void Start(string? deviceID, Action<RecordingAudioSample> onSample, Action<Exception>? onFailure = null)
    {
        if (_input is not null) throw new InvalidOperationException();
        try
        {
            using var device = MicrophoneDeviceSelection.CaptureDevice(deviceID) ?? throw new InvalidOperationException();
            _input = new RecordingWasapiCapture(device.CreateAudioClient(), false, onSample, onFailure);
        }
        catch (Exception ex)
        {
            throw new InvalidOperationException(L("The selected microphone could not be started. Check its connection and Microphone permission."), ex);
        }
    }

    public Task Stop() => Task.Run(Dispose);
    public void Dispose() => Interlocked.Exchange(ref _input, null)?.Dispose();
}

internal sealed class RecordingWasapiCapture : IDisposable
{
    private readonly WaveFormat _format;
    private readonly AudioClient _client;
    private readonly AutoResetEvent _packets = new(false);
    private readonly ManualResetEvent _stop = new(false);
    private readonly Thread _thread;
    private readonly Action<RecordingAudioSample> _onSample;
    private readonly Action<Exception>? _onFailure;

    internal RecordingWasapiCapture(AudioClient client, bool loopback, Action<RecordingAudioSample> onSample,
        Action<Exception>? onFailure)
    {
        _client = client;
        _format = new WaveFormat(48000, 16, loopback ? 2 : 1);
        _onSample = onSample;
        _onFailure = onFailure;
        try
        {
            var flags = AudioClientStreamFlags.EventCallback | AudioClientStreamFlags.AutoConvertPcm |
                AudioClientStreamFlags.SrcDefaultQuality;
            if (loopback) flags |= AudioClientStreamFlags.Loopback;
            client.Initialize(AudioClientShareMode.Shared, flags, 0, 0, _format, Guid.Empty);
            client.SetEventHandle(_packets.SafeWaitHandle.DangerousGetHandle());
            client.Start();
            _thread = new Thread(Read) { IsBackground = true, Name = loopback ? "Winshot system audio" : "Winshot microphone" };
            _thread.Start();
        }
        catch
        {
            client.Dispose();
            _packets.Dispose();
            _stop.Dispose();
            throw;
        }
    }

    internal static async Task<RecordingWasapiCapture> StartSystem(Action<RecordingAudioSample> onSample, Action<Exception> onFailure)
    {
        if (OperatingSystem.IsWindowsVersionAtLeast(10, 0, 20348))
        {
            try
            {
                var client = await AudioClient.ActivateProcessLoopbackAsync((uint)Environment.ProcessId, ProcessLoopbackMode.ExcludeTargetProcessTree)
                    .ConfigureAwait(false);
                return new RecordingWasapiCapture(client, true, onSample, onFailure);
            }
            catch (Exception ex) { Log.Warn($"Process loopback unavailable: {ex.Message}"); }
        }

        using var devices = new MMDeviceEnumerator();
        using var device = devices.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia);
        return new RecordingWasapiCapture(device.CreateAudioClient(), true, onSample, onFailure);
    }

    private void Read()
    {
        try
        {
            using var capture = _client.AudioCaptureClient;
            WaitHandle[] signals = [_stop, _packets];
            while (WaitHandle.WaitAny(signals, 50) != 0)
            {
                while (!_stop.WaitOne(0) && capture.GetNextPacketSize() > 0)
                {
                    var data = capture.GetBuffer(out int frames, out var flags, out _, out long qpcTime);
                    byte[] pcm;
                    try
                    {
                        if (frames <= 0) continue;
                        pcm = new byte[checked(frames * _format.BlockAlign)];
                        if (!flags.HasFlag(AudioClientBufferFlags.Silent)) Marshal.Copy(data, pcm, 0, pcm.Length);
                    }
                    finally { capture.ReleaseBuffer(frames); }
                    if (qpcTime <= 0 || flags.HasFlag(AudioClientBufferFlags.TimestampError))
                        qpcTime = SampleBufferTiming.Ticks(RecordingClock.Now) - (long)frames * TimeSpan.TicksPerSecond / _format.SampleRate;
                    _onSample(new RecordingAudioSample(pcm, qpcTime, _format.SampleRate, _format.Channels));
                }
            }
        }
        catch (Exception ex)
        {
            if (!_stop.WaitOne(0)) _onFailure?.Invoke(ex);
        }
    }

    public void Dispose()
    {
        _stop.Set();
        _thread.Join();
        try { _client.Stop(); }
        finally
        {
            _client.Dispose();
            _packets.Dispose();
            _stop.Dispose();
        }
    }
}
