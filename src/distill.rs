use std::collections::HashMap;

/// Zero-regex, single-pass ANSI escape stripper and `\r` progress-bar resolver.
pub fn clean_output(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut out = Vec::with_capacity(len);
    let mut line_start = 0usize;
    let mut i = 0usize;

    while i < len {
        match bytes[i] {
            0x1b => {
                // ANSI escape sequence
                i += 1;
                if i >= len {
                    break;
                }
                match bytes[i] {
                    b'[' => {
                        // CSI: ESC [ params intermediates final_byte (0x40..=0x7E)
                        i += 1;
                        while i < len {
                            let c = bytes[i];
                            i += 1;
                            if (0x40..=0x7e).contains(&c) {
                                break;
                            }
                        }
                    }
                    b']' => {
                        // OSC: ESC ] ... (BEL 0x07 or ST ESC \)
                        i += 1;
                        while i < len {
                            if bytes[i] == 0x07 {
                                i += 1;
                                break;
                            }
                            if bytes[i] == 0x1b && i + 1 < len && bytes[i + 1] == b'\\' {
                                i += 2;
                                break;
                            }
                            i += 1;
                        }
                    }
                    _ => {
                        // Two-byte escape sequence
                        i += 1;
                    }
                }
            }
            b'\r' => {
                // If followed immediately by '\n', it's CRLF -> just skip '\r'
                if i + 1 == len || bytes[i + 1] == b'\n' {
                    i += 1;
                } else {
                    // Mid-line carriage return (progress bar overwrite): rewind to current line_start!
                    // Wait: only rewind if next non-ANSI char isn't '\n'
                    let mut peek = i + 1;
                    while peek < len && bytes[peek] == b'\r' {
                        peek += 1;
                    }
                    if peek < len && bytes[peek] != b'\n' {
                        out.truncate(line_start);
                    }
                    i += 1;
                }
            }
            b'\n' => {
                out.push(b'\n');
                line_start = out.len();
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }

    // Input was valid `&str` and we only removed ASCII control sequences, so UTF-8 remains valid.
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(&e.into_bytes()).into_owned())
}

/// Fast zero-regex diagnostic line detector (compiler errors, panics, test failures, tracebacks).
#[inline]
pub fn is_diagnostic_line(line: &str) -> bool {
    let b = line.as_bytes();
    if b.len() < 4 {
        return false;
    }

    // Fast ASCII case-insensitive substring checks for high-signal error markers
    contains_icase_word_prefix(b, b"error:")
        || contains_icase(b, b"error[e")
        || contains_icase_word_prefix(b, b"fatal:")
        || contains_icase_word(b, b"panic")
        || contains_icase_word(b, b"panicked")
        || contains_exact_word(b, b"FAILED")
        || contains_icase(b, b"fail:")
        || contains_icase(b, b"assertionerror")
        || contains_icase(b, b"syntaxerror")
        || contains_icase(b, b"typeerror")
        || contains_icase(b, b"referenceerror")
        || contains_icase(b, b"traceback")
        || contains_icase(b, b"exception:")
        || contains_icase(b, b"segmentation fault")
        || contains_icase(b, b"cannot find")
        || contains_icase(b, b"undefined reference")
}

#[inline]
fn is_word_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

#[inline]
fn find_icase_at(haystack: &[u8], needle_lower: &[u8], start: usize) -> Option<usize> {
    if haystack.len() < start + needle_lower.len() {
        return None;
    }
    let first_lo = needle_lower[0];
    let first_hi = first_lo.to_ascii_uppercase();
    let rest = &needle_lower[1..];
    let last_start = haystack.len() - needle_lower.len();
    let mut pos = start;
    while pos <= last_start {
        let off = memchr::memchr2(first_lo, first_hi, &haystack[pos..=last_start])?;
        let idx = pos + off;
        if haystack[idx + 1..idx + 1 + rest.len()].eq_ignore_ascii_case(rest) {
            return Some(idx);
        }
        pos = idx + 1;
    }
    None
}

#[inline]
fn contains_icase(haystack: &[u8], needle_lower: &[u8]) -> bool {
    find_icase_at(haystack, needle_lower, 0).is_some()
}

#[inline]
fn contains_icase_word_prefix(haystack: &[u8], needle_lower: &[u8]) -> bool {
    let mut pos = 0;
    while let Some(idx) = find_icase_at(haystack, needle_lower, pos) {
        if idx == 0 || !is_word_byte(haystack[idx - 1]) {
            return true;
        }
        pos = idx + 1;
    }
    false
}

#[inline]
fn contains_icase_word(haystack: &[u8], needle_lower: &[u8]) -> bool {
    let mut pos = 0;
    while let Some(idx) = find_icase_at(haystack, needle_lower, pos) {
        let left_ok = idx == 0 || !is_word_byte(haystack[idx - 1]);
        let end = idx + needle_lower.len();
        let right_ok = end == haystack.len() || !is_word_byte(haystack[end]);
        if left_ok && right_ok {
            return true;
        }
        pos = idx + 1;
    }
    false
}

#[inline]
fn contains_exact_word(haystack: &[u8], needle: &[u8]) -> bool {
    let mut pos = 0;
    while pos + needle.len() <= haystack.len() {
        let Some(off) = memchr::memmem::find(&haystack[pos..], needle) else {
            return false;
        };
        let idx = pos + off;
        let left_ok = idx == 0 || !is_word_byte(haystack[idx - 1]);
        let end = idx + needle.len();
        let right_ok = end == haystack.len() || !is_word_byte(haystack[end]);
        if left_ok && right_ok {
            return true;
        }
        pos = idx + 1;
    }
    false
}

#[derive(Debug, Clone)]
pub struct DistillResult {
    pub output: String,
    pub top_diagnostics: Vec<String>,
    pub truncated: bool,
    pub raw_bytes: usize,
    pub emitted_bytes: usize,
}

pub fn distill_cleaned(
    cleaned: &str,
    raw_bytes: usize,
    budget_tokens: usize,
    raw_mode: bool,
) -> DistillResult {
    let mut result = select_lines(cleaned, raw_bytes, budget_tokens, raw_mode);
    if !raw_mode {
        let max = budget_tokens.saturating_mul(4);
        if result.output.is_empty() && !cleaned.trim().is_empty() {
            result.output = result
                .top_diagnostics
                .first()
                .map(String::as_str)
                .unwrap_or(cleaned)
                .to_owned();
        }
        let mut remaining = max;
        for text in std::iter::once(&mut result.output).chain(result.top_diagnostics.iter_mut()) {
            let mut cut = remaining.min(text.len());
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            result.truncated |= cut < text.len();
            text.truncate(cut);
            remaining -= cut;
        }
        result.top_diagnostics.retain(|d| !d.is_empty());
        result.emitted_bytes = max - remaining;
    }
    result
}

fn select_lines(
    cleaned: &str,
    raw_bytes: usize,
    budget_tokens: usize,
    raw_mode: bool,
) -> DistillResult {
    if raw_mode {
        let trimmed = cleaned.trim_end().to_string();
        let emitted_bytes = trimmed.len();
        let mut top_diagnostics = Vec::new();
        for line in trimmed.lines() {
            let t = line.trim_end();
            if is_diagnostic_line(t) && !top_diagnostics.iter().any(|d: &String| d == t) {
                top_diagnostics.push(t.to_string());
                if top_diagnostics.len() >= 15 {
                    break;
                }
            }
        }
        return DistillResult {
            output: trimmed,
            top_diagnostics,
            truncated: false,
            raw_bytes,
            emitted_bytes,
        };
    }

    let max_bytes = budget_tokens.saturating_mul(4).max(64);

    // 1. Deduplicate repeated non-empty lines while preserving order
    let mut deduped: Vec<String> = Vec::with_capacity(128);
    let mut is_diag_flags: Vec<bool> = Vec::with_capacity(128);
    let mut counts: HashMap<&str, usize> = HashMap::with_capacity(64);
    let mut last_line: Option<&str> = None;
    let mut run_repeat = 0usize;

    let flush_repeat = |out: &mut Vec<String>, flags: &mut Vec<bool>, count: &mut usize| {
        if *count > 0 {
            out.push(format!("... (previous line repeated {} more times)", *count));
            flags.push(false);
            *count = 0;
        }
    };

    for line in cleaned.lines() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            continue;
        }
        if last_line == Some(trimmed) {
            run_repeat += 1;
            continue;
        }
        flush_repeat(&mut deduped, &mut is_diag_flags, &mut run_repeat);

        let diag = is_diagnostic_line(trimmed);
        let seen = counts.entry(trimmed).or_insert(0);
        *seen += 1;
        if *seen <= 3 || diag {
            deduped.push(trimmed.to_string());
            is_diag_flags.push(diag);
        } else if *seen == 4 {
            let mut cut = trimmed.len().min(60);
            while cut > 0 && !trimmed.is_char_boundary(cut) {
                cut -= 1;
            }
            deduped.push(format!("... (suppressing further repeats of: {})", &trimmed[..cut]));
            is_diag_flags.push(false);
        }
        last_line = Some(trimmed);
    }
    flush_repeat(&mut deduped, &mut is_diag_flags, &mut run_repeat);

    // 2. Collect top diagnostic lines (up to 15 unique)
    let mut top_diagnostics = Vec::new();
    for (idx, line) in deduped.iter().enumerate() {
        if is_diag_flags[idx] && !top_diagnostics.contains(line) {
            top_diagnostics.push(line.clone());
            if top_diagnostics.len() >= 15 {
                break;
            }
        }
    }

    let total_joined_len: usize = deduped.iter().map(|s| s.len() + 1).sum::<usize>().saturating_sub(1);
    if total_joined_len <= max_bytes {
        let joined = deduped.join("\n");
        let emitted_bytes = joined.len();
        return DistillResult {
            output: joined,
            top_diagnostics,
            truncated: false,
            raw_bytes,
            emitted_bytes,
        };
    }

    // 3. Budget exceeded: prioritize diagnostic blocks (with full multi-line context) + tail + head
    let diag_budget = (max_bytes * 55) / 100;
    let tail_budget = (max_bytes * 30) / 100;
    let head_budget = max_bytes.saturating_sub(diag_budget + tail_budget);

    let mut diag_lines = Vec::new();
    let mut diag_used = 0usize;
    let mut included_idx = vec![false; deduped.len()];
    for (i, &is_d) in is_diag_flags.iter().enumerate() {
        if is_d {
            let start = i.saturating_sub(1);
            let end = (i + 6).min(deduped.len());
            for j in start..end {
                if !included_idx[j] {
                    let cand = &deduped[j];
                    if diag_used + cand.len() < diag_budget {
                        included_idx[j] = true;
                        diag_lines.push(cand.clone());
                        diag_used += cand.len() + 1;
                    }
                }
            }
        }
    }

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

    let mut selected: Vec<String> = Vec::with_capacity(head_lines.len() + diag_lines.len() + tail_lines.len() + 2);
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

pub fn distill_log(raw: &str, budget_tokens: usize) -> DistillResult {
    let cleaned = clean_output(raw);
    distill_cleaned(&cleaned, raw.len(), budget_tokens, false)
}

#[inline]
pub fn estimate_tokens(bytes: usize) -> usize {
    bytes.div_ceil(4)
}
