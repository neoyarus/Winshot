using System.Diagnostics;

namespace Winshot;

internal static class UpdaterSelfTest
{
    /// <summary>
    /// Shows the update download dialog twice on the desktop (a job that completes, then one that fails).
    /// Needs an interactive session; skipped in a service session.
    /// </summary>
    [SelfTestCheck("updater.progressdialog")]
    public static string ProgressDialog(string outDir)
    {
        if (Process.GetCurrentProcess().SessionId == 0) return "skipped (no interactive desktop)";
        var sw = Stopwatch.StartNew();
        var (done, _) = ProgressTaskDialog.Run("Downloading update…", "Winshot self-test", async (progress, token) =>
        {
            for (int i = 1; i <= 15; i++)
            {
                await Task.Delay(100, token);
                progress.Report(i / 15.0);
            }
        });
        if (done != ProgressTaskDialog.Outcome.Completed) throw new InvalidOperationException($"Expected Completed, got {done}");
        var (failed, error) = ProgressTaskDialog.Run("Downloading update…", "Winshot self-test", async (_, token) =>
        {
            await Task.Delay(300, token);
            throw new IOException("simulated network failure");
        });
        if (failed != ProgressTaskDialog.Outcome.Failed || error is not IOException)
            throw new InvalidOperationException($"Expected Failed with IOException, got {failed} {error?.GetType().Name}");
        return $"completed and failed outcomes reported correctly in {sw.ElapsedMilliseconds} ms";
    }
}
