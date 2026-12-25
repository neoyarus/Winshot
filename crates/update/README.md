# winshot-update

Updates: check GitHub, verify, stage, install, relaunch.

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
| `release.notes()` | Raw Markdown. |
| `release.is_installable()` | When false, offer `release.page_url()` in the browser instead of installing. |
| `prepare` | Downloads and verifies. Doesn't touch the install folder. Progress starts over if it falls back to the installer. |
| `cancel.cancel()` | `prepare` returns `UpdateError::Cancelled`, at the latest after a 20-second network timeout. |
| `update.launch()` | Save everything first, then call it and exit at once: the applier waits two minutes for this process. |
| `take_last_result()` | After startup: whether the last component update worked. Show the message if it didn't. |
| `clean_up()` | Some time after startup: deletes the last update's files. |

`work_dir` must be a folder only updates use, such as `%LOCALAPPDATA%\Winshot\Updates`. Logs go there:
`update-apply.log` and `update-install.log`.

Errors are `UpdateError`: `Network` (try later), `Untrusted` (a signature, size or hash didn't match), `Invalid`, `Io`
and `Cancelled`. After any of them nothing has been installed.

## What `prepare` does

1. Downloads `winshot-manifest.json` from the release and checks its signature, product, version and every field.
   Any failure stops the update.
2. Hashes the installed files and downloads only the parts that differ, then checks every package and file.
3. Uses the full installer instead when that can't work: no `winshot-files.json` in the install folder, a folder
   that isn't writable, parts adding up to the installer's size, or a failed download or check. The installer's size
   and hash come from the same signed manifest. `update.kind()` says which it was and why.

The program to run stays locked against changes from its check until it starts.

`Winshot-Apply.exe` waits for Winshot to quit, checks the manifest and all staged files again, replaces the files
and relaunches. If a file can't be replaced it puts everything back and starts the old version. A power cut during
those renames can leave a mix of versions; the file list is written last, so the next update repairs it if Winshot
still starts, and otherwise the installer does.

## Updating from 1.0.14 and earlier

Those versions were .NET programs with an updater of their own. It looks for the newest `v…` release (on the beta channel
the newest pre-release too), downloads `Winshot-Setup-<version>.exe`, checks the `.sig` next to it and runs it. So every
release needs that file and that signature: ECDSA P-256 / SHA-256 over the installer's bytes, base64 r‖s. `release`
writes it.

- No release may have a `winshot-update.json`. The old updater would take it for a list of its own kind of parts.
- Setup removes the old program's files afterwards. It finds them in the old `update-files.json`.
- Installing 1.0.14 again goes back. It leaves this version's extra files behind until the next update or uninstall.

The manifest is signed with the same key, over `"winshot-update-manifest-v2\0"` + its text, so it can't be mistaken for
one of the old ones.

## Releasing

`winshot-update-signer` keeps the key in `%APPDATA%\WinshotRelease\update-signing-key.dpapi`. `--key-file <file>` before the command picks another file.

```powershell
$v = "1.0.0"
cargo build --release -p winshot-update
# Fill dist\publish with exactly the installed files: Winshot.exe, Winshot-Apply.exe, DLLs, resources, licenses.
winshot-update-signer files dist\publish $v
# Build the installer from dist\publish as dist\Winshot-Setup-$v.exe.
winshot-update-signer release --publish dist\publish --version $v `
    --installer "dist\Winshot-Setup-$v.exe" --out "dist\update-$v" --previous <last winshot-manifest.json>
winshot-update-signer verify --manifest "dist\update-$v\winshot-manifest.json" `
    --installer "dist\Winshot-Setup-$v.exe" --packages "dist\update-$v" --packages <earlier packages>
gh release create "v$v" "dist\Winshot-Setup-$v.exe" (Get-ChildItem "dist\update-$v").FullName `
    --prerelease --title "Winshot $v" --notes-file notes.md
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

- use `INSTALLER_APP_ID`, so that it replaces the installed version;
- install everything in the publish folder, `winshot-files.json` included;
- wait for the running Winshot to quit, through its single-instance mutex;
- start `Winshot.exe` again when given `/RELAUNCH=1`.

Build the applier with the C runtime linked in (`-C target-feature=+crt-static`). It runs from the work folder, where
it can't find a `vcruntime140.dll` that ships next to Winshot.

## Tests

`cargo test -p winshot-update` uses throwaway keys, temporary folders and a server on this PC only. It never reads the
real key, contacts GitHub or runs an installer.
