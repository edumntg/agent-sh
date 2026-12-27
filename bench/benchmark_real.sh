#!/usr/bin/env bash
set -euo pipefail

# Real-world benchmark using real open-source git history (BurntSushi/ripgrep) & real cargo verbose output
BIN="${1:-./target/release/agent-sh}"
REPO_URL="https://github.com/BurntSushi/ripgrep.git"
WORKDIR="/tmp/bench-real-ripgrep-history"

if [ ! -x "$BIN" ]; then
  cargo build --release --quiet
fi

if [ ! -d "$WORKDIR/.git" ]; then
  git clone --depth 30 --quiet "$REPO_URL" "$WORKDIR"
fi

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
  printf "%-42s | %6d ms | %8d bytes | ~%7d tokens\n" "$label" "$elapsed_ms" "$bytes" "$tokens"
}

echo "=== agent-sh Real-World Benchmark (BurntSushi/ripgrep git log + cargo test) ==="
echo "Source: $REPO_URL (commit $(git -C "$WORKDIR" rev-parse --short HEAD))"
echo "Metric                                     | Latency   | Output Size    | Est. Tokens (~4B/tok)"
echo "-------------------------------------------|-----------|----------------|----------------------"
measure "Before: git log -n 20 --stat -p (raw)"    git -C "$WORKDIR" log -n 20 --stat -p
measure "After:  agent-sh --budget-tokens 400"     "$BIN" run --budget-tokens 400 --json -- git -C "$WORKDIR" log -n 20 --stat -p
measure "Before: cargo test --verbose (raw)"       cargo test --manifest-path /root/symedit/Cargo.toml --verbose
measure "After:  agent-sh --budget-tokens 300"     "$BIN" run --budget-tokens 300 --json -- cargo test --manifest-path /root/symedit/Cargo.toml --verbose
