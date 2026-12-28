use agent_sh::distill::{distill_cleaned, estimate_tokens};
use agent_sh::runner::{execute_batch, execute_command, RunOptions};
use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use regex::Regex;
use serde::Serialize;
use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "agent-sh",
    version,
    about = "Structured, token-budgeted shell and task runner built for AI agents"
)]
struct Cli {
    /// Emit compact machine-readable JSON
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Run a command with token budgeting, ANSI/progress stripping, and hard timeout
    Run {
        /// Maximum estimated tokens to emit in output
        #[arg(long, default_value_t = 1000)]
        budget_tokens: usize,

        /// Hard wall-clock timeout in seconds
        #[arg(long, default_value_t = 60)]
        timeout: u64,

        /// Hard wall-clock timeout in milliseconds (overrides --timeout if set)
        #[arg(long)]
        timeout_ms: Option<u64>,

        /// Working directory for the command
        #[arg(long)]
        cwd: Option<PathBuf>,

        /// Extra environment variables (KEY=VALUE)
        #[arg(long = "env")]
        env_vars: Vec<String>,

        /// Inline string to feed to child stdin
        #[arg(long)]
        stdin: Option<String>,

        /// File to feed to child stdin
        #[arg(long)]
        stdin_file: Option<PathBuf>,

        /// Emit full cleaned output without token truncation
        #[arg(long)]
        raw: bool,

        /// Directory for persisted full logs
        #[arg(long, default_value = "/tmp/agent-sh-runs")]
        log_dir: PathBuf,

        /// Command and arguments to execute
        #[arg(last = true, required = true)]
        cmd: Vec<String>,
    },
    /// Run multiple shell commands sequentially or concurrently in one structured call
    Batch {
        /// Run all commands concurrently
        #[arg(long)]
        parallel: bool,

        /// Stop sequential execution on first non-zero exit
        #[arg(long)]
        fail_fast: bool,

        /// Token budget per command
        #[arg(long, default_value_t = 500)]
        budget_tokens: usize,

        /// Timeout per command in seconds
        #[arg(long, default_value_t = 60)]
        timeout: u64,

        #[arg(long)]
        cwd: Option<PathBuf>,

        #[arg(long = "env")]
        env_vars: Vec<String>,

        #[arg(long, default_value = "/tmp/agent-sh-runs")]
        log_dir: PathBuf,

        /// Shell command strings to run
        #[arg(last = true, required = true)]
        cmds: Vec<String>,
    },
    /// Inspect a persisted log from a previous run
    Log {
        run_id: String,

        #[arg(long, default_value = "/tmp/agent-sh-runs")]
        log_dir: PathBuf,

        /// Read specific 1-indexed inclusive line range (e.g. 10:40)
        #[arg(long)]
        lines: Option<String>,

        /// Regex pattern to filter lines
        #[arg(long)]
        grep: Option<String>,

        /// Lines of context around --grep matches
        #[arg(long, default_value_t = 2)]
        context: usize,

        /// Show last N lines
        #[arg(long)]
        tail: Option<usize>,

        /// Show first N lines
        #[arg(long)]
        head: Option<usize>,

        /// Maximum estimated tokens to emit
        #[arg(long, default_value_t = 1000)]
        budget_tokens: usize,
    },
    /// List persisted run logs
    List {
        #[arg(long, default_value = "/tmp/agent-sh-runs")]
        log_dir: PathBuf,

        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Clean old persisted run logs, keeping the most recent N
    Clean {
        #[arg(long, default_value = "/tmp/agent-sh-runs")]
        log_dir: PathBuf,

        #[arg(long, default_value_t = 10)]
        keep: usize,
    },
}

#[derive(Serialize)]
struct LogQueryOut {
    run_id: String,
    log_path: String,
    total_lines: usize,
    matched_lines: usize,
    emitted_tokens_est: usize,
    truncated: bool,
    output: String,
}

#[derive(Serialize)]
struct LogEntryInfo {
    run_id: String,
    bytes: u64,
    path: String,
}

#[derive(Serialize)]
struct CleanReport {
    deleted: usize,
    kept: usize,
}

fn main() {
    match run() {
        Ok(code) => std::process::exit(code),
        Err(err) => {
            eprintln!("error: {:#}", err);
            std::process::exit(1);
        }
    }
}

fn parse_env_vars(env_vars: Vec<String>) -> Result<Vec<(String, String)>> {
    let mut env = Vec::with_capacity(env_vars.len());
    for kv in env_vars {
        let Some((k, v)) = kv.split_once('=') else {
            bail!("Invalid --env '{}': expected KEY=VALUE", kv);
        };
        env.push((k.to_string(), v.to_string()));
    }
    Ok(env)
}

fn run() -> Result<i32> {
    let cli = Cli::parse();
    let json = cli.json;

    match cli.command {
        Commands::Run {
            budget_tokens,
            timeout,
            timeout_ms,
            cwd,
            env_vars,
            stdin,
            stdin_file,
            raw,
            log_dir,
            cmd,
        } => {
            let env = parse_env_vars(env_vars)?;
            let stdin_data = if let Some(s) = stdin {
                Some(s.into_bytes())
            } else if let Some(p) = stdin_file {
                Some(
                    fs::read(&p)
                        .with_context(|| format!("Failed to read --stdin-file '{}'", p.display()))?,
                )
            } else {
                None
            };
            let dur = match timeout_ms {
                Some(ms) => Duration::from_millis(ms),
                None => Duration::from_secs(timeout),
            };
            let opts = RunOptions {
                command: cmd,
                budget_tokens,
                timeout: dur,
                cwd,
                env,
                stdin_data,
                raw_mode: raw,
                log_dir,
            };
            let report = execute_command(&opts)?;
            let stdout = io::stdout();
            let mut out = BufWriter::new(stdout.lock());
            if json {
                serde_json::to_writer(&mut out, &report)?;
                writeln!(out)?;
            } else {
                writeln!(
                    out,
                    "run_id={} exit={} timed_out={} duration={}ms tokens={}/{} truncated={}",
                    report.run_id,
                    report.exit_code,
                    report.timed_out,
                    report.duration_ms,
                    report.emitted_tokens_est,
                    report.raw_tokens_est,
                    report.truncated
                )?;
                if !report.top_diagnostics.is_empty() {
                    writeln!(out, "--- diagnostics ---")?;
                    for d in &report.top_diagnostics {
                        writeln!(out, "{}", d)?;
                    }
                }
                if !report.output.is_empty() {
                    writeln!(out, "--- output ---")?;
                    writeln!(out, "{}", report.output)?;
                }
            }
            out.flush()?;
            Ok(report.exit_code)
        }
        Commands::Batch {
            parallel,
            fail_fast,
            budget_tokens,
            timeout,
            cwd,
            env_vars,
            log_dir,
            cmds,
        } => {
            let env = parse_env_vars(env_vars)?;
            let base_opts = RunOptions {
                command: Vec::new(),
                budget_tokens,
                timeout: Duration::from_secs(timeout),
                cwd,
                env,
                stdin_data: None,
                raw_mode: false,
                log_dir,
            };
            let report = execute_batch(&cmds, parallel, fail_fast, &base_opts)?;
            let stdout = io::stdout();
            let mut out = BufWriter::new(stdout.lock());
            if json {
                serde_json::to_writer(&mut out, &report)?;
                writeln!(out)?;
            } else {
                writeln!(
                    out,
                    "batch total={} failed={} duration={}ms",
                    report.total_runs, report.failed_runs, report.total_duration_ms
                )?;
                for r in &report.runs {
                    writeln!(
                        out,
                        "  [exit={}] {:?} ({}ms, {} tokens)",
                        r.exit_code, r.command, r.duration_ms, r.emitted_tokens_est
                    )?;
                }
            }
            out.flush()?;
            Ok(if report.all_succeeded { 0 } else { 1 })
        }
        Commands::Log {
            run_id,
            log_dir,
            lines,
            grep,
            context,
            tail,
            head,
            budget_tokens,
        } => {
            let log_path = log_dir.join(format!("{}.log", run_id));
            let content = fs::read_to_string(&log_path)
                .with_context(|| format!("Failed to read log '{}'", log_path.display()))?;
            let all_lines: Vec<&str> = content.lines().collect();
            let total_lines = all_lines.len();

            let filtered: Vec<String> = if let Some(range_spec) = lines {
                let Some((s_str, e_str)) = range_spec.split_once(':') else {
                    bail!("Invalid --lines '{}': expected START:END (1-indexed)", range_spec);
                };
                let start: usize = s_str.parse().context("Invalid start line")?;
                let end: usize = e_str.parse().context("Invalid end line")?;
                if start == 0 || end < start {
                    bail!("Invalid --lines {}:{}: lines are 1-indexed and END >= START", start, end);
                }
                let s_idx = (start - 1).min(total_lines);
                let e_idx = end.min(total_lines);
                all_lines[s_idx..e_idx]
                    .iter()
                    .enumerate()
                    .map(|(off, l)| format!("L{}: {}", s_idx + off + 1, l))
                    .collect()
            } else if let Some(pat) = grep {
                let re = Regex::new(&pat).context("Invalid --grep regex")?;
                let mut keep = vec![false; all_lines.len()];
                for (i, line) in all_lines.iter().enumerate() {
                    if re.is_match(line) {
                        let start = i.saturating_sub(context);
                        let end = (i + context + 1).min(all_lines.len());
                        for k in &mut keep[start..end] {
                            *k = true;
                        }
                    }
                }
                all_lines
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| keep[*i])
                    .map(|(i, l)| format!("L{}: {}", i + 1, l))
                    .collect()
            } else if let Some(n) = tail {
                let start = all_lines.len().saturating_sub(n);
                all_lines[start..].iter().map(|s| s.to_string()).collect()
            } else if let Some(n) = head {
                all_lines.iter().take(n).map(|s| s.to_string()).collect()
            } else {
                all_lines.iter().map(|s| s.to_string()).collect()
            };

            let matched_lines = filtered.len();
            let joined = filtered.join("\n");
            let distilled = distill_cleaned(&joined, joined.len(), budget_tokens, false);

            if json {
                let out = LogQueryOut {
                    run_id,
                    log_path: log_path.display().to_string(),
                    total_lines,
                    matched_lines,
                    emitted_tokens_est: estimate_tokens(distilled.emitted_bytes),
                    truncated: distilled.truncated,
                    output: distilled.output,
                };
                println!("{}", serde_json::to_string(&out)?);
            } else {
                println!("{}", distilled.output);
            }
            Ok(0)
        }
        Commands::List { log_dir, limit } => {
            let mut entries = collect_logs(&log_dir);
            entries.truncate(limit);
            if json {
                println!("{}", serde_json::to_string(&entries)?);
            } else {
                for e in &entries {
                    println!("{} ({} bytes) {}", e.run_id, e.bytes, e.path);
                }
            }
            Ok(0)
        }
        Commands::Clean { log_dir, keep } => {
            let entries = collect_logs(&log_dir);
            let mut deleted = 0usize;
            for e in entries.iter().skip(keep) {
                if fs::remove_file(&e.path).is_ok() {
                    deleted += 1;
                }
            }
            let kept = entries.len().saturating_sub(deleted);
            if json {
                println!("{}", serde_json::to_string(&CleanReport { deleted, kept })?);
            } else {
                println!("deleted {} logs, kept {}", deleted, kept);
            }
            Ok(0)
        }
    }
}

fn collect_logs(log_dir: &PathBuf) -> Vec<LogEntryInfo> {
    let Ok(rd) = fs::read_dir(log_dir) else {
        return Vec::new();
    };
    let mut items: Vec<(std::time::SystemTime, LogEntryInfo)> = rd
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension()?.to_str()? != "log" {
                return None;
            }
            let meta = e.metadata().ok()?;
            let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            let run_id = path.file_stem()?.to_string_lossy().into_owned();
            Some((
                mtime,
                LogEntryInfo {
                    run_id,
                    bytes: meta.len(),
                    path: path.display().to_string(),
                },
            ))
        })
        .collect();
    items.sort_unstable_by_key(|item| std::cmp::Reverse(item.0));
    items.into_iter().map(|(_, info)| info).collect()
}
