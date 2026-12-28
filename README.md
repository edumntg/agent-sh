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

- **Strict Token Budgets (`--budget-tokens`):** Guarantees no command blows up the agent's context window. Strips ANSI codes and `\r` progress frames in a single zero-regex byte pass, deduplicates repetitive warnings, and preserves full multi-line `error` / `panic` / `FAILED` / `Traceback` blocks.
- **Parallel & Fail-Fast Batch Execution (`batch`):** Run multiple independent checks (`cargo fmt`, `cargo clippy`, `cargo test`) concurrently in one tool call (`--parallel`) or sequentially (`--fail-fast`).
- **Structured JSON Envelope (`--json`):** Always emits `run_id`, `exit_code`, `timed_out`, `duration_ms`, `raw_tokens_est`, `emitted_tokens_est`, `truncated`, `log_path`, `top_diagnostics`, and budgeted `output`.
- **Hard Sub-Second & Second Process-Group Timeouts (`--timeout` / `--timeout-ms`):** Spawns commands in their own Unix process group (`setpgid`) with event-driven child reaping (zero polling delay) and tears down the entire tree (`SIGTERM` -> `SIGKILL`) on timeout (`124`).
- **On-Demand Log Inspection & Lifecycle (`log`, `list`, `clean`):** Query persisted logs by exact line range (`--lines START:END`), `--grep`, `--head`, or `--tail`.

## v0.2 Speed Optimizations (v0.1 → v0.2)

`v0.2` replaces startup `Regex` DFA compilation with a single-pass zero-regex byte state machine for ANSI/`\r` stripping and `memchr` SIMD diagnostic matching, replaces 10 ms polling sleeps with an event-driven waiter channel, and enables full LTO:

| Workload | `v0.1` Latency | `v0.2` Latency | Speedup |
| --- | --- | --- | --- |
| Fast command wrapper overhead (`agent-sh run -- true`) | 15.80 ms | **4.14 ms** | **3.81x faster** |
| Noisy 800-line ANSI + progress bar build distillation | 44.93 ms | **14.31 ms** | **3.14x faster** |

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

## Installation

Requires Rust (`rustc` / `cargo` 1.75+) on Linux/macOS.

```bash
git clone https://github.com/edumntg/agent-sh.git
cd agent-sh

# Option A: install directly into Cargo's bin directory (~/.cargo/bin)
cargo install --path .

# Option B: build release binary and copy into PATH
cargo build --release
install -m 755 target/release/agent-sh ~/.local/bin/agent-sh

# Verify installation
agent-sh --version
```

## Usage

```bash
# Run a command with a 300-token output budget, stdin, and timeout
agent-sh run --budget-tokens 300 --timeout 60 --json -- cargo test

# Run multiple checks in parallel in a single structured call
agent-sh batch --parallel --budget-tokens 400 --json -- "cargo fmt --check" "cargo clippy" "cargo test"

# Query the full persisted log by regex, line range, or tail
agent-sh log <run-id> --grep "error\[E" --context 3 --json
agent-sh log <run-id> --lines 10:50 --json

# List or prune persisted logs
agent-sh list --limit 10 --json
agent-sh clean --keep 10 --json
```

## Testing & Verification

```bash
# Run integration tests (ANSI stripping, dedup, token budgeting, process-group timeout kill)
cargo test

# Quick live smoke test
agent-sh run --budget-tokens 200 --timeout 10 --json -- ls -la

# Run reproducible benchmarks (synthetic noisy build + real BurntSushi/ripgrep & cargo)
./bench/benchmark.sh
./bench/benchmark_real.sh
```

## Integrating with AI Agents & Harnesses

### 1. Skills-Compatible Agents (Antigravity, Claude Code, Codex CLI)

Install the compact [`SKILL.md`](./SKILL.md) into your agent's skills directory once `agent-sh` is on `PATH`:

```bash
# Antigravity
mkdir -p ~/.gemini/antigravity/skills/agent-sh && cp SKILL.md ~/.gemini/antigravity/skills/agent-sh/

# Claude Code
mkdir -p ~/.claude/skills/agent-sh && cp SKILL.md ~/.claude/skills/agent-sh/

# Codex CLI
mkdir -p ~/.codex/skills/agent-sh && cp SKILL.md ~/.codex/skills/agent-sh/
```

### 2. Instruction-File Harnesses (`AGENTS.md`, `CLAUDE.md`, Cursor, Windsurf, Cline)

Add to your project rules:

```markdown
- Wrap noisy build/test commands with `agent-sh run --budget-tokens 600 --timeout 60 --json -- <cmd>`.
- If `truncated: true`, inspect the persisted log on demand via `agent-sh log <run_id> --grep <pattern> --json`.
```

### 3. Custom Agent Harnesses (Drop-in Shell Tool Replacement)

Replace raw `subprocess.run` / `exec` in your agent's `bash` tool with `agent-sh`:

```python
import json, subprocess

def run_tool(cmd: list[str], budget_tokens: int = 800, timeout: int = 60) -> dict:
    res = subprocess.run(
        ["agent-sh", "run", "--budget-tokens", str(budget_tokens),
         "--timeout", str(timeout), "--json", "--", *cmd],
        capture_output=True, text=True,
    )
    # Always emits valid JSON even when child exits non-zero or times out (124)
    return json.loads(res.stdout)
```
