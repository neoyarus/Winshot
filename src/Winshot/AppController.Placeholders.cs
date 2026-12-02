using System.Diagnostics;

namespace Winshot;

// TEMPORARY: placeholder bodies for AppDelegate behaviour that is being ported in parallel.
// The integration step replaces this file with the real AppController.*.cs partials.
public sealed partial class AppController
{
    public bool IsRecordingActive => false;

    private void OnDidFinishLaunching(string[] args) { }
    private void OnWillTerminate() { }
    private bool ApplicationShouldTerminate() => true;
    private void MenuWillOpen() { }
    private void StopRecordingFromStatusItem() { }
    private void ScreenParametersDidChange() { }
    private void SystemDidWake() { }
    private void HandleOpenArguments(string[] args) => Log.Info("Open: " + string.Join(", ", args));

    private int _captureHotkey;

    private void RegisterHotkey()
    {
        // Ctrl+Shift+X → Capture Area (macshot default Cmd+Shift+X).
        _captureHotkey = GlobalHotkeys.Register(0x58, GlobalHotkeys.Modifiers.Control | GlobalHotkeys.Modifiers.Shift, CaptureScreen);
    }

    private string? MenuShortcut(string slot) => slot == HotkeySlotName.CaptureArea ? "Ctrl+Shift+X" : null;

    private List<NativeMenuItem> BuildHistoryMenu() => [new NativeMenuItem(L("No recent captures")) { IsEnabled = false }];

    private void CaptureScreen()
    {
        var sw = Stopwatch.StartNew();
        var shots = ScreenGrabber.CaptureAllScreens();
        Log.Info($"Captured {shots.Count} screen(s) in {sw.ElapsedMilliseconds} ms: {string.Join("; ", shots.Select(s => s.Screen))}");
    }

    private void CaptureFullScreen() => CaptureScreen();
    private void CaptureOCR() { }
    private void QuickCapture() { }
    private void CaptureLastArea() { }
    private void ScrollCapture() { }
    private void RecordArea() { }
    private void RecordGIF() { }
    private void RecordFullScreen() { }
    private void ShowHistoryOverlay() { }
    private void OpenImageFromMenu() { }
    private void OpenVideoFromMenu() { }
    private void ShowRecordingsInFinder() => Shell.Open(AppPaths.RecordingsDirectory);
    private void OpenImageFromClipboard() { }
    private void PinFromClipboard() { }
    public void OpenSettings() { }
    private void CheckForUpdates() { }
}
