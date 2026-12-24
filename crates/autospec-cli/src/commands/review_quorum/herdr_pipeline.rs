//! Is the repository enrolled in the herdr review/merge pipeline, and so HOW may a verified
//! head be merged?
//!
//! herdr-engineering enrols a repository with `.herdr/pipeline.yaml` on its base branch
//! (`mode: off | shadow | on`). At `mode: on` its contract is that CI is the only merger: a
//! pull request merges through GitHub's native auto-merge once its required checks are green,
//! and nothing merges it by hand. autospec's merge sites merged as an administrator, which
//! bypasses exactly those required checks, so an autonomous run against an enrolled repository
//! merged around the pipeline its owner had switched on.
//!
//! The file is read from the default branch as the forge serves it NOW, through the same
//! reader as the quorum policy: the checkout under review must not be able to un-enrol the
//! repository it is being merged into. A file that exists but cannot be read or parsed is a
//! reason not to merge, never "not enrolled".
//!
//! The grammar mirrors `herdr_engineering/ship/pipeline_config.py`: the document is a mapping,
//! `mode` is required and is one of the three words. `on` and `off` are the WORDS, not YAML
//! booleans, which is why the scalar is read as text.

use yaml_edit::Document;

use super::base_file;
use super::gate::{Base, Source, SourceProblem};
use super::herdr;

pub const PIPELINE_FILE: &str = ".herdr/pipeline.yaml";
const WHAT: &str = "default branch herdr pipeline";
/// Why a caller that can only merge a head itself is refused in an enrolled repository.
pub const DIRECT_ONLY_REFUSAL: &str = "the repository is enrolled in the herdr pipeline (.herdr/pipeline.yaml mode: on): CI is the only merger there, and this merge script can only merge the head itself; publish the branch with `herdr-eng ship` and let native auto-merge merge it";

/// How the merge sites may merge a head the quorum gate verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeStrategy {
    /// Not enrolled (or `off` / `shadow`): autospec merges the pinned head itself.
    Direct,
    /// Enrolled at `mode: on`: arm native auto-merge and let the required checks merge.
    AutoMerge,
}

impl MergeStrategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::AutoMerge => "auto",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "direct" => Some(Self::Direct),
            "auto" => Some(Self::AutoMerge),
            _ => None,
        }
    }

    /// The merge flag that selects this strategy. The two are mutually exclusive in `gh`, so
    /// a merge site passes exactly this one.
    /// The strategy a gate report names. `verify` writes the field from this enum, so an
    /// unknown value cannot occur; if it ever did, the answer is the strategy that cannot
    /// bypass a required check.
    pub fn of_report(body: &serde_json::Value) -> Self {
        Self::parse(body["merge_strategy"].as_str().unwrap_or("")).unwrap_or(Self::AutoMerge)
    }

    /// A merge command that succeeded has only ARMED the merge: the pull request stays open
    /// until its required checks finish, which is the expected state and not an invariant.
    pub fn waits_for_checks(self) -> bool {
        self == Self::AutoMerge
    }

    pub fn gh_flag(self) -> &'static str {
        match self {
            Self::Direct => "--admin",
            Self::AutoMerge => "--auto",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Shadow,
    On,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pipeline {
    /// No pipeline file on the default branch: the repository is not enrolled.
    Absent,
    Enrolled(Mode),
    /// The file exists but could not be fetched or is not a valid pipeline file.
    Unreadable(SourceProblem),
}

impl Pipeline {
    pub fn problem(&self) -> Option<&SourceProblem> {
        match self {
            Self::Unreadable(problem) => Some(problem),
            _ => None,
        }
    }

    /// The value of `herdr_pipeline` in the gate's JSON.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::Enrolled(Mode::Off) => "off",
            Self::Enrolled(Mode::Shadow) => "shadow",
            Self::Enrolled(Mode::On) => "on",
            Self::Unreadable(_) => "unreadable",
        }
    }

    /// Only `on` changes how a merge happens. `shadow` is herdr observing without enforcing,
    /// so the existing path stays in force. An unreadable file never reaches a merge (its
    /// problem refuses the gate); it still answers `auto`, the strategy that cannot bypass a
    /// required check, so no caller can turn "could not tell" into an admin merge.
    pub fn strategy(&self) -> MergeStrategy {
        match self {
            Self::Enrolled(Mode::On) | Self::Unreadable(_) => MergeStrategy::AutoMerge,
            Self::Absent | Self::Enrolled(Mode::Off | Mode::Shadow) => MergeStrategy::Direct,
        }
    }
}

