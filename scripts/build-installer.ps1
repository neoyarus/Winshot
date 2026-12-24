<#
.SYNOPSIS
  Tests and builds the Rust edition of Winshot and packages it with Inno Setup.
.DESCRIPTION
  Writes only into a new folder, dist\rust-<version> by default, and never into an existing one:
    publish\                          exactly the installed files, winshot-rust-files.json included
    WinshotRust-Setup-<version>.exe   the installer
    build.json                        commit, tests and hashes, which release.ps1 checks before signing
  It signs, installs and uploads nothing and doesn't use the update key. See docs\development\RELEASING.md.
.PARAMETER Version
  1.2.3 or 1.2.3-beta.1. The default is the version in crates\app\Cargo.toml.
.PARAMETER FfmpegDir
  The folder with the ffmpeg.exe and ffprobe.exe to ship (default: WINSHOT_FFMPEG_DIR). It must be the real build with
  its licence, not Chocolatey's or Scoop's shims.
.PARAMETER WithoutFfmpeg
  Leaves FFmpeg out: Studio then needs one on the PATH. release.ps1 refuses to sign such a build.
.PARAMETER SkipTests
  For trying out the packaging. release.ps1 refuses to sign such a build.
.PARAMETER StageOnly
  Stops after filling the publish folder.
