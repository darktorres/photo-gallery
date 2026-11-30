# The reader sweep of 0268efdd:docs/plans/ADAPTIVE_READERS_PLAN.md (Verification, manual validation): the import pass of one block of
# JPEGs, with the reads in flight pinned at each count (1, 2, 4, 8) and tuned (auto), warm or cold, in rotating order over
# the rounds. The decision uses the pipeline report's fields, not the printed verdict.
#
# Each run starts from a copy of one scanned template, so no run inherits another's catalog. A cold run purges the standby
# list first (tools/purge.ps1, which needs an elevated shell) and re-lists the folders with a scan, as after a scan. The
# import itself is timed from its run file's `pass.import` end record, and its numbers are the `pipeline.report` event of
# that run file (`pg-driver log summary` has the timings, not these fields). Every run's log file is kept under `logs`; one
# CSV row per run is written to results.csv.
#
# The app must be closed (it runs on the live catalog). Run from PowerShell 7, for example:
#   pwsh -NoProfile -File tools\readers_sweep.ps1 -Block E:\readers_bench\block -Work D:\PhotoGallery\scratch\adaptive_readers\exos -Driver target\release\pg-driver.exe -Cache warm

param(
    [Parameter(Mandatory)] [string] $Block,
    [Parameter(Mandatory)] [string] $Work,
    [Parameter(Mandatory)] [string] $Driver,
    [ValidateSet('warm', 'cold')] [string] $Cache = 'warm',
    [int] $Rounds = 3,
    [string[]] $Configs = @('1', '2', '4', '8', 'auto'),
    [int] $TimeoutSeconds = 3600
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# `pwsh -File` passes `-Configs 2,auto` as one string, so the commas are split here.
$Configs = @($Configs | ForEach-Object { $_ -split ',' } | Where-Object { $_ -ne '' })

$here =Split-Path -Parent $MyInvocation.MyCommand.Path
$purge = Join-Path $here 'purge.ps1'
$template = Join-Path $Work 'template'
$logs = Join-Path $Work 'logs'
$results = Join-Path $Work 'results.csv'
New-Item -ItemType Directory -Force -Path $logs | Out-Null

if (Get-Process -Name 'gallery' -ErrorAction SilentlyContinue) { throw 'the app is running (gallery.exe): close it first' }
if (-not (Test-Path -LiteralPath $Driver)) { throw "no driver at $Driver (build it with: cargo build --locked --release -p pg-driver)" }

# The environment, for the record: the Windows services and Defender that change what a cold read costs.
$sysmain = (Get-Service -Name 'SysMain' -ErrorAction SilentlyContinue).Status
$defender = try { (Get-MpComputerStatus).RealTimeProtectionEnabled } catch { 'unknown' }
$commit = (git -C (Split-Path -Parent $here) rev-parse --short HEAD)
@(
    "date: $(Get-Date -Format o)"
    "commit: $commit"
    "driver: $Driver"
    "block: $Block"
    "cache: $Cache, rounds: $Rounds, configs: $($Configs -join ',')"
    "SysMain: $sysmain"
    "Defender real-time: $defender"
) | Set-Content -LiteralPath (Join-Path $Work 'environment.txt') -Encoding UTF8

# The template: one scan of the block, so every run copies a scanned catalog.
if (-not (Test-Path -LiteralPath (Join-Path $template 'catalog'))) {
    & $Driver run --home $template --create --add $Block --passes scans --timeout $TimeoutSeconds
    if ($LASTEXITCODE -ne 0) { throw "the template scan failed: exit $LASTEXITCODE" }
}

function Get-Field([object] $record, [string] $key) {
    $prop = $record.fields.PSObject.Properties[$key]
    if ($null -eq $prop) { return $null }
    return $prop.Value
}

function Read-RunRecords([string] $path) {
    $records = @()
    foreach ($line in Get-Content -LiteralPath $path -Encoding UTF8) {
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        try { $records += ($line | ConvertFrom-Json) } catch { continue }
    }
    return $records
}

$rows = New-Object System.Collections.Generic.List[object]
for ($round = 1; $round -le $Rounds; $round++) {
    # Rotating order: round r starts at the (r-1)th configuration, so no count always runs first or last.
    $shift = ($round - 1) % $Configs.Count
    $order = @($Configs | Select-Object -Skip $shift) + @($Configs | Select-Object -First $shift)
    foreach ($config in $order) {
        $name = "$Cache-$config-r$round"
        $runHome = Join-Path $Work "run-$name"
        if (Test-Path -LiteralPath $runHome) { Remove-Item -LiteralPath $runHome -Recurse -Force }
        Copy-Item -LiteralPath $template -Destination $runHome -Recurse

        if ($Cache -eq 'cold') {
            & pwsh -NoProfile -File $purge
            if ($LASTEXITCODE -ne 0) { throw "the standby purge failed before $name (exit $LASTEXITCODE): no run counted" }
        }
        & $Driver run --home $runHome --passes scans --timeout $TimeoutSeconds
        if ($LASTEXITCODE -ne 0) { throw "the re-list failed in ${name}: exit $LASTEXITCODE" }

        $runArgs = @('run', '--home', $runHome, '--passes', 'import', '--timeout', "$TimeoutSeconds")
        if ($config -ne 'auto') { $runArgs += @('--pin-readers', $config) }
        & $Driver @runArgs
        if ($LASTEXITCODE -ne 0) { throw "the import failed in ${name}: exit $LASTEXITCODE" }

        # The driver writes its run file under the home's logs folder; this run's is the newest one there.
        $runFile = Get-ChildItem -LiteralPath (Join-Path $runHome 'logs') -Filter '*.log' | Sort-Object LastWriteTime | Select-Object -Last 1
        if ($null -eq $runFile) { throw "no run file under $runHome\logs for ${name}" }
        $log = Join-Path $logs "$name.log"
        Copy-Item -LiteralPath $runFile.FullName -Destination $log

        $records = Read-RunRecords $log
        # The driver runs the pass in rounds until the library is quiet: the round that imported the items is the one kept.
        $pass = $records | Where-Object { $_.kind -eq 'end' -and $_.msg -eq 'pass.import' } | Sort-Object { [double]$_.items } | Select-Object -Last 1
        $pipe = $records | Where-Object { $_.msg -eq 'pipeline.report' } | Sort-Object { [double](Get-Field $_ 'items') } | Select-Object -Last 1
        if ($null -eq $pass -or $null -eq $pipe) { throw "no import record in $log" }

        $rows.Add([pscustomobject]@{
            cache = $Cache
            config = $config
            round = $round
            import_s = [math]::Round($pass.dur_ms / 1000, 2)
            items = Get-Field $pipe 'items'
            readers_avg = Get-Field $pipe 'readers_avg'
            readers_max = Get-Field $pipe 'readers'
            readers_busy_pct = Get-Field $pipe 'readers_busy_pct'
            disk_ms_avg = Get-Field $pipe 'disk_ms_avg'
            workers_busy_pct = Get-Field $pipe 'workers_busy_pct'
            workers_wait_reads_pct = Get-Field $pipe 'workers_wait_reads_pct'
            writer_busy_pct = Get-Field $pipe 'writer_busy_pct'
            tuner_reason = Get-Field $pipe 'tuner_reason'
            tuner_changes = Get-Field $pipe 'tuner_changes'
        })
        $rows | Export-Csv -LiteralPath $results -Encoding UTF8
        Remove-Item -LiteralPath $runHome -Recurse -Force
        Write-Output ('{0}: {1} s, {2} items, readers avg {3}' -f $name, $rows[-1].import_s, $rows[-1].items, $rows[-1].readers_avg)
    }
}
Write-Output "done: $($rows.Count) runs, $results"
