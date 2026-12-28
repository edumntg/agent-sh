use assert_cmd::Command;
use serde_json::Value;
use std::fs;

#[test]
fn long_diagnostics_share_the_output_budget_and_keep_the_full_log() {
    let dir = tempfile::tempdir().unwrap();
    for tokens in [0, 1, 100] {
        let out = Command::cargo_bin("agent-sh")
            .unwrap()
            .args([
                "run",
                "--json",
                "--budget-tokens",
                &tokens.to_string(),
                "--log-dir",
            ])
            .arg(dir.path())
            .args(["--", "sh", "-c", "printf 'error: '; printf '%010000d' 1"])
            .assert()
            .success();
        let v: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
        let bytes = v["output"].as_str().unwrap().len()
            + v["top_diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().len())
                .sum::<usize>();
        assert!(bytes <= tokens * 4, "{bytes}");
        assert!(v["emitted_tokens_est"].as_u64().unwrap() <= tokens as u64);
        assert_eq!(v["truncated"], true);
        assert!(fs::metadata(v["log_path"].as_str().unwrap()).unwrap().len() > 10000);
        if tokens == 100 {
            assert!(bytes > 0);
        }
    }
}

#[test]
fn noisy_stream_preserves_a_middle_failure_and_both_tails() {
    let dir = tempfile::tempdir().unwrap();
    let script="yes 'ordinary status line' | head -n 60000; echo 'error: lost invoice'; yes 'other line' | head -n 120000; echo end-out; echo end-err >&2";
    let out = Command::cargo_bin("agent-sh")
        .unwrap()
        .args(["run", "--json", "--budget-tokens", "300", "--log-dir"])
        .arg(dir.path())
        .args(["--", "sh", "-c", script])
        .assert()
        .success();
    let v: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    let log = fs::read_to_string(v["log_path"].as_str().unwrap()).unwrap();
    for key in ["error: lost invoice", "end-out", "end-err"] {
        assert!(v["output"].as_str().unwrap().contains(key), "{v}");
        assert!(log.contains(key));
    }
    assert!(log.len() > 2000000);
}

#[test]
fn json_escaping_and_command_echo_fit_the_wire_budget() {
    let dir = tempfile::tempdir().unwrap();
    let script = format!("printf '%s' '{}'", "error: ☀ \" \t".repeat(500));
    let out = Command::cargo_bin("agent-sh")
        .unwrap()
        .args(["run", "--json", "--budget-tokens", "150", "--log-dir"])
        .arg(dir.path())
        .args(["--", "sh", "-c", &script])
        .assert()
        .success();
    assert!(out.get_output().stdout.len() <= 600);
    let v: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert!(v["output"].as_str().unwrap().contains("error:"));
    assert_eq!(v["truncated"], true);
}