.PARAMETER SyntheticPayload
  Packages tiny placeholder files to check the scripts: no app build, models or FFmpeg. The result is
  WinshotRust-Test-Setup-<version>.exe, with a separate app id.
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1 -FfmpegDir C:\ffmpeg\bin
#>
param(
    [string]$Version,
    [string]$FfmpegDir = $env:WINSHOT_FFMPEG_DIR,
    [switch]$WithoutFfmpeg,
    [string]$OutDir,
    [switch]$SkipTests,
    [switch]$StageOnly,
    [switch]$SyntheticPayload
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
. (Join-Path $PSScriptRoot "packaging\common.ps1")

# What nuget.org serves for exactly these versions. crates\vision needs ONNX Runtime 1.24 or later.
$onnxRuntime = @{
    Id = "microsoft.ml.onnxruntime.directml"; Version = "1.24.4"
    Sha256 = "57E9F11B73437BEF7A309496135D4C1F96B1A8E9DDBA60013FA27BFC1D788681"
}
$directMl = @{
    Id = "microsoft.ai.directml"; Version = "1.15.4"
    Sha256 = "4E7CB7DDCE8CF837A7A75DC029209B520CA0101470FCDF275C1F49736A3615B9"
}

function Copy-New([string]$Source, [string]$Destination) {
    New-Item -ItemType Directory -Force (Split-Path -Parent $Destination) | Out-Null
    if (Test-Path -LiteralPath $Destination) { throw "Two sources for $Destination" }
    Copy-Item -LiteralPath $Source -Destination $Destination
}

# The .nupkg from NuGet's cache, ours, or nuget.org. Its hash is checked every time.
function Get-NuGetPackage($Package) {
    $file = "$($Package.Id).$($Package.Version).nupkg"
    $nuget = if ($env:NUGET_PACKAGES) { $env:NUGET_PACKAGES } else { Join-Path $env:USERPROFILE ".nuget\packages" }
    $cache = Join-Path $PSScriptRoot ".cache"
    foreach ($path in (Join-Path $nuget "$($Package.Id)\$($Package.Version)\$file"), (Join-Path $cache $file)) {
        if (Test-Path -LiteralPath $path) {
            if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -eq $Package.Sha256) { return $path }
            Write-Warning "$path isn't the expected package; ignoring it."
        }
    }
    New-Item -ItemType Directory -Force $cache | Out-Null
    $download = Join-Path $cache "$file.$PID.download"
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        Invoke-WebRequest -UseBasicParsing -OutFile $download `
            -Uri "https://api.nuget.org/v3-flatcontainer/$($Package.Id)/$($Package.Version)/$file"
        if ((Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash -ne $Package.Sha256) { throw "$file did not match its checksum." }
        Move-Item -LiteralPath $download -Destination (Join-Path $cache $file) -Force
    }
    finally { if (Test-Path -LiteralPath $download) { Remove-Item -LiteralPath $download -Force } }
    Join-Path $cache $file
}

function Expand-NuGetPackage($Package, [hashtable]$Files) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead((Get-NuGetPackage $Package))
    try {
        foreach ($name in $Files.Keys) {
            $entry = $zip.GetEntry($name)
            if (-not $entry) { throw "$($Package.Id) has no $name" }
            $target = Join-Path $publish $Files[$name]
            New-Item -ItemType Directory -Force (Split-Path -Parent $target) | Out-Null
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target)
        }
    }
    finally { $zip.Dispose() }
}

# Checked before the long build. A shim or launcher only works on this PC.
function Assert-Ffmpeg([string]$Folder) {
    foreach ($name in "ffmpeg.exe", "ffprobe.exe") {
        $file = Get-Item -LiteralPath (Join-Path $Folder $name) -ErrorAction SilentlyContinue
        if (-not $file) { throw "$Folder has no $name" }
        $shared = Test-Path (Join-Path $Folder "avcodec-*.dll")
        if ("$($file.VersionInfo.ProductName) $($file.VersionInfo.FileDescription)" -match 'shim' -or
            ($file.Length -lt 5MB -and -not $shared)) {
            throw "$($file.FullName) only starts an FFmpeg installed elsewhere. Pass that FFmpeg's own bin folder (for Chocolatey: ...\chocolatey\lib\ffmpeg\tools\ffmpeg\bin)."
        }
    }
}

function Copy-Ffmpeg([string]$Folder) {
    $target = Join-Path $publish "ffmpeg"
    $notices = Join-Path $publish "licenses\ffmpeg"
    New-Item -ItemType Directory -Force $target, $notices | Out-Null
    $programs = @(Get-ChildItem -LiteralPath $Folder -File | Where-Object { $_.Name -in "ffmpeg.exe", "ffprobe.exe" -or $_.Extension -eq ".dll" })
    $programs | Copy-Item -Destination $target

    # Asks the copies, which also shows that they run from here.
    $about = @(Get-Native (Join-Path $target "ffmpeg.exe") @("-version"))
    $probe = @(Get-Native (Join-Path $target "ffprobe.exe") @("-version"))
    if ("$($about[0])" -notmatch '^ffmpeg version (\S+)') { throw "Unexpected answer from ffmpeg.exe: $($about[0])" }
    $found = $Matches[1]
    if ("$($probe[0])" -notlike "ffprobe version $found *") { throw "ffmpeg.exe and ffprobe.exe are different versions." }
    if ("$about" -match '--enable-nonfree') { throw "This FFmpeg was built with --enable-nonfree, so it can't be distributed." }
    $encoders = @(Get-Native (Join-Path $target "ffmpeg.exe") @("-hide_banner", "-v", "error", "-encoders")) -join "`n"
    # Studio exports with x264, or without it Windows' own encoder.
    foreach ($encoder in "(libx264|h264_mf)", "aac") {
        if ($encoders -notmatch "(?m)^\s*\S+\s+$encoder\s") { throw "This FFmpeg has no $encoder encoder, which Studio needs." }
    }

    $folders = $Folder, (Split-Path -Parent $Folder)
    $documents = @(Get-ChildItem -LiteralPath $folders -File | Where-Object { $_.Name -match '^(LICEN[CS]E|COPYING|README)([-_.].*)?$' })
    if (-not ($documents | Where-Object { $_.Name -notlike "README*" })) { throw "There is no FFmpeg licence file in $($folders -join ' or ')." }
    foreach ($document in $documents) {
        $name = if ($document.Extension) { $document.Name } else { "$($document.Name).txt" }
        Copy-New $document.FullName (Join-Path $notices $name)
    }
    if (-not ($documents | Where-Object { $_.Name -like "README*" } | Select-String -Pattern "source" -Quiet)) {
        Write-Warning "This FFmpeg's folder doesn't say where its source is. Its licence requires telling people; see RELEASING.md."
    }
    $hashes = $programs | ForEach-Object { "$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant())  $($_.Name)" }
    $text = @("The FFmpeg programs shipped with Winshot, unmodified.", "") + $about + @("", "SHA-256") + $hashes
    [IO.File]::WriteAllLines((Join-Path $notices "BUILD.txt"), [string[]]$text)
    $found
}

