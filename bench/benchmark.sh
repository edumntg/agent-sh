#!/usr/bin/env bash
set -euo pipefail

BIN="${1:-./target/release/agent-sh}"
if [ ! -x "$BIN" ]; then
  cargo build --release --quiet
fi

# Generate a realistic noisy build/test log (500 lines of ANSI warnings + progress bars + 2 errors)
NOISY_CMD='
for i in $(seq 1 400); do
  printf "\rCompiling crate-%d [=====>   ] %d%%\n" "$i" "$((i % 100))"
  printf "\033[33mwarning: unused import in module_%d\033[0m\n" "$((i % 5))"
done
printf "\033[31merror[E0308]: mismatched types: expected u64, found String\033[0m\n"
printf "test auth::tests::validate_token ... FAILED\n"
exit 1
'

measure() {
  local label="$1"
  shift
  local start end elapsed_ms bytes tokens
  start=$(date +%s%3N)
  local out
  out=$("$@" 2>&1 || true)
  end=$(date +%s%3N)
  elapsed_ms=$((end - start))
  bytes=${#out}
  tokens=$(( (bytes + 3) / 4 ))
  printf "%-36s | %6d ms | %7d bytes | ~%6d tokens\n" "$label" "$elapsed_ms" "$bytes" "$tokens"
}

echo "=== agent-sh Before/After Benchmark ==="
echo "Metric                               | Latency   | Output Size   | Est. Tokens (~4B/tok)"
echo "-------------------------------------|-----------|---------------|----------------------"
measure "Before: raw bash (noisy build fail)" bash -c "$NOISY_CMD"
measure "After:  agent-sh --budget-tokens 300" "$BIN" run --budget-tokens 300 --json -- bash -c "$NOISY_CMD"
