<#
.SYNOPSIS
  Lists the Rust libraries compiled into Winshot, with their licence texts, for licenses\RUST-CRATES.txt.
.DESCRIPTION
  Reads cargo's own dependency graph (Cargo.lock, Windows x64 only) and the licence files in each library's source.
  Build-time and test-time dependencies aren't in the programs, so they are left out.
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\packaging\rust-licenses.ps1 -Output crates.txt
#>
param([Parameter(Mandatory)][string]$Output)

$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "common.ps1")

# Cargo writes UTF-8.
$encoding = [Console]::OutputEncoding
try {
    [Console]::OutputEncoding = New-Object Text.UTF8Encoding $false
    $metadata = (Get-Native "cargo" @("metadata", "--format-version", "1", "--locked", "--filter-platform", $Triple,
            "--manifest-path", (Join-Path $RepositoryRoot "Cargo.toml"))) -join "`n" | ConvertFrom-Json
}
finally { [Console]::OutputEncoding = $encoding }

$packages = @{}
foreach ($package in $metadata.packages) { $packages[$package.id] = $package }
$nodes = @{}
foreach ($node in $metadata.resolve.nodes) { $nodes[$node.id] = $node }

$seen = @{}
$queue = New-Object Collections.Generic.Queue[string]
foreach ($package in $metadata.packages) {
    if (-not $package.source -and $package.name -in "winshot", "winshot-update", "winshot-elevated") { $queue.Enqueue($package.id) }
}
while ($queue.Count) {
    $id = $queue.Dequeue()
    if ($seen.ContainsKey($id)) { continue }
    $seen[$id] = $true
    foreach ($dependency in $nodes[$id].deps) {
        # A null kind is a normal dependency; the others are "build" and "dev".
        if (@($dependency.dep_kinds | Where-Object { -not $_.kind }).Count) { $queue.Enqueue($dependency.pkg) }
    }
}

$names = '^(.*[-_.])?(licen[cs]e|copying|notice|copyright|unlicense|ofl|ufl)([-_.].*)?$'
$texts = @{}     # hash -> text
$users = @{}     # hash -> the libraries it covers
$inventory = @()
$external = @($seen.Keys | ForEach-Object { $packages[$_] } | Where-Object { $_.source } | Sort-Object name, version)
function Get-LicenceFiles($Package) {
    $folder = Split-Path -Parent $Package.manifest_path
    @(Get-ChildItem -LiteralPath $folder -File -Recurse | Where-Object {
            $_.FullName.Substring($folder.Length) -notmatch '\\(tests?|examples|benches|target)\\' -and
            ($_.Name -match $names -and $_.Extension -notin ".rs", ".ttf", ".otf", ".html", ".py", ".json" -or
                ($Package.name -eq "epaint_default_fonts" -and $_.Extension -eq ".txt")) })
}
foreach ($package in $external) {
    $label = "$($package.name) $($package.version)"
    $files = Get-LicenceFiles $package
    if (-not $files.Count -and $package.repository) {
        # Some projects publish several libraries and put the licence in only one of them.
        $sibling = $external | Where-Object { $_.repository -eq $package.repository -and $_.license -eq $package.license -and
            (Get-LicenceFiles $_).Count } | Select-Object -Last 1
        if ($sibling) { $files = Get-LicenceFiles $sibling }
    }
    $license = if ($package.license) { $package.license } else { "see its licence file" }
    $note = if ($files.Count) { "" } else { " (its package has no licence file)" }
    $inventory += "- $label. $license$note. $($package.repository)"
    if ($package.authors) { $inventory += "  Authors: $($package.authors -join ', ')" }
    foreach ($file in $files) {
        $text = [IO.File]::ReadAllText($file.FullName).Replace("`r`n", "`n").Trim()
        $sha = [Security.Cryptography.SHA256]::Create()
        $hash = [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($text)))
        if (-not $texts.ContainsKey($hash)) { $texts[$hash] = $text; $users[$hash] = @() }
        if ($users[$hash] -notcontains $label) { $users[$hash] += $label }
    }
}
if ($external.Count -lt 1) { throw "cargo listed no libraries." }

$rule = "=" * 100
$lines = @("Rust libraries in Winshot", "", "$($external.Count) libraries. Their licence texts follow the list.",
    "A library without a licence file is under the standard text of the licence named in the list; THIRD-PARTY-NOTICES.txt",
    "has the MIT License and the Apache License 2.0. Where there is a choice, Winshot uses Apache 2.0.", "") + $inventory
foreach ($hash in ($texts.Keys | Sort-Object { $users[$_][0] }, { $_ })) {
    $lines += @("", $rule, "For: $($users[$hash] -join ', ')", $rule, "", $texts[$hash])
}
$path = Resolve-FullPath $Output
[IO.File]::WriteAllText($path, (($lines -join "`n") + "`n"), (New-Object Text.UTF8Encoding $false))
Write-Host "    $($external.Count) libraries, $($texts.Count) licence texts"
