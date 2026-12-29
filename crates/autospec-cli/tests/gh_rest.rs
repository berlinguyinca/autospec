//! `autospec gh-rest` against a stand-in for `gh`: which REST calls each command sends, and what
//! it prints. The stand-in logs `METHOD PATH BODY` and answers from files, so nothing here can
//! reach GitHub.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

const FAKE_GH: &str = r#"#!/bin/sh
root="$(dirname "$0")/.."
if [ "$1" != api ]; then echo "real gh: $*"; exit 3; fi
shift
method=GET path= body=
while [ $# -gt 0 ]; do
  case "$1" in
    -X) method="$2"; shift ;;
    -H) shift ;;
    --input) body="$(cat)"; shift ;;
    *) path="$1" ;;
  esac
  shift
done
printf '%s\n' "$method $path $body" >> "$root/log"
name="$(printf '%s %s' "$method" "$path" | tr -c 'A-Za-z0-9\n' '_')"
if [ -f "$root/answers/$name" ]; then cat "$root/answers/$name"; exit 0; fi
echo "gh: Not Found (HTTP 404)" >&2
exit 1
"#;

struct World {
    root: PathBuf,
}

impl World {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("gh-rest-{}-{id}", std::process::id()));
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(root.join("answers")).unwrap();
        autospec_core::test_support::write_executable(&root.join("bin/gh"), FAKE_GH);
        Self { root }
    }

    /// Answer `METHOD path` with `body`.
    fn on(self, call: &str, body: &str) -> Self {
        let name = call
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' });
        fs::write(
            self.root.join("answers").join(name.collect::<String>()),
            body,
        )
        .unwrap();
        self
    }

    fn command(&self, program: &str, args: &[&str]) -> Command {
        let path = std::env::var("PATH").unwrap();
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(&self.root)
            .env(
                "PATH",
                format!("{}:{path}", self.root.join("bin").display()),
            )
            .env("HOME", &self.root)
            .env("GH_REPO", "acme/app")
            .env_remove("AUTOSPEC_GH_MERGE");
        command
    }

    fn gh(&self, args: &[&str]) -> Output {
        let mut all = vec!["gh-rest"];
        all.extend(args);
        self.command(env!("CARGO_BIN_EXE_autospec"), &all)
            .output()
            .unwrap()
    }

    fn log(&self) -> String {
        fs::read_to_string(self.root.join("log")).unwrap_or_default()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn out(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{:?}: {stderr}", output.status);
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn refused(output: &Output, message: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains(message), "{stderr}");
}

const PULL: &str = r#"{"number":7,"title":"Add x","state":"open","draft":true,"merged_at":null,
"merge_commit_sha":"trial","mergeable_state":"clean","body":"Closes #3","html_url":"https://github.com/acme/app/pull/7",
"head":{"ref":"feat/x","sha":"abc","repo":{"full_name":"acme/app"}},
"base":{"ref":"main","sha":"def","repo":{"full_name":"acme/app"}}}"#;

fn with_pull() -> World {
    World::new().on("GET repos/acme/app/pulls/7", PULL)
}

