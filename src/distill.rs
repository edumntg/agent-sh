use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;

static ANSI_RE: OnceLock<Regex> = OnceLock::new();
static DIAG_RE: OnceLock<Regex> = OnceLock::new();

fn ansi_re() -> &'static Regex {
    ANSI_RE.get_or_init(|| {
        Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*(\x07|\x1b\\)").unwrap()
    })
}

fn diag_re() -> &'static Regex {
    DIAG_RE.get_or_init(|| {
        Regex::new(
            r"(?i)(^|\b)(error(\[E\d+\])?:|fatal:|panic(ked)?\b|FAILED\b|FAIL:|AssertionError|SyntaxError|TypeError|ReferenceError|Traceback|Exception:|segmentation fault|cannot find|undefined reference)",
        )
        .unwrap()
    })
}

/// Strip ANSI escape codes and collapse carriage-return progress overwrites.
pub fn clean_output(raw: &str) -> String {
    let no_ansi = ansi_re().replace_all(raw, "");
    let mut lines = Vec::new();
    for line in no_ansi.split('\n') {
        let stripped = line.trim_end_matches('\r');
        // If progress bars used '\r' mid-line, keep only the final visible frame
        let final_frame = match stripped.rsplit_once('\r') {
            Some((_, tail)) => tail,
            None => stripped,
        };
        lines.push(final_frame);
    }
    lines.join("\n")
}

#[derive(Debug, Clone)]
pub struct DistillResult {
    pub output: String,
    pub top_diagnostics: Vec<String>,
    pub truncated: bool,
    pub raw_bytes: usize,
    pub emitted_bytes: usize,
}

/// Deduplicate noisy lines, extract high-signal diagnostics, and enforce a strict token budget.
pub fn distill_log(raw: &str, budget_tokens: usize) -> DistillResult {
    let raw_bytes = raw.len();
    let cleaned = clean_output(raw);
    let max_bytes = budget_tokens.saturating_mul(4).max(64);

    // 1. Deduplicate repeated non-empty lines while preserving order
    let mut deduped: Vec<String> = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut last_line: Option<String> = None;
    let mut run_repeat = 0usize;

    let flush_repeat = |out: &mut Vec<String>, count: &mut usize| {
        if *count > 0 {
            out.push(format!("... (previous line repeated {} more times)", *count));
            *count = 0;
        }
    };

    for line in cleaned.lines() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            continue;
        }
        if last_line.as_deref() == Some(trimmed) {
            run_repeat += 1;
            continue;
        }
        flush_repeat(&mut deduped, &mut run_repeat);

        let seen = counts.entry(trimmed.to_string()).or_insert(0);
        *seen += 1;
        if *seen <= 3 || diag_re().is_match(trimmed) {
            deduped.push(trimmed.to_string());
        } else if *seen == 4 {
            deduped.push(format!("... (suppressing further repeats of: {})", &trimmed[..trimmed.len().min(60)]));
        }
        last_line = Some(trimmed.to_string());
    }
    flush_repeat(&mut deduped, &mut run_repeat);

    // 2. Collect top diagnostic lines (up to 15 unique)
    let mut top_diagnostics = Vec::new();
    for line in &deduped {
        if diag_re().is_match(line) && !top_diagnostics.contains(line) {
            top_diagnostics.push(line.clone());
            if top_diagnostics.len() >= 15 {
                break;
            }
        }
    }

    let joined = deduped.join("\n");
    if joined.len() <= max_bytes {
        let emitted_bytes = joined.len();
        return DistillResult {
            output: joined,
            top_diagnostics,
            truncated: false,
            raw_bytes,
            emitted_bytes,
        };
    }

    // 3. Budget exceeded: prioritize diagnostic blocks (with full multi-line context) + tail + head.
    // Never cut mid-line, and allocate diagnostics FIRST so compiler/test errors are never truncated.
    let diag_budget = (max_bytes * 55) / 100;
    let tail_budget = (max_bytes * 30) / 100;
    let head_budget = max_bytes.saturating_sub(diag_budget + tail_budget);

    // Diagnostics with -1..+5 line context (captures full Rust/Python/TS error blocks)
    let mut diag_lines = Vec::new();
    let mut diag_used = 0usize;
    let mut included_idx = vec![false; deduped.len()];
    for (i, l) in deduped.iter().enumerate() {
        if diag_re().is_match(l) {
            let start = i.saturating_sub(1);
            let end = (i + 6).min(deduped.len());
            for j in start..end {
                if !included_idx[j] {
                    let cand = &deduped[j];
                    if diag_used + cand.len() + 1 <= diag_budget {
                        included_idx[j] = true;
                        diag_lines.push(cand.clone());
                        diag_used += cand.len() + 1;
                    }
                }
            }
        }
    }

    // Head (only lines not already in diagnostics)
    let mut head_lines = Vec::new();
    let mut head_used = 0usize;
    for (i, l) in deduped.iter().enumerate() {
        if included_idx[i] {
            continue;
        }
        if head_used + l.len() + 1 > head_budget {
            break;
        }
        head_lines.push(l.clone());
        head_used += l.len() + 1;
    }

    // Remaining budget goes to tail (preferring lines not already emitted in diagnostics)
    let overhead = 60usize;
    let remaining_for_tail = max_bytes
        .saturating_sub(head_used + diag_used + overhead)
        .max(tail_budget.min(max_bytes.saturating_sub(diag_used + overhead)));
    let mut tail_lines = Vec::new();
    let mut tail_used = 0usize;
    for (i, l) in deduped.iter().enumerate().rev() {
        if included_idx[i] {
            continue;
        }
        if tail_used + l.len() + 1 > remaining_for_tail {
            break;
        }
        tail_lines.push(l.clone());
        tail_used += l.len() + 1;
    }
    tail_lines.reverse();

    let mut selected: Vec<String> = Vec::new();
    if !head_lines.is_empty() {
        selected.extend(head_lines);
    }
    if !diag_lines.is_empty() {
        selected.push("--- [prioritized diagnostics] ---".to_string());
        selected.extend(diag_lines);
    }
    if !tail_lines.is_empty() {
        selected.push("--- [tail] ---".to_string());
        selected.extend(tail_lines);
    }

    let out = selected.join("\n");
    let emitted_bytes = out.len();

    DistillResult {
        output: out,
        top_diagnostics,
        truncated: true,
        raw_bytes,
        emitted_bytes,
    }
}

pub fn estimate_tokens(bytes: usize) -> usize {
    bytes.div_ceil(4)
}
