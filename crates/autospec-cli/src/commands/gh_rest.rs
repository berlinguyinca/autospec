//! `autospec gh-rest`: the `gh` commands autospec uses, answered over the REST API.
//!
//! Claude cloud sessions refuse GitHub's GraphQL API, and `gh issue`, `gh pr` and `gh label` are
//! built on it. A launcher named `gh` (see [`launcher`]) sends each call here. Supported commands
//! become `gh api` REST calls with the same flags, output and exit codes; everything else goes to
//! the real `gh` unchanged. An unknown flag is an error before any request, never ignored.
//!
//! Merging is refused unless `AUTOSPEC_GH_MERGE=1`, so an unattended cloud run stops at an open
//! pull request until the operator decides otherwise.

/// Print one line; see [`output::write`] for what happens when nobody reads it.
macro_rules! say {
    ($($text:tt)*) => {
        $crate::commands::gh_rest::output::write(&format!("{}\n", format_args!($($text)*)))?
    };
}

mod api;
mod args;
mod body;
mod checks;
mod fields;
mod issue;
mod issue_write;
mod launcher;
mod merge;
mod misc;
mod output;
mod pull;
mod pull_fields;
mod pull_write;
mod repo;

use super::CommandFailure;
use api::Api;
use issue_write::Kind;

type Outcome<T = ()> = Result<T, CommandFailure>;

fn fail<T>(message: impl Into<String>) -> Outcome<T> {
    Err(CommandFailure::status(message, 1))
}

pub fn run(args: &[String]) -> Outcome {
    if args.first().map(String::as_str) == Some("install") {
        return launcher::install(&args[1..]);
    }
    let api = Api::from_path()?;
    let words = args.iter().map(String::as_str).collect::<Vec<_>>();
    if words.iter().any(|word| matches!(*word, "--help" | "-h")) {
        return api.pass_through(args);
    }
    let rest = args.get(2..).unwrap_or_default();
    match (words.first().copied(), words.get(1).copied()) {
        (Some("issue"), Some("list")) => issue::list(&api, rest),
        (Some("issue"), Some("view")) => issue::view(&api, rest),
        (Some("issue"), Some("create")) => issue_write::create(&api, rest),
        (Some("issue"), Some("edit")) => issue_write::edit(&api, Kind::Issue, rest),
        (Some("issue"), Some("comment")) => issue_write::comment(&api, Kind::Issue, rest),
        (Some("pr"), Some("comment")) => issue_write::comment(&api, Kind::Pull, rest),
        (Some("issue"), Some("close")) => issue_write::close(&api, rest),
        (Some("issue" | "pr"), Some("reopen")) => issue_write::reopen(&api, rest),
        (Some("pr"), Some("list")) => pull::list(&api, rest),
        (Some("pr"), Some("view")) => pull::view(&api, rest),
        (Some("pr"), Some("diff")) => pull::diff(&api, rest),
        (Some("pr"), Some("checks")) => checks::checks(&api, rest),
        (Some("pr"), Some("create")) => pull_write::create(&api, rest),
        (Some("pr"), Some("edit")) => issue_write::edit(&api, Kind::Pull, rest),
        (Some("pr"), Some("close")) => pull_write::close(&api, rest),
        (Some("pr"), Some("ready")) => pull_write::ready(&api, rest),
        (Some("pr"), Some("update-branch")) => pull_write::update_branch(&api, rest),
        (Some("pr"), Some("merge")) => merge::merge(&api, rest),
        (Some("label"), Some("list")) => misc::label_list(&api, rest),
        (Some("label"), Some("create")) => misc::label_create(&api, rest),
        (Some("repo"), Some("view")) => misc::repo_view(&api, rest),
        (Some("auth"), Some("status")) => misc::auth_status(&api),
        (Some("api"), _) => {
            merge::guard_raw_call(args)?;
            api.pass_through(args)
        }
        _ => api.pass_through(args),
    }
}
