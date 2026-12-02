using System.Diagnostics;
using System.Runtime.InteropServices;

namespace Winshot;

/// <summary>
/// Developer-only interactive checks: <c>Winshot.exe --devtest &lt;name&gt; &lt;outDir&gt;</c>.
/// They need a real desktop session (they inject input and capture the screen), so they are not part of
/// <see cref="SelfTest"/>. No user-visible UI.
/// </summary>
public static class DevTests
{
    public static void Run(string name, string outDir)
    {
        Directory.CreateDirectory(outDir);
        var report = new List<string> { $"devtest {name} session={Process.GetCurrentProcess().SessionId} {DateTime.Now:O}" };
        MessageWindow.Create();
        switch (name)
        {
            case "hotkeys":
                RunHotkeys(outDir, report);
                break;
            default:
                report.Add("unknown test");
                Finish(outDir, report);
                break;
        }
    }

    private static void Finish(string outDir, List<string> report)
    {
        File.WriteAllLines(Path.Combine(outDir, "devtest-report.txt"), report);
        Application.Current.Shutdown(0);
    }

    private static void RunHotkeys(string outDir, List<string> report)
    {
        int winShiftSFired = 0, ctrlShiftXFired = 0;
        int id1 = GlobalHotkeys.Register(0x53, GlobalHotkeys.Modifiers.Win | GlobalHotkeys.Modifiers.Shift, () => winShiftSFired++);
        int id2 = GlobalHotkeys.Register(0x58, GlobalHotkeys.Modifiers.Control | GlobalHotkeys.Modifiers.Shift, () => ctrlShiftXFired++);
        report.Add($"register Win+Shift+S -> id {id1} (hook active: {LowLevelHotkeys.IsActive})");
        report.Add($"register Ctrl+Shift+X -> id {id2}");
        var snippingBefore = SnippingProcesses();
        report.Add($"snipping processes before: {string.Join(",", snippingBefore)}");

        MainThread.AsyncAfter(0.6, () =>
        {
            // Physical-like injection (not marked), exactly what a user's key presses produce.
            SendKeys((0x5B, false), (0x10, false), (0x53, false), (0x53, true), (0x10, true), (0x5B, true));
            MainThread.AsyncAfter(1.5, () =>
            {
                report.Add($"Win+Shift+S callback fired: {winShiftSFired}");
                var after = SnippingProcesses();
                var started = after.Except(snippingBefore).ToList();
                report.Add($"snipping processes after: {string.Join(",", after)} (newly started: {string.Join(",", started)})");
                var shot = ScreenGrabber.CaptureScreen(ScreenInfo.Primary, false);
                if (shot != null) SelfTest.SavePng(shot.Image, Path.Combine(outDir, "after-win-shift-s.png"));
                report.Add($"start menu / search visible: {ForegroundDescription()}");

                // Plain Win+S must still reach Windows (Search) — we only verify we did NOT swallow it.
                int before = winShiftSFired;
                SendKeys((0x5B, false), (0x53, false), (0x53, true), (0x5B, true));
                MainThread.AsyncAfter(1.0, () =>
                {
                    report.Add($"Win+S triggered our callback: {winShiftSFired != before} (expected False)");
                    report.Add($"foreground after Win+S: {ForegroundDescription()}");
                    var shot2 = ScreenGrabber.CaptureScreen(ScreenInfo.Primary, false);
                    if (shot2 != null) SelfTest.SavePng(shot2.Image, Path.Combine(outDir, "after-win-s.png"));
                    // Close whatever Win+S opened.
                    SendKeys((0x1B, false), (0x1B, true));
                    GlobalHotkeys.UnregisterAll();
                    MainThread.AsyncAfter(0.5, () => Finish(outDir, report));
                });
            });
        });
    }

    private static List<string> SnippingProcesses() =>
        Process.GetProcesses()
            .Where(p => p.SessionId == Process.GetCurrentProcess().SessionId &&
                        (p.ProcessName.Contains("Snipping", StringComparison.OrdinalIgnoreCase) ||
                         p.ProcessName.Contains("ScreenClipping", StringComparison.OrdinalIgnoreCase)))
            .Select(p => $"{p.ProcessName}#{p.Id}").ToList();

    private static string ForegroundDescription()
    {
        var h = Native.GetForegroundWindow();
        if (h == IntPtr.Zero) return "(none)";
        Native.GetWindowThreadProcessId(h, out var pid);
        return $"{WindowList.ClassName(h)} '{WindowList.Title(h)}' ({WindowList.ProcessName((int)pid)})";
    }

    // MARK: - Input injection

    [StructLayout(LayoutKind.Sequential)]
    private struct INPUT { public uint type; public KEYBDINPUT ki; public long pad1; }

    [StructLayout(LayoutKind.Sequential)]
    private struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }

    [DllImport("user32.dll", SetLastError = true)] private static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);

    public static void SendKeys(params (ushort Vk, bool Up)[] keys)
    {
        var inputs = keys.Select(k => new INPUT
        {
            type = 1,
            ki = new KEYBDINPUT
            {
                wVk = k.Vk,
                dwFlags = (k.Up ? 0x0002u : 0u) | (k.Vk is 0x5B or 0x5C ? 0x0001u : 0u), // KEYEVENTF_EXTENDEDKEY for Win
            },
        }).ToArray();
        SendInput((uint)inputs.Length, inputs, Marshal.SizeOf<INPUT>());
    }
}
