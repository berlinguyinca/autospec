//! Which repository, issue or pull request a command is about.

use std::process::Command;

use serde_json::Value;

use super::api::{encode, Api};
use super::args::Parsed;
use super::{fail, Outcome};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Repo {
    pub owner: String,
    pub name: String,
}

impl std::fmt::Display for Repo {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}/{}", self.owner, self.name)
    }
}

pub(super) fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !text.is_empty()).then_some(text)
}

impl Repo {
    /// `OWNER/NAME`, `HOST/OWNER/NAME`, or any remote address ending in them.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let trimmed = text.trim().trim_end_matches('/');
        let trimmed = trimmed.strip_suffix(".git").unwrap_or(trimmed);
        let mut parts = trimmed.rsplit(['/', ':']);
        let (name, owner) = (parts.next()?, parts.next()?);
        (!name.is_empty() && !owner.is_empty()).then(|| Self {
            owner: owner.to_owned(),
            name: name.to_owned(),
        })
    }

    pub(super) fn resolve(parsed: &Parsed) -> Outcome<Self> {
        let named = parsed.value("repo").map(str::to_owned);
        let named = named.or_else(|| {
            std::env::var("GH_REPO")
                .ok()
                .filter(|name| !name.is_empty())
        });
        let Some(text) = named.or_else(|| git(&["remote", "get-url", "origin"])) else {
            return fail("gh-rest: no repository; use --repo OWNER/NAME");
        };
        match Self::parse(&text) {
            Some(repo) => Ok(repo),
            None => fail(format!("gh-rest: expected OWNER/NAME, got {text}")),
        }
    }

    pub(super) fn path(&self, tail: &str) -> String {
        format!("repos/{self}/{tail}")
    }
}

/// `12`, `#12` or an issue or pull request address.
fn number(text: &str) -> Option<(Option<Repo>, u64)> {
    if let Ok(number) = text.trim_start_matches('#').parse() {
        return Some((None, number));
    }
    let address = url::Url::parse(text).ok()?;
    let parts = address.path_segments()?.collect::<Vec<_>>();
    let [owner, name, "issues" | "pull", number, ..] = parts.as_slice() else {
        return None;
    };
    Some((
        Repo::parse(&format!("{owner}/{name}")),
        number.parse().ok()?,
    ))
}

pub(super) fn target(parsed: &Parsed, text: &str) -> Outcome<(Repo, u64)> {
    match number(text) {
        Some((Some(repo), number)) => Ok((repo, number)),
        Some((None, number)) => Ok((Repo::resolve(parsed)?, number)),
        None => fail(format!("invalid issue or pull request: {text}")),
    }
}

/// An issue is always named; only a pull request can be found through the current branch.
pub(super) fn issue_target(parsed: &Parsed) -> Outcome<(Repo, u64)> {
    match parsed.positional.as_slice() {
        [text] => target(parsed, text),
        _ => fail("accepts 1 arg(s): an issue number or address"),
    }
}

pub(super) fn current_branch() -> Outcome<String> {
    match git(&["symbolic-ref", "--short", "HEAD"]) {
        Some(branch) => Ok(branch),
        None => fail("could not determine the current branch"),
    }
}

/// A pull request given as number, address or branch; without one, that of the current branch.
pub(super) fn pull_target(api: &Api, parsed: &Parsed) -> Outcome<(Repo, u64)> {
    let named = parsed.positional.first().cloned();
    // An empty shell variable must never select "some" pull request.
    if named.as_deref().is_some_and(|name| name.trim().is_empty()) {
        return fail("the pull request number is empty");
    }
    if named.is_none() && parsed.value("repo").is_some() {
        return fail("argument required when using the --repo flag");
    }
    if let Some(found) = named.as_deref().and_then(number) {
        return Ok((found.0.map_or_else(|| Repo::resolve(parsed), Ok)?, found.1));
    }
    let branch = named.map_or_else(current_branch, Ok)?;
    let repo = Repo::resolve(parsed)?;
    let path = repo.path(&format!(
        "pulls?state=all&head={}",
        head_filter(&repo, &branch)
    ));
    // GitHub ignores a filter it cannot read, so check that the answer is for this branch.
    let wanted = branch.rsplit(':').next().unwrap_or(&branch);
    let pulls = api.pages(&path, None, usize::MAX, |pull| {
        pull["head"]["ref"] == wanted
    })?;
    let open = pulls.iter().find(|pull| pull["state"] == "open");
    match open
        .or(pulls.first())
        .and_then(|pull| pull["number"].as_u64())
    {
        Some(number) => Ok((repo, number)),
        None => fail(format!("no pull requests found for branch \"{branch}\"")),
    }
}

/// The API wants `owner:branch`; `gh` also takes a bare branch of the same repository.
pub(super) fn head_filter(repo: &Repo, branch: &str) -> String {
    match branch.split_once(':') {
        Some((owner, branch)) => format!("{}:{}", encode(owner), encode(branch)),
        None => format!("{}:{}", encode(&repo.owner), encode(branch)),
    }
}

pub(super) fn default_branch(api: &Api, repo: &Repo) -> Outcome<String> {
    let answer: Value = api.get(&format!("repos/{repo}"))?;
    super::api::string(&answer, "default_branch")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_repository_from_every_remote_form() {
        for text in [
            "acme/app",
            "github.com/acme/app",
            "git@github.com:acme/app.git",
            "https://github.com/acme/app.git",
            "http://proxy@127.0.0.1:4444/git/acme/app",
        ] {
            assert_eq!(Repo::parse(text).unwrap().to_string(), "acme/app", "{text}");
        }
        assert_eq!(Repo::parse("app"), None);
    }

    #[test]
    fn reads_numbers_and_addresses() {
        assert_eq!(number("#12"), Some((None, 12)));
        let (repo, id) = number("https://github.com/acme/app/pull/7#issuecomment-1").unwrap();
        assert_eq!((repo.unwrap().to_string().as_str(), id), ("acme/app", 7));
        assert_eq!(number("feat/12"), None);
    }
}
