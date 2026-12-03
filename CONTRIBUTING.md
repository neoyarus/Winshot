# Contributing to Winshot

Thanks for your interest in contributing! Winshot is a Windows port of [macshot](https://github.com/sw33tLie/macshot),
so it has one rule macshot doesn't need: **everything you see and touch matches macshot, except for the deliberate
differences listed in the README's [Differences from macshot](README.md#differences-from-macshot).** Some are
required by Windows; others were chosen for Windows users, like PrtScn as a capture shortcut. Bug fixes and
improvements are welcome within that rule.

## Before you start

- **Bug fixes:** Open a PR directly with a clear description of what's broken and how you fixed it.
- **Unintended differences from macshot** (a control, string, size, color or behavior that doesn't match and isn't on
  the list): PRs welcome. Say which macshot source file you matched.
- **New differences** (behaving differently from macshot on purpose): Open an issue first and explain why Windows
  users need it. If it's agreed, the PR adds it to the list.
- **New features:** Propose them to [macshot](https://github.com/sw33tLie/macshot/issues) first. Winshot adds features
  once macshot ships them, so the two apps stay the same. For large Windows-only changes (high-DPI, encoders, the
  installer), open an issue first to discuss the approach.
- **Small improvements** (performance, code cleanup): PRs welcome without prior discussion.

## Development setup

1. Install the [.NET 10 SDK](https://dotnet.microsoft.com/download/dotnet/10.0).
2. Clone macshot into `reference/macshot` (git ignores it). It's the reference every change is checked against:
   `git clone https://github.com/sw33tLie/macshot reference/macshot`
3. Run `scripts\fetch-models.ps1` once for background removal and Auto-Redact's people detection.
4. Build and run:
   ```
   dotnet build Winshot.sln -c Debug
   src\Winshot\bin\Debug\net10.0-windows10.0.22621.0\win-x64\Winshot.exe
   ```

Read the [porting guide](docs/development/PORTING.md) before writing code. It has the product rules, the macOS → Windows
API mapping and the coordinate rules.

## Tests

```
dotnet test tests/Winshot.Tests/Winshot.Tests.csproj                                          # everything
dotnet test tests/Winshot.Tests/Winshot.Tests.csproj --filter "FullyQualifiedName~Annotation"   # some
Winshot.exe --selftest <outDir> [filter]                                                        # headless checks
```

What belongs in a test: anything that is a function of its inputs — coordinate maths, hit testing, encoding and
decoding, filename templates, shortcut matching, the pixel comparisons behind scroll capture. Put them in
`tests/Winshot.Tests/<Area>/`, porting the matching `reference/macshot/macshotTests` cases.

What doesn't: anything needing real screen capture, a desktop session, or the network. Where that logic matters,
extract the computation. For UI, add a `[SelfTestCheck("area.name")]` method that renders it offscreen to PNG with
`--selftest`, and compare the result with macshot's screenshots.

## Guidelines

- **Native WPF.** C# / .NET 10 / WPF. No Electron, no web views.
- **Match macshot.** Read the Swift source for exact sizes, colors, wording and timings and copy them. Don't add UI
  macshot doesn't have unless it's an agreed difference, and change text only when Windows makes it unavoidable
  (strings go through `L("…")` with macshot's key).
- **No new dependencies** unless absolutely necessary. Prefer what Windows and .NET provide.
- **Minimum target is Windows 10 version 2004 (x64).** Guard newer APIs.
- **Test on single and multi-monitor setups, at different display scales,** if your change touches coordinates,
  overlays, or screen capture.
- **Don't add features to the PR beyond what it claims to fix/add.** Keep PRs focused.
- **Match existing code style.** No formatter — just follow what's already there.

## PR checklist

- [ ] Builds without errors or new warnings (`dotnet build Winshot.sln -c Release`)
- [ ] Tests pass, with tests for any logic you added
- [ ] Tested manually in the real app
- [ ] Matches macshot, or any difference is agreed in an issue and listed in the README
- [ ] Doesn't break existing behavior
- [ ] Commit message describes *what* and *why*

## Questions?

Open an issue.
