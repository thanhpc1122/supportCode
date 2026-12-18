use assert_cmd::Command;
use serde_json::Value;
use smartpatch_core::healer::{MARKER_REPLACE, MARKER_SEARCH, TAG_PATCH};
use std::fs;
use tempfile::tempdir;

#[test]
fn test_cli_exit_code_1_fatal_emits_valid_json() {
    let mut cmd = Command::cargo_bin("smartpatch").unwrap();
    let assert = cmd
        .args(["detect", "--project", "/path/that/definitely/does/not/exist", "--json"])
        .assert()
        .code(1);
    let stdout = String::from_utf8(assert.get_output().stdout.clone()).unwrap();
    let v: Value = serde_json::from_str(stdout.trim()).expect("valid fatal JSON");
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["status"], "fatal_error");
}

#[test]
fn test_cli_bundle_secret_guard_exit_2_and_redact_exit_0() {
    let dir = tempdir().unwrap();
    let fake_gh = format!("ghp_{}", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8");
    fs::write(
        dir.path().join("app.ts"),
        format!("export const token = \"{}\";\n", fake_gh),
    )
    .unwrap();

    // Blocked with exit 2 by default
    let out_file = dir.path().join("bundle.txt");
    let assert_block = Command::cargo_bin("smartpatch")
        .unwrap()
        .args([
            "bundle",
            "--project",
            dir.path().to_str().unwrap(),
            "--output",
            out_file.to_str().unwrap(),
            "--json",
        ])
        .assert()
        .code(2);
    let v: Value =
        serde_json::from_str(std::str::from_utf8(&assert_block.get_output().stdout).unwrap().trim())
            .unwrap();
    assert_eq!(v["status"], "secrets_blocked");
    assert!(!v["secrets_found"].as_array().unwrap().is_empty());

    // Redacted succeeds with exit 0
    Command::cargo_bin("smartpatch")
        .unwrap()
        .args([
            "bundle",
            "--project",
            dir.path().to_str().unwrap(),
            "--output",
            out_file.to_str().unwrap(),
            "--redact-secrets",
            "--json",
        ])
        .assert()
        .code(0);
    let bundled = fs::read_to_string(&out_file).unwrap();
    assert!(bundled.contains("[REDACTED:GITHUB_TOKEN]"));
    assert!(!bundled.contains(&fake_gh));
}

#[test]
fn test_cli_apply_exit_0_and_exit_2_and_dry_run_no_writes() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("main.rs");
    fs::write(&src, "fn main() {\n    let x = 1;\n}\n").unwrap();

    let sep = concat!("==", "==");
    let good_patch = dir.path().join("good.txt");
    fs::write(
        &good_patch,
        format!(
            "{tp} main.rs@@\n{ms}\n    let x = 1;\n{sep}\n    let x = 2;\n{mr}\n",
            tp = TAG_PATCH,
            ms = MARKER_SEARCH,
            sep = sep,
            mr = MARKER_REPLACE
        ),
    )
    .unwrap();

    // Dry run must exit 0 and NOT write disk
    Command::cargo_bin("smartpatch")
        .unwrap()
        .args([
            "apply",
            "--project",
            dir.path().to_str().unwrap(),
            "--file",
            good_patch.to_str().unwrap(),
            "--dry-run",
            "--json",
        ])
        .assert()
        .code(0);
    assert!(fs::read_to_string(&src).unwrap().contains("let x = 1;"));

    // Real apply exits 0 and writes disk
    let ok_assert = Command::cargo_bin("smartpatch")
        .unwrap()
        .args([
            "apply",
            "--project",
            dir.path().to_str().unwrap(),
            "--file",
            good_patch.to_str().unwrap(),
            "--note",
            "update x",
            "--json",
        ])
        .assert()
        .code(0);
    let ok_json: Value =
        serde_json::from_str(std::str::from_utf8(&ok_assert.get_output().stdout).unwrap().trim())
            .unwrap();
    assert_eq!(ok_json["status"], "success");
    assert!(fs::read_to_string(&src).unwrap().contains("let x = 2;"));

    // Bad patch exits 2 with surgical JSON
    let bad_patch = dir.path().join("bad.txt");
    fs::write(
        &bad_patch,
        format!(
            "{tp} main.rs@@\n{ms}\n    let x = 999;\n{sep}\n    let x = 3;\n{mr}\n",
            tp = TAG_PATCH,
            ms = MARKER_SEARCH,
            sep = sep,
            mr = MARKER_REPLACE
        ),
    )
    .unwrap();

    let fail_assert = Command::cargo_bin("smartpatch")
        .unwrap()
        .args([
            "apply",
            "--project",
            dir.path().to_str().unwrap(),
            "--file",
            bad_patch.to_str().unwrap(),
            "--json",
        ])
        .assert()
        .code(2);
    let fail_json: Value =
        serde_json::from_str(std::str::from_utf8(&fail_assert.get_output().stdout).unwrap().trim())
            .unwrap();
    assert_eq!(fail_json["failed_hunks_count"], 1);
    assert_eq!(fail_json["failures"][0]["error_type"], "no_match");
}
