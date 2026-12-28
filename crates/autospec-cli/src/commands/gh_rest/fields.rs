//! REST objects as the `--json` fields of `gh issue`.

use serde_json::{json, Value};

use super::api::Api;
use super::repo::Repo;
use super::Outcome;

pub(super) fn upper(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_uppercase()
}

fn or_empty(value: &Value) -> Value {
    if value.is_null() {
        json!("")
    } else {
        value.clone()
    }
}

pub(super) fn user(value: &Value) -> Value {
    if value.is_null() {
        return Value::Null;
    }
    json!({"login": value["login"], "id": value["node_id"], "is_bot": value["type"] == "Bot"})
}

fn list(value: &Value, map: impl Fn(&Value) -> Value) -> Value {
    value.as_array().into_iter().flatten().map(map).collect()
}

fn label(value: &Value) -> Value {
    json!({
        "id": value["node_id"], "name": value["name"], "color": value["color"],
        "description": or_empty(&value["description"]),
    })
}

fn milestone(value: &Value) -> Value {
    if value.is_null() {
        return Value::Null;
    }
    json!({"number": value["number"], "title": value["title"], "dueOn": value["due_on"]})
}

pub(super) fn comments(api: &Api, repo: &Repo, number: &Value) -> Outcome<Value> {
    let path = repo.path(&format!("issues/{number}/comments"));
    let found = api.pages(&path, None, usize::MAX, |_| true)?;
    Ok(list(&Value::Array(found), |comment| {
        json!({
            "id": comment["node_id"], "author": user(&comment["user"]), "body": comment["body"],
            "createdAt": comment["created_at"], "url": comment["html_url"],
            "authorAssociation": comment["author_association"],
        })
    }))
}

/// Fields that issues and pull requests share.
pub(super) fn common(api: &Api, repo: &Repo, raw: &Value, name: &str) -> Outcome<Option<Value>> {
    Ok(Some(match name {
        "number" | "title" => raw[name].clone(),
        "body" => or_empty(&raw["body"]),
        "url" => raw["html_url"].clone(),
        "id" => raw["node_id"].clone(),
        "author" => user(&raw["user"]),
        "labels" => list(&raw["labels"], label),
        "assignees" => list(&raw["assignees"], user),
        "milestone" => milestone(&raw["milestone"]),
        "createdAt" => raw["created_at"].clone(),
        "updatedAt" => raw["updated_at"].clone(),
        "closedAt" => raw["closed_at"].clone(),
        "closed" => json!(raw["state"] == "closed"),
        "comments" => comments(api, repo, &raw["number"])?,
        _ => return Ok(None),
    }))
}

pub(super) fn issue(api: &Api, repo: &Repo, raw: &Value, name: &str) -> Outcome<Option<Value>> {
    match name {
        "state" => Ok(Some(json!(upper(&raw["state"])))),
        "stateReason" => Ok(Some(json!(upper(&raw["state_reason"])))),
        _ => common(api, repo, raw, name),
    }
}

pub(super) fn label_names(raw: &Value) -> String {
    let labels = raw["labels"].as_array().into_iter().flatten();
    let names = labels.filter_map(|label| label["name"].as_str());
    names.collect::<Vec<_>>().join(", ")
}
