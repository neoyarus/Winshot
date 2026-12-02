using System.Collections.Concurrent;
using System.Diagnostics;
using System.Reflection;

namespace Winshot;

/// <summary>
/// Well-known folders. macshot's "~/Library/Application Support/macshot" maps to
/// <see cref="DataDirectory"/> (%LOCALAPPDATA%\Winshot); settings live in roaming AppData.
/// </summary>
public static class AppPaths
{
    public static readonly string RoamingDataDirectory =
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "Winshot");

    /// <summary>Application Support equivalent (history, recordings, projects, caches).</summary>
    public static readonly string DataDirectory =
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Winshot");

    public static string HistoryDirectory => Ensure(Path.Combine(DataDirectory, "History"));
    public static string RecordingsDirectory => Ensure(Path.Combine(DataDirectory, "Recordings"));
    public static string VideoProjectsDirectory => Ensure(Path.Combine(DataDirectory, "VideoProjects"));
    public static string LogsDirectory => Ensure(Path.Combine(DataDirectory, "Logs"));

    /// <summary>Scratch space for in-flight work (macshot TmpScratchDirectory).</summary>
    public static string TempDirectory => Ensure(Path.Combine(Path.GetTempPath(), "Winshot"));

    /// <summary>Default save folder: the user's Pictures\Screenshots-like default (macshot: ~/Desktop or Pictures).</summary>
    public static string DefaultSaveDirectory => Environment.GetFolderPath(Environment.SpecialFolder.Desktop);

    public static string ExecutablePath => Environment.ProcessPath ?? Assembly.GetExecutingAssembly().Location;
    public static string InstallDirectory => AppContext.BaseDirectory;

    public static string Ensure(string dir)
    {
        try { Directory.CreateDirectory(dir); } catch { }
        return dir;
    }
}

public static class AppInfo
{
    public static string Version
    {
        get
        {
            var v = Assembly.GetExecutingAssembly().GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion
                    ?? Assembly.GetExecutingAssembly().GetName().Version?.ToString(3) ?? "1.0.0";
            var plus = v.IndexOf('+');
            return plus >= 0 ? v[..plus] : v;
        }
    }

    public static string Name => PlatformText.AppName;
}

/// <summary>Minimal file logger (os_log / #if DEBUG print equivalent).</summary>
public static class Log
{
    private static readonly object Lock = new();
    private static string? _path;

    private static string LogPath => _path ??= Path.Combine(AppPaths.LogsDirectory, "winshot.log");

    public static void Debug(string message) { System.Diagnostics.Debug.WriteLine(message); Write("DEBUG", message); }
    public static void Info(string message) => Write("INFO", message);
    public static void Warn(string message) => Write("WARN", message);
    public static void Error(string message, Exception? ex = null) => Write("ERROR", ex == null ? message : $"{message}: {ex}");

    private static void Write(string level, string message)
    {
        try
        {
            lock (Lock)
            {
                var fi = new FileInfo(LogPath);
                if (fi.Exists && fi.Length > 4 * 1024 * 1024)
                {
                    File.Copy(LogPath, LogPath + ".1", true);
                    File.Delete(LogPath);
                }
                File.AppendAllText(LogPath, $"{DateTime.Now:yyyy-MM-dd HH:mm:ss.fff} [{level}] {message}{Environment.NewLine}");
            }
        }
        catch { }
    }
}

/// <summary>
/// NotificationCenter.default equivalent. Names are strings (use the Swift notification names).
/// Handlers run synchronously on the posting thread, like NotificationCenter.
/// </summary>
public static class AppNotifications
{
    private static readonly ConcurrentDictionary<string, List<Action<object?>>> Observers = new();

    public static void Post(string name, object? obj = null)
    {
        if (!Observers.TryGetValue(name, out var list)) return;
        Action<object?>[] snapshot;
        lock (list) snapshot = list.ToArray();
        foreach (var h in snapshot)
        {
            try { h(obj); } catch (Exception ex) { Log.Error($"Notification handler for {name} failed", ex); }
        }
    }

    /// <summary>Post on the UI thread (DispatchQueue.main.async { post }).</summary>
    public static void PostOnMain(string name, object? obj = null) =>
        Application.Current?.Dispatcher.BeginInvoke(() => Post(name, obj));

    /// <summary>Adds an observer. Dispose the returned token to remove it.</summary>
    public static IDisposable Observe(string name, Action<object?> handler)
    {
        var list = Observers.GetOrAdd(name, _ => new List<Action<object?>>());
        lock (list) list.Add(handler);
        return new Token(() => { lock (list) list.Remove(handler); });
    }

    private sealed class Token(Action dispose) : IDisposable
    {
        private Action? _dispose = dispose;
        public void Dispose() { Interlocked.Exchange(ref _dispose, null)?.Invoke(); }
    }
}

/// <summary>Main-thread helpers (DispatchQueue.main equivalents).</summary>
public static class MainThread
{
    public static Dispatcher Dispatcher => Application.Current.Dispatcher;
    public static bool IsMain => Application.Current?.Dispatcher.CheckAccess() ?? false;

    /// <summary>DispatchQueue.main.async</summary>
    public static void Async(Action action) => Application.Current?.Dispatcher.BeginInvoke(action);

    /// <summary>DispatchQueue.main.asyncAfter(deadline: .now() + seconds)</summary>
    public static DispatcherTimer AsyncAfter(double seconds, Action action)
    {
        var timer = new DispatcherTimer(DispatcherPriority.Normal, Application.Current.Dispatcher)
        {
            Interval = TimeSpan.FromSeconds(Math.Max(0, seconds)),
        };
        timer.Tick += (_, _) => { timer.Stop(); action(); };
        timer.Start();
        return timer;
    }

    /// <summary>Runs synchronously if already on the UI thread, else invokes and waits.</summary>
    public static void Sync(Action action)
    {
        var d = Application.Current?.Dispatcher;
        if (d == null || d.CheckAccess()) action();
        else d.Invoke(action);
    }

    public static T Sync<T>(Func<T> func)
    {
        var d = Application.Current?.Dispatcher;
        if (d == null || d.CheckAccess()) return func();
        return d.Invoke(func);
    }
}

public static class Shell
{
    /// <summary>NSWorkspace.shared.open(url)</summary>
    public static void Open(string pathOrUrl)
    {
        try { Process.Start(new ProcessStartInfo(pathOrUrl) { UseShellExecute = true }); }
        catch (Exception ex) { Log.Error($"Shell.Open failed for {pathOrUrl}", ex); }
    }

    /// <summary>NSWorkspace.activateFileViewerSelecting — "Show in File Explorer".</summary>
    public static void RevealInExplorer(string path)
    {
        try
        {
            if (File.Exists(path)) Process.Start("explorer.exe", $"/select,\"{path}\"");
            else if (Directory.Exists(path)) Process.Start("explorer.exe", $"\"{path}\"");
        }
        catch (Exception ex) { Log.Error($"RevealInExplorer failed for {path}", ex); }
    }
}