/// `mode` of a pipeline file's text.
pub fn parse_mode(text: &str) -> Result<Mode, String> {
    let parsed = yaml_edit::YamlFile::parse(text);
    if !parsed.errors().is_empty() {
        return Err(format!(
            "{PIPELINE_FILE} is not valid YAML: {}",
            parsed.errors().join("; ")
        ));
    }
    let doc: Document = text
        .parse()
        .map_err(|e| format!("{PIPELINE_FILE} is not valid YAML: {e:?}"))?;
    let Some(map) = doc.as_mapping() else {
        return Err(format!(
            "{PIPELINE_FILE} must be a mapping with at least `mode`"
        ));
    };
    let entries: Vec<_> = map.find_all_entries_by_key("mode").collect();
    let [entry] = entries.as_slice() else {
        return Err(format!(
            "{PIPELINE_FILE} must state `mode` exactly once (off | shadow | on)"
        ));
    };
    let node = entry.value_node();
    let Some(scalar) = node.as_ref().and_then(|n| n.as_scalar()) else {
        return Err(format!("{PIPELINE_FILE}: mode must be off | shadow | on"));
    };
    // The scalar's own text, so `on` and `off` stay the words they are rather than booleans.
    let value = scalar.value();
    let mut word = herdr::ws(&value);
    if scalar.is_quoted() {
        // one layer of matching quotes, which the scalar's text still carries
        word = ['"', '\'']
            .iter()
            .find_map(|q| word.strip_prefix(*q).and_then(|w| w.strip_suffix(*q)))
            .unwrap_or(word);
    }
    match word {
        "off" => Ok(Mode::Off),
        "shadow" => Ok(Mode::Shadow),
        "on" => Ok(Mode::On),
        other => Err(format!(
            "{PIPELINE_FILE}: mode must be off | shadow | on, not {other:?}"
        )),
    }
}

/// The pipeline as the merge path sees it, with anything that must stop the merge added to
/// `reasons`. Whether the repository is enrolled decides HOW a verified head may merge, so it
/// is read from the same trusted place as the policy. Only the merge path (`strict`) asks: a
/// report check that merges nothing has no strategy to pick. `direct_only` is a caller that
/// can only merge the head itself; where the strategy is `auto` it is refused rather than
/// allowed to merge around the required checks.
pub fn judge(
    strict: bool,
    direct_only: bool,
    base: &Base,
    reasons: &mut Vec<SourceProblem>,
) -> Pipeline {
    let pipeline = if strict { read(base) } else { Pipeline::Absent };
    if let Some(problem) = pipeline.problem() {
        if !reasons.iter().any(|r| r.covers(problem)) {
            reasons.push(problem.clone());
        }
    } else if direct_only && pipeline.strategy() == MergeStrategy::AutoMerge {
        reasons.push(SourceProblem::policy(DIRECT_ONLY_REFUSAL));
    }
    pipeline
}

