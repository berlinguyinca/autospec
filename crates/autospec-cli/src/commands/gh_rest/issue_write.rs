//! Commands that change issues, and the parts of pull requests that are issues.

use serde_json::{json, Map, Value};

use super::api::{encode, string, Api};
use super::args::{Parsed, Spec};
use super::body::body;
use super::repo::{issue_target, pull_target, target, Repo};
use super::{fail, Outcome};

const CREATE: Spec = Spec {
    values: &[
        "repo|R",
        "title|t",
        "body|b",
        "body-file|F",
        "label|l",
        "assignee|a",
    ],
    switches: &[],
};
const EDIT: Spec = Spec {
    values: &[
        "repo|R",
        "title|t",
        "body|b",
        "body-file|F",
        "add-label",
        "remove-label",
        "add-assignee",
        "remove-assignee",
        "base|B",
    ],
    switches: &[],
};
const COMMENT: Spec = Spec {
    values: &["repo|R", "body|b", "body-file|F"],
    switches: &["edit-last", "create-if-none"],
};
const CLOSE: Spec = Spec {
    values: &["repo|R", "comment|c", "reason|r"],
    switches: &[],
};

/// The API would silently create a missing label; `gh` refuses, and scripts rely on that.
pub(super) fn require_labels(api: &Api, repo: &Repo, labels: &[String]) -> Outcome {
    for label in labels {
        match api.get(&repo.path(&format!("labels/{}", encode(label)))) {
            Ok(_) => {}
            Err(error) if error.status == Some(404) => {
                return fail(format!("could not add label: '{label}' not found"));
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// `@me` is a `gh` word, not a login.
pub(super) fn logins(api: &Api, names: Vec<String>) -> Outcome<Vec<String>> {
    let resolve = |name: String| match name.as_str() {
        "@me" => string(&api.get("user")?, "login"),
        _ => Ok(name),
    };
    names.into_iter().map(resolve).collect()
}

pub(super) fn create(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &CREATE)?;
    let (Some(title), Some(body)) = (parsed.value("title"), body(&parsed)?) else {
        return fail("must provide `--title` and `--body` when not running interactively");
    };
    let repo = Repo::resolve(&parsed)?;
    let labels = parsed.list("label");
    require_labels(api, &repo, &labels)?;
    let assignees = logins(api, parsed.list("assignee"))?;
    let request = json!({"title": title, "body": body, "labels": labels, "assignees": assignees});
    let created = api.send("POST", &repo.path("issues"), &request)?;
    say!("{}", string(&created, "html_url")?);
    Ok(())
}

fn changed_text(parsed: &Parsed) -> Outcome<Map<String, Value>> {
    let mut changes = Map::new();
    if let Some(title) = parsed.value("title") {
        changes.insert("title".into(), json!(title));
    }
    if let Some(body) = body(parsed)? {
        changes.insert("body".into(), json!(body));
    }
    Ok(changes)
}

fn edit_labels(api: &Api, issue: &str, parsed: &Parsed) -> Outcome {
    let add = parsed.list("add-label");
    if !add.is_empty() {
        api.send("POST", &format!("{issue}/labels"), &json!({"labels": add}))?;
    }
    for label in parsed.list("remove-label") {
        match api.delete(&format!("{issue}/labels/{}", encode(&label))) {
            // Not on the issue: already the state that was asked for.
            Err(error) if error.status != Some(404) => return Err(error.into()),
            _ => {}
        }
    }
    Ok(())
}

fn edit_assignees(api: &Api, issue: &str, parsed: &Parsed) -> Outcome {
    for (flag, method) in [("add-assignee", "POST"), ("remove-assignee", "DELETE")] {
        let names = logins(api, parsed.list(flag))?;
        if !names.is_empty() {
            api.send(
                method,
                &format!("{issue}/assignees"),
                &json!({"assignees": names}),
            )?;
        }
    }
    Ok(())
}

/// Which of the two command groups was called; they find their target differently.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Issue,
    Pull,
}

/// `gh issue edit` and `gh pr edit`.
pub(super) fn edit(api: &Api, kind: Kind, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &EDIT)?;
    let changes = changed_text(&parsed)?;
    let targets = if kind == Kind::Pull {
        vec![pull_target(api, &parsed)?]
    } else if parsed.positional.is_empty() {
        return fail("requires at least 1 arg(s): an issue number or address");
    } else {
        let targets = parsed.positional.iter().map(|text| target(&parsed, text));
        targets.collect::<Outcome<Vec<_>>>()?
    };
    for (repo, number) in targets {
        require_labels(api, &repo, &parsed.list("add-label"))?;
        let issue = repo.path(&format!("issues/{number}"));
        if let Some(base) = parsed.value("base") {
            api.send(
                "PATCH",
                &repo.path(&format!("pulls/{number}")),
                &json!({"base": base}),
            )?;
        }
        edit_labels(api, &issue, &parsed)?;
        edit_assignees(api, &issue, &parsed)?;
        let current = if changes.is_empty() {
            api.get(&issue)?
        } else {
            api.send("PATCH", &issue, &Value::Object(changes.clone()))?
        };
        say!("{}", string(&current, "html_url")?);
    }
    Ok(())
}

fn own_last_comment(api: &Api, repo: &Repo, number: u64) -> Outcome<Option<u64>> {
    let login = string(&api.get("user")?, "login")?;
    let path = repo.path(&format!("issues/{number}/comments"));
    let mine = api.pages(&path, None, usize::MAX, |entry| {
        entry["user"]["login"] == login.as_str()
    })?;
    Ok(mine.last().and_then(|entry| entry["id"].as_u64()))
}

/// `gh issue comment` and `gh pr comment`.
pub(super) fn comment(api: &Api, kind: Kind, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &COMMENT)?;
    let Some(body) = body(&parsed)? else {
        return fail("`--body` or `--body-file` required when not running interactively");
    };
    let (repo, number) = match kind {
        Kind::Issue => issue_target(&parsed)?,
        Kind::Pull => pull_target(api, &parsed)?,
    };
    let request = json!({"body": body});
    if parsed.switch("edit-last") {
        if let Some(id) = own_last_comment(api, &repo, number)? {
            let path = repo.path(&format!("issues/comments/{id}"));
            say!(
                "{}",
                string(&api.send("PATCH", &path, &request)?, "html_url")?
            );
            return Ok(());
        }
        if !parsed.switch("create-if-none") {
            return fail("no comments found for current user");
        }
    }
    let path = repo.path(&format!("issues/{number}/comments"));
    say!(
        "{}",
        string(&api.send("POST", &path, &request)?, "html_url")?
    );
    Ok(())
}

pub(super) fn close(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &CLOSE)?;
    let reason = match parsed.value("reason").unwrap_or("completed") {
        "completed" => "completed",
        "not planned" => "not_planned",
        other => return fail(format!("invalid argument \"{other}\" for \"--reason\"")),
    };
    let request = json!({"state": "closed", "state_reason": reason});
    set_state(api, &parsed, &request)
}

/// `gh issue reopen` and `gh pr reopen`.
pub(super) fn reopen(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &CLOSE)?;
    set_state(api, &parsed, &json!({"state": "open"}))
}

fn set_state(api: &Api, parsed: &Parsed, request: &Value) -> Outcome {
    let [text] = parsed.positional.as_slice() else {
        return fail("accepts 1 arg(s): an issue or pull request number");
    };
    let (repo, number) = target(parsed, text)?;
    let issue = repo.path(&format!("issues/{number}"));
    if let Some(comment) = parsed.value("comment") {
        api.send(
            "POST",
            &format!("{issue}/comments"),
            &json!({"body": comment}),
        )?;
    }
    api.send("PATCH", &issue, request)?;
    Ok(())
}
