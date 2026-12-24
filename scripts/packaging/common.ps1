# Shared by build-installer.ps1, release.ps1 and test-component-update.ps1. Dot-source it; it does nothing by itself.
# ASCII only: Windows PowerShell reads scripts without a BOM as ANSI.

$RepositoryRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$Triple = "x86_64-pc-windows-msvc"
$ElevatedProgram = "WinshotRust-Elevated"
$ElevatedFileName = "$ElevatedProgram.exe"
$VisionModels = "isnet-general-use.onnx", "ppocr_v5_mobile_det.onnx", "retinaface_mv2.onnx", "yolox_s.onnx", "yunet_n_dynamic.onnx"
$VisualCRuntime = "msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll"
$VersionPattern = '^((?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*))(?:-([a-z]+(?:\.(?:0|[1-9]\d*))?))?$'

function Write-Step([string]$Text) { Write-Host "==> $Text" }

# Runs a program with its output on the console, and stops the script if it fails.
function Invoke-Native([string]$Program, [string[]]$Arguments) {
    # With "Stop", Windows PowerShell can take a line on stderr for a failure.
    $ErrorActionPreference = "Continue"
    & $Program @Arguments | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "$([IO.Path]::GetFileName($Program)) $($Arguments[0]) failed (exit code $LASTEXITCODE)" }
}

# The same, but returns the output lines.
function Get-Native([string]$Program, [string[]]$Arguments) {
    $ErrorActionPreference = "Continue"
    $output = & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$([IO.Path]::GetFileName($Program)) $($Arguments[0]) failed (exit code $LASTEXITCODE)" }
    $output
}

