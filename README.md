# Winshot

Native Windows screenshot & screen recording tool — a Windows port of
[macshot](https://github.com/sw33tLie/macshot) by sw33tLie, keeping its UI, UX and feature set.

Built with C# / .NET 10 / WPF. Lives in the system tray; no Electron.

## Build

```
%USERPROFILE%\.dotnet\dotnet.exe build Winshot.sln -c Release
```

Installer: `scripts\build-installer.ps1` (Inno Setup 6).

## License

GPL-3.0, like macshot (see `LICENSE`). Icons: Phosphor Icons (MIT), see
`src/Winshot/Resources/Icons/PHOSPHOR-LICENSE.txt`. Contributor porting rules: `PORTING.md`.
