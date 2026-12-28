//! `autospec queue reconcile`, and the queue hold it explains (issue #4295).

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

struct Fixture(PathBuf);

impl Fixture {
    /// A `gh` that answers from files and refuses every write.
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "autospec-queue-reconcile-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("bin")).expect("fixture");
        let gh = root.join("bin/gh");
        fs::write(
            &gh,
            r#"#!/bin/sh
here=$(dirname "$0")/..
case "$*" in
  *graphql*states:MERGED*) cat "$here/merged.json" ;;
  *graphql*) echo '{"items":[],"page_info":{"has_next_page":false,"end_cursor":null}}' ;;
  *labels=auto-implement*) cat "$here/candidates.json" ;;
  *labels=*) echo '{"raw_count":0,"items":[]}' ;;
  "api --method GET repos/me/repo/issues?state=open"*) cat "$here/issues.json" ;;
  "api --method GET repos/me/repo/pulls?state=closed"*"page=1 "*) cat "$here/pulls.json" ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
"#,
        )
        .expect("gh");
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).expect("chmod");
        Self(root)
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).expect(name);
    }

    fn queue(&self, args: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_autospec"))
            .arg("queue")
            .args(args)
            .args(["--repo", "me/repo"])
            .current_dir(&self.0)
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    self.0.join("bin").display(),
                    std::env::var("PATH").unwrap()
                ),
            )
            .env("HOME", &self.0)
            .env("AUTOSPEC_GH_API_RETRIES", "1")
            .env_remove("AUTOSPEC_CONFIG_FILE")
            .output()
            .expect("autospec");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("utf-8")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const HELD: &str = "Refs #10 (NOT closing: held for supervisor review; close it only once the acceptance criteria are verified)";

#[test]
fn it_lists_every_open_issue_with_merged_work_by_what_is_left_to_do() {
    let fixture = Fixture::new("report");
    fixture.write(
        "issues.json",
        r#"[{"number":10,"title":"ten","pull_request":false},{"number":11,"title":"eleven","pull_request":false},
            {"number":12,"title":"twelve","pull_request":false},{"number":13,"title":"untouched","pull_request":false},
            {"number":14,"title":"a pull request","pull_request":true}]"#,
    );
    fixture.write(
        "pulls.json",
        &format!(
            r#"[{{"number":50,"branch":"conv-10","body":"{HELD}","merged":true}},
                {{"number":51,"branch":"a","body":"Closes #11\nRefs #12","merged":true}},
                {{"number":52,"branch":"conv-13","body":"Refs #13 (does not close it)","merged":false}},
                {{"number":53,"branch":"b","body":"Closes #14\nCloses #99","merged":true}}]"#
        ),
    );

    let text = fixture.queue(&["reconcile"]);

    assert!(
        text.starts_with("me/repo: 3 of 4 open issues have merged work\n"),
        "{text}"
    );
    let position = |line: &str| text.find(line).unwrap_or_else(|| panic!("{line}: {text}"));
    assert!(position("  #11 eleven (merged: #51)") < position("  #10 ten (merged: #50)"));
    assert!(position("  #10 ten (merged: #50)") < position("  #12 twelve (merged: #51)"));
    assert!(!text.contains("untouched"), "{text}");

    let json: serde_json::Value =
        serde_json::from_str(&fixture.queue(&["reconcile", "--json"])).expect("json");
    assert_eq!(json["open_issues"], 4);
    assert_eq!(
        json["merged_but_open"][0],
        serde_json::json!({"issue":10,"title":"ten","pull_request":50,"branch":"conv-10","kind":"held_for_review"})
    );
}

#[test]
fn the_ready_queue_holds_an_issue_whose_conversion_merged_without_closing_it() {
    let fixture = Fixture::new("ready");
    let issue = |number: u64| {
        format!(
            r###"{{"number":{number},"title":"issue-{number}","body":"## Safety review\n\n<!-- autospec-safety:begin -->\n- **decision:** `SAFETY_PASS`\n<!-- autospec-safety:end -->\n\n## Implementation outline\n\n- edit `src/{number}.rs`\n","labels":["auto-implement","safety:reviewed"],"author":{{"login":"agent"}}}}"###
        )
    };
    fixture.write(
        "candidates.json",
        &format!(r#"{{"raw_count":2,"items":[{},{}]}}"#, issue(10), issue(11)),
    );
    fixture.write(
        "merged.json",
        &format!(
            r#"{{"items":[{{"number":50,"state":"MERGED","body":"{HELD}"}}],"page_info":{{"has_next_page":false,"end_cursor":null}}}}"#
        ),
    );

    let plan: serde_json::Value = serde_json::from_str(&fixture.queue(&["ready"])).expect("json");

    assert_eq!(plan["ready"].as_array().expect("ready").len(), 1, "{plan}");
    assert_eq!(plan["ready"][0]["number"], 11, "{plan}");
    assert_eq!(plan["blocked"][0]["number"], 10, "{plan}");
    assert_eq!(plan["blocked"][0]["reason"], "linked_pr_merged_undecided");
    assert_eq!(plan["blocked"][0]["linked_pr"], 50);
}
