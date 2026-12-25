<#
.SYNOPSIS
  Checks the installer and component updates without touching an installed Winshot.
.DESCRIPTION
  Makes two versions of a payload, A and B: B changes a file, adds one in a subfolder and drops one. By default it only
  checks the file lists, that the applier refuses an unsigned update, and that the test installer compiles.
  It writes to a new folder, dist\component-test-<time> by default, and uploads nothing. The versions are 0.0.1-test.*, older
  than any release, so no installed copy would ever take them.
.PARAMETER Payload
  The publish folder of a real build (dist\<version>\publish). The default is a small placeholder payload.
.PARAMETER OutDir
  A new folder in which to create the test files.
.PARAMETER RunSetup
  Also installs A with the test installer (its own app id, no shortcuts or file types), compares every file and
  uninstalls it. This adds and removes an "installer test" entry under Installed apps.
.PARAMETER UseReleaseKey
  Also signs A and B with this PC's update key, and updates a copy of A with one damaged file to B with the real
  applier. Programs trust only the release key, so this can't use a throwaway one. `cargo test -p winshot-update` covers
  the same steps with throwaway keys.
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\test-component-update.ps1
  powershell -ExecutionPolicy Bypass -File scripts\test-component-update.ps1 -Payload dist\1.1.0\publish -RunSetup -UseReleaseKey
#>
param([string]$Payload, [switch]$RunSetup, [switch]$UseReleaseKey, [string]$OutDir)

$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "packaging\common.ps1")

$versionA = "0.0.1-test.1"
$versionB = "0.0.1-test.2"
$fileList = "winshot-files.json"
$manifestName = "winshot-manifest.json"
$testKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{D0B6E0B4-6F0C-4C57-9C1B-3E1B7A5D2F68}_is1"
if (-not $OutDir) { $OutDir = Join-Path $RepositoryRoot "dist\component-test-$(Get-Date -Format yyyyMMdd-HHmmss)" }
$work = Resolve-FullPath $OutDir
$a = Join-Path $work "A"
$b = Join-Path $work "B"

function Check([bool]$Condition, [string]$Text) {
    if (-not $Condition) { throw "FAIL: $Text" }
    Write-Host "    ok: $Text"
}
function Compare-Tree([string]$Actual, [string]$Expected, [string]$Text) {
    $have = Get-Tree $Actual
    $want = Get-Tree $Expected
    foreach ($name in @($have.Keys)) { if ($name -like "unins000.*") { $have.Remove($name) } }
    $wrong = @(@($want.Keys | Where-Object { $have[$_] -ne $want[$_] }) + @($have.Keys | Where-Object { -not $want.ContainsKey($_) }) | Sort-Object)
    Check ($wrong.Count -eq 0) "$Text$(if ($wrong.Count) { " (different: $($wrong -join ', '))" })"
}
function Start-AndWait([string]$Program, [string]$Arguments) { (Start-Process $Program -WindowStyle Hidden -ArgumentList $Arguments -PassThru -Wait).ExitCode }

Write-Step "Building the release tool and the applier"
$signer = Build-Signer
$applier = Build-Applier

