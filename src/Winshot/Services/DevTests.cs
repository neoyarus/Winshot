#if DEVTOOLS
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
    public static void Run(string name, string outDir, string[]? extra = null)
    {
        extra ??= [];
        Directory.CreateDirectory(outDir);
        var report = new List<string> { $"devtest {name} session={Process.GetCurrentProcess().SessionId} {DateTime.Now:O}" };
        MessageWindow.Create();
        switch (name)
        {
            case "hotkeys":
                RunHotkeys(outDir, report);
                break;
            case "printscreen":
                RunPrintScreenRegistration(report);
                Finish(outDir, report);
                break;
            case "capture":
                RunCapture(outDir, report);
                break;
            case "menu":
                RunMenu(outDir, report);
                break;
            case "capturebench":
                RunCaptureBench(outDir, report);
                break;
            // UI driving helpers (global pixel coordinates):
            //   shot <file>            all monitors → <outDir>/<file>-<n>.png
            //   drag x1 y1 x2 y2       left-button drag
            //   click x y [right]      click
            //   keys k1 k2 ...         e.g. "esc", "ctrl+c", "shift+a", "enter", "t"
            //   move x y               move the pointer
            case "shot":
                for (int i = 0; i < ScreenInfo.All.Count; i++)
                {
                    var c = ScreenGrabber.CaptureScreen(ScreenInfo.All[i], false);
                    if (c != null) SelfTest.SavePng(c.Image, Path.Combine(outDir, $"{(extra.Length > 0 ? extra[0] : "shot")}-{i}.png"));
                }
                report.Add($"foreground: {ForegroundDescription()}");
                Finish(outDir, report);
                break;
            case "windows":
                foreach (var w in WindowList.Snapshot(includeOwnProcess: true)
                             .Where(w => w.AppName.Contains("Winshot", StringComparison.OrdinalIgnoreCase) && w.ProcessId != Environment.ProcessId))
                    report.Add($"{w.ClassName} '{w.Title}' {w.PixelFrame} topmost={w.IsTopmost}");
                Finish(outDir, report);
                break;
            case "drag":
                Drag(int.Parse(extra[0]), int.Parse(extra[1]), int.Parse(extra[2]), int.Parse(extra[3]));
                MainThread.AsyncAfter(0.3, () => Finish(outDir, report));
                break;
            case "click":
                Click(int.Parse(extra[0]), int.Parse(extra[1]), extra.Length > 2 && extra[2] == "right");
                MainThread.AsyncAfter(0.3, () => Finish(outDir, report));
                break;
            case "move":
                Native.SetCursorPos(int.Parse(extra[0]), int.Parse(extra[1]));
                MainThread.AsyncAfter(0.2, () => Finish(outDir, report));
                break;
            case "keys":
                foreach (var chord in extra) { Chord(chord); Thread.Sleep(120); }
                MainThread.AsyncAfter(0.3, () => Finish(outDir, report));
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

    /// <summary>PrtScn is claimed by the hook and, when free, registered normally too; unregistering releases both.
    /// Injects no input.</summary>
    private static void RunPrintScreenRegistration(List<string> report)
    {
        const int probeId = 0x4FFF;
        int id = GlobalHotkeys.Register(HotkeyManager.PrintScreenKey, GlobalHotkeys.Modifiers.None, () => { });
        report.Add($"register PrtScn -> id {id} (hook active: {LowLevelHotkeys.IsActive}, also registered: {GlobalHotkeys.IsAlsoRegistered(id)})");
        bool takenWhileHeld = !Native.RegisterHotKey(MessageWindow.Shared.Handle, probeId, (uint)GlobalHotkeys.Modifiers.NoRepeat, HotkeyManager.PrintScreenKey);
        if (!takenWhileHeld) Native.UnregisterHotKey(MessageWindow.Shared.Handle, probeId);
        report.Add($"another registration refused while held: {takenWhileHeld} (Win32 error {Marshal.GetLastWin32Error()})");
        GlobalHotkeys.Unregister(id);
        bool freeAfter = Native.RegisterHotKey(MessageWindow.Shared.Handle, probeId, (uint)GlobalHotkeys.Modifiers.NoRepeat, HotkeyManager.PrintScreenKey);
        if (freeAfter) Native.UnregisterHotKey(MessageWindow.Shared.Handle, probeId);
        report.Add($"free again after unregister: {freeAfter} (hook active: {LowLevelHotkeys.IsActive})");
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

    private static void RunCapture(string outDir, List<string> report)
    {
        foreach (var s in ScreenInfo.All) report.Add($"screen {s}");
        var times = new List<double>();
        for (int i = 0; i < 6; i++)
        {
            var sw = Stopwatch.StartNew();
            var shots = ScreenGrabber.CaptureAllScreens(false);
            sw.Stop();
            times.Add(sw.Elapsed.TotalMilliseconds);
            if (i == 0)
                for (int k = 0; k < shots.Count; k++)
                    report.Add($"  shot {k}: {shots[k].Image.PixelWidth}x{shots[k].Image.PixelHeight} dpi {shots[k].Image.DpiX:0}");
        }
        report.Add($"capture all screens ms: {string.Join(", ", times.Select(t => t.ToString("0.0")))} (first includes warm-up)");
        var under = Stopwatch.StartNew();
        var one = ScreenGrabber.CaptureScreen(ScreenInfo.UnderCursor, false);
        report.Add($"capture screen under cursor: {under.Elapsed.TotalMilliseconds:0.0} ms");
        if (one != null) SelfTest.SavePng(one.Image, Path.Combine(outDir, "capture.png"));
        Finish(outDir, report);
    }

    private static void RunCaptureBench(string outDir, List<string> report)
    {
        var s = ScreenInfo.UnderCursor;
        var r = s.PixelBounds;
        report.Add($"screen {s}");
        for (int round = 0; round < 4; round++)
        {
            // A: BitBlt into a DIB section only.
            var sw = Stopwatch.StartNew();
            IntPtr screenDc = Native.GetDC(IntPtr.Zero), memDc = Native.CreateCompatibleDC(screenDc);
            var bmi = new Native.BITMAPINFOHEADER { biSize = Marshal.SizeOf<Native.BITMAPINFOHEADER>(), biWidth = r.Width, biHeight = -r.Height, biPlanes = 1, biBitCount = 32 };
            var hbmp = Native.CreateDIBSection(screenDc, ref bmi, 0, out var bits, IntPtr.Zero, 0);
            var old = Native.SelectObject(memDc, hbmp);
            double tSetup = sw.Elapsed.TotalMilliseconds;
            Native.BitBlt(memDc, 0, 0, r.Width, r.Height, screenDc, r.X, r.Y, Native.SRCCOPY);
            double tBlt = sw.Elapsed.TotalMilliseconds;
            int stride = r.Width * 4;
            var bmp = BitmapSource.Create(r.Width, r.Height, 96 * s.Scale, 96 * s.Scale, PixelFormats.Bgr32, null, bits, stride * r.Height, stride);
            bmp.Freeze();
            double tCreate = sw.Elapsed.TotalMilliseconds;
            Native.SelectObject(memDc, old); Native.DeleteObject(hbmp); Native.DeleteDC(memDc); Native.ReleaseDC(IntPtr.Zero, screenDc);
            report.Add($"round {round}: setup {tSetup:0.0} ms, BitBlt {tBlt - tSetup:0.0} ms, BitmapSource.Create {tCreate - tBlt:0.0} ms, total {sw.Elapsed.TotalMilliseconds:0.0} ms");

            // B: memory section + InteropBitmap (no managed copy).
            sw.Restart();
            var section = CreateFileMapping(new IntPtr(-1), IntPtr.Zero, 0x04, 0, (uint)(stride * r.Height), null);
            screenDc = Native.GetDC(IntPtr.Zero); memDc = Native.CreateCompatibleDC(screenDc);
            hbmp = Native.CreateDIBSection(screenDc, ref bmi, 0, out bits, section, 0);
            old = Native.SelectObject(memDc, hbmp);
            Native.BitBlt(memDc, 0, 0, r.Width, r.Height, screenDc, r.X, r.Y, Native.SRCCOPY);
            double tBlt2 = sw.Elapsed.TotalMilliseconds;
            var interop = System.Windows.Interop.Imaging.CreateBitmapSourceFromMemorySection(section, r.Width, r.Height, PixelFormats.Bgr32, stride, 0);
            double tWrap = sw.Elapsed.TotalMilliseconds;
            interop.Freeze();
            double tFreeze = sw.Elapsed.TotalMilliseconds;
            Native.SelectObject(memDc, old); Native.DeleteObject(hbmp); Native.DeleteDC(memDc); Native.ReleaseDC(IntPtr.Zero, screenDc);
            report.Add($"         section: BitBlt {tBlt2:0.0} ms, wrap {tWrap - tBlt2:0.0} ms, freeze {tFreeze - tWrap:0.0} ms, total {tFreeze:0.0} ms");
            CloseHandle(section);
        }
        Finish(outDir, report);
    }

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern IntPtr CreateFileMapping(IntPtr hFile, IntPtr lpAttributes, uint flProtect, uint dwMaximumSizeHigh, uint dwMaximumSizeLow, string? lpName);
    [DllImport("kernel32.dll")] private static extern bool CloseHandle(IntPtr h);

    private static void RunMenu(string outDir, List<string> report)
    {
        var screen = ScreenInfo.Primary;
        var anchor = new Point(screen.PixelBounds.X + screen.PixelBounds.Width * 0.55, screen.PixelBounds.Y + screen.PixelBounds.Height * 0.25);
        var items = new List<NativeMenuItem>
        {
            new(L("Capture Area"), null, "crop") { Shortcut = "Ctrl+Shift+X" },
            new(L("Capture Screen"), null, "desktopcomputer") { Shortcut = "Ctrl+Shift+F" },
            new(L("Capture OCR & QR"), null, "text.viewfinder") { Shortcut = "Ctrl+Shift+T" },
            new(L("Quick Capture"), null, "square.and.arrow.down") { Shortcut = "Win+Shift+S" },
            new(L("Capture Last Area"), null, "arrow.counterclockwise.circle"),
            new(L("Scroll Capture"), null, "scroll"),
            new(L("Capture Delay"), null, "timer") { Submenu = [new(L("None")) { IsChecked = true }, new(LF("%d seconds", 3))] },
            NativeMenuItem.Separator(),
            new(L("Record Area"), null, "record.circle") { Shortcut = "Ctrl+Shift+R" },
            new($"{L("Record")} {L("GIF")}", null, "photo.stack"),
            new(L("Record Screen"), null, "menubar.dock.rectangle"),
            NativeMenuItem.Separator(),
            new(L("Recent Captures"), null, "clock.arrow.circlepath") { Submenu = [new(L("No recent captures")) { IsEnabled = false }] },
            new(L("Show History Panel"), null, "square.grid.2x2") { Shortcut = "Ctrl+Shift+H" },
            NativeMenuItem.Separator(),
            new(L("Settings..."), null, "gear"),
            new(L("Quit macshot")),
        };
        MainThread.AsyncAfter(0.8, () =>
        {
            var shot = ScreenGrabber.CaptureGlobalPixels(new Int32Rect((int)anchor.X - 40, (int)anchor.Y - 40, (int)(700 * screen.Scale / 1.5), (int)(900 * screen.Scale / 1.5)), screen.Scale);
            if (shot != null) SelfTest.SavePng(shot, Path.Combine(outDir, "tray-menu.png"));
            report.Add($"dark mode: {SystemAppearance.IsDarkMode}; scale {screen.Scale}");
            NativeMenu.Cancel();
        });
        MainThread.AsyncAfter(0.1, () =>
        {
            var chosen = NativeMenu.Show(items, anchor);
            report.Add($"menu closed, chosen: {chosen?.Title ?? "(none)"}");
            Finish(outDir, report);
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
    private struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)]
    private struct MINPUT { public uint type; public MOUSEINPUT mi; }
    [DllImport("user32.dll", EntryPoint = "SendInput")] private static extern uint SendMouseInput(uint n, MINPUT[] inputs, int size);

    private static void MouseButton(uint flags)
    {
        var input = new[] { new MINPUT { type = 0, mi = new MOUSEINPUT { dwFlags = flags } } };
        SendMouseInput(1, input, Marshal.SizeOf<MINPUT>());
    }

    private static void Drag(int x1, int y1, int x2, int y2)
    {
        Native.SetCursorPos(x1, y1);
        Thread.Sleep(60);
        MouseButton(0x0002); // left down
        for (int i = 1; i <= 20; i++)
        {
            Native.SetCursorPos(x1 + (x2 - x1) * i / 20, y1 + (y2 - y1) * i / 20);
            Thread.Sleep(15);
        }
        Thread.Sleep(60);
        MouseButton(0x0004); // left up
    }

    private static void Click(int x, int y, bool right)
    {
        Native.SetCursorPos(x, y);
        Thread.Sleep(60);
        MouseButton(right ? 0x0008u : 0x0002u);
        Thread.Sleep(30);
        MouseButton(right ? 0x0010u : 0x0004u);
    }

    private static void Chord(string chord)
    {
        var parts = chord.ToLowerInvariant().Split('+');
        var mods = new List<ushort>();
        foreach (var m in parts[..^1])
            mods.Add(m switch { "ctrl" => (ushort)0x11, "shift" => (ushort)0x10, "alt" => (ushort)0x12, "win" => (ushort)0x5B, _ => (ushort)0 });
        string key = parts[^1];
        ushort vk = key switch
        {
            "esc" => 0x1B, "enter" => 0x0D, "tab" => 0x09, "space" => 0x20, "delete" => 0x2E, "back" => 0x08,
            "left" => 0x25, "up" => 0x26, "right" => 0x27, "down" => 0x28,
            _ when key.Length == 1 && char.IsLetterOrDigit(key[0]) => (ushort)char.ToUpperInvariant(key[0]),
            _ when key.StartsWith('f') && int.TryParse(key[1..], out int f) => (ushort)(0x6F + f),
            _ => 0,
        };
        var seq = new List<(ushort, bool)>();
        foreach (var m in mods) seq.Add((m, false));
        seq.Add((vk, false));
        seq.Add((vk, true));
        for (int i = mods.Count - 1; i >= 0; i--) seq.Add((mods[i], true));
        SendKeys(seq.ToArray());
    }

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
#endif
