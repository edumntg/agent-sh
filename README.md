# agent-sh

**A structured, token-budgeted shell and task runner built exclusively for AI agents, written in Rust.**

---

## Why This Exists

AI agents spend a huge portion of their context window and reasoning steps fighting raw Unix stdout/stderr:

1. **Unbounded Log Floods:** Running `cargo test`, `npm run build`, or `docker build` can dump tens of thousands of lines of progress bars (`\r`), ANSI escape codes, and repetitive warnings—truncating or burying the actual root cause.
2. **Unstructured Failures:** A single exit code (`1`) forces the agent to parse noisy human-oriented terminal text to figure out *which* test failed, *where* the compiler error occurred, or *why* a command timed out.
3. **Ephemeral & Brittle Execution:** Agents frequently lose track of working directories, environment variables, and hanging background processes.

## The Solution

`agent-sh` is a deterministic command execution wrapper designed for machine consumption:

- **Strict Token/Byte Budgets:** Guarantee that no command ever blows up the agent's context window. Prioritize `error` / `panic` / `failed` lines while deduplicating repetitive warnings and stripping ANSI/progress noise.
- **Structured Output Contract:** Always return a compact JSON envelope containing `exit_code`, `duration_ms`, `timed_out`, `error_summary`, `top_diagnostics`, and a reference to the full persisted log if deeper inspection (`tail` / `grep`) is needed.
- **Smart Log Distillation:** Built-in parsers for common toolchains (`cargo`, `pytest`, `jest`/`vitest`, `go test`, `tsc`, `eslint`) that collapse passing noise and surface only failing assertions and compiler diagnostics.
- **Controlled Environment & Timeouts:** Hard wall-clock timeouts, clean process-group teardown on timeout, and explicit working directory / env injection.

## Planned Interface

```bash
# Run a build/test command with a 1,500-token output budget and structured JSON
agent-sh run --budget-tokens 1500 --timeout 60s -- cargo test

# Query the full persisted log from a previous run if needed
agent-sh log <run-id> --grep "panicked at" --context 5
```

## Why Rust

- **Zero-Overhead Process Management:** Fast PTY/pipe handling, reliable process-group signal cleanup (`SIGTERM`/`SIGKILL`), and streaming line-by-line filtering without buffering gigabytes in memory.
- **Portable Static Binary:** Drop it into any Linux container or dev sandbox as the default execution layer for any agent harness.

## Roadmap

- [ ] **Phase 1 (MVP):** Command runner with hard timeouts, process-group cleanup, ANSI/CR stripping, token-budgeted truncation, and persisted log artifacts.
- [ ] **Phase 2:** Built-in diagnostic extractors for Rust (`cargo`), JS/TS (`tsc`, `vitest`, `jest`), Python (`pytest`), and Go (`go test`).
- [ ] **Phase 3:** Persistent session daemon mode and MCP server interface.
