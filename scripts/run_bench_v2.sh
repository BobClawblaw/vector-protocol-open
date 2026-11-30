#!/usr/bin/env bash
# Vector Protocol Bench v2 reproducible runner.
# Runs paired mirrored-seat tournaments (default: 10 frozen seeds x 2 sides = 20 games),
# verifies Bradley-Terry Elo ratings independently, builds REPORT.md + X_POST.md + summary.json,
# and renders the top N most exciting matches as 1600x900 X.com MP4s with live LLM thought consoles.
#
# Usage:
#   ./scripts/run_bench_v2.sh [--entrants "ornith,qwen38"] [--seeds "102-111"] \
#                             [--out "benchmarks/v2-ornith-vs-qwen38"] [--render-top 4] [--fresh]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

ENTRANTS="ornith,qwen38"
SEEDS="102-111"
OUT="benchmarks/v2-ornith-vs-qwen38"
RENDER_TOP=4
FRESH_FLAG=""
NO_PARALLEL_FLAG=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --entrants)     ENTRANTS="$2"; shift 2 ;;
    --seeds)        SEEDS="$2"; shift 2 ;;
    --out)          OUT="$2"; shift 2 ;;
    --render-top)   RENDER_TOP="$2"; shift 2 ;;
    --fresh)        FRESH_FLAG="--fresh"; shift ;;
    --no-parallel)  NO_PARALLEL_FLAG="--no-parallel"; shift ;;
    *) echo "Unknown arg: $1" >&2; exit 1 ;;
  esac
done

ARENA="./target/release/vp-arena"
if [[ ! -x "$ARENA" ]]; then
  echo "== Building vp-arena (release)"
  cargo build --release -p vp-arena
fi

echo "== Probing configured LLM endpoints"
"$ARENA" --probe-agents || true

ENTRANT_ARGS=()
IFS=',' read -ra LIST <<< "$ENTRANTS"
for e in "${LIST[@]}"; do
  e_trim="$(echo "$e" | xargs)"
  [[ -n "$e_trim" ]] && ENTRANT_ARGS+=(--entrant "$e_trim")
done

echo "== Running Bench v2 tournament: entrants=[$ENTRANTS] seeds=[$SEEDS] out=[$OUT]"
"$ARENA" --tournament \
  "${ENTRANT_ARGS[@]}" \
  --seeds "$SEEDS" \
  --out "$OUT" \
  ${FRESH_FLAG:+$FRESH_FLAG} \
  ${NO_PARALLEL_FLAG:+$NO_PARALLEL_FLAG}

echo "== Independently verifying Bradley-Terry Elo ratings"
"$ARENA" --rate "$OUT/report.json"

echo "== Generating Bench v2 statistical report and Top-${RENDER_TOP} X.com MP4s"
python3 "$ROOT/scripts/bench_v2_report.py" "$OUT" \
  --render-top "$RENDER_TOP" \
  --repo-root "$ROOT" \
  --viewer "$ROOT/target/release/vp-viewer"

if [[ ${#LIST[@]} -eq 2 && -f "$OUT/analysis.json" && -d "$OUT/consoles" ]]; then
  echo "== Running standard post-series deep gameplay & LLM behavioral analysis"
  M0="$(echo "${LIST[0]}" | xargs)"
  M1="$(echo "${LIST[1]}" | xargs)"
  python3 "$ROOT/scripts/deep_analysis.py" "$OUT" \
    --model-a "$M0" --disp-a "$M0" --model-b "$M1" --disp-b "$M1"
fi

echo "== Bench v2 complete: $OUT/REPORT.md"