/// The default branch's pipeline file, fetched fresh from the forge.
pub fn read(base: &Base) -> Pipeline {
    match base {
        // Without a repository there is nothing to enrol (`--write-report`), and a base that
        // could not be established is already a reason raised by the policy read.
        Base::None | Base::Unavailable(_) => return Pipeline::Absent,
        Base::Forge { .. } => {}
    }
    match base_file::read(base, PIPELINE_FILE, WHAT) {
        Source::Absent => Pipeline::Absent,
        Source::Unreadable(problem) => Pipeline::Unreadable(problem),
        Source::Text(text) => match parse_mode(&text) {
            Ok(mode) => Pipeline::Enrolled(mode),
            Err(why) => Pipeline::Unreadable(SourceProblem::policy(format!("{WHAT}: {why}"))),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::review_quorum::gate::Gh;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    #[test]
    fn the_three_words_are_modes_and_on_is_not_a_boolean() {
        assert_eq!(parse_mode("mode: on\n"), Ok(Mode::On));
        assert_eq!(parse_mode("mode: off\n"), Ok(Mode::Off));
        assert_eq!(parse_mode("mode: shadow\n"), Ok(Mode::Shadow));
        assert_eq!(parse_mode("mode: \"on\"\n"), Ok(Mode::On));
        assert_eq!(parse_mode("mode: 'off'\n"), Ok(Mode::Off));
    }

    #[test]
    fn the_file_herdr_engineering_ships_reads_as_on() {
        let text = "# Unified review/merge pipeline\n# mode: off | shadow | on.\nmode: on\nrisky_globs:\n  - \"deploy/**\"\ntrusted_logins:\n  - someone\n";
        assert_eq!(parse_mode(text), Ok(Mode::On));
    }

    #[test]
    fn anything_else_is_an_error_and_never_a_mode() {
        for text in [
            "",
            "- mode: on\n",
            "risky_globs: []\n",
            "mode: true\n",
            "mode: ON\n",
            "mode: enabled\n",
            "mode:\n  - on\n",
            "mode: [on\n",
            "# mode: on\nother: 1\n",
        ] {
            assert!(
                parse_mode(text).is_err(),
                "{text:?} must not parse to a mode"
            );
        }
    }

    #[test]
    fn only_on_and_unreadable_take_the_merge_away_from_autospec() {
        assert_eq!(Pipeline::Absent.strategy(), MergeStrategy::Direct);
        assert_eq!(
            Pipeline::Enrolled(Mode::Off).strategy(),
            MergeStrategy::Direct
        );
        assert_eq!(
            Pipeline::Enrolled(Mode::Shadow).strategy(),
            MergeStrategy::Direct
        );
        assert_eq!(
            Pipeline::Enrolled(Mode::On).strategy(),
            MergeStrategy::AutoMerge
        );
        let unreadable = Pipeline::Unreadable(SourceProblem::policy("x"));
        assert_eq!(unreadable.strategy(), MergeStrategy::AutoMerge);
        assert!(unreadable.problem().is_some());
        for strategy in [MergeStrategy::Direct, MergeStrategy::AutoMerge] {
            assert_eq!(MergeStrategy::parse(strategy.as_str()), Some(strategy));
        }
        assert_eq!(MergeStrategy::parse("admin"), None);
        assert_eq!(MergeStrategy::AutoMerge.gh_flag(), "--auto");
        assert_ne!(
            MergeStrategy::Direct.gh_flag(),
            MergeStrategy::AutoMerge.gh_flag()
        );
    }

    /// A unique directory per test, removed on drop (the repository's convention: the
    /// system temp dir rather than a dev-dependency).
    struct Tmp(std::path::PathBuf);

    impl Tmp {
        fn new() -> Self {
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "autospec-herdr-pipeline-{}-{}",
                std::process::id(),
                N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A real executable standing in for `gh`: it answers `gh api ... <path>` from files in
    /// `dir`, the way the forge answers the contents API. `pipeline` holds the file's text when
    /// the repository has one; `status` is what a failed contents call prints on stderr.
    fn forge(dir: &Path, pipeline: Option<&str>, status: &str) -> Base {
        if let Some(text) = pipeline {
            std::fs::write(dir.join("pipeline.yaml"), text).unwrap();
        }
        let script = dir.join("gh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nfor last; do :; done\ncase \"$last\" in\n  */contents/.herdr/pipeline.yaml)\n    if [ -f '{d}/pipeline.yaml' ]; then cat '{d}/pipeline.yaml'; exit 0; fi\n    echo 'gh: {status}' >&2; exit 1 ;;\n  repos/o/r) echo '{{}}'; exit 0 ;;\nesac\necho 'gh: unexpected call' >&2; exit 2\n",
                d = dir.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        Base::Forge {
            host: "github.com".to_string(),
            owner: "o".to_string(),
            name: "r".to_string(),
            gh: Gh {
                program: Some(script),
                env: Vec::new(),
            },
        }
    }

    #[test]
    fn the_mode_is_read_from_the_forge_not_from_a_checkout() {
        let dir = Tmp::new();
        let base = forge(dir.path(), Some("mode: on\n"), "Not Found (HTTP 404)");
        assert_eq!(read(&base), Pipeline::Enrolled(Mode::On));
    }

    #[test]
    fn a_repository_without_the_file_is_not_enrolled() {
        let dir = Tmp::new();
        let base = forge(dir.path(), None, "Not Found (HTTP 404)");
        assert_eq!(read(&base), Pipeline::Absent);
    }

    #[test]
    fn an_outage_is_a_retryable_problem_and_never_reads_as_not_enrolled() {
        let dir = Tmp::new();
        let base = forge(dir.path(), None, "Bad Gateway (HTTP 502)");
        let got = read(&base);
        let problem = got.problem().expect("an outage must be a problem");
        assert_eq!(problem.class, super::super::gate::FailureClass::Transport);
        assert_eq!(got.strategy(), MergeStrategy::AutoMerge);
    }

    #[test]
    fn a_malformed_file_refuses_rather_than_un_enrolling() {
        let dir = Tmp::new();
        let base = forge(
            dir.path(),
            Some("mode: sometimes\n"),
            "Not Found (HTTP 404)",
        );
        let got = read(&base);
        let problem = got.problem().expect("a malformed file must be a problem");
        assert_eq!(problem.class, super::super::gate::FailureClass::Policy);
        assert!(
            problem.message.contains("mode must be off | shadow | on"),
            "{problem}"
        );
    }

    #[test]
    fn no_repository_context_has_no_pipeline() {
        assert_eq!(read(&Base::None), Pipeline::Absent);
    }
}
