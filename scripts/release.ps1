<#
.SYNOPSIS
  Builds, signs and publishes a release of the Rust edition from this PC (no CI runners), one explicit step at a time.
.DESCRIPTION
  Without -Build, -Sign or -Publish it only reports how far the release is. The steps can run in one call or separately:
    -Build    scripts\build-installer.ps1 with all tests, into dist\rust-<version>.
    -Sign     Uses the update key: packages the parts earlier releases don't have and writes the signed
              winshot-rust-update.json, into dist\rust-<version>\update. Uploads nothing.
    -Publish  Tags rust-v<version>, pushes the branch and the tag, and creates the GitHub release.
  -Sign and -Publish need a tested, complete build of the current commit with a clean working tree. Nothing that exists
  is overwritten. Every Rust release is marked as a pre-release on GitHub; see docs\development\RELEASING.md.
.PARAMETER Previous
  Signed manifests of earlier releases to reuse parts from, in place of looking them up on GitHub.
.PARAMETER NoPrevious
  Packages every part again.
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 1.0.0 -Build -Sign -FfmpegDir C:\ffmpeg\bin
  powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -Version 1.0.0 -Publish -NotesFile notes.md
#>
param(
    [string]$Version,
    [string]$BuildDir,
    [string]$FfmpegDir = $env:WINSHOT_FFMPEG_DIR,
    [switch]$Build,
    [switch]$Sign,
    [string[]]$Previous,
    [switch]$NoPrevious,
    [switch]$Publish,
    [string]$NotesFile,
    [switch]$Draft
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
. (Join-Path $PSScriptRoot "packaging\common.ps1")

$repo = "neoyarus/Winshot"
$manifestName = "winshot-rust-update.json"
if (-not $Version) { $Version = Get-CargoVersion }
Assert-Version $Version
$tag = "rust-v$Version"
$prerelease = $Version.Contains("-")
if (-not $BuildDir) { $BuildDir = Join-Path $RepositoryRoot "dist\rust-$Version" }
$BuildDir = Resolve-FullPath $BuildDir
$setup = Join-Path $BuildDir "WinshotRust-Setup-$Version.exe"
$updateDir = Join-Path $BuildDir "update"
$manifest = Join-Path $updateDir $manifestName

function Invoke-Git([string[]]$Arguments) { Get-Native "git" (@("-C", $RepositoryRoot) + $Arguments) }

# Only a tested, complete build of exactly this commit may be signed or published.
function Assert-Build {
    $file = Join-Path $BuildDir "build.json"
    if (-not (Test-Path -LiteralPath $file)) { throw "There is no build in $BuildDir. Run this script with -Build first." }
    $info = Get-Content -LiteralPath $file -Raw | ConvertFrom-Json
    if ($info.version -cne $Version) { throw "$BuildDir holds version $($info.version)." }
    if ($info.synthetic -or -not $info.tested -or -not $info.ffmpeg) {
        throw "$BuildDir is a test build (made with -SyntheticPayload, -SkipTests or -WithoutFfmpeg)."
    }
    if ($info.dirty) { throw "$BuildDir was built from uncommitted changes." }
    if ($info.commit -ne "$(Invoke-Git @('rev-parse', 'HEAD'))".Trim()) { throw "$BuildDir was built from another commit ($($info.commit))." }
    if (Invoke-Git @("status", "--porcelain")) { throw "The working tree has uncommitted changes." }
    if ((Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash -ne $info.sha256) { throw "$setup changed after it was built." }
}

# The newest earlier stable release's manifest and, for a beta, the newest earlier beta's too. A stable release only
# points at stable ones, so betas can be deleted later. GitHub marks them all as pre-releases: the tag decides.
function Get-PreviousManifests {
    $releases = (Get-Native "gh" @("release", "list", "--repo", $repo, "--limit", "1000", "--exclude-drafts", "--json", "tagName")) -join "`n" | ConvertFrom-Json
    $key = Get-VersionKey $Version
    $older = @($releases | ForEach-Object { $_.tagName } | Where-Object { $_ -cmatch '^rust-v' } |
        ForEach-Object { $_.Substring(6) } | Where-Object { $_ -cmatch $VersionPattern } |
        Where-Object { [string]::CompareOrdinal((Get-VersionKey $_), $key) -lt 0 })
    $folder = Join-Path $BuildDir "previous-$(Get-Date -Format yyyyMMdd-HHmmss)"
    foreach ($beta in $(if ($prerelease) { $false, $true } else { , $false })) {
        $newest = $null
        foreach ($candidate in $older | Where-Object { $_.Contains("-") -eq $beta }) {
            if (-not $newest -or [string]::CompareOrdinal((Get-VersionKey $candidate), (Get-VersionKey $newest)) -gt 0) { $newest = $candidate }
        }
        if (-not $newest) { continue }
        $target = Join-Path $folder $newest
        Invoke-Native "gh" @("release", "download", "rust-v$newest", "--repo", $repo, "--pattern", $manifestName, "--dir", $target)
        Join-Path $target $manifestName
    }
}

function Assert-Download($Component) {
    $response = Invoke-WebRequest -Uri $Component.url -Method Head -UseBasicParsing
    if ([long]"$($response.Headers['Content-Length'])" -ne [long]$Component.size) { throw "$($Component.url) isn't the expected $($Component.size)-byte package." }
}

if (-not ($Build -or $Sign -or $Publish)) {
    Write-Host "Winshot Rust $Version ($tag)"
    Write-Host "  built:  $(if (Test-Path -LiteralPath $setup) { $setup } else { 'no (-Build)' })"
    Write-Host "  signed: $(if (Test-Path -LiteralPath $manifest) { $manifest } else { 'no (-Sign)' })"
    Write-Host "Nothing was built, signed or published."
    return
}
if ($Previous -and $NoPrevious) { throw "Use either -Previous or -NoPrevious." }
if ($Publish) {
    # Shown in the update window, so they have to be written, not generated.
    if (-not $NotesFile) { throw "-Publish needs -NotesFile." }
    $NotesFile = Resolve-FullPath $NotesFile
    if (-not (Test-Path -LiteralPath $NotesFile -PathType Leaf)) { throw "$NotesFile doesn't exist." }
}

if ($Build) { & (Join-Path $PSScriptRoot "build-installer.ps1") -Version $Version -OutDir $BuildDir -FfmpegDir $FfmpegDir }

if ($Sign) {
    Write-Step "Signing $tag"
    Assert-Build
    if (Test-Path -LiteralPath $updateDir) { throw "$updateDir already exists: this build is signed already." }
    $manifests = @(if ($Previous) { $Previous | ForEach-Object { Resolve-FullPath $_ } } elseif (-not $NoPrevious) { Get-PreviousManifests })
    $arguments = @("release", "--publish", (Join-Path $BuildDir "publish"), "--version", $Version, "--installer", $setup, "--out", $updateDir)
    foreach ($file in $manifests) { $arguments += @("--previous", $file) }
    Invoke-Native (Build-Signer) $arguments
    Invoke-Native (Build-Signer) @("verify", "--manifest", $manifest, "--installer", $setup)
}

if ($Publish) {
    Write-Step "Checking $tag"
    Assert-Build
    if (-not (Test-Path -LiteralPath $manifest)) { throw "This build isn't signed. Run this script with -Sign first." }
    Invoke-Native (Build-Signer) @("verify", "--manifest", $manifest, "--installer", $setup)
    $components = ((Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json).manifest | ConvertFrom-Json).components
    $branch = "$(Invoke-Git @('rev-parse', '--abbrev-ref', 'HEAD'))".Trim()
    if ($branch -notin "main", "rustshot") { throw "Release from main or rustshot (currently on $branch)." }
    Invoke-Native "gh" @("auth", "status", "--hostname", "github.com")
    Invoke-Native "git" @("-C", $RepositoryRoot, "fetch", "origin", "--tags", "--quiet")
    if (Invoke-Git @("tag", "--list", $tag)) { throw "Tag $tag already exists." }
    if (Invoke-Git @("branch", "--remotes", "--list", "origin/$branch")) {
        $behind = "$(Invoke-Git @('rev-list', '--count', "HEAD..origin/$branch"))".Trim()
        if ($behind -ne "0") { throw "$branch is $behind commit(s) behind origin/$branch; pull first." }
    }
    $here = "/releases/download/$tag/"
    foreach ($component in $components | Where-Object { -not $_.url.Contains($here) }) { Assert-Download $component }

    Write-Step "Tagging $tag and pushing"
    Invoke-Native "git" @("-C", $RepositoryRoot, "tag", "-a", $tag, "-m", "Winshot Rust $Version")
    Invoke-Native "git" @("-C", $RepositoryRoot, "push", "origin", "refs/heads/${branch}:refs/heads/$branch", "refs/tags/$tag")

    Write-Step "Creating the GitHub release"
    $files = @($setup) + @(Get-ChildItem -LiteralPath $updateDir -File | ForEach-Object { $_.FullName })
    # Always a pre-release, stable versions too: WPF copies ask GitHub for the latest release, which skips those.
    $arguments = @("release", "create", $tag) + $files + @("--repo", $repo, "--title", "Winshot Rust $Version", "--verify-tag",
        "--prerelease", "--notes-file", $NotesFile)
    if ($Draft) { $arguments += "--draft" }
    try { Invoke-Native "gh" $arguments }
    catch { throw "gh release create failed. The tag is pushed, so finish by hand: gh release create $tag <files in $BuildDir> --prerelease --verify-tag --notes-file $NotesFile" }

    if (-not $Draft) {
        Write-Step "Checking the downloads"
        foreach ($component in $components) { Assert-Download $component }
    }
    Write-Step "$(if ($Draft) { 'Drafted' } else { 'Released' }) $tag"
}
