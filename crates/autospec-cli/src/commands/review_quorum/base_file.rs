//! One file of a repository's default branch, read fresh from the forge.
//!
//! Policy that decides whether and how a pull request may merge is never taken from the
//! checkout under review: it is read from the default branch as the forge serves it now.

use super::gate::{gh_api, Base, Source, SourceProblem};

/// `what` names the file in problems. A 404 on the file only means "absent" if the repository
/// itself is readable (a token without access also answers 404).
pub(super) fn read(base: &Base, path: &str, what: &str) -> Source {
    let (host, owner, name, gh) = match base {
        Base::None => return Source::Absent,
        // `Base::Unavailable` is already classified by `base_for`; carry it.
        Base::Unavailable(problem) => return Source::Unreadable(problem.clone()),
        Base::Forge {
            host,
            owner,
            name,
            gh,
        } => (host, owner, name, gh),
    };
    let file = format!("repos/{owner}/{name}/contents/{path}");
    let out = match gh_api(gh, host, &file, true) {
        Ok(out) => out,
        // `gh_api` fails only when the process could not be run, which is a
        // transport failure by construction.
        Err(e) => return Source::Unreadable(SourceProblem::transport(format!("{what}: {e}"))),
    };
    if out.status.success() {
        return Source::Text(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    // `gh` reports the HTTP status on stderr. A 404 is the one status that
    // carries an answer: the file is not there. Everything else means the
    // request did not complete — a 502 gateway error, a 403 rate limit, a 5xx —
    // and those are outages a retry can clear, not refusals.
    //
    // Reading the status here is the classification decision, and it is made
    // once. Downstream code used to re-derive it from the message text, which is
    // how a reworded error could flip the gate from "retry" to "refused".
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if stderr.contains("HTTP 404") {
        return match gh_api(gh, host, &format!("repos/{owner}/{name}"), false) {
            Ok(repo) if repo.status.success() => Source::Absent,
            // The file is absent and the repository cannot be confirmed
            // readable, so absence cannot be established. Nothing about the
            // answer is retryable: the repository is not readable, full stop.
            _ => Source::Unreadable(SourceProblem::policy(format!(
                "{what}: {owner}/{name} is not readable from the forge"
            ))),
        };
    }
    Source::Unreadable(SourceProblem::transport(format!(
        "{what} of {owner}/{name}: {}",
        stderr.trim()
    )))
}
