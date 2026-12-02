using System.Media;
using System.Text;

namespace Winshot;

public sealed class CaptureSound(Action<bool> start)
{
    private readonly object gate = new();
    private Task tail = Task.CompletedTask;
    public static CaptureSound Shared { get; } = new(CreatePlayer());

    public void Play() => Enqueue(false);
    public void PlayCopySound()
    {
        if (Defaults.Bool("playCopySound", true)) Play();
    }
    public void WarmUp() => Enqueue(true);

    public void Drain()
    {
        Task queued;
        lock (gate) queued = tail;
        queued.GetAwaiter().GetResult();
    }

    private void Enqueue(bool prepareOnly)
    {
        lock (gate)
            tail = tail.ContinueWith(_ =>
            {
                try { start(prepareOnly); }
                catch (Exception ex) { Log.Warn($"Capture sound failed: {ex.Message}"); }
            }, CancellationToken.None, TaskContinuationOptions.None, TaskScheduler.Default);
    }

    private static Action<bool> CreatePlayer()
    {
        SoundPlayer? player = null;
        return prepareOnly =>
        {
            if (player is null)
            {
                string path = Path.Combine(AppPaths.TempDirectory, "shutter-v1.wav");
                if (!File.Exists(path)) AtomicFile.WriteAllBytes(path, ShutterWave());
                player = new SoundPlayer(path);
                player.Load();
            }
            if (prepareOnly) return;
            player.Stop();
            player.Play();
        };
    }

    private static byte[] ShutterWave()
    {
        const int rate = 44100, samples = 4851;
        using var stream = new MemoryStream();
        using var writer = new BinaryWriter(stream, Encoding.ASCII, leaveOpen: true);
        writer.Write("RIFF"u8); writer.Write(36 + 2 * samples); writer.Write("WAVEfmt "u8);
        writer.Write(16); writer.Write((short)1); writer.Write((short)1);
        writer.Write(rate); writer.Write(rate * 2); writer.Write((short)2); writer.Write((short)16);
        writer.Write("data"u8); writer.Write(2 * samples);
        var noise = new Random(2671);
        double previous = 0;
        for (int i = 0; i < samples; i++)
        {
            double t = (double)i / rate;
            double n = noise.NextDouble() * 2 - 1;
            double click = (n - previous) * Math.Exp(-t * 115) * Math.Min(1, t * 1800);
            double returnTime = Math.Max(0, t - 0.037);
            double release = (n * 0.3 + Math.Sin(returnTime * 2600) * 0.22) *
                Math.Exp(-returnTime * 88) * Math.Min(1, returnTime * 1600);
            writer.Write((short)(8500 * (click + release)));
            previous = n;
        }
        return stream.ToArray();
    }
}
