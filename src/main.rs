use agent_sh::distill::{distill_log, estimate_tokens};
use agent_sh::runner::{execute_command, RunOptions};
use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use regex::Regex;
use serde::Serialize;
use std::fs;
use std::path::PathBuf;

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

        /// Working directory for the command
        #[arg(long)]
        cwd: Option<PathBuf>,

        /// Extra environment variables (KEY=VALUE)
        #[arg(long = "env")]
        env_vars: Vec<String>,

        /// Directory for persisted full logs
        #[arg(long, default_value = "/tmp/agent-sh-runs")]
        log_dir: PathBuf,

        /// Command and arguments to execute
        #[arg(last = true, required = true)]
        cmd: Vec<String>,
    },
    /// Inspect a persisted log from a previous run
    Log {
        run_id: String,

        #[arg(long, default_value = "/tmp/agent-sh-runs")]
        log_dir: PathBuf,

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
}

#[derive(Serialize)]
struct LogQueryOut {
    run_id: String,
    log_path: String,
    matched_lines: usize,
    emitted_tokens_est: usize,
    truncated: bool,
    output: String,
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

fn run() -> Result<i32> {
    let cli = Cli::parse();
    let json = cli.json;

    match cli.command {
        Commands::Run {
            budget_tokens,
            timeout,
            cwd,
            env_vars,
            log_dir,
            cmd,
        } => {
            let mut env = Vec::new();
            for kv in env_vars {
                let Some((k, v)) = kv.split_once('=') else {
                    bail!("Invalid --env '{}': expected KEY=VALUE", kv);
                };
                env.push((k.to_string(), v.to_string()));
            }
            let opts = RunOptions {
                command: cmd,
                budget_tokens,
                timeout_secs: timeout,
                cwd,
                env,
                log_dir,
            };
            let report = execute_command(&opts)?;
            if json {
                println!("{}", serde_json::to_string(&report)?);
            } else {
                println!(
                    "run_id={} exit={} timed_out={} duration={}ms tokens={}/{} truncated={}",
                    report.run_id,
                    report.exit_code,
                    report.timed_out,
                    report.duration_ms,
                    report.emitted_tokens_est,
                    report.raw_tokens_est,
                    report.truncated
                );
                if !report.top_diagnostics.is_empty() {
                    println!("--- diagnostics ---");
                    for d in &report.top_diagnostics {
                        println!("{}", d);
                    }
                }
                if !report.output.is_empty() {
                    println!("--- output ---");
                    println!("{}", report.output);
                }
            }
            Ok(report.exit_code)
        }
        Commands::Log {
            run_id,
            log_dir,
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

            let filtered: Vec<String> = if let Some(pat) = grep {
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
            let distilled = distill_log(&joined, budget_tokens);

            if json {
                let out = LogQueryOut {
                    run_id,
                    log_path: log_path.display().to_string(),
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
    }
}
