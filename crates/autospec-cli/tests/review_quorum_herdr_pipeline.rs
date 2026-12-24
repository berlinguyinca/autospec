//! The merge gate and a repository enrolled in the herdr review/merge pipeline.
//!
//! At `.herdr/pipeline.yaml` `mode: on` (read from the default branch as the forge serves it)
//! CI is the only merger. These run the REAL `autospec review-quorum merge-gate` and the REAL
//! `scripts/autospec-guarded-merge.sh` against a stand-in forge: an executable `gh` that
//! serves the pipeline file, the live head and records every merge it is asked to make.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

struct Forge {
    dir: PathBuf,
    bin: PathBuf,
}

impl Drop for Forge {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Forge {
    /// `pipeline`: the text of the default branch's pipeline file, or `None` for a repository
    /// that has none (the contents API then answers 404).
    fn new(name: &str, pipeline: Option<&str>) -> Self {
        let dir =
            std::env::temp_dir().join(format!("autospec-herdr-gate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(dir.join("home/.autospec")).unwrap();
        // The operator opts out of the review quorum, so the pipeline is the only thing
        // between these pull requests and a merge.
        std::fs::write(
            dir.join("home/.autospec/autospec.yml"),
            "review_quorum:\n  required: false\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("live.json"),
            format!(r#"{{"headRefOid":"{HEAD}","url":"https://github.com/o/r/pull/7"}}"#),
        )
        .unwrap();
        if let Some(text) = pipeline {
            std::fs::write(dir.join("pipeline.yaml"), text).unwrap();
        }
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_autospec"), bin.join("autospec")).unwrap();
        let d = dir.display();
        let gh = bin.join("gh");
        std::fs::write(
            &gh,
            format!(
                r#"#!/bin/sh
case "$*" in
*"api "*"contents/.herdr/pipeline.yaml"*)
  if [ -f {d}/pipeline_outage ]; then echo "gh: Bad Gateway (HTTP 502)" >&2; exit 1; fi
  if [ -f {d}/pipeline.yaml ]; then cat {d}/pipeline.yaml; else echo "gh: Not Found (HTTP 404)" >&2; exit 1; fi;;
*"api "*"contents/.autospec/autospec.yml"*) echo "gh: Not Found (HTTP 404)" >&2; exit 1;;
*"api "*) echo '{{}}';;
*"pr view"*"--json files"*) echo README.md;;
*"pr view"*"--json headRefOid --jq"*) echo {HEAD};;
*"pr view"*) cat {d}/live.json;;
*"pr merge"*) echo "$*" >> {d}/merge.log;;
*"label create"*|*"issue edit"*|*"pr edit"*|*"pr comment"*) :;;
*) echo "unexpected gh $*" >&2; exit 1;;
esac
"#
            ),
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { dir, bin }
    }

    fn path(&self) -> String {
        format!("{}:/usr/bin:/bin", self.bin.display())
    }

    fn merge_gate(&self, script_version: &str) -> (Option<i32>, serde_json::Value) {
        let out = Command::new(env!("CARGO_BIN_EXE_autospec"))
            .env("PATH", self.path())
            .env("HOME", self.dir.join("home"))
            .args(["review-quorum", "merge-gate", "--repo-root"])
            .arg(&self.dir)
            .args([
                "--pr",
                "7",
                "--repo",
                "o/r",
                "--script-version",
                script_version,
            ])
            .output()
            .unwrap();
        (
            out.status.code(),
            serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null),
        )
    }

    fn guarded_merge(&self) -> (Option<i32>, String) {
        let script: &Path = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/autospec-guarded-merge.sh"
        ));
        let out = Command::new("bash")
            .env("PATH", self.path())
            .env("HOME", self.dir.join("home"))
            .current_dir(&self.dir)
            .arg(script)
            .args([
                "--pr",
                "7",
                "--repo",
                "o/r",
                "--no-require-checks",
                "--no-require-local-build",
            ])
            .output()
            .unwrap();
        (
            out.status.code(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    fn merges(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("merge.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

fn reasons(v: &serde_json::Value) -> String {
    v["reasons"].to_string()
}

#[test]
fn a_repository_without_a_pipeline_file_merges_as_before() {
    let forge = Forge::new("absent", None);
    let (code, v) = forge.merge_gate("2");
    assert_eq!(code, Some(0), "{v}");
    assert_eq!(v["herdr_pipeline"], "absent", "{v}");
    assert_eq!(v["merge_strategy"], "direct", "{v}");
    assert_eq!(v["merge_head"], HEAD, "{v}");
    let (code, out) = forge.guarded_merge();
    assert_eq!(code, Some(0), "{out}");
    let merges = forge.merges();
    assert_eq!(merges.len(), 1, "{out}");
    assert!(
        merges[0].contains(&format!("--match-head-commit {HEAD}")),
        "{merges:?}"
    );
}

#[test]
fn off_and_shadow_do_not_change_how_a_head_merges() {
    for mode in ["off", "shadow"] {
        let forge = Forge::new(mode, Some(&format!("mode: {mode}\n")));
        let (code, v) = forge.merge_gate("2");
        assert_eq!(code, Some(0), "{mode}: {v}");
        assert_eq!(v["herdr_pipeline"], mode, "{v}");
        assert_eq!(v["merge_strategy"], "direct", "{v}");
        let (code, out) = forge.guarded_merge();
        assert_eq!(code, Some(0), "{mode}: {out}");
        assert_eq!(forge.merges().len(), 1, "{mode}: {out}");
    }
}

#[test]
fn at_mode_on_the_merge_script_is_refused_and_merges_nothing() {
    let forge = Forge::new(
        "on-script",
        Some("# enrolled\nmode: on\nrisky_globs:\n  - \"deploy/**\"\n"),
    );
    let (code, v) = forge.merge_gate("2");
    assert_eq!(code, Some(3), "a policy refusal, not a retry: {v}");
    assert_eq!(v["ok"], false, "{v}");
    assert_eq!(v["retry"], false, "{v}");
    assert!(
        v["merge_head"].is_null(),
        "no head may be pinned for a refused merge: {v}"
    );
    assert_eq!(v["herdr_pipeline"], "on", "{v}");
    assert_eq!(v["merge_strategy"], "auto", "{v}");
    assert!(reasons(&v).contains("herdr-eng ship"), "{v}");
    let (code, out) = forge.guarded_merge();
    assert_eq!(code, Some(3), "{out}");
    assert!(out.contains("blocked review_quorum_not_verified"), "{out}");
    assert!(
        forge.merges().is_empty(),
        "the script merged around the pipeline: {:?}",
        forge.merges()
    );
}

#[test]
fn at_mode_on_a_caller_that_can_arm_auto_merge_is_told_to() {
    let forge = Forge::new("on-auto", Some("mode: on\n"));
    let (code, v) = forge.merge_gate("3");
    assert_eq!(code, Some(0), "{v}");
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["herdr_pipeline"], "on", "{v}");
    assert_eq!(v["merge_strategy"], "auto", "{v}");
    assert_eq!(v["merge_head"], HEAD, "{v}");
}

#[test]
fn a_pipeline_file_that_cannot_be_understood_refuses_instead_of_un_enrolling() {
    for (name, text) in [
        ("word", "mode: sometimes\n"),
        ("nomode", "risky_globs:\n  - \"deploy/**\"\n"),
        ("bool", "mode: true\n"),
    ] {
        let forge = Forge::new(name, Some(text));
        for version in ["2", "3"] {
            let (code, v) = forge.merge_gate(version);
            assert_eq!(code, Some(3), "{text:?} v{version}: {v}");
            assert_eq!(v["herdr_pipeline"], "unreadable", "{v}");
            assert!(v["merge_head"].is_null(), "{v}");
        }
        let (code, out) = forge.guarded_merge();
        assert_eq!(code, Some(3), "{out}");
        assert!(forge.merges().is_empty(), "{out}");
    }
}

#[test]
fn a_forge_outage_on_the_pipeline_file_is_a_retry_and_merges_nothing() {
    let forge = Forge::new("outage", Some("mode: off\n"));
    std::fs::write(forge.dir.join("pipeline_outage"), "").unwrap();
    let (code, v) = forge.merge_gate("2");
    assert_eq!(code, Some(4), "could not determine: {v}");
    assert_eq!(v["retry"], true, "{v}");
    assert!(v["merge_head"].is_null(), "{v}");
    let (code, out) = forge.guarded_merge();
    assert_eq!(code, Some(4), "{out}");
    assert!(forge.merges().is_empty(), "{out}");
    std::fs::remove_file(forge.dir.join("pipeline_outage")).unwrap();
    let (code, out) = forge.guarded_merge();
    assert_eq!(
        code,
        Some(0),
        "the same pull request merges once the forge answers: {out}"
    );
    assert_eq!(forge.merges().len(), 1);
}
