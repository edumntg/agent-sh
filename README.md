# agent-sh

**A structured, token-budgeted shell and task runner built exclusively for AI agents, written in Rust.**

> **For AI Agents:** See [`SKILL.md`](./SKILL.md) for compact, zero-fluff usage instructions.

---

## Why This Exists

AI agents spend a huge portion of their context window and reasoning steps fighting raw Unix stdout/stderr:

1. **Unbounded Log Floods:** Running `cargo test`, `npm run build`, or `docker build` can dump tens of thousands of lines of progress bars (`\r`), ANSI escape codes, and repetitive warnings—truncating or burying the actual root cause.
2. **Unstructured Failures:** A single exit code (`1`) forces the agent to parse noisy human-oriented terminal text to figure out *which* test failed, *where* the compiler error occurred, or *why* a command timed out.
3. **Hanging Subprocesses:** Naive timeouts often leave orphaned background child processes alive.

## The Solution

`agent-sh` is a deterministic command execution wrapper designed for machine consumption:

- **Strict Token Budgets (`--budget-tokens`):** Guarantees no command blows up the agent's context window. Strips ANSI codes and `\r` progress frames, deduplicates repetitive warnings, and prioritizes `error` / `panic` / `FAILED` lines.
- **Structured JSON Envelope (`--json`):** Always emits `run_id`, `exit_code`, `timed_out`, `duration_ms`, `raw_tokens_est`, `emitted_tokens_est`, `truncated`, `log_path`, `top_diagnostics`, and budgeted `output`.
- **Hard Process-Group Timeouts (`--timeout`):** Spawns commands in their own Unix process group (`setpgid`) and tears down the entire tree (`SIGTERM` -> `SIGKILL`) on timeout (exit code `124`).
- **On-Demand Log Inspection (`log`):** Persists the full cleaned log to disk so agents can `grep` or `tail` specific sections only when needed.

## Benchmarks (Before vs. After)

### 1. Real-World Open-Source Benchmark (`BurntSushi/ripgrep` & `cargo test --verbose`)

Measured using [`bench/benchmark_real.sh`](./bench/benchmark_real.sh) against [`BurntSushi/ripgrep`](https://github.com/BurntSushi/ripgrep) (commit `496a9db`) and live `cargo test --verbose`:

| Command | Before (Raw) | After (`agent-sh --json`) | Savings |
| --- | --- | --- | --- |
| `git log -n 20 --stat -p` (ripgrep) | 41 ms, ~28,077 tokens | **56 ms, ~734 tokens** (`--budget-tokens 400`) | **97.4% fewer tokens (38.3x)** |
| `cargo test --verbose` | 707 ms, ~1,398 tokens | **337 ms, ~341 tokens** (`--budget-tokens 300`) | **75.6% fewer tokens (4.1x)** |

### 2. Synthetic Noisy Build Failure Benchmark

Measured using [`bench/benchmark.sh`](./bench/benchmark.sh) on a realistic 800-line noisy build/test failure with ANSI colors, `\r` progress bars, repeated warnings, and 2 buried errors:

| Mode | Latency | Output Size | Est. Tokens (~4B/tok) | Savings |
| --- | --- | --- | --- | --- |
| Before: raw `bash` | 18 ms | 32,363 bytes | ~8,091 tokens | baseline |
| After: `agent-sh --budget-tokens 300 --json` | **41 ms** | **2,006 bytes** | **~502 tokens** | **93.8% fewer tokens (16.1x)** |

## Usage

```bash
cargo build --release

# Run a command with a 300-token output budget and 60s hard timeout
agent-sh run --budget-tokens 300 --timeout 60 --json -- cargo test

# Query the full persisted log if truncated
agent-sh log <run-id> --grep "error\[E" --context 3 --json
```

## Testing

```bash
cargo test
./bench/benchmark.sh
```
