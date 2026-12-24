# Releasing Winshot (Rust edition)

Releases are built, signed and published from the release PC by hand. There is no CI build and no runner.
`crates/update/README.md` describes the update format and how installed copies use it.

The WPF edition's release scripts are in the Git history before the Rust rewrite. Releases of the two editions live
side by side in the same repository; see [Kept apart from the WPF edition](#kept-apart-from-the-wpf-edition).

## What the release PC needs

- Rust (`x86_64-pc-windows-msvc`) and the Visual Studio C++ build tools with the Windows SDK. The .NET SDK isn't needed.
- Inno Setup 6: `winget install JRSoftware.InnoSetup --scope user`.
- An FFmpeg build to ship, see [FFmpeg](#ffmpeg).
- `gh`, signed in, and the update-signing key. Only for `-Sign` and `-Publish`.

## Publish a release

```powershell
# Tests, build and installer. Uses no key and uploads nothing.
powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 1.0.0 -Build -FfmpegDir C:\ffmpeg\bin
# Uses the update key; uploads nothing.
powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 1.0.0 -Sign
# Pushes the branch and the tag, and creates the GitHub release.
powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 1.0.0 -Publish -NotesFile notes.md
```

The switches can be combined in one call. Without any of them, `release.ps1` only reports how far the version is.
Without `-Version` it takes the one in `crates/app/Cargo.toml`. Versions look like `1.2.3` or `1.3.0-beta.1`.

| Step | What it does |
|---|---|
| `-Build` | Runs `scripts\build-installer.ps1` into `dist\rust-<version>`. |
| `-Sign` | Downloads the manifests of the newest earlier stable release and, for a beta, the newest earlier beta; packages the parts they don't have; writes the signed `winshot-rust-update.json`. All into `dist\rust-<version>\update`. `-Previous <files>` uses local manifests instead, `-NoPrevious` packages everything. |
| `-Publish` | Checks the signature, that the parts reused from earlier releases are still online, and that the branch (`main` or `rustshot`) isn't behind. Then tags `rust-v<version>`, pushes and uploads. `-Draft` leaves the GitHub release as a draft. |

`-Sign` and `-Publish` refuse a build that skipped tests or FFmpeg, was made from another commit or from uncommitted
changes, or whose installer changed since. No step overwrites or deletes an earlier build: to build a version again,
move its folder away or pass another `-BuildDir`.

**Every Rust release is marked as a pre-release on GitHub, stable ones too.** The script does this. WPF copies ask
GitHub for the "latest" release, which skips pre-releases; a Rust release there would break their update check.

**Never delete a stable release or its assets**: later manifests point at the parts in it. Betas can be deleted.

The update window shows the notes (the `-NotesFile` Markdown), so write them for people deciding whether to update, in
macshot's shape: `### New`, `### Improved` and `### Fixed` sections of `- ` items, each led by a **bold** phrase where
that helps.

## What is in the installer

`build-installer.ps1` fills `dist\rust-<version>\publish` with exactly the installed files:

| Files | From |
|---|---|
| `Winshot.exe` | `crates/app`, built with `WINSHOT_VERSION=<version>` |
| `WinshotRust-Apply.exe` | `crates/update`, with the C runtime linked in, because it runs from a folder without DLLs |
| `WinshotRust-Elevated.exe` | `crates/elevated`, with the C runtime linked in so the protected copy can run on its own |
| `onnxruntime.dll` | NuGet package Microsoft.ML.OnnxRuntime.DirectML 1.24.4 |
| `DirectML.dll` | NuGet package Microsoft.AI.DirectML 1.15.4 |
| `msvcp140.dll`, `msvcp140_1.dll`, `vcruntime140.dll`, `vcruntime140_1.dll` | The Visual Studio build tools' redistributable folder. ONNX Runtime needs all four. |
| `Resources\Models\*.onnx` | The five models from `scripts\fetch-models.ps1` |
| `ffmpeg\ffmpeg.exe`, `ffmpeg\ffprobe.exe` | `-FfmpegDir` |
| `LICENSE.txt`, `NOTICE.md`, `THIRD-PARTY-NOTICES.txt`, `licenses\` | See [Licences](#licences) |
| `winshot-rust-files.json` | `winshot-update-signer files`: size, hash and part of every file above |

- `crates/app/build.rs` must put `WINSHOT_VERSION` into the program's ProductVersion as well as into the app. The build
  stops if `Winshot.exe` reports another version.
- The NuGet packages come from NuGet's cache on this PC if they are there, otherwise from nuget.org into
  `scripts\.cache`. Their SHA-256 is pinned in the script either way.
- `fetch-models.ps1` keeps models that are already there. It checks downloads against pinned hashes, but not a model
  that is already converted to FP16.
- The build stops if a program isn't x64, or needs a DLL that neither Windows nor the installer has.
  The helper and applier must use only Windows DLLs.
- Packaging compiles into `target\package` and `target\package-static`, apart from the developer's builds. It keeps the
  Windows account name out of the source paths in the programs. `--locked` stops it when `Cargo.lock` is out of date.

### FFmpeg

Studio runs `ffmpeg` and `ffprobe` as separate programs. Pass the `bin` folder of a real build with `-FfmpegDir`, or set
`WINSHOT_FFMPEG_DIR`. Get it from a source you trust: FFmpeg publishes no Windows builds itself, but
[links to some](https://ffmpeg.org/download.html#build-windows), and there is no hash to check here, so compare the
download with its publisher's checksum. `licenses\ffmpeg\BUILD.txt` records the hashes that ship.

- Shims and launchers are refused. For Chocolatey's FFmpeg the real folder is
  `C:\ProgramData\chocolatey\lib\ffmpeg\tools\ffmpeg\bin`.
- It needs the `aac` encoder and `libx264` (or, without that, `h264_mf`).
- Builds made with `--enable-nonfree` are refused, because they may not be distributed.
- The licence file must be in that folder or the one above it.
- Builds with x264 are under the GPL. Whoever distributes one has to offer its exact source, including x264 and the
  other libraries in it. The build's README, shipped in `licenses\ffmpeg`, names FFmpeg's source commit. Check for each
  release that this source and the libraries' can still be downloaded, or attach a source archive to the release.

### Licences

- `scripts\packaging\THIRD-PARTY-NOTICES.txt` covers the DLLs, models and icons. Update it by hand when those change.
- `licenses\RUST-CRATES.txt` is generated by `scripts\packaging\rust-licenses.ps1` from `Cargo.lock` and the licence
  files in the libraries' packages. It names the libraries whose package has no licence file.
- `licenses\onnxruntime`, `licenses\directml` and `licenses\ffmpeg` hold the files that came with those binaries.
- DirectML and the Visual C++ runtime are Microsoft redistributables, under Microsoft's terms.

## What the installer does

`installer\Winshot.iss` makes `WinshotRust-Setup-<version>.exe`.

- It installs per user, without administrator rights, into `%LOCALAPPDATA%\Programs\Winshot Rust`.
- It waits for the running Rust Winshot, found by the mutex
  `Local\WinshotRust.SingleInstance.{FA56405A-42EC-44BE-905F-99B8759F8AB6}`: two minutes in a silent update; otherwise it
  asks to quit it. The app must hold that mutex next to the one it shares with the WPF edition. Setup and the
  uninstaller never kill a process.
- It refuses a folder that holds anything else, because uninstalling deletes the whole folder.
- `/RELAUNCH=1` starts Winshot afterwards. The in-app updater passes it.
- Uninstalling keeps settings, history and recordings. It removes the launch-at-login entry only if that entry starts
  this copy.

### Optional administrator helper

The app component includes `WinshotRust-Elevated.exe`, so component updates can add it to older installations.
Setup only copies the file. Enabling the feature in Settings requires a signed release manifest for the installed
version and UAC consent. An unsigned local build can test packaging without installing the helper.
The native package check uses copies of the shipped executables and a temporary test signature to exercise the
Windows pipe and file verification. Follow the [interactive checks](../../crates/elevated/README.md#interactive-verification)
on a signed release to cover consent, recording over elevated apps, upgrades and removal.

The protected copy lives at `%ProgramFiles%\Winshot Rust\WinshotRust-Elevated.exe`. During uninstall, that copy
checks for the current user's scheduled task with `--is-installed`. Only a successful check triggers `--uninstall`,
which asks for UAC consent to remove the task. The test installer skips both commands.

### Kept apart from the WPF edition

Both can be installed. The Rust edition has its own AppId, folder, shortcuts ("Winshot Rust") and file types.

Two things can only belong to one of them: `winshot://` links and the default program for `.winshot` projects. Setup
takes them if no other Winshot has them. Otherwise it leaves them alone unless "Open winshot:// links and .winshot
projects with Winshot Rust" is ticked. Uninstalling gives them back to the WPF edition if that is still installed.

The WPF edition's own uninstaller runs `taskkill /IM Winshot.exe`, which closes either edition.

## Trying things out safely

None of these signs, installs or uploads anything:

```powershell
# The scripts and the installer source, with placeholder files, in about a minute
powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1 -SyntheticPayload
# A real payload without tests, FFmpeg or an installer. release.ps1 refuses to sign it.
powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1 -SkipTests -WithoutFfmpeg -StageOnly -OutDir dist\rust-try
# File lists, the applier's refusal of an unsigned update, and the test installer
powershell -ExecutionPolicy Bypass -File scripts\test-component-update.ps1
```

`test-component-update.ps1` has two switches that go further. Use them before a release with
`-Payload dist\rust-<version>\publish`:

- `-RunSetup` installs a test copy with its own app id and no shortcuts or file types, compares every file, and
  uninstalls it.
- `-UseReleaseKey` signs two made-up versions (`0.0.1-test.*`, older than any release) with the update key and updates a
  damaged copy from one to the other. Installed programs trust only that key, so a throwaway one can't do this;
  `cargo test -p winshot-update` covers the same steps with throwaway keys.

## The update-signing key

- ECDSA P-256, the same key for both editions. The private key is in
  `%APPDATA%\WinshotRelease\update-signing-key.dpapi`, encrypted with Windows DPAPI for the release account on the
  release PC. The public key is in `TRUSTED_PUBLIC_KEYS` in `crates/update/src/crypto.rs`.
- The Rust installer has no `.sig` file: its hash is in the signed manifest. **Never sign it with the old
  `UpdateSigner sign`**, because WPF copies would accept that signature.
- Backup: the GitHub Actions secret `WINSHOT_UPDATE_SIGNING_KEY` (base64 PKCS#8). Secrets can be written but never read
  back from outside a workflow. To refresh it:
  `winshot-update-signer export-backup | gh secret set WINSHOT_UPDATE_SIGNING_KEY --repo neoyarus/Winshot`.
- Keep 2FA on the GitHub account: anyone with write access to the repo could read the secret through a workflow.
  Pull requests from forks cannot.

`winshot-update-signer.exe` is in `target\package\x86_64-pc-windows-msvc\release` after a build.

### Recovering the signing key

If the release PC's key is lost (new PC, reinstalled Windows):

1. On a machine you control (e.g. your Linux server), register a self-hosted runner for this repo with the extra label
   `winshot-key-recovery` (Settings → Actions → Runners → New self-hosted runner).
2. Run the **Recover update signing key** workflow (Actions tab → Run workflow). It writes the key to
   `~/winshot-key-recovery/update-signing-key.pkcs8.b64` on that runner. Never point it at a GitHub-hosted runner:
   logs and artifacts are public on a public repository.
3. Copy that file to the release PC, then `winshot-update-signer import-backup <file>`.
4. Delete the file on the server and remove the runner.

### Rotating the key

Move the old key file away and run `winshot-update-signer init`. Add the new public key to `TRUSTED_PUBLIC_KEYS` next to
the old one and release that version signed with the **old** key. Then sign later releases with the new key and update
the backup secret. While the WPF edition still gets updates, its `UpdateVerification.TrustedPublicKeys` needs the same.

## GitHub Pages and Google OAuth

- Pages serves `docs/` from `main`: home `https://neoyarus.github.io/Winshot/`, privacy policy
  `https://neoyarus.github.io/Winshot/privacy.html` (Settings → Pages → Deploy from a branch → `main` / `/docs`).
- Google Cloud project "winshot" (Google Auth Platform): Branding uses those two links with the authorized domain
  `neoyarus.github.io`, no logo (a logo triggers brand verification). Data access: `drive.file`, `userinfo.email`.
  Google treats a desktop client's secret as non-confidential.
