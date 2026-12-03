<#
.SYNOPSIS
  Regenerates the preview images (assets/preview.png, assets/preview-studio.png, and their copies in docs/assets for
  the website) from the real capture overlay and Studio views. Needs Chrome or Edge, Node.js 22+ and an internet
  connection.
.DESCRIPTION
  The capture preview is rendered over three pages: Wikipedia's "Print Screen" article (the one in use; the README
  and website credit it under CC BY-SA 4.0), Google's homepage (like macshot's preview) and a joke blue screen. All
  three land in %TEMP%\winshot-readme-images as preview-<name>.png; -Capture picks the one that becomes
  assets/preview.png. Studio shows Winshot's website.
  Screenshots of live pages (Google, Wikipedia) are kept in that folder and reused; -Refresh takes them again.
.EXAMPLE
  scripts\make-readme-images.ps1 -Capture google -Refresh
#>
param([ValidateSet("wikipedia", "google", "bluescreen")][string]$Capture = "wikipedia", [switch]$Refresh)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$dotnet = Join-Path $env:USERPROFILE ".dotnet\dotnet.exe"
$out = Join-Path $env:TEMP "winshot-readme-images"
$siteAssets = Join-Path $root "docs\assets"
if ($Refresh) { Remove-Item -Recurse -Force $out -ErrorAction SilentlyContinue }
New-Item -ItemType Directory -Force $out, $siteAssets | Out-Null
Remove-Item "$out\preview-*.png", "$out\report.txt" -ErrorAction SilentlyContinue

# Chrome first: headless Edge signs in with the Windows Microsoft account, which can show up on Microsoft pages.
$browser = @(
    "$env:ProgramFiles\Google\Chrome\Application\chrome.exe",
    "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $browser) { throw "Chrome or Edge is required for the page screenshots." }
if (-not (Get-Command node -ErrorAction SilentlyContinue)) { throw "Node.js 22 or later is required." }
$userAgent = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"

# Dark color scheme, 2x pixels (page-screenshot.mjs), optionally running a page script first.
function Save-PageScreenshot([string]$Url, [int]$Width, [int]$Height, [string]$File, [string]$Script, [switch]$Live) {
    if ($Live -and (Test-Path "$out\$File")) { return }
    $arguments = @("--browser", $browser, "--url", $Url, "--width", $Width, "--height", $Height, "--out", "$out\$File",
        "--user-agent", $userAgent)
    if ($Script) { $arguments += @("--script", (Join-Path $PSScriptRoot $Script)) }
    # Live pages sometimes load slowly or not at all; try a few times.
    for ($attempt = 1; $attempt -le 3; $attempt++) {
        Remove-Item "$out\$File" -ErrorAction SilentlyContinue
        $ErrorActionPreference = "Continue"
        node (Join-Path $PSScriptRoot "page-screenshot.mjs") @arguments 2>$null | Out-Null
        $ErrorActionPreference = "Stop"
        if ($LASTEXITCODE -eq 0 -and (Test-Path "$out\$File")) { return }
    }
    throw "The screenshot of $Url failed."
}
function Get-FileUrl([string]$Path) { "file:///" + ((Resolve-Path (Join-Path $root $Path)).Path -replace '\\', '/') }

# The website shows the current preview images; copy them in first so the Studio shot isn't missing them.
foreach ($name in "preview.png", "preview-studio.png") { Copy-Item (Join-Path $root "assets\$name") $siteAssets -Force }
Save-PageScreenshot (Get-FileUrl "docs\index.html") 1200 760 "site.png"
# Google: google-homepage.js replaces a Doodle with the plain logo and moves the AI tools line up. gl=us keeps the
# local region and language links off the page. Headless Chrome's own user agent gets an older page without the "+"
# and AI Mode buttons, hence the desktop user agent.
Save-PageScreenshot "https://www.google.com/?hl=en&gl=us" 1100 620 "google.png" "google-homepage.js" -Live
# Wikipedia in night mode; wikipedia-page.js puts back the normal logo and hides banners.
Save-PageScreenshot "https://en.wikipedia.org/wiki/Print_Screen?vectornightmode=1" 1100 700 "wikipedia.png" "wikipedia-page.js" -Live
Save-PageScreenshot (Get-FileUrl "scripts\readme-bluescreen.html") 1130 720 "bluescreen.png"

& $dotnet build (Join-Path $root "src\Winshot\Winshot.csproj") -c Debug -v q -nologo | Out-Null
if ($LASTEXITCODE -ne 0) { throw "Build failed." }
$exe = Join-Path $root "src\Winshot\bin\Debug\net10.0-windows10.0.22621.0\win-x64\Winshot.exe"
& $exe --selftest $out readme | Out-Null
foreach ($name in "preview-$Capture.png", "preview-studio.png") {
    if (-not (Test-Path "$out\$name")) { Get-Content "$out\report.txt"; throw "$name was not rendered." }
}
foreach ($target in (Join-Path $root "assets"), $siteAssets) {
    Copy-Item "$out\preview-$Capture.png" (Join-Path $target "preview.png") -Force
    Copy-Item "$out\preview-studio.png" (Join-Path $target "preview-studio.png") -Force
}
Get-Content "$out\report.txt"
