# PTY echo-latency benchmark on Windows (ConPTY). One mode everywhere (a reader thread feeds
# the bridge), so unlike in the pre-Phase-9 layout there is nothing to compare — like
# scripts/pty-latency-bench.sh there is no build — the reviewer builds
# the release example first, this script only runs the already-built
# `$env:CARGO_TARGET_DIR\release\examples\pty_latency_bench.exe --json` 3x and prints a
# table with the median of the three runs' p50/p95/p99/max (us) per scenario plus the
# flood throughput (MB/s), the close time (close scenario, ms) and lost samples.
#
# Usage: powershell -ExecutionPolicy Bypass -File scripts\pty-latency-bench.ps1
#            [-Runs 3] [--samples N] [--warmup N]     (everything but -Runs goes to the bench)

param(
    [int]$Runs = 3
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot

# Offscreen rendering, like the .sh on Linux: the views still paint through the same
# session path, but no window pops up on the VM. Override with your own value.
if (-not $env:QT_QPA_PLATFORM) { $env:QT_QPA_PLATFORM = "offscreen" }

$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Root "target" }
$Bench = Join-Path $TargetDir "release\examples\pty_latency_bench.exe"
if (-not (Test-Path $Bench)) {
    Write-Error "bench not found: $Bench (build it first: cargo build --release -p termigator-term-bridge --example pty_latency_bench)"
}

$BenchArgs = @("--json") + $args
Write-Host "== running the bench $Runs times: $Bench $($BenchArgs -join ' ')"

$AllRows = @()
for ($Run = 1; $Run -le $Runs; $Run++) {
    Write-Host "== run $Run"
    $Output = & $Bench @BenchArgs
    foreach ($Line in $Output) {
        if ($Line -match '^\s*\{') {
            $AllRows += ($Line | ConvertFrom-Json)
        }
        else {
            Write-Host $Line
        }
    }
}

function Get-Median([object[]]$Values) {
    $Sorted = @($Values | Sort-Object)
    $N = $Sorted.Count
    if ($N -eq 0) { return $null }
    if ($N % 2 -eq 1) { return [double]$Sorted[[int](($N - 1) / 2)] }
    return ([double]$Sorted[[int]($N / 2 - 1)] + [double]$Sorted[[int]($N / 2)]) / 2.0
}

$Groups = $AllRows | Group-Object -Property mode, scenario | Sort-Object Name
if ($Groups.Count -eq 0) {
    Write-Error "the bench printed no JSON rows (build or run failed)"
}
$Header = "{0,-11}{1,-10}{2,5}{3,10}{4,10}{5,10}{6,10}{7,9}{8,9}{9,6}" -f `
    "mode", "scenario", "runs", "p50 us", "p95 us", "p99 us", "max us", "close ms", "MB/s", "lost"
Write-Host $Header
Write-Host ("-" * $Header.Length)
foreach ($Group in $Groups) {
    $Rows = @($Group.Group)
    $Cells = ""
    foreach ($Field in "p50_us", "p95_us", "p99_us", "max_us") {
        $Median = Get-Median ($Rows | ForEach-Object { $_.$Field })
        $Cells += "{0,10:F0}" -f $Median
    }
    # `close_ms` is measured only in the `close` scenario (null elsewhere); one decimal, or
    # a sub-millisecond close would print as a bare 0.
    $CloseValues = @($Rows | Where-Object { $null -ne $_.close_ms } | ForEach-Object { $_.close_ms })
    $CloseCell = if ($CloseValues.Count -gt 0) {
        "{0,9:F1}" -f (Get-Median $CloseValues)
    }
    else { "{0,9}" -f "-" }
    $Mbps = (Get-Median ($Rows | ForEach-Object { $_.bytes_per_s })) / 1e6
    $Lost = ($Rows | Measure-Object -Property lost -Sum).Sum
    $First = $Rows[0]
    Write-Host ("{0,-11}{1,-10}{2,5}{3}{4}{5,9:F1}{6,6}" -f `
        $First.mode, $First.scenario, $Rows.Count, $Cells, $CloseCell, $Mbps, $Lost)
}
