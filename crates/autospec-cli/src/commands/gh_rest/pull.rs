//! `gh pr list`, `gh pr view` and `gh pr diff`.

use serde_json::Value;

use super::api::{encode, Api};
use super::args::{Parsed, Spec};
use super::issue::{print_comments, print_text, search_path};
use super::repo::{head_filter, pull_target, Repo};
use super::{fail, fields, output, pull_fields, Outcome};

const LIST: Spec = Spec {
    values: &[
        "repo|R",
        "state|s",
        "label|l",
        "limit|L",
        "search|S",
        "assignee|a",
        "author|A",
        "head|H",
        "base|B",
        "json",
        "jq|q",
    ],
    switches: &["draft|d"],
};
const VIEW: Spec = Spec {
    values: &["repo|R", "json", "jq|q"],
    switches: &["comments|c"],
};
const DIFF: Spec = Spec {
    values: &["repo|R", "color"],
    switches: &["name-only", "patch"],
};

fn is_labelled(raw: &Value, wanted: &[String]) -> bool {
    let labels = raw["labels"].as_array().into_iter().flatten();
    let names = labels
        .filter_map(|label| label["name"].as_str())
        .collect::<Vec<_>>();
    wanted
        .iter()
        .all(|label| names.iter().any(|name| name.eq_ignore_ascii_case(label)))
}

fn listed(api: &Api, repo: &Repo, state: &str, parsed: &Parsed) -> Outcome<Vec<Value>> {
    let asked = match state {
        "open" | "all" | "closed" => state,
        "merged" => "closed",
        other => return fail(format!("invalid argument \"{other}\" for \"--state\"")),
    };
    let mut path = repo.path(&format!("pulls?state={asked}"));
    if let Some(head) = parsed.value("head") {
        path.push_str(&format!("&head={}", head_filter(repo, head)));
    }
    if let Some(base) = parsed.value("base") {
        path.push_str(&format!("&base={}", encode(base)));
    }
    let (labels, drafts) = (parsed.list("label"), parsed.switch("draft"));
    let keep = |raw: &Value| {
        (state != "merged" || !raw["merged_at"].is_null())
            && (!drafts || raw["draft"] == true)
            && is_labelled(raw, &labels)
    };
    Ok(api.pages(&path, None, parsed.limit()?, keep)?)
}

/// Search answers issues, so each hit is read again as a pull request.
fn searched(api: &Api, repo: &Repo, state: &str, parsed: &Parsed) -> Outcome<Vec<Value>> {
    let path = search_path(repo, "pr", state, parsed)?;
    let drafts = parsed.switch("draft");
    let hits = api.pages(&path, Some("items"), parsed.limit()?, |hit| {
        !drafts || hit["draft"] == true
    })?;
    hits.iter()
        .map(|hit| Ok(api.get(&repo.path(&format!("pulls/{}", hit["number"])))?))
        .collect()
}

pub(super) fn list(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &LIST)?;
    let repo = Repo::resolve(&parsed)?;
    let state = parsed.value("state").unwrap_or("open");
    let search = ["search", "assignee", "author"]
        .iter()
        .any(|flag| parsed.value(flag).is_some());
    let mut pulls = if search {
        searched(api, &repo, state, &parsed)?
    } else {
        listed(api, &repo, state, &parsed)?
    };
    let names = parsed.list("json");
    if names.is_empty() {
        pulls.iter().try_for_each(print_row)?;
        return Ok(());
    }
    if !search && pull_fields::needs_detail(&names) {
        for pull in &mut pulls {
            *pull = api.get(&repo.path(&format!("pulls/{}", pull["number"])))?;
        }
    }
    let rows = pulls
        .iter()
        .map(|raw| output::select(&names, |name| pull_fields::pull(api, &repo, raw, name)));
    output::emit(&Value::Array(rows.collect::<Outcome<Vec<_>>>()?), &parsed)
}

fn shown_state(raw: &Value) -> &'static str {
    match pull_fields::state(raw) {
        "OPEN" if raw["draft"] == true => "DRAFT",
        state => state,
    }
}

fn print_row(raw: &Value) -> Outcome {
    say!(
        "{}\t{}\t{}\t{}\t{}",
        raw["number"],
        raw["title"].as_str().unwrap_or_default(),
        raw["head"]["ref"].as_str().unwrap_or_default(),
        shown_state(raw),
        raw["created_at"].as_str().unwrap_or_default()
    );
    Ok(())
}

pub(super) fn view(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &VIEW)?;
    let (repo, number) = pull_target(api, &parsed)?;
    let raw = api.get(&repo.path(&format!("pulls/{number}")))?;
    let names = parsed.list("json");
    if !names.is_empty() {
        let object = output::select(&names, |name| pull_fields::pull(api, &repo, &raw, name))?;
        return output::emit(&object, &parsed);
    }
    if parsed.switch("comments") {
        print_comments(&fields::comments(api, &repo, &raw["number"])?)?;
    } else {
        print_text(&raw, shown_state(&raw))?;
    }
    Ok(())
}

pub(super) fn diff(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &DIFF)?;
    let (repo, number) = pull_target(api, &parsed)?;
    let path = repo.path(&format!("pulls/{number}"));
    if parsed.switch("name-only") {
        for file in api.pages(&format!("{path}/files"), None, usize::MAX, |_| true)? {
            say!("{}", file["filename"].as_str().unwrap_or_default());
        }
        return Ok(());
    }
    let kind = if parsed.switch("patch") {
        "patch"
    } else {
        "diff"
    };
    output::write(&api.text(&path, &format!("application/vnd.github.{kind}"))?)?;
    Ok(())
}