function Copy-VisualCRuntime {
    $folder = Split-Path -Parent (Find-VisualStudioFile "VC\Redist\MSVC\**\x64\Microsoft.VC*.CRT\vcruntime140.dll")
    # onnxruntime.dll needs all four, Winshot.exe the third.
    foreach ($name in $VisualCRuntime) {
        Copy-New (Join-Path $folder $name) (Join-Path $publish $name)
    }
}

# Every program must be x64 and find its DLLs on a PC without developer tools.
function Assert-Dependencies {
    $dumpbin = Find-VisualStudioFile "VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe"
    foreach ($file in Get-ChildItem -LiteralPath $publish -Recurse -File | Where-Object { $_.Extension -in ".exe", ".dll" }) {
        $output = @(Get-Native $dumpbin @("/nologo", "/headers", "/dependents", $file.FullName))
        if (-not ($output -match '^\s+8664 machine')) { throw "$($file.Name) isn't an x64 program." }
        # The applier and the protected administrator helper run outside the app folder.
        $standalone = $file.Name -in "WinshotRust-Apply.exe", $ElevatedFileName
        foreach ($line in $output -match '^    \S+\.dll\s*$') {
            $name = $line.Trim()
            if (-not $standalone -and (Test-Path -LiteralPath (Join-Path $file.DirectoryName $name))) { continue }
            if ($name -match '^(api|ext)-ms-') { continue }
            # This PC may have the C++ runtime installed; other PCs may not.
            $system = $name -notmatch '^(vcruntime|msvcp|concrt|vcomp|vccorlib|mfc)\d' -and
                (Test-Path -LiteralPath (Join-Path $env:SystemRoot "System32\$name"))
            if (-not $system) { throw "$($file.Name) needs $name, which the installer doesn't ship$(if ($standalone) { ' for it' })." }
        }
    }
}

function Assert-ProgramVersion([string]$Program) {
    $info = (Get-Item -LiteralPath $Program).VersionInfo
    $name = Split-Path -Leaf $Program
    if ("$($info.ProductVersion)".Trim() -cne $Version) {
        throw "$name has version '$($info.ProductVersion)'. Expected WINSHOT_VERSION $Version."
    }
    if ($info.OriginalFilename -cne $name) {
        throw "The embedded filename '$($info.OriginalFilename)' differs from $name."
    }
    $bytes = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($Program))
    if ($bytes.IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
        Write-Warning "$name contains this PC's user folder name."
    }
}

