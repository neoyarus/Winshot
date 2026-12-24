<#
.SYNOPSIS
  Verify a local Rust build without installing it. Accepts either a staged or a full build.
.DESCRIPTION
  Checks the file inventory, sizes and SHA-256, then runs the packaged app's isolated self-test.
  With -Native, verify the administrator protocol and run the Studio and vision test executables next to copies of the shipped libraries,
  models and FFmpeg. This needs the English OCR language pack and Windows face analysis.
  Only use this on your own local builds. File hashes are consistency checks, not authentication.
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\test-package.ps1 -BuildDir dist\rust-1.0.0 -Native
#>
[CmdletBinding()]
param([string]$BuildDir, [switch]$Native)
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "packaging\common.ps1")
if (-not $BuildDir) { $BuildDir = Join-Path $RepositoryRoot ("dist\rust-" + (Get-CargoVersion)) }
$BuildDir = (Resolve-Path -LiteralPath $BuildDir).ProviderPath
$publish = Join-Path $BuildDir "publish"
$fileList = "winshot-rust-files.json"
$list = Get-Content -LiteralPath (Join-Path $publish $fileList) -Encoding UTF8 -Raw | ConvertFrom-Json
if ($list.format -ne 1 -or $list.product -cne "winshot-rust") { throw "Unrecognized file list." }
Assert-Version $list.version
Write-Step "Verifying Winshot $($list.version) in $publish"
# Compare against the directory listing before interpreting any path in the manifest.
$actual = Get-Tree $publish
$actual.Remove($fileList)
foreach ($required in "Winshot.exe", "WinshotRust-Apply.exe", $ElevatedFileName, "onnxruntime.dll", "DirectML.dll") {
    if (-not $actual.ContainsKey($required)) { throw "Missing $required" }
}
foreach ($file in $list.files) {
    $relative = $file.path.Replace("/", "\")
    if (-not $actual.ContainsKey($relative)) { throw "Missing or repeated entry $relative" }
    if ($actual[$relative] -ne $file.sha256 -or (Get-Item -LiteralPath (Join-Path $publish $relative)).Length -ne $file.size) {
        throw "Size or SHA-256 mismatch for $relative"
    }
    $actual.Remove($relative)
}
if ($actual.Count) { throw "Files absent from the manifest: $($actual.Keys -join ', ')" }
Write-Step "$($list.files.Count) payload files verified"
$helper = Get-Item -LiteralPath (Join-Path $publish $ElevatedFileName)
if ($helper.VersionInfo.ProductVersion -cne $list.version -or $helper.VersionInfo.OriginalFilename -cne $ElevatedFileName) {
    throw "The administrator helper metadata differs from the package."
}
$metadata = Join-Path $BuildDir "build.json"
if (Test-Path -LiteralPath $metadata -PathType Leaf) {
    $build = Get-Content -LiteralPath $metadata -Encoding UTF8 -Raw | ConvertFrom-Json
    $name = "WinshotRust-Setup-$($list.version).exe"
    if ($build.synthetic -or $build.version -cne $list.version -or $build.installer -cne $name) { throw "Inconsistent build information." }
    if ((Get-FileHash -LiteralPath (Join-Path $BuildDir $name) -Algorithm SHA256).Hash -ne $build.sha256) {
        throw "Installer SHA-256 mismatch."
    }
    Write-Step "Verified $name from $($build.commit)"
}
$work = Join-Path $RepositoryRoot ("target\verify-" + [guid]::NewGuid().ToString("N"))
New-EmptyFolder $work
$ui = Join-Path $work "ui"
& (Join-Path $PSScriptRoot "test-ui.ps1") -Binary (Join-Path $publish "Winshot.exe") -OutDir $ui
$result = Get-Content -LiteralPath (Join-Path $ui "result.json") -Raw -Encoding UTF8 | ConvertFrom-Json
if ($result.version -cne $list.version) { throw "The application version differs from the package version." }
if (-not $Native) { return }

Write-Step "Checking the packaged app and administrator helper over a test pipe"
$previousRelease = $env:WINSHOT_TEST_RELEASE
try {
    $env:WINSHOT_TEST_RELEASE = $publish
    # The signed test release compresses the actual binaries. Use the release
    # profile for the packager as we do when producing the distribution.
    Invoke-Native "cargo" @("test","--release","--locked","--manifest-path",(Join-Path $RepositoryRoot "Cargo.toml"),
        "-p","winshot-elevated","--lib","server::protocol_tests::verify_packaged_binaries_over_windows_pipe",
        "--","--exact","--ignored")
}
finally { $env:WINSHOT_TEST_RELEASE = $previousRelease }

Write-Step "Building the native test programs"
$manifest = Join-Path $RepositoryRoot "Cargo.toml"
$programs = @{}
# Use the artifacts from this build, avoiding stale copies in target\debug\deps.
Get-Native "cargo" @("test", "--no-run", "--workspace", "--locked", "--manifest-path", $manifest, "--message-format=json-render-diagnostics") |
    Where-Object { $_ -match '"executable":"[^"]*winshot_(vision|studio)-[^"]*\.exe"' } |
    ForEach-Object {
        $event = $_ | ConvertFrom-Json
        if ($event.reason -eq "compiler-artifact" -and $event.profile.test) {
            $programs[$event.target.name] = $event.executable
        }
    }
foreach ($name in "winshot_vision", "winshot_studio") {
    if (-not $programs.ContainsKey($name)) { throw "Cargo did not report the $name test program." }
    Copy-Item -LiteralPath $programs[$name] -Destination (Join-Path $work "$name.exe")
}
foreach ($name in "Resources","ffmpeg","onnxruntime.dll","DirectML.dll","msvcp140.dll","msvcp140_1.dll","vcruntime140.dll","vcruntime140_1.dll") {
    Copy-Item -LiteralPath (Join-Path $publish $name) -Destination $work -Recurse
}
foreach ($name in "ffmpeg\ffmpeg.exe","ffmpeg\ffprobe.exe","Resources\Models\isnet-general-use.onnx",
    "Resources\Models\ppocr_v5_mobile_det.onnx","Resources\Models\retinaface_mv2.onnx",
    "Resources\Models\yolox_s.onnx","Resources\Models\yunet_n_dynamic.onnx") {
    if (-not (Test-Path -LiteralPath (Join-Path $work $name) -PathType Leaf)) { throw "Missing $name" }
}
$previousFfmpeg = $env:WINSHOT_FFMPEG_DIR
try {
    $env:WINSHOT_FFMPEG_DIR = $null
    Write-Step "Checking Windows OCR and the packaged models"
    Invoke-Native (Join-Path $work "winshot_vision.exe") @("--ignored","--test-threads=1")
    Write-Step "Checking Studio with the packaged FFmpeg"
    Invoke-Native (Join-Path $work "winshot_studio.exe") @("--test-threads=4")
}
finally { $env:WINSHOT_FFMPEG_DIR = $previousFfmpeg }
Write-Step "Package checks passed. Results in $work"
