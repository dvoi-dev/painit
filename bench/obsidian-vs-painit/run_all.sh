#!/bin/bash
set -euo pipefail
export DISPLAY=:99
export XDG_RUNTIME_DIR=/tmp/rt
export LIBGL_ALWAYS_SOFTWARE=1
cd /bench

run() {
  local app="$1" vault="$2" notes="$3"
  echo "=== $app $notes notes ==="
  BENCH_VAULT="$vault" \
  BENCH_VAULT_PRISTINE="${vault}-pristine" \
  BENCH_NOTES="$notes" \
  python3 bench.py --app "$app" --trials 3 --idle 10 \
    --search-repeats 12 --open-repeats 8 \
    --out "/bench/results/${app}-${notes}.json"
}

run obsidian /vault 2000
run painit /vault 2000
run obsidian /bench/vault-10000 10000
run painit /bench/vault-10000 10000
