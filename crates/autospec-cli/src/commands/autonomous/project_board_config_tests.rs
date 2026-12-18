use super::*;
use autospec_core::autonomous::config::AutonomousConfig;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_PROJECT_FIXTURE: AtomicU64 = AtomicU64::new(1);

// format_project_board_config is a pure formatter over an already-parsed
// ProjectBoardConfig, so these tests exercise it directly against
// AutonomousConfig::parse output — the same path load_autonomous_config
// uses — rather than touching the filesystem or git.

fn board(source: &str) -> autospec_core::autonomous::config::ProjectBoardConfig {
    AutonomousConfig::parse(source)
        .expect("config should parse")
        .project_board
}

// The default tail shared by every unconfigured field, in the same
// order format_project_board_config emits them. Defaults here MUST
// match the shell's own former hardcoded literals byte-for-byte —
// that equivalence is what keeps an absent-YAML-key run behaviorally
// unchanged.
const DEFAULT_TAIL: &str = "\"ttl\":300,\"label_map\":null,\"state_fields\":\"AutoSpec state,Delivery status\",\"state_options\":\"Blocked=Blocked,Done=Done,Implementation=Implementation|In progress,Ready=Ready,Review=Review|In review,Testing=Testing|Verify\",\"dep_fields\":\"Dependencies,Depends on\",\"dep_markers\":\"Blocked by,Depends on\",\"parallel\":2,\"limit\":500,\"spend_scope\":null";

#[test]
fn valid_config_emits_all_keys_with_url_and_allowlist_populated() {
    let source = "project_board:\n  url: https://github.com/orgs/acme/projects/1\n  repo_allowlist: [\"acme/widgets\", \"acme/gadgets\"]\n";
    let json = format_project_board_config(&board(source));
    assert_eq!(
        json,
        format!(
            "{{\"url\":\"https://github.com/orgs/acme/projects/1\",\"allowlist\":[\"acme/widgets\",\"acme/gadgets\"],\"control_issue\":null,{DEFAULT_TAIL},\"write_back\":true}}"
        )
    );
}

#[test]
fn managed_config_hydrates_the_url_from_the_durable_project_binding() {
    let serial = NEXT_PROJECT_FIXTURE.fetch_add(1, Ordering::Relaxed);
    let repo_dir = std::env::temp_dir().join(format!(
        "autospec-project-board-config-{}-{serial}",
        std::process::id()
    ));
    let state_root = repo_dir.join(".autospec/state");
    let policy = board(
        "project_board:\n  mode: managed\n  product_key: autospec\n  owner: berlinguyinca\n  repository_seeds: [\"berlinguyinca/autospec\"]\n  repo_allowlist: [\"berlinguyinca/*\"]\n",
    )
    .managed_policy()
    .unwrap()
    .clone();
    std::fs::create_dir_all(&state_root).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&state_root, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut store = crate::commands::managed_project::ManagedProjectStore::open_product(
        &state_root,
        &policy.product_key,
    )
    .unwrap();
    store
        .record_project(
            "berlinguyinca",
            "PVT_7",
            7,
            "https://github.com/orgs/berlinguyinca/projects/7",
            "Autospec",
        )
        .unwrap();
    drop(store);

    let mut managed = board(
        "project_board:\n  mode: managed\n  product_key: autospec\n  owner: berlinguyinca\n  repository_seeds: [\"berlinguyinca/autospec\"]\n  repo_allowlist: [\"berlinguyinca/*\"]\n",
    );
    hydrate_managed_project_url(&mut managed, &repo_dir).unwrap();

    assert_eq!(
        managed.url.as_deref(),
        Some("https://github.com/orgs/berlinguyinca/projects/7")
    );
    let _ = std::fs::remove_dir_all(repo_dir);
}

#[test]
fn control_issue_flows_through_alongside_a_configured_url_and_allowlist() {
    // control_issue is independent of the url/repo_allowlist gate — it is
    // emitted whenever set, whether or not a board url is configured
    // (see the field's doc comment above format_project_board_config).
    // This proves both can be set together without one suppressing the
    // other's emission.
    let source = "project_board:\n  url: https://github.com/orgs/acme/projects/1\n  repo_allowlist: [\"acme/widgets\"]\n  control_issue: acme/widgets#42\n";
    let json = format_project_board_config(&board(source));
    assert!(
        json.contains("\"control_issue\":\"acme/widgets#42\""),
        "expected control_issue to flow through in {json}"
    );
}

