use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

fn agent_sh_cmd() -> Command {
    Command::cargo_bin("agent-sh").unwrap()
}

#[test]
fn strips_ansi_dedups_and_enforces_token_budget() {
    let log_dir = TempDir::new().unwrap();
    let script = r#"
for i in $(seq 1 200); do
  printf '\033[33mwarning: unused variable foo\033[0m\n'
done
printf '\033[31merror[E0425]: cannot find value `bar` in this scope\033[0m\n'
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
    let diags = v["top_diagnostics"].as_array().unwrap();
    assert!(diags
        .iter()
        .any(|d| d.as_str().unwrap().contains("error[E0425]")));
    assert!(!v["output"].as_str().unwrap().contains("\x1b["));

    // Query persisted log via run_id
    let run_id = v["run_id"].as_str().unwrap();
    let log_out = agent_sh_cmd()
        .args([
            "log",
            run_id,
            "--log-dir",
            log_dir.path().to_str().unwrap(),
            "--grep",
            "E0425",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let lv: serde_json::Value = serde_json::from_slice(&log_out).unwrap();
    assert!(lv["output"].as_str().unwrap().contains("error[E0425]"));
    assert!(fs::metadata(v["log_path"].as_str().unwrap()).is_ok());
}

#[test]
fn enforces_hard_timeout_and_kills_process_group() {
    let log_dir = TempDir::new().unwrap();
    let out = agent_sh_cmd()
        .args([
            "run",
            "--timeout",
            "1",
            "--log-dir",
            log_dir.path().to_str().unwrap(),
            "--json",
            "--",
            "bash",
            "-c",
            "echo starting; sleep 30",
        ])
        .assert()
        .code(124)
        .get_output()
        .stdout
        .clone();

    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["timed_out"], true);
    assert_eq!(v["exit_code"], 124);
    assert!(v["duration_ms"].as_u64().unwrap() < 4000);
}
