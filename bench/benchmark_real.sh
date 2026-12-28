#!/usr/bin/env bash
set -euo pipefail

# Real-world benchmark using real open-source git history (BurntSushi/ripgrep) & real cargo verbose output
BIN="${1:-${CARGO_TARGET_DIR:-./target}/release/agent-sh}"
REPO_URL="https://github.com/BurntSushi/ripgrep.git"
WORKDIR=$(mktemp -d)
trap 'rm -rf "$WORKDIR"' EXIT

if [ ! -x "$BIN" ]; then
  cargo build --release --quiet
fi

if [ ! -d "$WORKDIR/.git" ]; then
  git clone --depth 30 --quiet "$REPO_URL" "$WORKDIR"
fi

measure() {
  python3 "$(dirname "$0")/measure.py" "$@"
}

echo "=== agent-sh Real-World Benchmark (BurntSushi/ripgrep git log + cargo test) ==="
echo "Source: $REPO_URL (commit $(git -C "$WORKDIR" rev-parse --short HEAD))"
echo "Metric                                     | Latency   | Output Size    | Est. Tokens (~4B/tok)"
echo "-------------------------------------------|-----------|----------------|----------------------"
measure "Before: git log -n 20 --stat -p (raw)"    git -C "$WORKDIR" log -n 20 --stat -p
measure "After:  agent-sh --budget-tokens 400"     "$BIN" run --budget-tokens 400 --json -- git -C "$WORKDIR" log -n 20 --stat -p
cargo test --no-run --quiet
measure "Before: cargo test --verbose (raw)"       cargo test --manifest-path Cargo.toml --verbose
measure "After:  agent-sh --budget-tokens 300"     "$BIN" run --budget-tokens 300 --json -- cargo test --manifest-path Cargo.toml --verbose