#[test]
fn issue_list_reads_every_page_and_drops_pull_requests() {
    let entry = |n: usize, extra: &str| {
        format!(
            r#"{{"number":{n},"title":"t","state":"open","body":null,"labels":[{{"name":"ready"}}]{extra}}}"#
        )
    };
    let mut first = (1..100).map(|n| entry(n, "")).collect::<Vec<_>>();
    first.push(entry(100, r#","pull_request":{}"#));
    let path = "GET repos/acme/app/issues?state=open&labels=ready&per_page=100&page=";
    let world = World::new()
        .on(&format!("{path}1"), &format!("[{}]", first.join(",")))
        .on(&format!("{path}2"), &format!("[{}]", entry(101, "")));
    let list = [
        "issue", "list", "--label", "ready", "--limit", "200", "--json",
    ];
    let numbers =
        out(&world.gh(&[&list[..], &["number", "--jq", "length, .[-1].number"]].concat()));
    assert_eq!(numbers, "100\n101\n");
    let shaped = out(&world.gh(&[
        &list[..],
        &[
            "state,body,labels",
            "-q",
            ".[0]|.state,.body,.labels[0].name",
        ],
    ]
    .concat()));
    assert_eq!(shaped, "OPEN\n\nready\n");
}

#[test]
fn a_search_stays_inside_the_repository() {
    let world = World::new().on(
        "GET search/issues?q=repo%3Aacme%2Fapp%20is%3Aissue%20label%3A%22a%20b%22%20dup%20in%3Atitle&per_page=100&page=1",
        r#"{"items":[{"number":4,"state":"closed"}]}"#,
    );
    let args = [
        "issue",
        "list",
        "--state",
        "all",
        "-l",
        "a b",
        "--search",
        "dup in:title",
        "--json",
        "number,state",
    ];
    assert_eq!(
        out(&world.gh(&args)),
        "[{\"number\":4,\"state\":\"CLOSED\"}]\n"
    );
}

#[test]
fn pull_request_fields_carry_the_names_and_values_gh_uses() {
    let world = with_pull()
        .on(
            "GET repos/acme/app/commits/abc/check-runs?per_page=100&page=1",
            r#"{"check_runs":[{"name":"lint","status":"completed","conclusion":"success"}]}"#,
        )
        .on(
            "GET repos/acme/app/commits/abc/status?per_page=100&page=1",
            r#"{"statuses":[{"context":"ci","state":"pending"}]}"#,
        );
    let filter = "[.state,.isDraft,.headRefOid,.baseRefName,.mergeStateStatus,.mergeCommit,\
                  .closingIssuesReferences[0].number,.statusCheckRollup[0].conclusion,.statusCheckRollup[1].state]";
    let fields = "state,isDraft,headRefOid,baseRefName,mergeStateStatus,mergeCommit,closingIssuesReferences,statusCheckRollup";
    let answer = out(&world.gh(&["pr", "view", "7", "--json", fields, "--jq", filter]));
    assert_eq!(
        answer,
        "[\"OPEN\",true,\"abc\",\"main\",\"CLEAN\",null,3,\"SUCCESS\",\"PENDING\"]\n"
    );
    let checks = world.gh(&["pr", "checks", "7"]);
    assert_eq!(checks.status.code(), Some(8), "pending checks");
    assert!(String::from_utf8_lossy(&checks.stdout).starts_with("lint\tpass\t"));
}

#[test]
fn a_merged_pull_request_is_found_by_branch() {
    let world = World::new().on(
        "GET repos/acme/app/pulls?state=closed&head=acme:feat%2Fx&per_page=100&page=1",
        r#"[{"number":1,"state":"closed","merged_at":null},{"number":2,"state":"closed","merged_at":"2026-01-01"}]"#,
    );
    let args = [
        "pr",
        "list",
        "--head",
        "feat/x",
        "--state",
        "merged",
        "--json",
        "number,state",
    ];
    assert_eq!(
        out(&world.gh(&args)),
        "[{\"number\":2,\"state\":\"MERGED\"}]\n"
    );
}

#[test]
fn creating_with_an_unknown_label_creates_nothing() {
    let world = World::new();
    refused(
        &world.gh(&["issue", "create", "-t", "T", "-b", "B", "-l", "nope"]),
        "'nope' not found",
    );
    assert!(!world.log().contains("POST"), "{}", world.log());
}

#[test]
fn issue_edit_changes_labels_then_text() {
    let world = World::new()
        .on("GET repos/acme/app/labels/in%20work", "{}")
        .on("POST repos/acme/app/issues/3/labels", "[]")
        .on(
            "PATCH repos/acme/app/issues/3",
            r#"{"html_url":"https://github.com/acme/app/issues/3"}"#,
        );
    fs::write(world.root.join("body.md"), "line \"one\"\nline two").unwrap();
    // `ready` is not on the issue: the stand-in answers 404, which is not an error.
    let args = [
        "issue",
        "edit",
        "3",
        "--add-label",
        "in work",
        "--remove-label",
        "ready",
        "--body-file",
        "body.md",
    ];
    assert_eq!(
        out(&world.gh(&args)),
        "https://github.com/acme/app/issues/3\n"
    );
    let log = world.log();
    assert!(
        log.contains(r#"POST repos/acme/app/issues/3/labels {"labels":["in work"]}"#),
        "{log}"
    );
    assert!(
        log.contains("DELETE repos/acme/app/issues/3/labels/ready"),
        "{log}"
    );
    assert!(
        log.contains(r#"PATCH repos/acme/app/issues/3 {"body":"line \"one\"\nline two"}"#),
        "{log}"
    );
}

#[test]
fn pr_create_opens_a_draft_against_the_default_branch() {
    let world = World::new()
        .on("GET repos/acme/app", r#"{"default_branch":"trunk"}"#)
        .on("POST repos/acme/app/pulls", PULL);
    let args = [
        "pr", "create", "--draft", "--head", "feat/x", "--title", "T", "--body", "B",
    ];
    assert_eq!(
        out(&world.gh(&args)),
        "https://github.com/acme/app/pull/7\n"
    );
    let wanted = r#"POST repos/acme/app/pulls {"base":"trunk","body":"B","draft":true,"head":"feat/x","title":"T"}"#;
    assert!(world.log().contains(wanted), "{}", world.log());
}

#[test]
fn merging_is_refused_before_any_request() {
    let world = with_pull();
    refused(
        &world.gh(&["pr", "merge", "7", "--squash"]),
        "AUTOSPEC_GH_MERGE",
    );
    let raw = ["api", "-X", "PUT", "repos/acme/app/pulls/7/merge"];
    refused(&world.gh(&raw), "AUTOSPEC_GH_MERGE");
    assert_eq!(world.log(), "");
}

#[test]
fn an_enabled_merge_is_pinned_to_the_reviewed_commit() {
    let world = with_pull().on("PUT repos/acme/app/pulls/7/merge", "{}");
    let merge = |args: &[&str]| {
        let mut command = world.command(
            env!("CARGO_BIN_EXE_autospec"),
            &["gh-rest", "pr", "merge", "7"],
        );
        command
            .args(args)
            .env("AUTOSPEC_GH_MERGE", "1")
            .output()
            .unwrap()
    };
    refused(&merge(&[]), "exactly one of");
    out(&merge(&["--squash", "--match-head-commit", "seen"]));
    out(&merge(&["--squash"]));
    let log = world.log();
    assert!(
        log.contains(r#"{"merge_method":"squash","sha":"seen"}"#),
        "{log}"
    );
    assert!(
        log.contains(r#"{"merge_method":"squash","sha":"abc"}"#),
        "{log}"
    );
    refused(
        &merge(&["--squash", "--auto", "--match-head-commit", "old"]),
        "nothing was merged",
    );
    assert!(!world.log().contains("auto_merge"));
}

#[test]
fn what_is_not_translated_fails_loudly_or_reaches_the_real_gh() {
    let world = World::new();
    refused(
        &world.gh(&["issue", "list", "--web"]),
        "--web is not supported",
    );
    assert_eq!(world.log(), "");
    let other = world.gh(&["run", "list"]);
    assert_eq!(
        other.status.code(),
        Some(3),
        "the exit code of the real gh is kept"
    );
    assert_eq!(
        String::from_utf8_lossy(&other.stdout),
        "real gh: run list\n"
    );
    let world = World::new().on("GET repos/acme/app/issues/3", r#"{"number":3}"#);
    refused(
        &world.gh(&["issue", "view", "3", "--json", "bogus"]),
        "Unknown JSON field: \"bogus\"",
    );
}

#[test]
fn the_launcher_answers_as_gh_and_never_replaces_another_program() {
    let world = World::new().on("GET user", r#"{"login":"octo"}"#);
    let install = |dir: &str| world.gh(&["install", "--dir", dir]);
    refused(&install("bin"), "is another program");
    out(&install("first"));
    out(&install("first"));
    let path = format!(
        "{0}/first:{0}/bin:{1}",
        world.root.display(),
        std::env::var("PATH").unwrap()
    );
    let mut command = world.command("gh", &["auth", "status"]);
    let output = command.env("PATH", path).output().unwrap();
    assert!(out(&output).contains("account octo"));
}

#[test]
fn draft_state_and_branch_updates_use_their_routes() {
    let world = with_pull()
        .on("POST repos/acme/app/pulls/7/ccr/ready_for_review", "{}")
        .on("POST repos/acme/app/pulls/7/ccr/convert_to_draft", "{}")
        .on("PUT repos/acme/app/pulls/7/update-branch", "{}");
    out(&world.gh(&["pr", "ready", "7"]));
    out(&world.gh(&["pr", "ready", "7", "--undo"]));
    out(&world.gh(&["pr", "update-branch", "7"]));
    let log = world.log();
    let calls = log.lines().map(|line| line.trim_end_matches(" {}"));
    assert_eq!(
        calls.collect::<Vec<_>>(),
        [
            "POST repos/acme/app/pulls/7/ccr/ready_for_review",
            "POST repos/acme/app/pulls/7/ccr/convert_to_draft",
            "PUT repos/acme/app/pulls/7/update-branch",
        ]
    );
}

#[test]
fn closing_deletes_only_a_branch_of_the_same_repository() {
    let close = ["pr", "close", "7", "--delete-branch"];
    let world = World::new()
        .on("PATCH repos/acme/app/pulls/7", PULL)
        .on("DELETE repos/acme/app/git/refs/heads/feat/x", "");
    out(&world.gh(&close));
    assert!(world
        .log()
        .contains("DELETE repos/acme/app/git/refs/heads/feat/x"));

    let fork = PULL.replacen(
        "\"full_name\":\"acme/app\"",
        "\"full_name\":\"other/app\"",
        1,
    );
    let world = World::new().on("PATCH repos/acme/app/pulls/7", &fork);
    out(&world.gh(&close));
    assert!(!world.log().contains("DELETE"), "{}", world.log());
}

#[test]
fn an_existing_label_changes_only_with_force() {
    // The stand-in answers 404 unless told otherwise, so make this one say 422.
    let world = World::new()
        .on("GET repos/acme/app/labels/ready", "{}")
        .on("PATCH repos/acme/app/labels/ready", "{}");
    let script = FAKE_GH.replace("Not Found (HTTP 404)", "Validation Failed (HTTP 422)");
    autospec_core::test_support::write_executable(&world.root.join("bin/gh"), &script);
    let create = ["label", "create", "ready", "--color", "#00ff00"];
    refused(&world.gh(&create), "already exists");
    assert!(!world.log().contains("PATCH"), "{}", world.log());
    out(&world.gh(&[&create[..], &["--force"]].concat()));
    assert!(
        world
            .log()
            .contains(r#"PATCH repos/acme/app/labels/ready {"color":"00ff00"}"#),
        "{}",
        world.log()
    );
}

#[test]
fn an_empty_or_missing_number_never_selects_a_pull_request() {
    // GitHub ignores the filter `head=acme:` and answers with any open pull request.
    let any = format!("[{PULL}]");
    let world = with_pull()
        .on(
            "GET repos/acme/app/pulls?state=all&head=acme:&per_page=100&page=1",
            &any,
        )
        .on(
            "GET repos/acme/app/pulls?state=all&head=acme:gone&per_page=100&page=1",
            &any,
        );
    for command in ["view", "close", "ready", "checks", "comment", "edit"] {
        let mut args = vec!["pr", command, ""];
        if command == "comment" {
            args.extend(["--body", "x"]);
        }
        refused(&world.gh(&args), "is empty");
    }
    refused(
        &world.gh(&["pr", "close", "gone"]),
        "no pull requests found",
    );
    refused(
        &world.gh(&["pr", "view", "-R", "acme/app"]),
        "argument required",
    );
    refused(
        &world.gh(&["issue", "comment", "--body", "x"]),
        "accepts 1 arg",
    );
    refused(
        &world.gh(&["issue", "comment", "", "--body", "x"]),
        "invalid issue",
    );
    refused(
        &world.gh(&["issue", "edit", "--title", "x"]),
        "requires at least 1 arg",
    );
    assert!(
        world.log().lines().all(|line| line.starts_with("GET")),
        "{}",
        world.log()
    );
}
