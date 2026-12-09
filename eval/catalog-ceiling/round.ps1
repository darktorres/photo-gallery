# One round of ceiling runs, one variant after another (see README.md).
#   pwsh -File round.ps1 -N 25000000 -Out D:\ceiling-runs -Tag x25m -Variants 't:1 u:4 w:12'
# A spec is `variant:k`, or `variant:k:sessions:workers` for F (PG_SESSIONS and PG_WORKERS). Each run's output goes in
# its own folder under -Out, which is deleted after the run (only the log is kept: -Out\<Tag>.log). -Out must be on a
# disk with room: about 60 GB for P at 100M.
param([string]$N, [string]$Out, [string]$Tag, [string]$Variants)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
# pwsh -File turns a comma list into an array, which the [string] parameter joins with spaces.
# A new variable: the [string] parameter would join an array assigned back to it.
$specs = @($Variants -split '[,\s]+' | Where-Object { $_ })
$exe = Join-Path $PSScriptRoot 'target\release\ceiling.exe'
New-Item -ItemType Directory -Force $Out | Out-Null
$log = Join-Path $Out "$Tag.log"
foreach ($spec in $specs) {
    $parts = $spec.Split(':')
    $v = $parts[0]
    $k = $parts[1]
    # F only: index sessions and parallel workers per session.
    if ($parts.Count -ge 4) { $env:PG_SESSIONS = $parts[2]; $env:PG_WORKERS = $parts[3] } else { $env:PG_SESSIONS = '12'; $env:PG_WORKERS = '1' }
    $dir = Join-Path $Out "$Tag-$v$k-$($env:PG_SESSIONS)x$($env:PG_WORKERS)"
    if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
    Add-Content $log "=== $v $k $(Get-Date -Format o)"
    & $exe $v $N $dir $k 2>&1 | ForEach-Object { Add-Content $log "$_" }
    Add-Content $log "exit $LASTEXITCODE"
    # The output is kept for the read-back numbers only; free the disk before the next variant.
    if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
    # t, u, r and w put SQLite's sort files beside the output.
    if (Test-Path "$dir.tmp") { Remove-Item -Recurse -Force "$dir.tmp" }
}
Add-Content $log "=== done $(Get-Date -Format o)"
