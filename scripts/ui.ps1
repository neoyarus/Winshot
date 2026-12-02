<#
.SYNOPSIS
  Dev helper: drives the Winshot UI on the user's desktop session from a non-interactive shell.
.DESCRIPTION
  Release builds need -p:WinshotDevTools=true to support the --devtest actions.
.EXAMPLE
  scripts\ui.ps1 launch                 # start Winshot (Release build) resident in the desktop session
  scripts\ui.ps1 url winshot://capture  # send a command to the running instance
  scripts\ui.ps1 shot overlay           # screenshot all monitors → $env:TEMP\winshot-ui\overlay-<n>.png
  scripts\ui.ps1 drag 800 400 2200 1300
  scripts\ui.ps1 keys esc
  scripts\ui.ps1 quit
#>
param([Parameter(Mandatory)][string]$Action, [Parameter(ValueFromRemainingArguments)][string[]]$Rest)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$config = if ($env:WINSHOT_CONFIG) { $env:WINSHOT_CONFIG } else { "Release" }
$exe = Join-Path $root "src\Winshot\bin\$config\net10.0-windows10.0.22621.0\win-x64\Winshot.exe"
$out = Join-Path $env:TEMP "winshot-ui"
New-Item -ItemType Directory -Force $out | Out-Null
$run = Join-Path $PSScriptRoot "run-interactive.ps1"
switch ($Action) {
    "launch" { & $run -Exe $exe -Arguments "" -NoWait | Out-Null; Start-Sleep -Seconds 3; Get-Process Winshot -ErrorAction SilentlyContinue | Select-Object Id, SessionId }
    "url"    { & $run -Exe $exe -Arguments ($Rest -join ' ') -TimeoutSeconds 20 | Out-Null }
    "quit"   { Get-Process Winshot -ErrorAction SilentlyContinue | Stop-Process -Force; Get-ScheduledTask -TaskName 'WinshotDevRun_*' -ErrorAction SilentlyContinue | Unregister-ScheduledTask -Confirm:$false }
    default  {
        $args2 = @("--devtest", $Action, "`"$out`"") + $Rest
        & $run -Exe $exe -Arguments ($args2 -join ' ') -TimeoutSeconds 30 | Out-Null
        $report = Join-Path $out "devtest-report.txt"
        if (Test-Path $report) { Get-Content $report | Select-Object -Skip 1 }
    }
}
