<#
.SYNOPSIS
  Builds, signs and publishes a Winshot release from this PC (no CI runners).
.DESCRIPTION
  1. Checks: on main, clean working tree, tag not used yet, gh signed in, signing key present.
  2. Runs scripts\build-installer.ps1 (tests + self-contained publish + Inno Setup).
  3. Signs the installer with the update key (tools\UpdateSigner → Winshot-Setup-<v>.exe.sig).
  4. Tags v<version>, pushes main + the tag, and creates the GitHub Release with both files
     (pre-release for versions like 1.2.0-beta.1, which "Check for beta updates" picks up).
  Installed copies of Winshot find the release on their next daily check (or Check for Updates…),
  verify the signature and install it.
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 1.0.1
  powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 1.1.0-beta.1 -NotesFile notes.md
#>
param(
    [Parameter(Mandatory)][string]$Version,
    [string]$NotesFile,
    [switch]$Draft
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$repo = "neoyarus/Winshot"
$dotnet = Join-Path $env:USERPROFILE ".dotnet\dotnet.exe"
if (-not (Test-Path $dotnet)) { $dotnet = "dotnet" }
if ($Version -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$') { throw "Version must look like 1.2.3 or 1.2.3-beta.1" }
$prerelease = $Version.Contains("-")
$tag = "v$Version"

Push-Location $root
try {
    Write-Host "==> Checking repository state"
    $branch = (git rev-parse --abbrev-ref HEAD).Trim()
    if ($branch -ne "main") { throw "Release from main (currently on $branch)." }
    if (git status --porcelain) { throw "Working tree has uncommitted changes." }
    git fetch origin --tags --quiet
    if (git tag --list $tag) { throw "Tag $tag already exists." }
    $behind = (git rev-list --count "HEAD..origin/main").Trim()
    if ($behind -ne "0") { throw "main is $behind commit(s) behind origin/main; pull first." }
    gh auth status --hostname github.com *> $null
    if ($LASTEXITCODE -ne 0) { throw "gh is not signed in (run: gh auth login)." }

    Write-Host "==> Building the signing tool"
    & $dotnet build (Join-Path $root "tools\UpdateSigner\UpdateSigner.csproj") -c Release --nologo -v q
    if ($LASTEXITCODE -ne 0) { throw "UpdateSigner build failed" }
    $signer = Join-Path $root "tools\UpdateSigner\bin\Release\net10.0-windows\UpdateSigner.exe"
    $publicKey = & $signer public-key
    if ($LASTEXITCODE -ne 0 -or -not $publicKey) { throw "No update signing key on this PC (see docs/development/RELEASING.md)." }
    $publicKey = "$publicKey".Trim()
    $trusted = Get-Content (Join-Path $root "src\Winshot\Services\UpdateVerification.cs") -Raw
    if (-not $trusted.Contains($publicKey)) { throw "This PC's signing key is not in UpdateVerification.TrustedPublicKeys; installed copies would reject the update." }

    & (Join-Path $PSScriptRoot "build-installer.ps1") -Version $Version
    $setup = Join-Path $root "dist\Winshot-Setup-$Version.exe"
    if (-not (Test-Path $setup)) { throw "Installer not found: $setup" }

    Write-Host "==> Signing $([IO.Path]::GetFileName($setup))"
    & $signer sign $setup
    if ($LASTEXITCODE -ne 0) { throw "Signing failed" }

    Write-Host "==> Tagging $tag and pushing"
    git tag -a $tag -m "Winshot $Version"
    git push origin main
    git push origin $tag

    Write-Host "==> Creating the GitHub release"
    $ghArgs = @("release", "create", $tag, $setup, "$setup.sig", "--repo", $repo, "--title", "Winshot $Version", "--verify-tag")
    if ($NotesFile) { $ghArgs += @("--notes-file", $NotesFile) } else { $ghArgs += "--generate-notes" }
    if ($prerelease) { $ghArgs += "--prerelease" }
    if ($Draft) { $ghArgs += "--draft" }
    & gh @ghArgs
    if ($LASTEXITCODE -ne 0) { throw "gh release create failed (the tag is pushed; rerun the 'gh release create' step by hand)." }
    Write-Host "==> Released $tag"
}
finally {
    Pop-Location
}
