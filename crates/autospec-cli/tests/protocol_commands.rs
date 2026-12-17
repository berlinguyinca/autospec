//! End-to-end coverage for `autospec protocol check` (issue #4795).
//!
//! The golden protocol fixtures (`tests/fixtures/protocol/`) are the shared
//! vocabulary between the Rust validator and the TypeScript side; this suite
//! proves the CLI command reaches that same validator through the real binary:
//! valid fixtures pass with the conformance line, invalid fixtures fail closed
//! with the violated pointers, and unreadable input is a diagnostic, not a
//! silent pass.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "support/temp_directory.rs"]
mod temp_directory;

fn autospec() -> Command {
    Command::new(env!("CARGO_BIN_EXE_autospec"))
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/protocol")
        .join(name)
}

#[test]
fn a_valid_fixture_conforms_and_exits_zero() {
    let output = autospec()
        .args(["protocol", "check"])
        .arg(fixture("valid.json"))
        .output()
        .expect("autospec runs");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "valid fixture must exit 0: {stdout}"
    );
    assert!(
        stdout.contains("conform to the v1 protocol"),
        "the conformance summary is the pass signal: {stdout}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("violation"),
        "a valid fixture reports no violations: {stderr}"
    );
}

#[test]
fn an_invalid_fixture_fails_closed_with_exit_two_and_violations() {
    let output = autospec()
        .args(["protocol", "check"])
        .arg(fixture("invalid.json"))
        .output()
        .expect("autospec runs");

    assert_eq!(
        output.status.code(),
        Some(2),
        "a violating fixture exits with the violation code"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Schema violations"),
        "the violated records are reported: {stderr}"
    );
    assert!(
        stderr.contains("required") || stderr.contains("additionalProperties"),
        "the violated keyword is named: {stderr}"
    );
}

#[test]
fn an_unreadable_file_is_a_diagnostic_not_a_silent_pass() {
    let output = autospec()
        .args(["protocol", "check"])
        .arg("/nonexistent/envelope.json")
        .output()
        .expect("autospec runs");

    assert_eq!(
        output.status.code(),
        Some(2),
        "a missing file exits with the failure code"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("cannot read"),
        "the failure names the file: {stderr}"
    );
}

#[test]
fn a_single_envelope_file_is_checked_directly() {
    // A one-record envelope file is the primary shape: the `schema` field
    // names the entity, and the record is checked against its compiled schema.
    let dir = std::env::temp_dir().join(format!(
        "autospec-protocol-single-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let envelope = serde_json::json!({
        "schema": "autospec.protocol.execution.v1",
        "protocol_version": 1,
        "idempotency_key": "idem-single-1",
        "mission_id": "m-single-1",
        "sequence": 1,
        "required_extensions": [],
        "execution_id": "e-1",
        "attempt_id": "a-1",
        "task_id": "t-1",
        "worker_id": "w-1",
        "executor": "pi-local",
        "model_policy": {
            "model": "fixture-model",
            "provider": "fixture-provider"
        },
        "start_evidence": {
            "agent_rc": 0,
            "session_recorded": true,
            "assistant_turns": 3
        },
        "status": "OK"
    });
    let path = dir.join("envelope.json");
    std::fs::write(&path, envelope.to_string()).expect("write envelope");

    let output = autospec()
        .args(["protocol", "check"])
        .arg(&path)
        .output()
        .expect("autospec runs");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "a conforming single envelope exits 0: {stdout}"
    );

    // Corrupt the record: drop a required field and expect exit 2.
    let mut broken = envelope.clone();
    broken
        .as_object_mut()
        .expect("object")
        .remove("execution_id");
    std::fs::write(&path, broken.to_string()).expect("write broken");
    let output = autospec()
        .args(["protocol", "check"])
        .arg(&path)
        .output()
        .expect("autospec runs");
    assert_eq!(
        output.status.code(),
        Some(2),
        "a record missing a required field exits 2"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("execution_id"),
        "the missing required field is named: {stderr}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_command_is_listed_in_the_top_level_help() {
    let output = autospec().arg("--help").output().expect("autospec runs");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("protocol"),
        "the protocol command is discoverable: {stdout}"
    );
}

#[test]
fn an_installed_binary_finds_schemas_from_an_unrelated_directory() {
    let outside = temp_directory::unique("autospec-protocol-cwd");
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let built_exe = Path::new(env!("CARGO_BIN_EXE_autospec"));
    let installation = built_exe
        .parent()
        .expect("built executable directory")
        .join(outside.file_name().expect("unique fixture name"));
    let schemas = installation.join("schemas");
    let bin = installation.join("bin");
    fs::create_dir_all(&schemas).expect("create installed schemas directory");
    fs::create_dir_all(&bin).expect("create installed bin directory");
    let exe = bin.join(format!("autospec{}", std::env::consts::EXE_SUFFIX));
    if fs::hard_link(built_exe, &exe).is_err() {
        fs::copy(built_exe, &exe).expect("copy installed executable");
    }
    for entry in fs::read_dir(checkout.join("schemas")).expect("read checked-in schemas") {
        let entry = entry.expect("read schema entry");
        if entry.file_type().expect("schema file type").is_file() {
            fs::copy(entry.path(), schemas.join(entry.file_name())).expect("copy schema");
        }
    }
    let run = |override_dir: Option<&Path>| {
        let mut command = Command::new(&exe);
        command
            .args(["protocol", "check"])
            .arg(fixture("valid.json"))
            .current_dir(&outside)
            .env_remove("AUTOSPEC_PROTOCOL_SCHEMAS");
        if let Some(dir) = override_dir {
            command.env("AUTOSPEC_PROTOCOL_SCHEMAS", dir);
        }
        command.output().expect("run installed autospec")
    };
    let autodetected = run(None);
    let overridden = run(Some(&installation));
    let invalid_override = run(Some(&outside));
    fs::remove_dir_all(installation).expect("remove installation fixture");
    fs::remove_dir_all(outside).expect("remove working directory fixture");

    for result in [autodetected, overridden] {
        assert!(
            result.status.success(),
            "protocol check failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    assert_eq!(invalid_override.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&invalid_override.stderr);
    assert!(
        stderr.contains("AUTOSPEC_PROTOCOL_SCHEMAS does not hold protocol schemas"),
        "an invalid override must fail rather than falling back: {stderr}"
    );
}
