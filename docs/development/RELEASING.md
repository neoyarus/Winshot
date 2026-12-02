# Releasing Winshot

Releases are built, signed and published from the release PC by hand. There is no CI build and no runner.

## Publish a release

```powershell
powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 1.0.1
powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 1.1.0-beta.1 -NotesFile notes.md   # pre-release
```

`release.ps1` refuses to run unless you're on an up-to-date, clean `main` with `gh` signed in and the signing key present.
It then:

1. runs `scripts\build-installer.ps1` (tests → self-contained ReadyToRun publish → Inno Setup),
2. signs `dist\Winshot-Setup-<version>.exe` → `….exe.sig` with `tools\UpdateSigner`,
3. tags `v<version>`, pushes `main` and the tag,
4. creates the GitHub Release with the installer and its signature (`--prerelease` for `-beta.N` versions).

Installed copies check `api.github.com/repos/neoyarus/Winshot/releases` once a day (Settings → General → "Check for
updates automatically"), download the installer, verify the `.sig` against `UpdateVerification.TrustedPublicKeys`,
quit, and run Setup silently with `/RELAUNCH=1`, which reinstalls in place and starts Winshot again. Pre-releases are
offered only with "Check for beta updates" on. An installer without a valid signature is never run.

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
