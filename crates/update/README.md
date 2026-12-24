# winshot-update

Updates for the Rust edition of Winshot: check GitHub, verify, stage, install, relaunch. Ported from the WPF edition's
`AppController.Updates.cs`, `UpdateComponents.cs`, `UpdateVerification.cs` and `tools/UpdateSigner`.

The crate has no UI and starts nothing by itself. It never runs a program that a signed manifest doesn't vouch for.

## Using it from the app

```toml
winshot-update = { path = "../update", default-features = false }
```

Every `Updater` method blocks, so call them on a background thread (a plain one, not inside an async runtime) and send
the results to egui through a channel. `Updater`, `Release`, `Cancel` and `PreparedUpdate` can move between threads.

```rust
let updater = Updater::new(Config { current_version, install_dir, work_dir })?;
let release = updater.check(Channel::Stable, CheckOrigin::Manual, skipped.as_ref())?; // None: up to date
let update = updater.prepare(&release, &cancel, &mut |progress| { /* progress.fraction() */ })?;
update.launch()?; // the last thing before the process exits
```

| Call | What the app does |
|---|---|
| `check` | `Channel::Beta` also considers versions like `1.3.0-beta.1`. `CheckOrigin::Scheduled` hides the skipped version; `Manual` shows it again. |
| `until_next_check(last, now)` | How long to wait before the next daily check, if there are automatic checks. |
| `release.notes()` | Raw Markdown. The WPF edition's `ReleaseNotes` parser isn't ported here. |
| `release.is_installable()` | When false, offer `release.page_url()` in the browser instead of installing. |
| `prepare` | Downloads and verifies. Doesn't touch the install folder. Progress starts over if it falls back to the installer. |
| `cancel.cancel()` | `prepare` returns `UpdateError::Cancelled`, at the latest after a 20-second network timeout. |
| `update.launch()` | Save everything first, then call it and exit at once: the applier waits two minutes for this process. |
| `take_last_result()` | After startup: whether the last component update worked. Show the message if it didn't. |
| `clean_up()` | Some time after startup: deletes the last update's files. |

`work_dir` must be a folder only updates use, such as `%LOCALAPPDATA%\WinshotRust\Updates`. Logs go there:
`update-apply.log` and `update-install.log`.

