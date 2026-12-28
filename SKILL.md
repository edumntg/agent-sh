---
name: agent-sh
description: Structured, token-budgeted command and parallel batch runner with hard process-group timeouts, ANSI/progress stripping, diagnostic extraction, and persisted logs.
---

# agent-sh

Run single or batch commands with estimated token budgets, clean timeouts, and structured JSON output.

Check `truncated` and retrieve the persisted log when a preview omits arguments or diagnostics. Metadata has a minimum size.

## Commands

1. **Run a single command**:
   ```bash
   agent-sh run --budget-tokens 800 --timeout 60 [--cwd <dir>] [--env K=V] [--stdin <str>] --json -- cargo test
   ```
   Flags: `--timeout-ms <ms>` for sub-second timeouts, `--stdin-file <path>`, `--raw` to disable truncation.
2. **Run multiple commands concurrently or fail-fast**:
   ```bash
   agent-sh batch --parallel --budget-tokens 400 --json -- "cargo fmt --check" "cargo clippy" "cargo test"
   agent-sh batch --fail-fast --json -- "npm run typecheck" "npm test"
   ```
3. **Inspect persisted full log on demand** (when `truncated: true`):
   ```bash
   agent-sh log <run-id> --grep "error\[E" --context 3 --json
   agent-sh log <run-id> --lines 50:100 --json
   agent-sh log <run-id> --tail 40 --json
   ```
4. **List or prune persisted logs**:
   ```bash
   agent-sh list --limit 10 --json
   agent-sh clean --keep 10 --json
   ```

## Exit Codes

- Propagates child exit code (`0` success, non-zero failure, `124` timeout). Always emits valid JSON with `--json`.
