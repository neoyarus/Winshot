<#
.SYNOPSIS
  Builds a self-contained Release of Winshot and packages it with Inno Setup.
.DESCRIPTION
  dist\publish ends up holding exactly the installed files, including Winshot-Apply.exe (component-update applier)
  and update-files.json (every file's size, SHA-256 and part); release.ps1 builds the component update from it.
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1 -Version 1.0.0
#>
param(
    [string]$Version = "1.0.0",
    [switch]$SkipTests
)

$ErrorActionPreference = "Stop"
if ($Version -notmatch '^(\d+\.\d+\.\d+)(?:-([0-9A-Za-z.]+))?$') { throw "Version must look like 1.2.3 or 1.2.3-beta.1" }
$versionPrefix = $Matches[1]
$versionSuffix = $Matches[2]
$root = Split-Path -Parent $PSScriptRoot
$dotnet = Join-Path $env:USERPROFILE ".dotnet\dotnet.exe"
if (-not (Test-Path $dotnet)) { $dotnet = "dotnet" }

$iscc = @(
    (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw "Inno Setup 6 (ISCC.exe) not found. Install it with: winget install JRSoftware.InnoSetup --scope user" }

$dist = Join-Path $root "dist"
$publish = Join-Path $dist "publish"
if (Test-Path $publish) { Remove-Item -Recurse -Force $publish }
New-Item -ItemType Directory -Force $dist | Out-Null

# Optional model download (background removal). The feature degrades gracefully without it.
$fetch = Join-Path $PSScriptRoot "fetch-models.ps1"
if (Test-Path $fetch) {
    Write-Host "==> Fetching models"
    & $fetch
}

if (-not $SkipTests) {
    Write-Host "==> Running tests"
    & $dotnet test (Join-Path $root "tests\Winshot.Tests\Winshot.Tests.csproj") -c Release --nologo
    if ($LASTEXITCODE -ne 0) { throw "Tests failed" }
}

Write-Host "==> Publishing Winshot $Version (self-contained, ReadyToRun)"
& $dotnet publish (Join-Path $root "src\Winshot\Winshot.csproj") -c Release -r win-x64 --self-contained true `
    -p:PublishReadyToRun=true -p:VersionPrefix=$versionPrefix -p:VersionSuffix=$versionSuffix -p:InformationalVersion=$Version `
    -p:DebugType=none -p:DebugSymbols=false -o $publish --nologo
if ($LASTEXITCODE -ne 0) { throw "Publish failed" }

# Everything the installer puts in the app folder comes from $publish, so component updates can list and ship it.
Copy-Item (Join-Path $root "LICENSE") (Join-Path $publish "LICENSE.txt")
Copy-Item (Join-Path $root "NOTICE.md") $publish
Copy-Item (Join-Path $root "src\Winshot\Resources\THIRD-PARTY-NOTICES.txt") $publish

Write-Host "==> Publishing the Run as administrator helper (NativeAOT)"
# NativeAOT links with the Visual Studio C++ build tools, which its targets find with vswhere.
$vsInstaller = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer"
if ((Test-Path $vsInstaller) -and ($env:PATH -notlike "*$vsInstaller*")) { $env:PATH = "$vsInstaller;$env:PATH" }
$elevated = Join-Path $dist "elevated"
if (Test-Path $elevated) { Remove-Item -Recurse -Force $elevated }
& $dotnet publish (Join-Path $root "src\Winshot.Elevated\Winshot.Elevated.csproj") -c Release -o $elevated --nologo -v q
if ($LASTEXITCODE -ne 0) { throw "Publish failed (Winshot-Elevated.exe; needs the Visual Studio C++ build tools)" }
Copy-Item (Join-Path $elevated "Winshot-Elevated.exe") $publish

Write-Host "==> Building the update applier"
& $iscc /Q "/DApplyOnly" "/DOutputDir=$publish" (Join-Path $root "installer\Winshot.iss")
if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed (applier)" }

Write-Host "==> Listing files for component updates"
& $dotnet build (Join-Path $root "tools\UpdateSigner\UpdateSigner.csproj") -c Release --nologo -v q
if ($LASTEXITCODE -ne 0) { throw "UpdateSigner build failed" }
& (Join-Path $root "tools\UpdateSigner\bin\Release\net10.0-windows\UpdateSigner.exe") files $publish $Version
if ($LASTEXITCODE -ne 0) { throw "Listing files failed" }

Write-Host "==> Building installer"
& $iscc "/DAppVersion=$Version" "/DNumericVersion=$versionPrefix" "/DPublishDir=$publish" "/DOutputDir=$dist" (Join-Path $root "installer\Winshot.iss")
if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }

$setup = Join-Path $dist "Winshot-Setup-$Version.exe"
Write-Host "==> Done: $setup ($([math]::Round((Get-Item $setup).Length / 1MB, 1)) MB)"
