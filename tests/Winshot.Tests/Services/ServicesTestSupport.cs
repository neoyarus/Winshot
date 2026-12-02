using System.Runtime.ExceptionServices;

namespace Winshot.Tests;

[CollectionDefinition(Name, DisableParallelization = true)]
public sealed class ServicesDefaultsCollection
{
    public const string Name = "Services defaults store";
}

internal sealed class ServicesTestDirectory : IDisposable
{
    public string Root { get; } = Path.Combine(Path.GetTempPath(), $"winshot-test-{Guid.NewGuid():N}");
    public ServicesTestDirectory() => Directory.CreateDirectory(Root);
    public string At(string name) => Path.Combine(Root, name);
    public void Dispose() => Directory.Delete(Root, recursive: true);
}

internal sealed class ServicesTestDefaults : IDisposable
{
    private readonly string original = Defaults.FilePath;
    private readonly ServicesTestDirectory directory = new();

    public ServicesTestDefaults() => Defaults.UseStore(directory.At("test-settings.json"));

    public void Dispose()
    {
        Defaults.Flush();
        Defaults.UseStore(original);
        directory.Dispose();
    }
}

internal static class ServicesTestImage
{
    public static BitmapSource Solid(Color color, int width = 32, int height = 24, double dpi = 96)
    {
        var bytes = new byte[width * height * 4];
        for (int pos = 0; pos < bytes.Length; pos += 4)
        {
            bytes[pos] = color.B;
            bytes[pos + 1] = color.G;
            bytes[pos + 2] = color.R;
            bytes[pos + 3] = color.A;
        }
        return BitmapUtil.FromBgraPixels(bytes, width, height, dpi);
    }

    public static void OnSta(Action action)
    {
        ExceptionDispatchInfo? error = null;
        var thread = new Thread(() =>
        {
            try { action(); }
            catch (Exception ex) { error = ExceptionDispatchInfo.Capture(ex); }
        });
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        thread.Join();
        error?.Throw();
    }
}
