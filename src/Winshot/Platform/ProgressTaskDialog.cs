using System.Runtime.InteropServices;

namespace Winshot;

/// <summary>
/// Native Task Dialog with a progress bar and a Cancel button that runs a background job
/// (Sparkle's "Downloading update…" window). Returns when the job finishes or the user cancels.
/// </summary>
public static class ProgressTaskDialog
{
    public enum Outcome { Completed, Cancelled, Failed }

    public static (Outcome Outcome, Exception? Error) Run(string message, string detail,
        Func<IProgress<double>, CancellationToken, Task> job)
    {
        using var cancellation = new CancellationTokenSource();
        double fraction = 0;
        var progress = new Progress<double>(value => Volatile.Write(ref fraction, Math.Clamp(value, 0, 1)));
        Task? running = null;
        bool closingBecauseDone = false;

        TaskDialogCallback callback = (hwnd, msg, wParam, lParam, _) =>
        {
            switch (msg)
            {
                case TDN_CREATED:
                    Native.SendMessage(hwnd, TDM_SET_PROGRESS_BAR_RANGE, IntPtr.Zero, (IntPtr)(1000 << 16));
                    running = Task.Run(() => job(new SyncProgress(v => Volatile.Write(ref fraction, Math.Clamp(v, 0, 1))), cancellation.Token));
                    break;
                case TDN_TIMER:
                    Native.SendMessage(hwnd, TDM_SET_PROGRESS_BAR_POS, (IntPtr)(int)(Volatile.Read(ref fraction) * 1000), IntPtr.Zero);
                    if (running is { IsCompleted: true } && !closingBecauseDone)
                    {
                        closingBecauseDone = true;
                        Native.PostMessage(hwnd, TDM_CLICK_BUTTON, (IntPtr)IDCANCEL, IntPtr.Zero);
                    }
                    break;
                case TDN_BUTTON_CLICKED:
                    if (!closingBecauseDone) cancellation.Cancel();
                    break;
            }
            return 0;
        };

        var config = new TASKDIALOGCONFIG
        {
            cbSize = (uint)Marshal.SizeOf<TASKDIALOGCONFIG>(),
            hwndParent = IntPtr.Zero,
            dwFlags = TDF_SHOW_PROGRESS_BAR | TDF_CALLBACK_TIMER | TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW,
            dwCommonButtons = TDCBF_CANCEL_BUTTON,
            pszWindowTitle = PlatformText.AppName,
            pszMainInstruction = message,
            pszContent = string.IsNullOrEmpty(detail) ? null : detail,
            pfCallback = Marshal.GetFunctionPointerForDelegate(callback),
        };
        int hr = TaskDialogIndirect(ref config, out _, out _, out _);
        GC.KeepAlive(callback);

        if (hr != 0)
        {
            // No task dialog available: run without UI.
            running ??= Task.Run(() => job(progress, cancellation.Token));
        }
        try
        {
            if (running == null) return (Outcome.Cancelled, null);
            if (!closingBecauseDone) cancellation.Cancel();
            running.Wait();
            return cancellation.IsCancellationRequested && !closingBecauseDone ? (Outcome.Cancelled, null) : (Outcome.Completed, null);
        }
        catch (AggregateException ex) when (ex.InnerException is OperationCanceledException)
        {
            return (Outcome.Cancelled, null);
        }
        catch (AggregateException ex)
        {
            return (Outcome.Failed, ex.InnerException ?? ex);
        }
    }

    private sealed class SyncProgress(Action<double> report) : IProgress<double>
    {
        public void Report(double value) => report(value);
    }

    // MARK: - Interop

    private const int WM_USER = 0x0400;
    private const int TDM_CLICK_BUTTON = WM_USER + 102;
    private const int TDM_SET_PROGRESS_BAR_RANGE = WM_USER + 105;
    private const int TDM_SET_PROGRESS_BAR_POS = WM_USER + 106;
    private const uint TDN_CREATED = 0, TDN_BUTTON_CLICKED = 2, TDN_TIMER = 4;
    private const int IDCANCEL = 2;
    private const int TDF_ALLOW_DIALOG_CANCELLATION = 0x0008, TDF_SHOW_PROGRESS_BAR = 0x0200, TDF_CALLBACK_TIMER = 0x0800,
        TDF_POSITION_RELATIVE_TO_WINDOW = 0x1000;
    private const int TDCBF_CANCEL_BUTTON = 0x0008;

    [UnmanagedFunctionPointer(CallingConvention.StdCall)]
    private delegate int TaskDialogCallback(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam, IntPtr refData);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode, Pack = 1)]
    private struct TASKDIALOGCONFIG
    {
        public uint cbSize;
        public IntPtr hwndParent;
        public IntPtr hInstance;
        public int dwFlags;
        public int dwCommonButtons;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszWindowTitle;
        public IntPtr hMainIcon;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszMainInstruction;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszContent;
        public uint cButtons;
        public IntPtr pButtons;
        public int nDefaultButton;
        public uint cRadioButtons;
        public IntPtr pRadioButtons;
        public int nDefaultRadioButton;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszVerificationText;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszExpandedInformation;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszExpandedControlText;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszCollapsedControlText;
        public IntPtr hFooterIcon;
        [MarshalAs(UnmanagedType.LPWStr)] public string? pszFooter;
        public IntPtr pfCallback;
        public IntPtr lpCallbackData;
        public uint cxWidth;
    }

    [DllImport("comctl32.dll", CharSet = CharSet.Unicode, EntryPoint = "TaskDialogIndirect")]
    private static extern int TaskDialogIndirect(ref TASKDIALOGCONFIG pTaskConfig, out int pnButton, out int pnRadioButton, out bool pfVerificationFlagChecked);
}
