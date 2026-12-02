namespace Winshot;

public sealed class ApplicationTerminationCoordinator
{
    public enum TerminateReply { TerminateNow, TerminateCancel }
    public bool IsWaiting { get; private set; }

    public TerminateReply Request(bool hasActiveWork, Func<Task> drain, Action terminate)
    {
        if (IsWaiting) return TerminateReply.TerminateCancel;
        if (!hasActiveWork) return TerminateReply.TerminateNow;
        IsWaiting = true;
        _ = Finish();
        return TerminateReply.TerminateCancel;

        async Task Finish()
        {
            await Task.Yield();
            try { await drain(); }
            catch (Exception ex)
            {
                Log.Error("Could not drain pending application work", ex);
                return;
            }
            finally { IsWaiting = false; }
            terminate();
        }
    }

    public static async Task DrainPendingWork()
    {
        do
        {
            await MediaExportCoordinator.Shared.WaitUntilIdle();
            await ScreenshotHistory.Shared.WaitUntilIdle();
        }
        while (MediaExportCoordinator.Shared.HasActiveJobs || ScreenshotHistory.Shared.HasPendingWrites);
    }
}
