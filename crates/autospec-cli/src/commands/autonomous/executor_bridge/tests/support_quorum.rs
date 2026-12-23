// executor_bridge tests: the merge site driven against a stand-in forge.
//
// Shared by the review-quorum cases in base_merge.rs and the herdr pipeline cases.

use super::support_base::{git, git_stdout};
use super::support_invocation::{commit_implementation, implementation_proof_fixture};
use super::support_shim::write_executable;
use crate::commands::autonomous::executor_bridge as bridge;
use std::collections::BTreeMap;
use std::fs;

/// `api` is the shell the stand-in `gh` runs for every `gh api ...` call. The last element is
/// the arguments of the merge call when one was made, read before the fixture is removed, so
/// a test can see HOW the merge was asked for.
pub(super) fn quorum_case_with_forge(
    name: &str,
    live_head: Option<&str>,
    operator: Option<&str>,
    api: &str,
) -> (
    Result<String, bridge::BridgeRunFailure>,
    std::path::PathBuf,
    bridge::BridgePhase,
    Option<String>,
) {
    let (fixture, mut state, _snapshot, _) = implementation_proof_fixture(name);
    commit_implementation(&state);
    let head = git_stdout(&state.identity.worktree, &["rev-parse", "HEAD"]);
    git(
        &state.identity.worktree,
        &[
            "push",
            "origin",
            &format!("{head}:refs/heads/{}", state.identity.branch),
        ],
    );
    state.phase = bridge::BridgePhase::ResultAccepted;
    state.pr = Some(17);
    state.head_oid = Some(head.clone());
    let closeout = "## Closeout report\n";
    state.closeout_digest = Some(autospec_core::autonomous::waterfall::sha256_hex(
        closeout.as_bytes(),
    ));
    let body =
        serde_json::to_string(&bridge::canonical_pull_request_body(&state, closeout).unwrap())
            .unwrap();
    let state_path = fixture.root.join("state/invocation.json");
    bridge::write_invocation_atomic(&state_path, &state).expect("accepted state");
    let live = live_head.unwrap_or(&head).to_string();
    let merged = fixture.root.join("merged");
    let gh = fixture.root.join("gh-quorum");
    write_executable(
        &gh,
        &format!(
            "#!/bin/sh\nset -eu\n\
             case \" $* \" in *headRefOid,url*) printf '%s\\n' '{{\"headRefOid\":\"{live}\",\"url\":\"https://github.com/o/r/pull/17\"}}'; exit 0;; esac\n\
             if [ \"$1 $2\" = 'pr view' ]; then\n\
               printf '%s\\n' '{{\"number\":17,\"state\":\"OPEN\",\"isDraft\":false,\"headRefOid\":\"{live}\",\"baseRefName\":\"main\",\"mergeCommit\":null,\"body\":{body}}}'\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = 'api' ]; then {api}; fi\n\
             if [ \"$1 $2\" = 'pr merge' ]; then printf '%s\\n' \"$*\" > \"$MERGED\"; exit 0; fi\n\
             exit 64\n"
        ),
    );
    let operator_path = operator.map(|yaml| {
        let path = fixture.root.join("operator.yml");
        fs::write(&path, yaml).unwrap();
        path
    });
    let adapter = bridge::DraftPrAdapter {
        // absent file: the gate must treat "no stated policy" as required
        quorum_operator_config: Some(
            operator_path.unwrap_or_else(|| fixture.root.join("no-such-operator.yml")),
        ),
        gh,
        environment: BTreeMap::from([("MERGED".into(), merged.clone().into_os_string())]),
    };
    let result = bridge::admin_squash_merge_exact_with_refresh_and_admission(
        &state_path,
        &mut state,
        &adapter,
        || Ok(bridge::BridgeClaimOwnership::Refreshed { ttl_seconds: 60 }),
        || Ok(()),
    );
    let asked = fs::read_to_string(&merged).ok();
    (result, merged, state.phase, asked)
}
