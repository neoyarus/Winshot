using System.Runtime;

namespace Winshot;

/// <summary>
/// Process entry (macshot main.swift + NSApplication). Winshot is a tray-resident app with no main
/// window (LSUIElement). Startup: single-instance check → message window → <see cref="AppController"/>.
/// </summary>
public partial class App : Application
{
    private static Mutex? _instanceMutex;

    protected override void OnStartup(StartupEventArgs e)
    {
        // Keep the capture path hot: JIT profile + sustained low latency GC while resident.
        try
        {
            ProfileOptimization.SetProfileRoot(AppPaths.Ensure(Path.Combine(AppPaths.DataDirectory, "Profile")));
            ProfileOptimization.StartProfile("startup.profile");
        }
        catch { }

        var args = e.Args;
        if (args.Length > 0 && args[0] == "--selftest")
        {
            var outDir = args.Length > 1 ? args[1] : Path.Combine(AppPaths.TempDirectory, "selftest");
            if (args.Length > 2) SelfTest.Filter = args[2];
            int failures = SelfTest.Run(outDir);
            Shutdown(failures);
            return;
        }
#if DEVTOOLS
        if (args.Length > 0 && args[0] == "--devtest")
        {
            base.OnStartup(e);
            DevTests.Run(args.Length > 1 ? args[1] : "", args.Length > 2 ? args[2] : Path.Combine(AppPaths.TempDirectory, "devtest"), args.Skip(3).ToArray());
            return;
        }
#endif
        _instanceMutex = new Mutex(true, @"Local\Winshot.SingleInstance.{0B5F3C1A-7B0C-4D8E-9F1E-5A4C2D7E9B13}", out bool createdNew);
        if (!createdNew && !ClaimOrForward(args))
        {
            Shutdown();
            return;
        }

        base.OnStartup(e);
        DispatcherUnhandledException += (_, ex) =>
        {
            Log.Error("Unhandled UI exception", ex.Exception);
            ex.Handled = true;
        };
        AppDomain.CurrentDomain.UnhandledException += (_, ex) => Log.Error("Unhandled exception", ex.ExceptionObject as Exception);
        TaskScheduler.UnobservedTaskException += (_, ex) => { Log.Error("Unobserved task exception", ex.Exception); ex.SetObserved(); };

        var messageWindow = MessageWindow.Create();
        SystemAppearance.AllowDarkMenus(messageWindow.Handle);
        messageWindow.CopyDataReceived += payload =>
        {
            string[] forwarded;
            try { forwarded = JsonSerializer.Deserialize<string[]>(payload) ?? []; }
            catch (JsonException) { forwarded = payload.Split('\n'); }
            AppController.Shared.HandleExternalCommand(forwarded);
        };

        AppController.Shared.ApplicationDidFinishLaunching(args);
    }

    private static bool ClaimOrForward(string[] args)
    {
        var deadline = System.Diagnostics.Stopwatch.StartNew();
        var relaunch = RelaunchHandoff.IsRelaunch(args);
        var payload = JsonSerializer.Serialize(args.Length > 0
            ? args.Select(AppController.PrepareForwardedArgument).ToArray()
            : ["--reopen"]);
        do
        {
            try
            {
                if (_instanceMutex!.WaitOne(TimeSpan.FromMilliseconds(50))) return true;
            }
            catch (AbandonedMutexException) { return true; }
            if (!relaunch && MessageWindow.SendToRunningInstance(payload)) return false;
        }
        while (deadline.Elapsed < TimeSpan.FromSeconds(8));
        return false;
    }

    protected override void OnSessionEnding(SessionEndingCancelEventArgs e)
    {
        base.OnSessionEnding(e);
        if (!e.Cancel) e.Cancel = !AppController.Shared.ApplicationShouldTerminate();
    }

    protected override void OnExit(ExitEventArgs e)
    {
        try { AppController.Shared.ApplicationWillTerminate(); } catch (Exception ex) { Log.Error("Terminate failed", ex); }
        Defaults.Flush();
        try { _instanceMutex?.ReleaseMutex(); } catch (ApplicationException) { }
        _instanceMutex?.Dispose();
        base.OnExit(e);
    }
}

/// <summary>Lets a "Restart Winshot" replacement pass the single-instance check (RelaunchHandoff.swift).</summary>
public static class RelaunchHandoff
{
    public const string Argument = "--relaunch-handoff";
    public static bool IsRelaunch(string[] args) => args.Contains(Argument);

    /// <summary>Starts a fresh instance, then quits this one (AppDelegate.relaunchApp).</summary>
    public static void RelaunchApp()
    {
        AppController.Shared.RequestQuit(() =>
        {
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(AppPaths.ExecutablePath, Argument) { UseShellExecute = false });
        });
    }
}