#[test]
fn url_without_repo_allowlist_fails_to_parse_so_the_bridge_never_sees_a_url() {
    // The security gate lives in project_board::parse itself: a
    // configured url with an empty/absent repo_allowlist is a parse
    // error, not a value the formatter could ever be asked to print.
    // load_autonomous_config propagates that Err, so
    // `autospec autonomous project-board-config` exits non-zero and
    // prints nothing on stdout — it is structurally impossible for a
    // url to reach format_project_board_config without a valid
    // allowlist alongside it.
    let source = "project_board:\n  url: https://github.com/orgs/acme/projects/1\n";
    let result = AutonomousConfig::parse(source);
    assert!(
        result.is_err(),
        "url without repo_allowlist must fail validation, got {result:?}"
    );
}

#[test]
fn absent_project_board_block_yields_null_url_and_empty_allowlist() {
    let json = format_project_board_config(&board("main_health:\n  branch: main\n"));
    assert_eq!(
        json,
        format!("{{\"url\":null,\"allowlist\":[],\"control_issue\":null,{DEFAULT_TAIL},\"write_back\":false}}")
    );
}

#[test]
fn absent_config_file_defaults_to_no_board_configured() {
    // Mirrors load_autonomous_config's NotFound branch: a missing
    // .autospec/autonomous.yml yields AutonomousConfig::default(),
    // whose project_board has no url and an empty allowlist.
    let json = format_project_board_config(&AutonomousConfig::default().project_board);
    assert_eq!(
        json,
        format!("{{\"url\":null,\"allowlist\":[],\"control_issue\":null,{DEFAULT_TAIL},\"write_back\":false}}")
    );
}

#[test]
fn config_with_only_some_keys_set_still_emits_defaults_for_the_rest() {
    // control_issue and write_back are set but url/repo_allowlist are
    // not present at all — a legal, non-board-ingesting configuration.
    // max_parallel_repos is explicitly overridden to prove it flows
    // through as "parallel" rather than the default.
    let source =
        "project_board:\n  control_issue: 7\n  write_back: false\n  max_parallel_repos: 9\n";
    let json = format_project_board_config(&board(source));
    assert_eq!(
        json,
        "{\"url\":null,\"allowlist\":[],\"control_issue\":\"7\",\"ttl\":300,\"label_map\":null,\"state_fields\":\"AutoSpec state,Delivery status\",\"state_options\":\"Blocked=Blocked,Done=Done,Implementation=Implementation|In progress,Ready=Ready,Review=Review|In review,Testing=Testing|Verify\",\"dep_fields\":\"Dependencies,Depends on\",\"dep_markers\":\"Blocked by,Depends on\",\"parallel\":9,\"limit\":500,\"spend_scope\":null,\"write_back\":false"
            .to_string()
            + "}"
    );
}

#[test]
fn operator_overrides_for_new_fields_flow_through_as_real_values() {
    let source = "project_board:\n  ttl: 60\n  label_map: bug=defect\n  state_field_candidates: [\"Status\"]\n  state_option_candidates:\n    Done: [\"Complete\"]\n  dep_field_candidates: [\"Blocks\"]\n  dep_markers: [\"Waiting on\"]\n  item_limit: 1000\n  spend_scope: fleet-1\n";
    let json = format_project_board_config(&board(source));
    assert_eq!(
        json,
        "{\"url\":null,\"allowlist\":[],\"control_issue\":null,\"ttl\":60,\"label_map\":\"bug=defect\",\"state_fields\":\"Status\",\"state_options\":\"Done=Complete\",\"dep_fields\":\"Blocks\",\"dep_markers\":\"Waiting on\",\"parallel\":2,\"limit\":1000,\"spend_scope\":\"fleet-1\",\"write_back\":false}"
    );
}

#[test]
fn explicit_write_back_true_flows_through() {
    let source = "project_board:\n  url: https://github.com/orgs/acme/projects/1\n  repo_allowlist: [\"acme/widgets\"]\n  write_back: true\n";
    let json = format_project_board_config(&board(source));
    assert!(
        json.ends_with("\"write_back\":true}"),
        "expected write_back:true in {json}"
    );
}

#[test]
fn explicit_write_back_false_flows_through_even_with_a_configured_board() {
    let source = "project_board:\n  url: https://github.com/orgs/acme/projects/1\n  repo_allowlist: [\"acme/widgets\"]\n  write_back: false\n";
    let json = format_project_board_config(&board(source));
    assert!(
        json.ends_with("\"write_back\":false}"),
        "expected write_back:false in {json}"
    );
}
