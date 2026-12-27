use crate::distill::{clean_output, distill_log, estimate_tokens};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub command: Vec<String>,
    pub budget_tokens: usize,
    pub timeout_secs: u64,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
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
    let run_id = format!("run-{}-{}", ts, std::process::id());
    let log_path = opts.log_dir.join(format!("{}.log", run_id));

    let mut cmd = Command::new(&opts.command[0]);
    cmd.args(&opts.command[1..])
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

    let mut stdout_pipe = child.stdout.take().unwrap();
    let mut stderr_pipe = child.stderr.take().unwrap();

    let stdout_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    let stderr_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    let timeout = Duration::from_secs(opts.timeout_secs);
    let mut timed_out = false;
    let exit_code: i32;

    loop {
        if let Some(status) = child.try_wait()? {
            exit_code = status.code().unwrap_or(1);
            break;
        }
        if start.elapsed() >= timeout {
            timed_out = true;
            // Kill the entire process group
            unsafe {
                libc::kill(-pgid, libc::SIGTERM);
            }
            thread::sleep(Duration::from_millis(150));
            unsafe {
                libc::kill(-pgid, libc::SIGKILL);
            }
            let _ = child.wait();
            exit_code = 124;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }

    let duration_ms = start.elapsed().as_millis();
    let stdout_str = stdout_handle.join().unwrap_or_default();
    let stderr_str = stderr_handle.join().unwrap_or_default();

    let combined = match (stdout_str.is_empty(), stderr_str.is_empty()) {
        (false, false) => format!("{}\n{}", stdout_str.trim_end(), stderr_str.trim_end()),
        (false, true) => stdout_str,
        (true, false) => stderr_str,
        (true, true) => String::new(),
    };

    let cleaned_full = clean_output(&combined);
    fs::write(&log_path, &cleaned_full)
        .with_context(|| format!("Failed to persist log to '{}'", log_path.display()))?;

    let distilled = distill_log(&combined, opts.budget_tokens);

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