Write-Step "Making versions A and B in $work"
New-EmptyFolder $work
if ($Payload) {
    Copy-Item -LiteralPath (Resolve-FullPath $Payload) -Destination $a -Recurse
    Remove-Item -LiteralPath (Join-Path $a $fileList) -ErrorAction SilentlyContinue
}
else {
    $placeholderFiles = @("Winshot.exe", $ElevatedFileName, "onnxruntime.dll", "DirectML.dll", "LICENSE.txt",
        "ffmpeg\ffmpeg.exe", "ffmpeg\ffprobe.exe") + $VisualCRuntime + @($VisionModels | ForEach-Object { "Resources\Models\$_" })
    foreach ($name in $placeholderFiles) {
        $path = Join-Path $a $name
        New-Item -ItemType Directory -Force (Split-Path -Parent $path) | Out-Null
        [IO.File]::WriteAllText($path, "Placeholder for $name`n" * 500)
    }
    Copy-Item -LiteralPath $applier -Destination $a
}
Copy-Item -LiteralPath $a -Destination $b -Recurse
[IO.File]::WriteAllText((Join-Path $a "Resources\obsolete-test.txt"), "only in A")
New-Item -ItemType Directory (Join-Path $b "Resources\Test") | Out-Null
[IO.File]::WriteAllText((Join-Path $b "Resources\Test\added-test.txt"), "only in B")
[IO.File]::AppendAllText((Join-Path $b "LICENSE.txt"), "`nChanged in B.")
Invoke-Native $signer @("files", $a, $versionA)
Invoke-Native $signer @("files", $b, $versionB)
$listed = @((Get-Content -LiteralPath (Join-Path $a $fileList) -Raw | ConvertFrom-Json).files)
Check ($listed.Count -eq (Get-Tree $a).Count - 1) "A's file list names every file but itself"
Check (($listed | Where-Object { $_.path -eq "Winshot.exe" }).component -eq "app") "Winshot.exe is in the app part"
Check (($listed | Where-Object { $_.path -eq $ElevatedFileName }).component -eq "app") "$ElevatedFileName is in the app part"
if (-not $Payload) {
    Assert-PayloadComponents $listed
    Assert-PayloadComponents @($listed | Where-Object path -NotLike "ffmpeg/*") -WithoutFfmpeg
    foreach ($name in $ElevatedFileName, "msvcp140_1.dll", "Resources/Models/ppocr_v5_mobile_det.onnx", "ffmpeg/ffprobe.exe") {
        $rejected = $false
        try { Assert-PayloadComponents @($listed | Where-Object path -NE $name) }
        catch { $rejected = $_.Exception.Message.Contains($name) }
        Check $rejected "an inventory missing $name is rejected"
    }
    $model = $listed | Where-Object path -EQ "Resources/Models/yolox_s.onnx"
    $originalPart = $model.component
    $rejected = $false
    try {
        $model.component = "app"
        Assert-PayloadComponents $listed
    }
    catch { $rejected = $_.Exception.Message.Contains("model-yolox-s") }
    finally { $model.component = $originalPart }
    Check $rejected "a model assigned to the wrong component is rejected"
}

Write-Step "Offering the applier an unsigned update"
$badWork = Join-Path $work "unsigned"
$badInstall = Join-Path $badWork "install"
New-EmptyFolder (Join-Path $badWork "stage")
Copy-Item -LiteralPath $a -Destination $badInstall -Recurse
[IO.File]::WriteAllText((Join-Path $badWork "stage\$manifestName"), '{"manifest": "{}", "signature": "AAAA"}')
$exit = Start-AndWait $applier "--stage `"$(Join-Path $badWork 'stage')`" --install `"$badInstall`""
Check ($exit -eq 1) "the applier refuses it"
Compare-Tree $badInstall $a "it changed nothing"

Write-Step "Compiling the test installer"
$setup = Build-Setup $versionA $a $work -Test
Check (Test-Path -LiteralPath $setup) "$([IO.Path]::GetFileName($setup)) was built"