function Get-CargoVersion {
    $match = Select-String -LiteralPath (Join-Path $RepositoryRoot "crates\app\Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' |
        Select-Object -First 1
    if (-not $match) { throw "crates\app\Cargo.toml has no version." }
    $match.Matches[0].Groups[1].Value
}

function Assert-Version([string]$Version) {
    if ($Version -cnotmatch $VersionPattern) { throw "The version must look like 1.2.3 or 1.2.3-beta.1, not '$Version'." }
}

# Checking every hash alone misses a file left out of both the package and its
# inventory. The updater also needs the app, helper and models in the right parts.
function Assert-PayloadComponents([object[]]$Files, [switch]$WithoutFfmpeg) {
    $required = @{
        "Winshot.exe" = "app"
        $ElevatedFileName = "app"
        "WinshotRust-Apply.exe" = "updater"
        "onnxruntime.dll" = "libraries"
        "DirectML.dll" = "libraries"
    }
    foreach ($name in $VisualCRuntime) { $required[$name] = "libraries" }
    foreach ($model in $VisionModels) {
        $stem = [IO.Path]::GetFileNameWithoutExtension($model)
        $required["Resources/Models/$model"] = "model-" + ($stem -replace '[_. ]', '-')
    }
    if (-not $WithoutFfmpeg) {
        $required["ffmpeg/ffmpeg.exe"] = "ffmpeg"
        $required["ffmpeg/ffprobe.exe"] = "ffmpeg"
    }
    $seen = @{}
    foreach ($file in $Files) {
        $name = [string]$file.path
        if (-not $name -or $seen.ContainsKey($name)) { throw "Missing or repeated payload path '$name'." }
        $seen[$name] = $true
        if ($WithoutFfmpeg -and $name -like "ffmpeg/*") { throw "Unexpected FFmpeg file $name in a build without FFmpeg." }
        if (-not $required.ContainsKey($name)) { continue }
        if ($file.component -cne $required[$name]) { throw "Expected $name in the $($required[$name]) component." }
        if ($file.size -le 0) { throw "Empty package file $name." }
        $required.Remove($name)
    }
    if ($required.Count) { throw "Missing package files: $(@($required.Keys | Sort-Object) -join ', ')" }
}

# A string that sorts, by character code, the way SemVer orders the versions Assert-Version accepts.
function Get-VersionKey([string]$Version) {
    Assert-Version $Version
    $core, $suffix = $Version.Split("-", 2)
    $key = ($core.Split(".") | ForEach-Object { $_.PadLeft(10, "0") }) -join ""
    if (-not $suffix) { return $key + "~" }
    $word, $number = $suffix.Split(".", 2)
    if ($number) { $key + $word + "!" + $number.PadLeft(10, "0") } else { $key + $word }
}

function Find-InnoSetup {
    $compiler = @(
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
    ) | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (-not $compiler) { throw "Inno Setup 6 (ISCC.exe) not found. Install it with: winget install JRSoftware.InnoSetup --scope user" }
    $compiler
}

# Compiles installer\Winshot.iss. -Test makes the flavour that can't touch a real installation. Returns the Setup's path.
function Build-Setup([string]$Version, [string]$Publish, [string]$Output, [switch]$Test) {
    Assert-Version $Version
    $arguments = @("/Q", "/DAppVersion=$Version", "/DNumericVersion=$($Version.Split('-')[0])", "/DPublishDir=$Publish", "/DOutputDir=$Output")
    if ($Test) { $arguments += "/DWinshotTest" }
    Invoke-Native (Find-InnoSetup) ($arguments + (Join-Path $RepositoryRoot "installer\Winshot.iss"))
    $name = if ($Test) { "WinshotRust-Test-Setup-$Version.exe" } else { "WinshotRust-Setup-$Version.exe" }
    $setup = Join-Path $Output $name
    if (-not (Test-Path -LiteralPath $setup)) { throw "Inno Setup didn't write $setup" }
    $setup
}

# Builds one program for release, apart from the developer's target folder, and returns its path.
#   -StaticRuntime links the C runtime in. -AppVersion becomes WINSHOT_VERSION.
function Build-Program([string]$Package, [string]$Program, [switch]$StaticRuntime, [string]$AppVersion) {
    $target = Join-Path $RepositoryRoot $(if ($StaticRuntime) { "target\package-static" } else { "target\package" })
    # Panic messages hold source paths: keep the account name out of them. /Brepro leaves timestamps out, so a program
    # whose code didn't change stays the same file and updates don't download it again.
    $flags = @("--remap-path-prefix=$env:USERPROFILE=~", "-Clink-arg=/Brepro")
    if ($StaticRuntime) { $flags += "-Ctarget-feature=+crt-static" }
    $values = @{
        CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
        CARGO_TARGET_DIR        = $target
        WINSHOT_VERSION         = $AppVersion
    }
    $before = @{}
    foreach ($name in $values.Keys) { $before[$name] = [Environment]::GetEnvironmentVariable($name) }
    try {
        foreach ($name in $values.Keys) { [Environment]::SetEnvironmentVariable($name, $values[$name]) }
        # With --target the flags don't reach build scripts and procedural macros.
        Invoke-Native "cargo" @("build", "--release", "--locked", "--target", $Triple, "--manifest-path",
            (Join-Path $RepositoryRoot "Cargo.toml"), "-p", $Package, "--bin", $Program)
    }
    finally {
        foreach ($name in $before.Keys) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
    }
    Join-Path $target "$Triple\release\$Program.exe"
}

function Build-Signer { Build-Program "winshot-update" "winshot-update-signer" }
function Build-Applier { Build-Program "winshot-update" "WinshotRust-Apply" -StaticRuntime }

# A file or folder inside a Visual Studio installation, from a vswhere pattern.
function Find-VisualStudioFile([string]$Pattern, [string]$Exclude = '\\(onecore|debug_nonredist)\\') {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path -LiteralPath $vswhere)) { throw "Visual Studio's C++ build tools are missing." }
    $found = Get-Native $vswhere @("-latest", "-products", "*", "-find", $Pattern) |
        Where-Object { $_ -notmatch $Exclude } | Select-Object -Last 1
    if (-not $found) { throw "Visual Studio has no $Pattern. Install its C++ build tools." }
    $found
}

function New-EmptyFolder([string]$Path) {
    if (Test-Path -LiteralPath $Path) { throw "$Path already exists. Earlier builds are never overwritten: move it away or choose another folder." }
    New-Item -ItemType Directory -Path $Path -Force | Out-Null
}

function Resolve-FullPath([string]$Path) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path) }

# Every file under a folder with its hash, for comparing two folders.
function Get-Tree([string]$Folder) {
    $map = @{}
    $base = (Resolve-FullPath $Folder).TrimEnd("\")
    Get-ChildItem -LiteralPath $base -Recurse -File -Force | ForEach-Object {
        $map[$_.FullName.Substring($base.Length + 1)] = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash
    }
    $map
}