Errors are `UpdateError`: `Network` (try later), `Untrusted` (a signature, size or hash didn't match), `Invalid`, `Io`
and `Cancelled`. After any of them nothing has been installed.

## What `prepare` does

1. Downloads `winshot-rust-update.json` from the release and checks its signature, edition, version and every field.
   Any failure stops the update.
2. Hashes the installed files and downloads only the parts that differ, then checks every package and file.
3. Uses the full installer instead when that can't work: no `winshot-rust-files.json` in the install folder, a folder
   that isn't writable, parts adding up to the installer's size, or a failed download or check. The installer's size
   and hash come from the same signed manifest. `update.kind()` says which it was and why.

The program to run stays locked against changes from its check until it starts.

`WinshotRust-Apply.exe` waits for Winshot to quit, checks the manifest and all staged files again, replaces the files
and relaunches. If a file can't be replaced it puts everything back and starts the old version. A power cut during
those renames can leave a mix of versions; the file list is written last, so the next update repairs it if Winshot
still starts, and otherwise the installer does.

## Kept apart from the WPF edition

| | WPF | Rust |
|---|---|---|
| Tag | `v1.2.3` | `rust-v1.2.3` |
| Installer | `Winshot-Setup-1.2.3.exe` + `.sig` | `WinshotRust-Setup-1.2.3.exe` |
| Signed manifest | `winshot-update.json` | `winshot-rust-update.json` |
| Installed file list | `update-files.json` | `winshot-rust-files.json` |
| Packages | `app-1.2.3.pkg` | `rust-app-1.2.3.pkg` |
| Applier | `Winshot-Apply.exe` | `WinshotRust-Apply.exe` |
| Inno Setup AppId | `{9C4B2E71-…}` | `{FA56405A-42EC-44BE-905F-99B8759F8AB6}` |

Both editions trust the same key (ECDSA P-256 / SHA-256, base64 r‖s). This edition signs
`"winshot-rust-update-manifest-v1\0"` + the manifest text, and the manifest names its product, so a signature made for
one edition is invalid in the other even if files are renamed. For the same reason there is no `.sig` for the Rust
installer: **don't run the old `UpdateSigner sign` on it**, because WPF copies would accept that signature.

**Mark every Rust release as a pre-release on GitHub, stable ones too.** WPF copies ask for GitHub's "latest" release,
which skips pre-releases. A Rust release there would make their update check fail with an error. This crate ignores the
mark and takes the channel from the version. WPF copies on the beta channel read only the 30 newest releases, so more
than about 25 Rust releases in a row would hide WPF ones from them.

## Releasing

`winshot-update-signer` uses the same key file as the old `UpdateSigner`
(`%APPDATA%\WinshotRelease\update-signing-key.dpapi`) and the same `init`, `public-key`, `export-backup` and
`import-backup` commands. `--key-file <file>` before the command picks another file.

```powershell
$v = "1.0.0"
cargo build --release -p winshot-update
# Fill dist\rust-publish with exactly the installed files: Winshot.exe, WinshotRust-Apply.exe, DLLs, resources, licenses.
winshot-update-signer files dist\rust-publish $v
# Build the installer from dist\rust-publish as dist\WinshotRust-Setup-$v.exe.
winshot-update-signer release --publish dist\rust-publish --version $v `
    --installer "dist\WinshotRust-Setup-$v.exe" --out "dist\rust-update-$v" --previous <last winshot-rust-update.json>
winshot-update-signer verify --manifest "dist\rust-update-$v\winshot-rust-update.json" `
    --installer "dist\WinshotRust-Setup-$v.exe" --packages "dist\rust-update-$v" --packages <earlier packages>
gh release create "rust-v$v" "dist\WinshotRust-Setup-$v.exe" (Get-ChildItem "dist\rust-update-$v").FullName `
    --prerelease --title "Winshot Rust $v" --notes-file notes.md
```

- `files` puts models in `Resources/Models/` into one part each, DLLs in `libraries`, the applier in `updater` and the
  rest in `app`. File names must be plain ASCII.
- `--previous` takes the newest stable manifest and, for a beta, the newest beta's too. Parts they already have aren't
  packaged again; the new manifest points at the earlier release, so **never delete a stable release**. Stable
  releases never point at betas.
- `release` fails if the key isn't one of `TRUSTED_PUBLIC_KEYS`, or if the publish folder changed after `files`.
- `stage` prepares an update of an installed copy from local files and prints the command that would apply it.
- To rotate the key, ship a release with the new key added to `TRUSTED_PUBLIC_KEYS`, then sign with the new one.

### What the installer must do

This crate doesn't include the installer script. It is run with `/SILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER
/RELAUNCH=1 /LOG=<file>` and, for a copy it installed itself, `/DIR=<install folder>`. Like `installer/Winshot.iss` it
has to:

- use `INSTALLER_APP_ID` and its own default folder, never the WPF edition's;
- install everything in the publish folder, `winshot-rust-files.json` included;
- wait for the running Rust Winshot to quit, through a mutex the WPF edition doesn't hold;
- start `Winshot.exe` again when given `/RELAUNCH=1`.

Both editions' program is called `Winshot.exe`, so the old uninstaller's `taskkill /IM Winshot.exe` closes either one.

Build the applier with the C runtime linked in (`-C target-feature=+crt-static`). It runs from the work folder, where
it can't find a `vcruntime140.dll` that ships next to Winshot.

## Tests

`cargo test -p winshot-update` uses throwaway keys, temporary folders and a server on this PC only. It never reads the
real key, contacts GitHub or runs an installer.
