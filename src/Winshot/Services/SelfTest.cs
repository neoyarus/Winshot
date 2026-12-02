using System.Diagnostics;

namespace Winshot;

/// <summary>
/// Marks a headless self-test: <c>public static string Name(string outDir)</c>. Return a short summary,
/// throw on failure. Discovered by reflection, so any area can add checks in its own file.
/// </summary>
[AttributeUsage(AttributeTargets.Method)]
public sealed class SelfTestCheckAttribute(string name) : Attribute
{
    public string Name { get; } = name;
}

/// <summary>
/// <c>Winshot.exe --selftest [outDir] [filter]</c>: exercises platform plumbing headlessly and writes PNGs + a report.
/// </summary>
public static partial class SelfTest
{
    public sealed record Check(string Name, Func<string, string> Run);

    private static readonly List<Check> Checks = new();

    private static void RegisterChecks(List<Check> checks)
    {
        foreach (var type in typeof(SelfTest).Assembly.GetTypes())
        foreach (var m in type.GetMethods(System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Static))
        {
            if (m.GetCustomAttributes(typeof(SelfTestCheckAttribute), false).FirstOrDefault() is not SelfTestCheckAttribute attr) continue;
            var method = m;
            checks.Add(new Check(attr.Name, dir => method.Invoke(null, [dir]) as string ?? ""));
        }
    }

    public static string? Filter { get; set; }

    public static int Run(string outDir)
    {
        Directory.CreateDirectory(outDir);
        var report = new List<string>();
        Checks.Clear();
        Checks.Add(new Check("screens", _ => string.Join(" | ", ScreenInfo.All.Select(s => s.ToString()))));
        Checks.Add(new Check("capture", dir =>
        {
            var sw = Stopwatch.StartNew();
            var shots = ScreenGrabber.CaptureAllScreens(false);
            var ms = sw.ElapsedMilliseconds;
            for (int i = 0; i < shots.Count; i++) SavePng(shots[i].Image, Path.Combine(dir, $"screen{i}.png"));
            return $"{shots.Count} screen(s) in {ms} ms";
        }));
        Checks.Add(new Check("icons", dir =>
        {
            string[] names = ["cursorarrow", "scribble", "line.diagonal", "arrow.up.right", "rectangle", "oval", "highlighter", "1.circle.fill",
                "_custom.checkerboard", "sun.max", "magnifyingglass", "face.smiling", "eyedropper", "ruler", "arrow.uturn.backward",
                "xmark", "doc.on.doc", "square.and.arrow.down.fill", "pin.fill", "doc.text.viewfinder", "translate", "scroll", "video.fill", "_app.statusbar"];
            var dv = new DrawingVisual();
            using (var dc = dv.RenderOpen())
            {
                dc.DrawRectangle(new SolidColorBrush(ToolbarLayout.DefaultBgColor), null, new Rect(0, 0, names.Length * 40, 40));
                for (int i = 0; i < names.Length; i++) SymbolIcons.Draw(dc, names[i], new Rect(i * 40 + 10, 10, 20, 20), Brushes.White);
            }
            var rtb = new RenderTargetBitmap(names.Length * 40 * 2, 80, 192, 192, PixelFormats.Pbgra32);
            rtb.Render(dv);
            SavePng(rtb, Path.Combine(dir, "icons.png"));
            return $"{names.Length} icons";
        }));
        Checks.Add(new Check("localization", _ =>
            $"{L("Capture Area")} | {L("Quit macshot")} | {L("Save as Editable Project (⇧⌘S)")} | {LF("%d seconds", 5)} | {L("Show in Finder")}"));
        RegisterChecks(Checks);

        int failures = 0;
        foreach (var c in Checks)
        {
            if (Filter != null && !c.Name.Contains(Filter, StringComparison.OrdinalIgnoreCase)) continue;
            try { report.Add($"PASS {c.Name}: {c.Run(outDir)}"); }
            catch (System.Reflection.TargetInvocationException ex) { failures++; report.Add($"FAIL {c.Name}: {ex.InnerException ?? ex}"); }
            catch (Exception ex) { failures++; report.Add($"FAIL {c.Name}: {ex}"); }
        }
        File.WriteAllLines(Path.Combine(outDir, "report.txt"), report);
        return failures;
    }

    public static void SavePng(BitmapSource image, string path)
    {
        var enc = new PngBitmapEncoder();
        enc.Frames.Add(BitmapFrame.Create(image));
        using var fs = File.Create(path);
        enc.Save(fs);
    }
}
