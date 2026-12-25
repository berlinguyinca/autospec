//! What an acquirer does with the heartbeat its predecessor left behind.
//!
//! Linux-only: the fixture forges that heartbeat, which means reproducing the host and
//! boot identity it is keyed by from /proc.
use super::*;

/// The nonce `autospec` derives for a startup heartbeat of issue 42.
fn heartbeat_nonce(claim_id: &str) -> String {
    let mut identity = b"autospec-startup-heartbeat-nonce-v1".to_vec();
    for field in ["testorg/testrepo", "42", claim_id] {
        identity.extend_from_slice(&(field.len() as u64).to_be_bytes());
        identity.extend_from_slice(field.as_bytes());
    }
    autospec_core::autonomous::waterfall::sha256_hex(&identity)
}

/// `worker-b` acquires issue 42 after a dead `worker-a`, whose claim ended in `state` and
/// whose heartbeat names `heartbeat_claim` and carries `nonce`.
fn acquire_after(
    state: &str,
    heartbeat_claim: &str,
    nonce: &str,
) -> (std::path::PathBuf, std::process::Output) {
    let fixture = temp_dir(&format!(
        "autospec-claim-predecessor-{state}-{heartbeat_claim}"
    ));
    let bin = fixture.join("bin");
    let log = fixture.join("gh.log");
    let heartbeats = fixture.join("heartbeats");
    let heartbeat_repo = heartbeats.join("o7_testorg_r8_testrepo");
    let repo = claim_git_repo(&fixture);
    transition_claim_ref(
        &repo,
        &RunStateRecord::new(
            "testorg/testrepo",
            42,
            "worker-a",
            state,
            "feat/test",
            "",
            state,
            Vec::new(),
            "2026-07-14T00:00:00Z",
            "2026-07-14T00:00:00Z",
            10_800,
        )
        .with_claim_id("claim-predecessor"),
    );
    std::fs::create_dir_all(&heartbeat_repo).expect("heartbeat repository");
    std::fs::set_permissions(&heartbeats, std::fs::Permissions::from_mode(0o700))
        .expect("private heartbeat root");
    std::fs::set_permissions(&heartbeat_repo, std::fs::Permissions::from_mode(0o700))
        .expect("private heartbeat repository");
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").expect("host identity");
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").expect("boot identity");
    // A heartbeat whose claim identity may not match the record.
    let heartbeat = heartbeat_repo.join("42.json");
    std::fs::write(
        &heartbeat,
        format!(
            "{{\"issue\":\"42\",\"branch\":\"feat/test\",\"step\":\"claimed\",\"ts\":1,\"ttl_seconds\":10800,\"pid\":2147483647,\"nonce\":\"{nonce}\",\"host\":{:?},\"boot_id\":{:?},\"process_start\":\"1\",\"pr\":\"\",\"repo\":\"testorg/testrepo\",\"worker_id\":\"worker-a\",\"claim_id\":\"{heartbeat_claim}\"}}\n",
            host.trim(),
            boot.trim()
        ),
    )
    .expect("mismatched predecessor heartbeat");
    std::fs::set_permissions(&heartbeat, std::fs::Permissions::from_mode(0o600))
        .expect("private predecessor heartbeat");
    std::fs::create_dir_all(&bin).expect("fake bin directory");
    write_executable(
        &bin.join("gh"),
        "#!/bin/sh\nset -eu\nprintf '%s\\n' \"$@\" >> \"$AUTOSPEC_CLAIM_LOG\"\nif [ \"$1\" = issue ] && [ \"$2\" = view ]; then\n  jq -n --arg body \"$AUTOSPEC_CLAIM_ISSUE_BODY\" '{labels:[\"auto-implement\",\"safety:reviewed\"],title:\"Add Rust claim\",body:$body,author:\"agent\"}'\n  exit 0\nfi\nif [ \"$1\" = api ]; then printf '[]\\n'; exit 0; fi\nexit 0\n",
    );
    let body = "## Safety review\n\n<!-- autospec-safety:begin -->\n- **decision:** `SAFETY_PASS`\n<!-- autospec-safety:end -->\n\n## Goal\nAdd the Rust implementation.";

    let output = autospec()
        .args([
            "claim",
            "acquire",
            "--issue",
            "42",
            "--repo",
            "testorg/testrepo",
            "--worker-id",
            "worker-b",
            "--branch",
            "feat/next",
            "--session-id",
            "session-next",
        ])
        .env("PATH", path_with(&bin))
        .env("AUTOSPEC_CLAIM_LOG", &log)
        .env("AUTOSPEC_CLAIM_ISSUE_BODY", body)
        .env("AUTOSPEC_HEARTBEAT_DIR", &heartbeats)
        .env(
            "AUTOSPEC_CLAIM_GIT_REMOTE",
            fixture.join("claim-remote.git"),
        )
        .env("AUTOSPEC_CLAIM_GIT_STATE_DIR", fixture.join("claim-state"))
        .env("AUTOSPEC_GH_API_RETRIES", "1")
        .env("AUTOSPEC_CLAIM_RETRY_SLEEP_MS", "0")
        .output()
        .expect("autospec claim acquire starts");
    (heartbeat, output)
}

#[test]
fn claim_acquire_reports_the_predecessor_claim_id_when_retirement_fails() {
    // Reproduces the wedge seen in production: a released predecessor whose
    // on-disk heartbeat carries a different claim identity (a legacy record, or
    // one from an earlier generation) makes retirement fail on every subsequent
    // acquire. Recovery needs `claim release --claim-id <predecessor>`, so the
    // refusal must name that claim id instead of forcing the operator to scrape
    // it out of a GitHub comment.
    let (_, output) = acquire_after(
        "released",
        "claim-from-an-older-generation",
        &"cb".repeat(32),
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(2), "stdout: {stdout}");
    assert!(
        stdout.contains("\"reason\":\"predecessor_heartbeat_retirement_failed\""),
        "stdout: {stdout}"
    );
    assert!(
        stdout.contains("\"claim_id\":\"claim-predecessor\""),
        "the refusal must name the predecessor claim id needed to release it: {stdout}"
    );
}

/// Issue #3455: recovery marks the claim it takes away `available` and leaves the
/// heartbeat. The next acquirer retires it, as it does for a released claim.
#[test]
fn available_predecessor_heartbeat_is_retired_before_the_successor_publishes() {
    let nonce = heartbeat_nonce("claim-predecessor");
    for state in ["released", "available"] {
        let (heartbeat, output) = acquire_after(state, "claim-predecessor", &nonce);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(!stdout.contains("heartbeat"), "{state}: {stdout}");
        let left = std::fs::read_to_string(&heartbeat).unwrap_or_default();
        assert!(!left.contains("claim-predecessor"), "{state}: {left}");
    }
}
