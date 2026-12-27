---
name: agent-sh
description: Structured, token-budgeted command runner with hard process-group timeouts, ANSI/progress stripping, diagnostic extraction, and persisted logs. Use instead of raw unbounded shell execution.
---

# agent-sh

Run build, test, and ops commands with guaranteed token budgets and structured JSON output.

## Commands

1. **Run a command with token budget & timeout**:
   ```bash
   agent-sh run --budget-tokens 800 --timeout 60 --json -- cargo test
   ```
   Flags:
   - `--budget-tokens <N>` (default `1000`): hard cap on emitted output tokens (~4 bytes/token).
   - `--timeout <secs>` (default `60`): kills entire process group (`SIGTERM` -> `SIGKILL`) on expiry.
   - `--cwd <dir>`: working directory.
   - `--env KEY=VAL`: repeatable environment variable injection.
   - `--log-dir <dir>`: where full logs are persisted (default `/tmp/agent-sh-runs`).

   JSON fields returned:
   `run_id`, `exit_code`, `timed_out`, `duration_ms`, `raw_tokens_est`, `emitted_tokens_est`, `truncated`, `log_path`, `top_diagnostics`, `output`.

2. **Inspect persisted full log on demand** (only when `truncated: true` and you need more context):
   ```bash
   agent-sh log <run-id> --grep "panicked at" --context 3 --budget-tokens 600 --json
   agent-sh log <run-id> --tail 50 --json
   ```

## Exit Codes

- Propagates the child command's exit code (`0` on success, non-zero on failure, `124` on timeout).
- Always emits valid JSON to stdout when `--json` is passed, even on failure or timeout.
