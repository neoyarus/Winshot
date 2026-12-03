<#
.SYNOPSIS
  End-to-end check of component updates with the real tools, without touching the installed Winshot.
.DESCRIPTION
  Publishes Winshot once and makes two versions of it: A, and B, which changes an app file, adds a file in a
  subfolder and drops one. It then:
    1. installs A with a test-only Setup (installer\Winshot.iss /DWinshotTest: its own app id, no shortcuts,
       associations or uninstall steps);
    2. builds A's and B's release manifests, where B must reuse A's unchanged parts;
    3. damages a runtime file in the install;
    4. runs the app's update steps (UpdateSigner stage) and B's Winshot-Apply.exe.
  It checks that:
    - the install then matches B file for file;
    - the dropped file is gone;
    - Windows lists B's version;
    - the updated Winshot passes a self-test.
  Finally it uninstalls the test copy.
  Signs the test manifests with this PC's update key. Nothing is uploaded.
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\test-component-update.ps1
#>
param([switch]$SkipPublish)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$dotnet = Join-Path $env:USERPROFILE ".dotnet\dotnet.exe"
if (-not (Test-Path $dotnet)) { $dotnet = "dotnet" }
$iscc = @(
    (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw "Inno Setup 6 (ISCC.exe) not found." }
$iss = Join-Path $root "installer\Winshot.iss"
$signer = Join-Path $root "tools\UpdateSigner\bin\Release\net10.0-windows\UpdateSigner.exe"
$testKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{6F1D0A57-2B9E-4C3A-A8D4-0E7C5B3F9A21}_is1"
$downloads = "https://github.com/neoyarus/Winshot/releases/download"

$work = Join-Path $root "dist\component-test"
$publish = Join-Path $work "publish"
$a = Join-Path $work "A"
$b = Join-Path $work "B"
$install = Join-Path $work "install"
$stage = Join-Path $work "stage"

function Step([string]$text) { Write-Host "==> $text" }
function Check([bool]$condition, [string]$text) {
    if (-not $condition) { throw "FAIL: $text" }
    Write-Host "    ok: $text"
}
function Invoke-Tool { & $signer @args; if ($LASTEXITCODE -ne 0) { throw "UpdateSigner $($args[0]) failed" } }
function Get-Tree([string]$dir) {
    $map = @{}
    Get-ChildItem $dir -Recurse -File | ForEach-Object {
        $map[$_.FullName.Substring($dir.Length + 1)] = (Get-FileHash $_.FullName -Algorithm SHA256).Hash
    }
    $map
}
function Wait-Until([scriptblock]$condition, [int]$seconds = 60) {
    for ($i = 0; $i -lt $seconds * 2; $i++) { if (& $condition) { return $true }; Start-Sleep -Milliseconds 500 }
    $false
}
function Remove-TestInstall {
    $uninstaller = Join-Path $install "unins000.exe"
    if (Test-Path $uninstaller) {
        Start-Process $uninstaller -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART" -Wait
        # The uninstaller re-runs itself from %TEMP% and returns at once.
        [void](Wait-Until { -not (Test-Path $testKey) -and -not (Test-Path $install) })
    }
}

Step "Building the signing tool"
& $dotnet build (Join-Path $root "tools\UpdateSigner\UpdateSigner.csproj") -c Release --nologo -v q
if ($LASTEXITCODE -ne 0) { throw "UpdateSigner build failed" }

Remove-TestInstall
foreach ($dir in @($a, $b, $install, $stage, (Join-Path $work "release-A"), (Join-Path $work "release-B"), (Join-Path $work "selftest"))) {
    if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
}

if (-not $SkipPublish -or -not (Test-Path $publish)) {
    Step "Publishing Winshot (self-contained, ReadyToRun)"
    if (Test-Path $publish) { Remove-Item -Recurse -Force $publish }
    & $dotnet publish (Join-Path $root "src\Winshot\Winshot.csproj") -c Release -r win-x64 --self-contained true `
        -p:PublishReadyToRun=true -p:DebugType=none -p:DebugSymbols=false -o $publish --nologo -v q
    if ($LASTEXITCODE -ne 0) { throw "Publish failed" }
    Copy-Item (Join-Path $root "LICENSE") (Join-Path $publish "LICENSE.txt")
    Copy-Item (Join-Path $root "NOTICE.md") $publish
    Copy-Item (Join-Path $root "src\Winshot\Resources\THIRD-PARTY-NOTICES.txt") $publish
    & $iscc /Q "/DApplyOnly" "/DWinshotTest" "/DOutputDir=$publish" $iss
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed (test applier)" }
}

Step "Making versions A and B"
Copy-Item $publish $a -Recurse
Copy-Item $publish $b -Recurse
Set-Content (Join-Path $a "Resources\obsolete-test.txt") "only in A" -Encoding ascii
New-Item -ItemType Directory (Join-Path $b "Resources\Test") | Out-Null
Set-Content (Join-Path $b "Resources\Test\added-test.txt") "only in B" -Encoding ascii
Add-Content (Join-Path $b "NOTICE.md") "`nChanged in B." -Encoding ascii
Invoke-Tool files $a "1.0.6-test.1"
Invoke-Tool files $b "1.0.6-test.2"

Step "Building release manifests"
Invoke-Tool release --publish $a --version "1.0.6-test.1" --out (Join-Path $work "release-A") --base-url "$downloads/v1.0.6-test.1/"
Invoke-Tool release --publish $b --version "1.0.6-test.2" --out (Join-Path $work "release-B") --base-url "$downloads/v1.0.6-test.2/" `
    --previous (Join-Path $work "release-A\winshot-update.json")
$newPackages = @(Get-ChildItem (Join-Path $work "release-B") -Filter *.pkg | ForEach-Object { $_.Name })
Check (($newPackages -join ",") -eq "app-1.0.6-test.2.pkg") "B uploads only its changed part (got: $($newPackages -join ', '))"

try {
    Step "Installing A with the test Setup"
    & $iscc /Q "/DWinshotTest" "/DAppVersion=1.0.6-test.1" "/DNumericVersion=1.0.6" "/DPublishDir=$a" "/DOutputDir=$work" $iss
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed (test Setup)" }
    $setup = Start-Process (Join-Path $work "Winshot-Setup-1.0.6-test.1.exe") -PassThru -Wait -ArgumentList `
        "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CURRENTUSER", "`"/DIR=$install`"", "`"/LOG=$(Join-Path $work 'install-A.log')`""
    Check ($setup.ExitCode -eq 0) "test Setup installed A"
    Check ((Get-ItemProperty $testKey).DisplayVersion -eq "1.0.6-test.1") "Windows lists A's version"

    Step "Damaging a runtime file in the install"
    $coreclr = Join-Path $install "coreclr.dll"
    $bytes = [IO.File]::ReadAllBytes($coreclr)
    $bytes[4096] = $bytes[4096] -bxor 0xFF
    [IO.File]::WriteAllBytes($coreclr, $bytes)

    Step "Running the app's update steps"
    Invoke-Tool stage --manifest (Join-Path $work "release-B\winshot-update.json") --install $install --stage $stage `
        --packages (Join-Path $work "release-A") --packages (Join-Path $work "release-B")
    $staged = @(Get-ChildItem (Join-Path $stage "files") -Recurse -File | ForEach-Object { $_.FullName.Substring($stage.Length + 7) } | Sort-Object)
    Check (($staged -join ",") -eq "coreclr.dll,NOTICE.md,Resources\Test\added-test.txt,update-files.json") "only the changed and damaged files are staged (got: $($staged -join ', '))"
    Check ((Get-Content (Join-Path $stage "remove.txt")) -eq "Resources\obsolete-test.txt") "remove.txt lists the dropped file"

    Step "Applying with Winshot-Apply.exe"
    $apply = Start-Process (Join-Path $stage "Winshot-Apply.exe") -PassThru -Wait -ArgumentList `
        "/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CURRENTUSER", "`"/LOG=$(Join-Path $work 'apply.log')`"", "`"/DIR=$install`"", "`"/VERSION=1.0.6-test.2`""
    Check ($apply.ExitCode -eq 0) "Winshot-Apply.exe finished"

    Step "Checking the result"
    $expected = Get-Tree $b
    $actual = Get-Tree $install
    foreach ($name in @($actual.Keys)) { if ($name -like "unins000.*") { $actual.Remove($name) } }
    $missing = @($expected.Keys | Where-Object { $actual[$_] -ne $expected[$_] })
    $extra = @($actual.Keys | Where-Object { -not $expected.ContainsKey($_) })
    Check ($missing.Count -eq 0) "every file matches B ($($missing.Count) differ: $($missing -join ', '))"
    Check ($extra.Count -eq 0) "no leftover files ($($extra -join ', '))"
    Check ((Get-ItemProperty $testKey).DisplayVersion -eq "1.0.6-test.2") "Windows lists B's version"

    $selftest = Start-Process (Join-Path $install "Winshot.exe") -PassThru -Wait -ArgumentList "--selftest", "`"$(Join-Path $work 'selftest')`"", "intelligence.people"
    Check ($selftest.ExitCode -eq 0) "the updated Winshot passes its person-detection self-test"
}
finally {
    Step "Uninstalling the test copy"
    Remove-TestInstall
}
Check (-not (Test-Path $install) -and -not (Test-Path $testKey)) "the test copy is fully uninstalled"
Write-Host "PASS"
