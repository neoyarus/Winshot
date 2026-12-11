# Releasing Winshot

Releases are built, signed and published from the release PC by hand. There is no CI build and no runner.

## Publish a release

```powershell
powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 1.0.1
powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 1.1.0-beta.1 -NotesFile notes.md   # pre-release
```

`release.ps1` refuses to run unless you're on an up-to-date, clean `main` with `gh` signed in and the signing key present.
It then:

1. runs `scripts\build-installer.ps1`: tests, then a self-contained ReadyToRun publish, then `Winshot-Elevated.exe`
   (NativeAOT, needs the Visual Studio C++ build tools), `Winshot-Apply.exe` and `update-files.json` in the publish
   folder, then Inno Setup;
2. signs `dist\Winshot-Setup-<version>.exe` → `….exe.sig` with `tools\UpdateSigner`;
3. builds the component update (`UpdateSigner release`) into `dist\update-<version>`: a package for every part the
   previous release's manifest doesn't already have, plus the signed `winshot-update.json`;
4. tags `v<version>`, pushes `main` and the tag;
5. creates the GitHub Release with the installer, its signature and the component update (`--prerelease` for
   `-beta.N` versions).

Installed copies check `api.github.com/repos/neoyarus/Winshot/releases` once a day (Settings → General → "Check for
updates automatically"). Pre-releases are offered only with "Check for beta updates" on.

The update window shows the release's notes (the `-NotesFile` Markdown), so write them for people deciding whether
to update, in macshot's shape: `### New`, `### Improved` and `### Fixed` sections of `- ` items, each led by a
**bold** phrase where that helps. The window reads headings, list items, paragraphs, `**bold**`, `*italic*`,
`` `code` `` and http(s) links; anything else shows as written. Skip This Version hides that version from the daily
check; Check for Updates still offers it.

## Component updates

The app is split into parts:

| Part | Contents |
|---|---|
| `app` | `Winshot.dll`/`.exe`, config, notices |
| `updater` | `Winshot-Apply.exe` |
| `elevated` | `Winshot-Elevated.exe` (Run as administrator) |
| `libraries` | NuGet packages |
| `runtime` | .NET, WPF, Windows SDK projection |
| `model-*` | one part per ONNX model |

Each release's `winshot-update.json` lists every installed file with its size, SHA-256 and part, and for each part
the URL, size and SHA-256 of its package (`<part>-<version>.pkg`: a tar of Brotli-compressed files). It is signed with
the update key over the manifest's UTF-8 bytes.

A package is uploaded only in the release where its part changed. Later manifests point at that earlier release's
copy, so **never delete a stable release or its assets**. A stable release reuses parts only from stable releases, so
betas can be deleted. A beta reuses from both.

An installed copy (1.0.6 or later):

1. verifies the manifest;
2. hashes its own files against it;
3. downloads only the parts with a missing or different file, from any older version straight to the newest;
4. checks every package and file against the manifest;
5. stages the changed files with the list of files to delete, then quits and runs `Winshot-Apply.exe` from the stage
   folder with Setup's update arguments plus `/DIR` and `/VERSION`.

`Winshot-Apply.exe` is `installer\Winshot.iss` built with `/DApplyOnly`. It copies the files in, deletes the obsolete
ones, updates the version Windows lists, and relaunches Winshot like Setup does.

Winshot downloads the signed installer instead when:

- the install is older than 1.0.6 (no `update-files.json`);
- the folder isn't writable;
- the parts add up to the installer's size;
- anything fails.

An installer or package without a valid signature is never run.

Check the whole flow without touching the installed Winshot with
`powershell -ExecutionPolicy Bypass -File scripts\test-component-update.ps1`. It installs a test copy under its own app
id, updates it from local packages, verifies the result and uninstalls it. It needs this PC's signing key; nothing is
uploaded.

## Run as administrator

Windows keeps input aimed at apps running as administrator (Task Manager, an admin terminal) from programs that
aren't: Winshot's keyboard hook, PrtScn, the keystroke and click overlays and scroll capture don't work over them.
Settings → General → Run as administrator (shown on administrator accounts only) fixes that without running Winshot
itself as administrator:

- Turning it on runs `Winshot-Elevated.exe --install` through one UAC prompt. It checks itself, `Winshot.exe` and
  `Winshot.dll` against the signed `winshot-update.json` of the running version, copies itself to
  `C:\Program Files\Winshot\` (only administrators can change it there) and registers the task
  `\Winshot\Run as administrator <user SID>` (run with highest privileges, started on demand).
- At every launch Winshot creates the pipe `Winshot.Elevated.<SID>.<session>` and starts the task without a prompt.
  The helper connects, checks that the other end is the `Winshot.exe` its task names, running as that user, and that
  its files match the manifest Winshot sends, then claims the shortcuts Winshot's hook would claim and passes on key
  presses, mouse buttons and wheel turns that go to administrator windows while Winshot asks for them. It also turns
  scroll capture's wheel and gives Winshot's own windows the focus. It never does anything else as administrator.
- Winshot keeps the manifest in `%LOCALAPPDATA%\Winshot\winshot-update.json` (a component update saves the new one;
  otherwise it is downloaded once from the version's release), so **every release needs its `winshot-update.json`**,
  and the option only works with release builds.
- The helper is built reproducibly (`/Brepro`, a fixed version without the commit), so its part changes only with
  its code (or the .NET SDK). When a
  release ships a new one, the old helper verifies it against the manifest and replaces itself; no prompt.
- Turning the option off stops using the helper; the uninstaller removes the task and, once no user needs it, the
  Program Files folder (one UAC prompt).

## The update-signing key

- ECDSA P-256. The private key is in `%APPDATA%\WinshotRelease\update-signing-key.dpapi`, encrypted with Windows DPAPI
  for the release account on the release PC. The matching public key is in `src/Winshot/Services/UpdateVerification.cs`.
- Backup: the GitHub Actions secret `WINSHOT_UPDATE_SIGNING_KEY` (base64 PKCS#8). Secrets can be written but never read
  back from outside a workflow. To refresh it: `UpdateSigner export-backup | gh secret set WINSHOT_UPDATE_SIGNING_KEY --repo neoyarus/Winshot`.
- Keep 2FA on the GitHub account: anyone with write access to the repo could read the secret through a workflow.
  Pull requests from forks cannot.

### Recovering the signing key

If the release PC's key is lost (new PC, reinstalled Windows):

1. On a machine you control (e.g. your Linux server), register a self-hosted runner for this repo with the extra label
   `winshot-key-recovery` (Settings → Actions → Runners → New self-hosted runner).
2. Run the **Recover update signing key** workflow (Actions tab → Run workflow). It writes the key to
   `~/winshot-key-recovery/update-signing-key.pkcs8.b64` on that runner. Never point it at a GitHub-hosted runner:
   logs and artifacts are public on a public repository.
3. Copy that file to the release PC, then `tools\UpdateSigner\…\UpdateSigner.exe import-backup <file>`.
4. Delete the file on the server and remove the runner.

### Rotating the key

Generate a new key (`UpdateSigner init` after moving the old file away), add its public key to
`UpdateVerification.TrustedPublicKeys` next to the old one, release that version signed with the **old** key, then
sign later releases with the new key and update the backup secret.

## GitHub Pages and Google OAuth

- Pages serves `docs/` from `main`: home `https://neoyarus.github.io/Winshot/`, privacy policy
  `https://neoyarus.github.io/Winshot/privacy.html` (Settings → Pages → Deploy from a branch → `main` / `/docs`).
- Google Cloud project "winshot" (Google Auth Platform): Branding uses those two links with the authorized domain
  `neoyarus.github.io`, no logo (a logo triggers brand verification). Data access: `drive.file`, `userinfo.email`.
  The Desktop OAuth client ID and secret are in `src/Winshot/Upload/GoogleDriveUploader.cs`; Google treats a desktop
  client's secret as non-confidential.