if (-not $Version) { $Version = Get-CargoVersion }
Assert-Version $Version
if (-not $OutDir) { $OutDir = Join-Path $RepositoryRoot "dist\rust-$Version$(if ($SyntheticPayload) { '-synthetic' })" }
$OutDir = Resolve-FullPath $OutDir
if (Test-Path -LiteralPath $OutDir) { throw "$OutDir already exists. Earlier builds are never overwritten: move it away or pass another -OutDir." }
if (-not $StageOnly) { [void](Find-InnoSetup) }
if (-not $SyntheticPayload -and -not $WithoutFfmpeg) {
    if (-not $FfmpegDir) { throw "Studio needs FFmpeg. Pass -FfmpegDir <folder with ffmpeg.exe and ffprobe.exe>, or -WithoutFfmpeg for a test build." }
    $FfmpegDir = (Resolve-FullPath $FfmpegDir).TrimEnd("\")
    Assert-Ffmpeg $FfmpegDir
}
$commit = "$(Get-Native 'git' @('-C', $RepositoryRoot, 'rev-parse', 'HEAD'))".Trim()
$dirty = [bool](Get-Native "git" @("-C", $RepositoryRoot, "status", "--porcelain"))

if (-not $SkipTests -and -not $SyntheticPayload) {
    Write-Step "Running tests"
    $previousFfmpeg = $env:WINSHOT_FFMPEG_DIR
    try {
        if (-not $WithoutFfmpeg) { $env:WINSHOT_FFMPEG_DIR = $FfmpegDir }
        Invoke-Native "cargo" @("test", "--workspace", "--locked", "--manifest-path", (Join-Path $RepositoryRoot "Cargo.toml"))
    }
    finally { $env:WINSHOT_FFMPEG_DIR = $previousFfmpeg }
}

Write-Step "Building the release tool"
$signer = Build-Signer
if (-not $SyntheticPayload) {
    Write-Step "Building Winshot $Version"
    $app = Build-Program "winshot" "Winshot" -AppVersion $Version
    Assert-ProgramVersion $app
    Write-Step "Building the update applier"
    $applier = Build-Applier
    Write-Step "Building the administrator helper"
    $elevated = Build-Program "winshot-elevated" $ElevatedProgram -StaticRuntime -AppVersion $Version
    Assert-ProgramVersion $elevated
    Write-Step "Fetching models"
    & (Join-Path $PSScriptRoot "fetch-models.ps1") | Out-Null
}

Write-Step "Filling the publish folder"
New-EmptyFolder $OutDir
$publish = Join-Path $OutDir "publish"
New-EmptyFolder $publish
$ffmpegVersion = $null
if ($SyntheticPayload) {
    $placeholders = @("Winshot.exe", "WinshotRust-Apply.exe", $ElevatedFileName, "onnxruntime.dll", "DirectML.dll") +
        $VisualCRuntime + @($VisionModels | ForEach-Object { "Resources\Models\$_" })
    if (-not $WithoutFfmpeg) { $placeholders += "ffmpeg\ffmpeg.exe", "ffmpeg\ffprobe.exe" }
    foreach ($name in $placeholders) {
        $path = Join-Path $publish $name
        New-Item -ItemType Directory -Force (Split-Path -Parent $path) | Out-Null
        [IO.File]::WriteAllText($path, "Placeholder for $name`n" * 500)
    }
}
else {
    Copy-New $app (Join-Path $publish "Winshot.exe")
    Copy-New $applier (Join-Path $publish "WinshotRust-Apply.exe")
    Copy-New $elevated (Join-Path $publish $ElevatedFileName)
    foreach ($model in $VisionModels) {
        Copy-New (Join-Path $RepositoryRoot "src\Winshot\Resources\Models\$model") (Join-Path $publish "Resources\Models\$model")
    }
    Expand-NuGetPackage $onnxRuntime @{
        "runtimes/win-x64/native/onnxruntime.dll" = "onnxruntime.dll"
        "LICENSE" = "licenses\onnxruntime\LICENSE.txt"; "ThirdPartyNotices.txt" = "licenses\onnxruntime\ThirdPartyNotices.txt"
    }
    Expand-NuGetPackage $directMl @{
        "bin/x64-win/DirectML.dll" = "DirectML.dll"
        "LICENSE.txt" = "licenses\directml\LICENSE.txt"; "ThirdPartyNotices.txt" = "licenses\directml\ThirdPartyNotices.txt"
    }
    Copy-VisualCRuntime
    if (-not $WithoutFfmpeg) { $ffmpegVersion = Copy-Ffmpeg $FfmpegDir }
    Write-Step "Collecting the Rust libraries' licences"
    & (Join-Path $PSScriptRoot "packaging\rust-licenses.ps1") -Output (Join-Path $publish "licenses\RUST-CRATES.txt")
    Write-Step "Checking what the programs depend on"
    Assert-Dependencies
}
Copy-New (Join-Path $RepositoryRoot "LICENSE") (Join-Path $publish "LICENSE.txt")
Copy-New (Join-Path $RepositoryRoot "NOTICE.md") (Join-Path $publish "NOTICE.md")
Copy-New (Join-Path $PSScriptRoot "packaging\THIRD-PARTY-NOTICES.txt") (Join-Path $publish "THIRD-PARTY-NOTICES.txt")

Write-Step "Listing files for component updates"
Invoke-Native $signer @("files", $publish, $Version)
$inventory = Get-Content -LiteralPath (Join-Path $publish "winshot-rust-files.json") -Encoding UTF8 -Raw | ConvertFrom-Json
Assert-PayloadComponents $inventory.files -WithoutFfmpeg:$WithoutFfmpeg
if ($StageOnly) { Write-Step "Done: $publish"; return }

Write-Step "Building the installer"
$setup = Build-Setup $Version $publish $OutDir -Test:$SyntheticPayload
[ordered]@{
    version   = $Version
    commit    = $commit
    dirty     = $dirty
    tested    = -not ($SkipTests -or $SyntheticPayload)
    synthetic = [bool]$SyntheticPayload
    ffmpeg    = $ffmpegVersion
    installer = [IO.Path]::GetFileName($setup)
    sha256    = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash
} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $OutDir "build.json") -Encoding ascii
Write-Step "Done: $setup ($([math]::Round((Get-Item -LiteralPath $setup).Length / 1MB, 1)) MB, unsigned)"
