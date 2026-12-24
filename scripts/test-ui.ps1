<#
.SYNOPSIS
  Renders synthetic Winshot captures and exercises native windows away from the desktop.
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\test-ui.ps1
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\test-ui.ps1 -Binary dist\rust-1.0.0\publish\Winshot.exe
#>
[CmdletBinding()]
param(
    [string]$Binary,
    [string]$OutDir,
    [switch]$OffscreenOnly
)
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "packaging\common.ps1")
if (-not $Binary) {
    $manifest = Join-Path $RepositoryRoot "Cargo.toml"
    Invoke-Native "cargo" @("build", "--locked", "--release", "-p", "winshot", "--manifest-path", $manifest)
    $metadata = Get-Native "cargo" @("metadata", "--locked", "--no-deps", "--format-version", "1", "--manifest-path", $manifest) | ConvertFrom-Json
    $Binary = Join-Path $metadata.target_directory "release\Winshot.exe"
}
$Binary = (Resolve-Path -LiteralPath $Binary).ProviderPath
if (-not $OutDir) {
    $OutDir = Join-Path $RepositoryRoot ("target\ui-" + [Guid]::NewGuid().ToString("N"))
}
if (Test-Path -LiteralPath $OutDir) { throw "Choose a new folder for the self-test. $OutDir already exists." }
$OutDir = (New-Item -ItemType Directory -Path $OutDir -Force).FullName
$arguments = @("--selftest", ('"' + $OutDir + '"'))
if (-not $OffscreenOnly) { $arguments += "--windows" }
$stderr = Join-Path $OutDir "stderr.log"
$process = Start-Process -FilePath $Binary -WindowStyle Hidden -PassThru -ArgumentList $arguments -RedirectStandardError $stderr
try {
    # Open the process handle before waiting, including on Windows PowerShell 5.1.
    $null = $process.Handle
    if (-not $process.WaitForExit(120000)) {
        $process.Kill()
        throw "Winshot self-test timed out. See $stderr"
    }
    $status = Join-Path $OutDir "result.json"
    if ($process.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $status)) {
        throw "Winshot exited with $($process.ExitCode). $(Get-Content -LiteralPath $stderr -Raw)"
    }
    $result = Get-Content -LiteralPath $status -Raw -Encoding UTF8 | ConvertFrom-Json
    if (-not $result.passed -or $result.windows -ne (-not $OffscreenOnly)) { throw "Check failed. See $status" }
    foreach ($name in @("capture.png","selection.png","editor.png","editor-compact.png","recording.png","frame.png","settings.png","walkthrough.png","export.png","editable.winshot")) {
        if ((Get-Item -LiteralPath (Join-Path $OutDir $name)).Length -lt 1) { throw "Missing output $name." }
    }
    Write-Host "Winshot $($result.version) self-test passed. Results in $OutDir"
} finally { $process.Dispose() }
