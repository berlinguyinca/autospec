//! `gh label`, `gh repo view` and `gh auth status`.

use serde_json::{json, Value};

use super::api::{encode, string, Api};
use super::args::{Parsed, Spec};
use super::repo::Repo;
use super::{fail, fields, output, Outcome};

const LABELS: Spec = Spec {
    values: &["repo|R", "limit|L", "search|S", "json", "jq|q"],
    switches: &[],
};
const LABEL: Spec = Spec {
    values: &["repo|R", "color|c", "description|d"],
    switches: &["force|f"],
};
const REPO: Spec = Spec {
    values: &["repo|R", "json", "jq|q"],
    switches: &[],
};

pub(super) fn label_list(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &LABELS)?;
    let repo = Repo::resolve(&parsed)?;
    let wanted = parsed.value("search").unwrap_or_default().to_lowercase();
    let matches = |label: &Value| {
        let text = |key: &str| label[key].as_str().unwrap_or_default().to_lowercase();
        text("name").contains(&wanted) || text("description").contains(&wanted)
    };
    let labels = api.pages(&repo.path("labels"), None, parsed.limit()?, matches)?;
    let names = parsed.list("json");
    if !names.is_empty() {
        let rows = labels
            .iter()
            .map(|raw| output::select(&names, |name| Ok(label_field(raw, name))));
        return output::emit(&Value::Array(rows.collect::<Outcome<Vec<_>>>()?), &parsed);
    }
    for label in &labels {
        let text = |key: &str| label[key].as_str().unwrap_or_default();
        say!(
            "{}\t{}\t#{}",
            text("name"),
            text("description"),
            text("color")
        );
    }
    Ok(())
}

fn label_field(raw: &Value, name: &str) -> Option<Value> {
    match name {
        "name" | "color" | "url" => Some(raw[name].clone()),
        "description" => Some(json!(raw[name].as_str().unwrap_or_default())),
        "id" => Some(raw["node_id"].clone()),
        "isDefault" => Some(raw["default"].clone()),
        _ => None,
    }
}

pub(super) fn label_create(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &LABEL)?;
    let [name] = parsed.positional.as_slice() else {
        return fail("cannot create label: name argument required");
    };
    let repo = Repo::resolve(&parsed)?;
    let mut request = json!({"name": name});
    if let Some(color) = parsed.value("color") {
        request["color"] = json!(color.trim_start_matches('#'));
    }
    if let Some(description) = parsed.value("description") {
        request["description"] = json!(description);
    }
    let error = match api.send("POST", &repo.path("labels"), &request) {
        Ok(_) => return Ok(()),
        Err(error) => error,
    };
    let path = repo.path(&format!("labels/{}", encode(name)));
    if error.status != Some(422) || api.get(&path).is_err() {
        return Err(error.into());
    }
    if !parsed.switch("force") {
        return fail(format!(
            "label with name \"{name}\" already exists; use `--force` to update its color and description"
        ));
    }
    if let Some(changes) = request.as_object_mut() {
        changes.remove("name");
    }
    api.send("PATCH", &path, &request)?;
    Ok(())
}

fn repo_field(raw: &Value, name: &str) -> Option<Value> {
    Some(match name {
        "name" => raw["name"].clone(),
        "nameWithOwner" => raw["full_name"].clone(),
        "owner" => json!({"id": raw["owner"]["node_id"], "login": raw["owner"]["login"]}),
        "url" => raw["html_url"].clone(),
        "sshUrl" => raw["ssh_url"].clone(),
        "description" => json!(raw["description"].as_str().unwrap_or_default()),
        "defaultBranchRef" => json!({"name": raw["default_branch"]}),
        "isPrivate" => raw["private"].clone(),
        "isFork" => raw["fork"].clone(),
        "isArchived" => raw["archived"].clone(),
        "visibility" => json!(fields::upper(&raw["visibility"])),
        "hasIssuesEnabled" => raw["has_issues"].clone(),
        _ => return None,
    })
}

pub(super) fn repo_view(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &REPO)?;
    let repo = match parsed.positional.first() {
        Some(text) => match Repo::parse(text) {
            Some(repo) => repo,
            None => return fail(format!("expected OWNER/NAME, got {text}")),
        },
        None => Repo::resolve(&parsed)?,
    };
    let raw = api.get(&format!("repos/{repo}"))?;
    let names = parsed.list("json");
    if !names.is_empty() {
        let object = output::select(&names, |name| Ok(repo_field(&raw, name)))?;
        return output::emit(&object, &parsed);
    }
    say!("name:\t{repo}");
    say!(
        "description:\t{}",
        raw["description"].as_str().unwrap_or_default()
    );
    Ok(())
}

/// The real command asks GraphQL and calls a working token invalid, so ask who we are instead.
pub(super) fn auth_status(api: &Api) -> Outcome {
    match api.get("user") {
        Ok(user) => {
            say!(
                "github.com\n  - Logged in to github.com account {} (REST API only)",
                string(&user, "login")?
            );
            Ok(())
        }
        Err(error) => fail(format!(
            "You are not logged into any GitHub hosts. {}",
            error.message
        )),
    }
}
