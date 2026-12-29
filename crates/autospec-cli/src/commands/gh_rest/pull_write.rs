//! Commands that open and change pull requests. Merging is in [`super::merge`].

use serde_json::json;

use super::api::{encode, string, Api};
use super::args::{Parsed, Spec};
use super::body::body;
use super::issue_write::{logins, require_labels};
use super::repo::{current_branch, default_branch, pull_target, Repo};
use super::{fail, Outcome};

const CREATE: Spec = Spec {
    values: &[
        "repo|R",
        "title|t",
        "body|b",
        "body-file|F",
        "base|B",
        "head|H",
        "label|l",
        "assignee|a",
        "reviewer|r",
    ],
    switches: &["draft|d"],
};
const CLOSE: Spec = Spec {
    values: &["repo|R", "comment|c"],
    switches: &["delete-branch|d"],
};
const READY: Spec = Spec {
    values: &["repo|R"],
    switches: &["undo"],
};
const UPDATE: Spec = Spec {
    values: &["repo|R"],
    switches: &[],
};

pub(super) fn create(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &CREATE)?;
    let (Some(title), Some(body)) = (parsed.value("title"), body(&parsed)?) else {
        return fail("must provide `--title` and `--body` when not running interactively");
    };
    let repo = Repo::resolve(&parsed)?;
    let head = parsed
        .value("head")
        .map(str::to_owned)
        .map_or_else(current_branch, Ok)?;
    let base = parsed.value("base").map(str::to_owned);
    let base = base.map_or_else(|| default_branch(api, &repo), Ok)?;
    let labels = parsed.list("label");
    require_labels(api, &repo, &labels)?;
    let assignees = logins(api, parsed.list("assignee"))?;
    let request = json!({
        "title": title, "body": body, "head": head, "base": base, "draft": parsed.switch("draft"),
    });
    let created = api.send("POST", &repo.path("pulls"), &request)?;
    // Print the address first: a failure below must not hide that the pull request exists.
    say!("{}", string(&created, "html_url")?);
    let issue = repo.path(&format!("issues/{}", created["number"]));
    if !labels.is_empty() {
        api.send(
            "POST",
            &format!("{issue}/labels"),
            &json!({"labels": labels}),
        )?;
    }
    if !assignees.is_empty() {
        api.send(
            "POST",
            &format!("{issue}/assignees"),
            &json!({"assignees": assignees}),
        )?;
    }
    request_reviews(api, &repo, &created["number"], &parsed.list("reviewer"))
}

/// Reviewers are logins, or `ORG/TEAM`.
fn request_reviews(
    api: &Api,
    repo: &Repo,
    number: &serde_json::Value,
    names: &[String],
) -> Outcome {
    if names.is_empty() {
        return Ok(());
    }
    let (teams, people): (Vec<_>, Vec<_>) = names.iter().partition(|name| name.contains('/'));
    let teams = teams
        .iter()
        .filter_map(|name| name.rsplit('/').next())
        .collect::<Vec<_>>();
    let path = repo.path(&format!("pulls/{number}/requested_reviewers"));
    api.send(
        "POST",
        &path,
        &json!({"reviewers": people, "team_reviewers": teams}),
    )?;
    Ok(())
}

/// Delete the pull request's branch, unless it lives in a fork.
pub(super) fn delete_head(api: &Api, repo: &Repo, pull: &serde_json::Value) -> Outcome {
    if pull["head"]["repo"]["full_name"] != pull["base"]["repo"]["full_name"] {
        eprintln!("gh-rest: the branch is in a fork and was not deleted");
        return Ok(());
    }
    let branch = string(&pull["head"], "ref")?;
    match api.delete(&repo.path(&format!(
        "git/refs/heads/{}",
        encode(&branch).replace("%2F", "/")
    ))) {
        // Already gone, for example through the repository's own cleanup setting.
        Err(error)
            if error.status == Some(404) || error.message.contains("Reference does not exist") =>
        {
            Ok(())
        }
        other => Ok(other?),
    }
}

pub(super) fn close(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &CLOSE)?;
    if parsed.positional.len() != 1 {
        return fail("accepts 1 arg(s): a pull request number, address or branch");
    }
    let (repo, number) = pull_target(api, &parsed)?;
    if let Some(comment) = parsed.value("comment") {
        let path = repo.path(&format!("issues/{number}/comments"));
        api.send("POST", &path, &json!({"body": comment}))?;
    }
    let path = repo.path(&format!("pulls/{number}"));
    let pull = api.send("PATCH", &path, &json!({"state": "closed"}))?;
    if parsed.switch("delete-branch") {
        delete_head(api, &repo, &pull)?;
    }
    Ok(())
}

/// The draft state has no public REST route; Claude cloud sessions offer these two.
pub(super) fn ready(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &READY)?;
    let (repo, number) = pull_target(api, &parsed)?;
    let action = if parsed.switch("undo") {
        "convert_to_draft"
    } else {
        "ready_for_review"
    };
    api.send(
        "POST",
        &repo.path(&format!("pulls/{number}/ccr/{action}")),
        &json!({}),
    )?;
    Ok(())
}

pub(super) fn update_branch(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &UPDATE)?;
    let (repo, number) = pull_target(api, &parsed)?;
    let path = repo.path(&format!("pulls/{number}/update-branch"));
    match api.send("PUT", &path, &json!({})) {
        // Nothing to update is the state that was asked for.
        Err(error) if error.message.contains("no new commits") => Ok(()),
        other => Ok(other.map(drop)?),
    }
}
