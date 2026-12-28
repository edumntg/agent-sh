use crate::distill::{clean_output, distill_cleaned, estimate_tokens};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static RUN_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub command: Vec<String>,
    pub budget_tokens: usize,
    pub timeout: Duration,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub stdin_data: Option<Vec<u8>>,
    pub raw_mode: bool,
    pub log_dir: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunReport {
    pub run_id: String,
    pub command: Vec<String>,
    pub exit_code: i32,
    pub timed_out: bool,
    pub duration_ms: u128,
    pub raw_bytes: usize,
    pub raw_tokens_est: usize,
    pub emitted_bytes: usize,
    pub emitted_tokens_est: usize,
    pub truncated: bool,
    pub log_path: String,
    pub top_diagnostics: Vec<String>,
    pub output: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchReport {
    pub all_succeeded: bool,
    pub total_runs: usize,
    pub failed_runs: usize,
    pub total_duration_ms: u128,
    pub runs: Vec<RunReport>,
}

pub fn execute_command(opts: &RunOptions) -> Result<RunReport> {
    if opts.command.is_empty() {
        bail!("No command provided");
    }

    fs::create_dir_all(&opts.log_dir)
        .with_context(|| format!("Failed to create log dir '{}'", opts.log_dir.display()))?;

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
    let run_id = format!("run-{}-{}-{}", ts, std::process::id(), seq);
    let log_path = opts.log_dir.join(format!("{}.log", run_id));

    let mut cmd = Command::new(&opts.command[0]);
    cmd.args(&opts.command[1..])
        .stdin(if opts.stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(cwd) = &opts.cwd {
        cmd.current_dir(cwd);
    }
    for (k, v) in &opts.env {
        cmd.env(k, v);
    }

    // Place child in its own process group so timeout kills all descendants cleanly
    unsafe {
        cmd.pre_exec(|| {
            if libc::setpgid(0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    let start = Instant::now();
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to spawn '{}'", opts.command[0]))?;
    let pgid = child.id() as libc::pid_t;

    if let Some(ref input_bytes) = opts.stdin_data {
        if let Some(mut stdin_pipe) = child.stdin.take() {
            let data = input_bytes.clone();
            thread::spawn(move || {
                let _ = stdin_pipe.write_all(&data);
                let _ = stdin_pipe.flush();
            });
        }
    }

    let mut stdout_pipe = child.stdout.take().unwrap();
    let mut stderr_pipe = child.stderr.take().unwrap();

    let stdout_handle = thread::spawn(move || {
        let mut buf = Vec::with_capacity(4096);
        let _ = stdout_pipe.read_to_end(&mut buf);
        buf
    });

    let stderr_handle = thread::spawn(move || {
        let mut buf = Vec::with_capacity(1024);
        let _ = stderr_pipe.read_to_end(&mut buf);
        buf
    });

    // Dedicated event-driven waiter: zero polling sleep! Wakes immediately upon child exit.
    let (tx, rx) = mpsc::channel();
    let wait_handle = thread::spawn(move || {
        let res = child.wait();
        let _ = tx.send(res);
    });

    let mut timed_out = false;
    let exit_code = match rx.recv_timeout(opts.timeout) {
        Ok(Ok(status)) => status.code().unwrap_or(1),
        Ok(Err(e)) => return Err(e).context("Failed waiting for child process"),
        Err(RecvTimeoutError::Timeout) => {
            timed_out = true;
            unsafe {
                libc::kill(-pgid, libc::SIGTERM);
            }
            if rx.recv_timeout(Duration::from_millis(100)).is_err() {
                unsafe {
                    libc::kill(-pgid, libc::SIGKILL);
                }
                let _ = rx.recv_timeout(Duration::from_millis(200));
            }
            124
        }
        Err(RecvTimeoutError::Disconnected) => 1,
    };
    let _ = wait_handle.join();

    let duration_ms = start.elapsed().as_millis();
    let stdout_bytes = stdout_handle.join().unwrap_or_default();
    let stderr_bytes = stderr_handle.join().unwrap_or_default();

    let stdout_str = String::from_utf8_lossy(&stdout_bytes);
    let stderr_str = String::from_utf8_lossy(&stderr_bytes);

    let combined = match (stdout_str.is_empty(), stderr_str.is_empty()) {
        (false, false) => {
            let a = stdout_str.trim_end();
            let b = stderr_str.trim_end();
            let mut s = String::with_capacity(a.len() + b.len() + 1);
            s.push_str(a);
            s.push('\n');
            s.push_str(b);
            s
        }
        (false, true) => stdout_str.into_owned(),
        (true, false) => stderr_str.into_owned(),
        (true, true) => String::new(),
    };

    let raw_bytes = combined.len();
    let cleaned_full = clean_output(&combined);
    fs::write(&log_path, &cleaned_full)
        .with_context(|| format!("Failed to persist log to '{}'", log_path.display()))?;

    let distilled = distill_cleaned(&cleaned_full, raw_bytes, opts.budget_tokens, opts.raw_mode);

    Ok(RunReport {
        run_id,
        command: opts.command.clone(),
        exit_code,
        timed_out,
        duration_ms,
        raw_bytes: distilled.raw_bytes,
        raw_tokens_est: estimate_tokens(distilled.raw_bytes),
        emitted_bytes: distilled.emitted_bytes,
        emitted_tokens_est: estimate_tokens(distilled.emitted_bytes),
        truncated: distilled.truncated,
        log_path: log_path.display().to_string(),
        top_diagnostics: distilled.top_diagnostics,
        output: distilled.output,
    })
}

pub fn execute_batch(
    commands: &[String],
    parallel: bool,
    fail_fast: bool,
    base_opts: &RunOptions,
) -> Result<BatchReport> {
    if commands.is_empty() {
        bail!("No commands provided to batch");
    }
    let start = Instant::now();
    let mut runs = Vec::with_capacity(commands.len());

    if parallel {
        let handles: Vec<_> = commands
            .iter()
            .map(|cmd_str| {
                let mut o = base_opts.clone();
                o.command = vec!["bash".to_string(), "-c".to_string(), cmd_str.clone()];
                thread::spawn(move || execute_command(&o))
            })
            .collect();

        for h in handles {
            let r = h
                .join()
                .map_err(|_| anyhow::anyhow!("Batch worker thread panicked"))??;
            runs.push(r);
        }
    } else {
        for cmd_str in commands {
            let mut o = base_opts.clone();
            o.command = vec!["bash".to_string(), "-c".to_string(), cmd_str.clone()];
            let r = execute_command(&o)?;
            let failed = r.exit_code != 0;
            runs.push(r);
            if failed && fail_fast {
                break;
            }
        }
    }

    let failed_runs = runs.iter().filter(|r| r.exit_code != 0).count();
    Ok(BatchReport {
        all_succeeded: failed_runs == 0,
        total_runs: runs.len(),
        failed_runs,
        total_duration_ms: start.elapsed().as_millis(),
        runs,
    })
}
