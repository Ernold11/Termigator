#!/usr/bin/env bash
# PTY echo-latency benchmark on the real session path (one mode everywhere: a reader thread
# feeds the bridge). Builds the example in release, runs it 3x at half power
# (taskset/nice/ionice), and prints a table with the median of the three runs'
# p50/p95/p99/max (µs) per scenario plus the flood throughput (MB/s), the close time
# (close scenario, ms) and lost samples.
#
# Usage: scripts/pty-latency-bench.sh [--samples N] [--warmup N]   (passed to the bench)
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/.."
cd "$ROOT"

export PATH="$HOME/.cargo/bin:$PATH"
export QT_QPA_PLATFORM="${QT_QPA_PLATFORM:-offscreen}"
export GHOSTTY_RELEASE_DIR="${GHOSTTY_RELEASE_DIR:-$HOME/.cache/ghostty-vt-release}"

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
BENCH="$TARGET_DIR/release/examples/pty_latency_bench"
HALF_POWER=(taskset -c 0-7 nice -n 15 ionice -c3)
BENCH_ARGS=("$@")

echo "== building (release, --example pty_latency_bench)"
taskset -c 0-7 nice -n 15 ionice -c3 cargo build -j 8 --release \
    -p termigator-term-bridge --example pty_latency_bench

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

run() {
    local run
    for run in 1 2 3; do
        echo "== run $run" >&2
        "${HALF_POWER[@]}" "$BENCH" --json "${BENCH_ARGS[@]}" >"$WORK/run-$run.json"
    done
}

run

python3 - "$WORK" <<'EOF'
import json, statistics, sys
from pathlib import Path

runs = {}
for path in sorted(Path(sys.argv[1]).glob("*.json")):
    for line in path.read_text().splitlines():
        if not line.strip():
            continue
        row = json.loads(line)
        runs.setdefault((row["mode"], row["scenario"]), []).append(row)

FIELDS = ("p50_us", "p95_us", "p99_us", "max_us")
header = f"{'mode':<11}{'scenario':<10}{'runs':>5}{'p50 µs':>10}{'p95 µs':>10}" \
         f"{'p99 µs':>10}{'max µs':>10}{'close ms':>9}{'MB/s':>9}{'lost':>6}"
print(header)
print("-" * len(header))
for (mode, scenario), rows in sorted(runs.items()):
    med = {f: statistics.median(r[f] for r in rows) for f in FIELDS}
    mbps = statistics.median(r["bytes_per_s"] for r in rows) / 1e6
    lost = sum(r["lost"] for r in rows)
    cells = [f"{med[f]:>10.0f}" for f in FIELDS]
    if all(r["samples"] == 0 for r in rows):
        cells = ["—" .rjust(10) for _ in FIELDS]
    # `close_ms` is measured only in the `close` scenario (null elsewhere); one decimal,
    # or a Linux close of ~0.1 ms would print as a bare 0.
    close = [r["close_ms"] for r in rows if r.get("close_ms") is not None]
    close_cell = f"{statistics.median(close):>9.1f}" if close else "—".rjust(9)
    print(f"{mode:<11}{scenario:<10}{len(rows):>5}{''.join(cells)}{close_cell}"
          f"{mbps:>9.1f}{lost:>6}")
EOF
