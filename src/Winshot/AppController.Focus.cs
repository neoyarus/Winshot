using System.Windows.Interop;

namespace Winshot;

public sealed partial class AppController
{
    private IntPtr _previousApp;
    private IntPtr _menuPreviousApp;
    private long _focusGeneration;
    private readonly DeferredRestoration<Window> _backgroundWindowRestoration = new();

    public bool HasVisibleFloatingPanels => _thumbnailControllers.Count != 0 || _pinControllers.Count != 0;

    private static bool IsExternalWindow(IntPtr hwnd) =>
        hwnd != IntPtr.Zero && Native.GetWindowThreadProcessId(hwnd, out uint pid) != 0 &&
        pid != Environment.ProcessId && Native.IsWindowVisible(hwnd);

    private void RememberForeground()
    {
        _focusGeneration++;
        var foreground = Native.GetForegroundWindow();
        _previousApp = _menuPreviousApp != IntPtr.Zero ? _menuPreviousApp : foreground;
    }

    public void ReturnFocusIfNeeded() => ReturnFocus(forcePreviousApp: false);

    private void ReturnFocus(bool forcePreviousApp)
    {
        var previous = _previousApp;
        _previousApp = IntPtr.Zero;
        long generation = _focusGeneration;
        var token = _backgroundWindowRestoration.Schedule();
        MainThread.Async(() =>
        {
            if (generation != _focusGeneration || _quitRequested) return;
            if (!IsRecordingActive &&
                (forcePreviousApp || !Application.Current.Windows.OfType<Window>().Any(IsVisibleTitledWindow)))
            {
                if (!IsExternalWindow(previous))
                {
                    var foreground = Native.GetForegroundWindow();
                    previous = IsExternalWindow(foreground) ? foreground :
                        WindowList.Snapshot().FirstOrDefault(window => !Native.IsIconic(window.Handle))?.Handle ?? IntPtr.Zero;
                }
                ForegroundHelper.Activate(previous);
            }

            if (token is { } id && _backgroundWindowRestoration.Take(id) is { } pending)
                RestoreBackgroundWindows(pending, previous);
        });
    }

    private static bool IsVisibleTitledWindow(Window window) => window.IsVisible &&
        window.WindowStyle != WindowStyle.None && window.ShowInTaskbar && window.WindowState != WindowState.Minimized;

    private void StashBackgroundWindows()
    {
        Native.GetWindowThreadProcessId(_previousApp, out uint pid);
        Window[] hidden = pid == Environment.ProcessId ? [] :
            Application.Current.Windows.OfType<Window>().Where(IsVisibleTitledWindow).ToArray();
        _backgroundWindowRestoration.Begin(hidden);
        foreach (var window in hidden)
        {
            window.Closed += StashedWindowClosed;
            window.Hide();
        }
    }

    private void StashedWindowClosed(object? sender, EventArgs args)
    {
        if (sender is Window window) _backgroundWindowRestoration.Remove(window);
    }

    private void RestoreBackgroundWindowsNow() => RestoreBackgroundWindows(_backgroundWindowRestoration.TakeNow(), _previousApp);

    private void RestoreBackgroundWindows(IEnumerable<Window> windows, IntPtr behind)
    {
        foreach (var window in windows.Reverse())
        {
            window.Closed -= StashedWindowClosed;
            var activate = window.ShowActivated;
            window.ShowActivated = false;
            window.Show();
            window.ShowActivated = activate;
            if (IsExternalWindow(behind))
                Native.SetWindowPos(new WindowInteropHelper(window).Handle, behind, 0, 0, 0, 0,
                    Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE | Native.SWP_NOOWNERZORDER);
        }
    }
}
