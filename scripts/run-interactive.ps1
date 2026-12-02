<#
.SYNOPSIS
  Dev helper: runs a program inside the logged-on user's interactive desktop session (via a one-shot
  scheduled task) and waits for it to exit. Used to test Winshot on the real desktop from a non-interactive
  shell (e.g. an agent running in session 0).
.EXAMPLE
  scripts\run-interactive.ps1 -Exe C:\path\Winshot.exe -Arguments '--devtest hotkeys C:\temp\out' -TimeoutSeconds 60
#>
param(
    [Parameter(Mandatory)] [string]$Exe,
    [string]$Arguments = "",
    [int]$TimeoutSeconds = 120,
    [switch]$NoWait
)
$ErrorActionPreference = "Stop"
$name = "WinshotDevRun_" + [guid]::NewGuid().ToString("N").Substring(0, 8)
$action = New-ScheduledTaskAction -Execute $Exe -Argument $Arguments -WorkingDirectory (Split-Path -Parent $Exe)
$principal = New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType Interactive -RunLevel Limited
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Seconds ([Math]::Max(60, $TimeoutSeconds + 30)))
Register-ScheduledTask -TaskName $name -Action $action -Principal $principal -Settings $settings -Force | Out-Null
try {
    Start-ScheduledTask -TaskName $name
    if ($NoWait) { Write-Output "started $name"; return }
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    Start-Sleep -Milliseconds 800
    while ((Get-Date) -lt $deadline) {
        $state = (Get-ScheduledTask -TaskName $name).State
        if ($state -ne 'Running') { break }
        Start-Sleep -Milliseconds 500
    }
    $info = Get-ScheduledTaskInfo -TaskName $name
    Write-Output "task finished: state=$((Get-ScheduledTask -TaskName $name).State) lastResult=$($info.LastTaskResult)"
}
finally {
    if (-not $NoWait) { Unregister-ScheduledTask -TaskName $name -Confirm:$false }
}
