use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

fn agent_sh_cmd() -> Command {
    Command::cargo_bin("agent-sh").unwrap()
}

#[test]
fn strips_ansi_progress_bars_dedups_and_enforces_token_budget() {
    let log_dir = TempDir::new().unwrap();
    let script = r#"
printf 'Downloading [==>    ] 20%%\rDownloading [====>  ] 60%%\rDownloading [======>] 100%%\n'
for i in $(seq 1 200); do
  printf '\033[33mwarning: unused variable foo\033[0m\n'
done
printf '\033[31merror[E0425]: cannot find value `bar` in this scope\033[0m\n'
printf ' --> src/lib.rs:14:9\n'
printf '  |\n'
printf '14|     let x = bar;\n'
printf '  |             ^^^ not found in this scope\n'
exit 1
"#;

    let out = agent_sh_cmd()
        .args([
            "run",
            "--budget-tokens",
            "150",
            "--log-dir",
            log_dir.path().to_str().unwrap(),
            "--json",
            "--",
            "bash",
            "-c",
            script,
        ])
        .assert()
        .code(1)
        .get_output()
        .stdout
        .clone();

    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["exit_code"], 1);
    assert_eq!(v["timed_out"], false);
    assert!(v["emitted_tokens_est"].as_u64().unwrap() <= 160);
    assert!(v["raw_tokens_est"].as_u64().unwrap() > 1000);
    let output_text = v["output"].as_str().unwrap();
    assert!(!output_text.contains("\x1b["));
    assert!(!output_text.contains("20%"));
    assert!(output_text.contains("100%"));
    // Multi-line compiler error block must be intact!
    assert!(output_text.contains("error[E0425]"));
    assert!(output_text.contains("^^^ not found in this scope"));

    let run_id = v["run_id"].as_str().unwrap();

    // 1. Query persisted log by regex --grep
    let log_out = agent_sh_cmd()
        .args([
            "log",
            run_id,
            "--log-dir",
            log_dir.path().to_str().unwrap(),
            "--grep",
            "E0425",
            "--context",
            "3",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let lv: serde_json::Value = serde_json::from_slice(&log_out).unwrap();
    assert!(lv["output"].as_str().unwrap().contains("error[E0425]"));

    // 2. Query persisted log by specific line range (--lines 1:3)
    let lines_out = agent_sh_cmd()
        .args([
            "log",
            run_id,
            "--log-dir",
            log_dir.path().to_str().unwrap(),
            "--lines",
            "1:3",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let lrv: serde_json::Value = serde_json::from_slice(&lines_out).unwrap();
    assert_eq!(lrv["matched_lines"], 3);
    assert!(lrv["output"].as_str().unwrap().contains("L1: Downloading [======>] 100%"));

    // 3. Query persisted log by --head and --tail
    let head_out = agent_sh_cmd()
        .args([
            "log",
            run_id,
            "--log-dir",
            log_dir.path().to_str().unwrap(),
            "--head",
            "2",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let hv: serde_json::Value = serde_json::from_slice(&head_out).unwrap();
    assert_eq!(hv["matched_lines"], 2);

    assert!(fs::metadata(v["log_path"].as_str().unwrap()).is_ok());
}

#[test]
fn supports_cwd_env_stdin_and_raw_mode() {
    let work_dir = TempDir::new().unwrap();
    let log_dir = TempDir::new().unwrap();
    fs::write(work_dir.path().join("hello.txt"), "world").unwrap();

    let out = agent_sh_cmd()
        .args([
            "run",
            "--cwd",
            work_dir.path().to_str().unwrap(),
            "--env",
            "AGENT_TOKEN=xyz987",
            "--stdin",
            "piped_payload",
            "--raw",
            "--log-dir",
            log_dir.path().to_str().unwrap(),
            "--json",
            "--",
            "bash",
            "-c",
            "read inp; echo \"file=$(cat hello.txt) env=$AGENT_TOKEN in=$inp\"",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["exit_code"], 0);
    assert_eq!(v["truncated"], false);
    assert_eq!(
        v["output"].as_str().unwrap(),
        "file=world env=xyz987 in=piped_payload"
    );
}

#[test]
fn enforces_subsecond_timeout_ms_and_kills_process_group() {
    let log_dir = TempDir::new().unwrap();
    let marker = log_dir.path().join("orphan_check.txt");
    let script = format!(
        "(sleep 2 && echo leaked > '{}') & echo spawned; sleep 30",
        marker.display()
    );

    let out = agent_sh_cmd()
        .args([
            "run",
            "--timeout-ms",
            "250",
            "--log-dir",
            log_dir.path().to_str().unwrap(),
            "--json",
            "--",
            "bash",
            "-c",
            &script,
        ])
        .assert()
        .code(124)
        .get_output()
        .stdout
        .clone();

    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["timed_out"], true);
    assert_eq!(v["exit_code"], 124);
    assert!(v["duration_ms"].as_u64().unwrap() < 1500);
    assert!(!marker.exists());
}

#[test]
fn batch_parallel_fail_fast_list_and_clean() {
    let log_dir = TempDir::new().unwrap();

    // 1. Parallel batch of 3 commands sleeping 150ms each finishes in <350ms total
    let out = agent_sh_cmd()
        .args([
            "batch",
            "--parallel",
            "--log-dir",
            log_dir.path().to_str().unwrap(),
            "--json",
            "--",
            "sleep 0.15 && echo one",
            "sleep 0.15 && echo two",
            "sleep 0.15 && echo three",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["all_succeeded"], true);
    assert_eq!(v["total_runs"], 3);
    assert!(v["total_duration_ms"].as_u64().unwrap() < 400);

    // 2. Sequential fail-fast stops after failing command
    let ff_out = agent_sh_cmd()
        .args([
            "batch",
            "--fail-fast",
            "--log-dir",
            log_dir.path().to_str().unwrap(),
            "--json",
            "--",
            "echo ok1",
            "echo bad && exit 2",
            "echo should_not_run",
        ])
        .assert()
        .code(1)
        .get_output()
        .stdout
        .clone();
    let ffv: serde_json::Value = serde_json::from_slice(&ff_out).unwrap();
    assert_eq!(ffv["all_succeeded"], false);
    assert_eq!(ffv["total_runs"], 2);

    // 3. List and clean persisted logs
    let list_out = agent_sh_cmd()
        .args([
            "list",
            "--log-dir",
            log_dir.path().to_str().unwrap(),
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let listed: serde_json::Value = serde_json::from_slice(&list_out).unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 5);

    let clean_out = agent_sh_cmd()
        .args([
            "clean",
            "--log-dir",
            log_dir.path().to_str().unwrap(),
            "--keep",
            "2",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let cv: serde_json::Value = serde_json::from_slice(&clean_out).unwrap();
    assert_eq!(cv["deleted"], 3);
    assert_eq!(cv["kept"], 2);
}

#[test]
fn stdin_file_and_multiline_python_traceback_preservation() {
    let dir = TempDir::new().unwrap();
    let in_file = dir.path().join("input.txt");
    fs::write(&in_file, "line_alpha\nline_beta\n").unwrap();

    let out = agent_sh_cmd()
        .args([
            "run",
            "--stdin-file",
            in_file.to_str().unwrap(),
            "--log-dir",
            dir.path().to_str().unwrap(),
            "--json",
            "--",
            "wc",
            "-l",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["output"].as_str().unwrap().trim(), "2");

    // Python Traceback preservation under tight token budget
    let py_fail = r#"
for i in $(seq 1 150); do echo "INFO: processing step $i"; done
echo "Traceback (most recent call last):"
echo "  File \"app.py\", line 29, in run"
echo "    result = 1 / 0"
echo "ZeroDivisionError: division by zero"
exit 1
"#;
    let tb_out = agent_sh_cmd()
        .args([
            "run",
            "--budget-tokens",
            "120",
            "--log-dir",
            dir.path().to_str().unwrap(),
            "--json",
            "--",
            "bash",
            "-c",
            py_fail,
        ])
        .assert()
        .code(1)
        .get_output()
        .stdout
        .clone();
    let tv: serde_json::Value = serde_json::from_slice(&tb_out).unwrap();
    let text = tv["output"].as_str().unwrap();
    assert!(text.contains("Traceback (most recent call last):"));
    assert!(text.contains("ZeroDivisionError: division by zero"));
}

#[test]
fn log_tail_and_invalid_range_errors() {
    let dir = TempDir::new().unwrap();
    let out = agent_sh_cmd()
        .args([
            "run",
            "--log-dir",
            dir.path().to_str().unwrap(),
            "--json",
            "--",
            "bash",
            "-c",
            "printf 'a\nb\nc\nd\ne\n'",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    let run_id = v["run_id"].as_str().unwrap();

    let tail_out = agent_sh_cmd()
        .args([
            "log",
            run_id,
            "--log-dir",
            dir.path().to_str().unwrap(),
            "--tail",
            "2",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let tv: serde_json::Value = serde_json::from_slice(&tail_out).unwrap();
    assert_eq!(tv["output"], "d\ne");

    // Invalid line range 10:2 fails cleanly with code 1
    agent_sh_cmd()
        .args([
            "log",
            run_id,
            "--log-dir",
            dir.path().to_str().unwrap(),
            "--lines",
            "10:2",
        ])
        .assert()
        .code(1);
}
