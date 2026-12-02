using System.Globalization;
using System.Speech.Recognition;
using NAudio.Wave;

namespace Winshot;

public static class VideoCaptionTranscriber
{
    public const double ChunkDuration = 50;

    public static Task<List<CaptionTimeline.Word>> Transcribe(string asset, VideoSourceSnapshot lease,
        CancellationToken cancellationToken = default)
    {
        var retained = lease.Retain();
        return Task.Run(async () =>
        {
            using (retained)
            {
                cancellationToken.ThrowIfCancellationRequested();
                return await Run(asset, cancellationToken).ConfigureAwait(false);
            }
        });
    }

    public static Task<List<CaptionTimeline.Word>> Transcribe(PreparedVideoSource source, CancellationToken cancellationToken = default) =>
        Transcribe(source.Asset, source.Snapshot, cancellationToken);

    private static async Task<List<CaptionTimeline.Word>> Run(string asset, CancellationToken cancellation)
    {
        var metadata = StudioMedia.ReadMetadata(asset, cancellation, inspectCadence: false);
        if (metadata.AudioStreams.Length == 0) throw new InvalidOperationException(L("This recording has no audio to transcribe."));
        using var engine = Recognizer();
        const int samplesPerSecond = 16000;
        var readers = new List<StudioAudioReader>();
        string directory = Path.Combine(AppPaths.TempDirectory, $"captions-{Guid.NewGuid():N}");
        Directory.CreateDirectory(directory);
        string path = Path.Combine(directory, "chunk.wav");
        var words = new List<CaptionTimeline.Word>();
        try
        {
            foreach (int stream in metadata.AudioStreams) readers.Add(new StudioAudioReader(asset, stream));
            for (double start = 0; start < metadata.Duration - 0.05; start += ChunkDuration)
            {
                cancellation.ThrowIfCancellationRequested();
                double length = Math.Min(ChunkDuration, metadata.Duration - start);
                int durationSamples = (int)Math.Ceiling(length * samplesPerSecond);
                using (var wave = new WaveFileWriter(path, new WaveFormat(samplesPerSecond, 16, 1)))
                {
                    var buffer = new byte[samplesPerSecond * 2];
                    for (int offset = 0; offset < durationSamples;)
                    {
                        cancellation.ThrowIfCancellationRequested();
                        int count = Math.Min(samplesPerSecond, durationSamples - offset);
                        for (int i = 0; i < count; i++)
                        {
                            double time = start + (double)(offset + i) / samplesPerSecond;
                            int mix = 0;
                            foreach (var reader in readers)
                            {
                                var (left, right) = reader.Sample(time, cancellation);
                                mix += (left + right) / 2;
                            }
                            short value = (short)Math.Clamp(mix, short.MinValue, short.MaxValue);
                            System.Buffers.Binary.BinaryPrimitives.WriteInt16LittleEndian(buffer.AsSpan(i * 2), value);
                        }
                        wave.Write(buffer, 0, count * 2);
                        offset += count;
                    }
                }
                words.AddRange(await Recognize(engine, path, start, cancellation).ConfigureAwait(false));
            }
            return words.OrderBy(w => w.Start).ToList();
        }
        finally
        {
            foreach (var reader in readers) reader.Dispose();
            try { File.Delete(path); Directory.Delete(directory); }
            catch (IOException e) { Log.Debug(e.Message); }
            catch (UnauthorizedAccessException e) { Log.Debug(e.Message); }
        }
    }

    private static SpeechRecognitionEngine Recognizer()
    {
        try
        {
            var available = SpeechRecognitionEngine.InstalledRecognizers();
            var culture = CultureInfo.CurrentUICulture;
            var match = available.FirstOrDefault(i => i.Culture.Equals(culture)) ??
                available.FirstOrDefault(i => i.Culture.TwoLetterISOLanguageName == culture.TwoLetterISOLanguageName);
            if (match is not null)
            {
                var engine = new SpeechRecognitionEngine(match);
                try { engine.LoadGrammar(new DictationGrammar()); return engine; }
                catch { engine.Dispose(); throw; }
            }
        }
        catch (Exception e) when (e is InvalidOperationException or PlatformNotSupportedException or System.Runtime.InteropServices.COMException)
        {
            Log.Debug(e.Message);
        }
        string message = L("On-device speech recognition isn't available for your language on this Mac.")
            .Replace("this Mac", "this PC", StringComparison.Ordinal);
        throw new InvalidOperationException(message);
    }

    private static async Task<List<CaptionTimeline.Word>> Recognize(SpeechRecognitionEngine engine, string path,
        double offset, CancellationToken cancellation)
    {
        var words = new List<CaptionTimeline.Word>();
        var done = new TaskCompletionSource<RecognizeCompletedEventArgs>(TaskCreationOptions.RunContinuationsAsynchronously);
        void Recognized(object? sender, SpeechRecognizedEventArgs e)
        {
            var phrase = e.Result.Audio;
            if (phrase is null) return;
            int index = 0;
            foreach (var word in e.Result.Words)
            {
                var audio = e.Result.GetAudioForWordRange(word, word);
                // The word-range position is relative to its recognized phrase.
                double start = offset + phrase.AudioPosition.TotalSeconds + (audio?.AudioPosition.TotalSeconds ?? 0);
                double duration = audio?.Duration.TotalSeconds ?? 0;
                string text = word.Text;
                if (++index == e.Result.Words.Count && e.Result.Text.Length > 0 &&
                    ".!?".Contains(e.Result.Text[^1]) && !text.EndsWith(e.Result.Text[^1]))
                    text += e.Result.Text[^1];
                words.Add(new(text, start, start + duration));
            }
        }
        void Completed(object? sender, RecognizeCompletedEventArgs e) => done.TrySetResult(e);
        engine.SetInputToWaveFile(path);
        engine.SpeechRecognized += Recognized;
        engine.RecognizeCompleted += Completed;
        try
        {
            cancellation.ThrowIfCancellationRequested();
            engine.RecognizeAsync(RecognizeMode.Multiple);
            using var stop = cancellation.Register(() =>
            {
                try { engine.RecognizeAsyncCancel(); }
                catch (InvalidOperationException) { }
            });
            var completion = await done.Task.ConfigureAwait(false);
            cancellation.ThrowIfCancellationRequested();
            if (completion.Error is { } error) throw error;
            return words;
        }
        finally
        {
            engine.SpeechRecognized -= Recognized;
            engine.RecognizeCompleted -= Completed;
            engine.SetInputToNull();
        }
    }
}