if ($RunSetup) {
    Write-Step "Installing A with the test installer"
    if (Test-Path $testKey) { throw "An earlier test copy is still installed. Uninstall 'Winshot (installer test)' first." }
    $install = Join-Path $work "install"
    # As if 1.0.14 were there: files that are gone now, one that stayed and one that isn't Winshot's.
    $old = "Winshot.dll", "Resources\old.txt", "onnxruntime.dll"
    New-Item -ItemType Directory -Force (Join-Path $install "Resources") | Out-Null
    foreach ($name in $old) { [IO.File]::WriteAllText((Join-Path $install $name), "old") }
    [IO.File]::WriteAllText((Join-Path $install "mine.txt"), "not Winshot's")
    @{ format = 1; version = "1.0.14"; files = @($old | ForEach-Object { [ordered]@{ path = $_.Replace("\", "/"); size = 3 } }) } |
        ConvertTo-Json -Depth 4 | ForEach-Object { $_ -replace '":  ', '": ' } | Set-Content -LiteralPath (Join-Path $install "update-files.json") -Encoding ascii
    $exit = Start-AndWait $setup "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER `"/DIR=$install`" `"/LOG=$(Join-Path $work 'install.log')`""
    try {
        Check ($exit -eq 0) "the test installer finished"
        Check ((Get-ItemProperty $testKey).DisplayVersion -eq $versionA) "Windows lists A's version"
        Check (Test-Path -LiteralPath (Join-Path $install "mine.txt")) "a file that isn't Winshot's is still there"
        Remove-Item -LiteralPath (Join-Path $install "mine.txt")
        Compare-Tree $install $a "the old version is gone and every installed file matches A"
    }
    finally {
        Write-Step "Uninstalling the test copy"
        $uninstaller = Join-Path $install "unins000.exe"
        if (Test-Path -LiteralPath $uninstaller) {
            [void](Start-AndWait $uninstaller "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART")
            # It runs on from %TEMP% and returns before it is done.
            for ($i = 0; $i -lt 120 -and ((Test-Path $testKey) -or (Test-Path -LiteralPath $install)); $i++) { Start-Sleep -Milliseconds 500 }
        }
    }
    Check (-not (Test-Path $testKey) -and -not (Test-Path -LiteralPath $install)) "the test copy is fully uninstalled"

    Write-Step "Installing into a folder with other files"
    $other = Join-Path $work "other files"
    New-EmptyFolder $other
    [IO.File]::WriteAllText((Join-Path $other "keep.txt"), "not Winshot's")
    $exit = Start-AndWait $setup "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER `"/DIR=$other`""
    Check ($exit -ne 0 -and (Get-Tree $other).Count -eq 1 -and -not (Test-Path $testKey)) "the installer refuses it"
}

if ($UseReleaseKey) {
    Write-Step "Signing A and B with this PC's update key"
    $releaseA = Join-Path $work "release-A"
    $releaseB = Join-Path $work "release-B"
    # Only their size and hash count here: an update bigger than the installer would download the installer.
    $installers = foreach ($version in $versionA, $versionB) {
        $path = Join-Path $work "Winshot-Setup-$version.exe"
        Copy-Item -LiteralPath $setup -Destination $path
        $path
    }
    Invoke-Native $signer @("release", "--publish", $a, "--version", $versionA, "--installer", $installers[0], "--out", $releaseA)
    Invoke-Native $signer @("release", "--publish", $b, "--version", $versionB, "--installer", $installers[1], "--out", $releaseB,
        "--previous", (Join-Path $releaseA $manifestName))
    $packages = @(Get-ChildItem -LiteralPath $releaseB -Filter *.pkg | ForEach-Object { $_.Name })
    Check (($packages -join ",") -eq "app-$versionB.pkg") "B uploads only its changed part (got: $($packages -join ', '))"

    Write-Step "Updating a damaged copy of A"
    $install = Join-Path $work "updated"
    Copy-Item -LiteralPath $a -Destination $install -Recurse
    $damaged = Join-Path $install "onnxruntime.dll"
    $bytes = [IO.File]::ReadAllBytes($damaged)
    $bytes[1000] = $bytes[1000] -bxor 0xFF
    [IO.File]::WriteAllBytes($damaged, $bytes)
    $printed = @(Get-Native $signer @("stage", "--install", $install, "--work", (Join-Path $work "updates"), "--version", $versionB,
            "--files", $releaseB, "--files", $releaseA) | ForEach-Object { "$_".Trim() })
    Check ($printed[0] -eq "Components") "the update downloads parts, not the installer (got: $($printed[0]))"
    $stage = $printed[[array]::IndexOf($printed, "--stage") + 1]
    # Without the arguments that wait for the app and start it again.
    $exit = Start-AndWait $printed[1] "--stage `"$stage`" --install `"$install`""
    Check ($exit -eq 0) "the applier finished"
    Compare-Tree $install $b "every file matches B"
}
Write-Host "PASS. The files are in $work"
