//! `gh issue list` and `gh issue view`.

use serde_json::Value;

use super::api::{encode, Api};
use super::args::{Parsed, Spec};
use super::repo::{target, Repo};
use super::{fail, fields, output, Outcome};

const LIST: Spec = Spec {
    values: &[
        "repo|R",
        "state|s",
        "label|l",
        "limit|L",
        "search|S",
        "assignee|a",
        "author|A",
        "json",
        "jq|q",
    ],
    switches: &[],
};
const VIEW: Spec = Spec {
    values: &["repo|R", "json", "jq|q"],
    switches: &["comments|c"],
};

/// `is:` filter terms of the search API for one kind of object.
pub(super) fn search_path(
    repo: &Repo,
    kind: &str,
    state: &str,
    parsed: &Parsed,
) -> Outcome<String> {
    let mut query = format!("repo:{repo} is:{kind}");
    match state {
        "all" => {}
        "open" | "closed" | "merged" => query.push_str(&format!(" is:{state}")),
        other => return fail(format!("invalid argument \"{other}\" for \"--state\"")),
    }
    for label in parsed.list("label") {
        query.push_str(&format!(" label:\"{label}\""));
    }
    for (flag, term) in [
        ("assignee", "assignee"),
        ("author", "author"),
        ("head", "head"),
        ("base", "base"),
    ] {
        if let Some(value) = parsed.value(flag) {
            query.push_str(&format!(" {term}:{value}"));
        }
    }
    let text = parsed.value("search").unwrap_or_default();
    Ok(format!(
        "search/issues?q={}",
        encode(format!("{query} {text}").trim())
    ))
}

fn list_path(repo: &Repo, state: &str, parsed: &Parsed) -> Outcome<String> {
    if !matches!(state, "open" | "closed" | "all") {
        return fail(format!("invalid argument \"{state}\" for \"--state\""));
    }
    let labels = parsed.list("label").join(",");
    let mut path = repo.path(&format!("issues?state={state}&labels={}", encode(&labels)));
    for (flag, key) in [("assignee", "assignee"), ("author", "creator")] {
        if let Some(value) = parsed.value(flag) {
            path.push_str(&format!("&{key}={}", encode(value)));
        }
    }
    Ok(path)
}

pub(super) fn list(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &LIST)?;
    let repo = Repo::resolve(&parsed)?;
    let (state, limit) = (parsed.value("state").unwrap_or("open"), parsed.limit()?);
    // `@me` is understood by the search API only.
    let me = ["assignee", "author"]
        .iter()
        .any(|flag| parsed.value(flag) == Some("@me"));
    let issues = if parsed.value("search").is_some() || me {
        api.pages(
            &search_path(&repo, "issue", state, &parsed)?,
            Some("items"),
            limit,
            |_| true,
        )?
    } else {
        // This endpoint also returns pull requests.
        let path = list_path(&repo, state, &parsed)?;
        api.pages(&path, None, limit, |entry| entry["pull_request"].is_null())?
    };
    let names = parsed.list("json");
    if names.is_empty() {
        issues.iter().try_for_each(print_row)?;
        return Ok(());
    }
    let rows = issues
        .iter()
        .map(|raw| output::select(&names, |name| fields::issue(api, &repo, raw, name)));
    output::emit(&Value::Array(rows.collect::<Outcome<Vec<_>>>()?), &parsed)
}

fn print_row(raw: &Value) -> Outcome {
    say!(
        "{}\t{}\t{}\t{}\t{}",
        raw["number"],
        fields::upper(&raw["state"]),
        raw["title"].as_str().unwrap_or_default(),
        fields::label_names(raw),
        raw["updated_at"].as_str().unwrap_or_default()
    );
    Ok(())
}

pub(super) fn print_text(raw: &Value, state: &str) -> Outcome {
    say!("title:\t{}", raw["title"].as_str().unwrap_or_default());
    say!("state:\t{state}");
    say!(
        "author:\t{}",
        raw["user"]["login"].as_str().unwrap_or_default()
    );
    say!("labels:\t{}", fields::label_names(raw));
    say!("number:\t{}\n--", raw["number"]);
    say!("{}", raw["body"].as_str().unwrap_or_default());
    Ok(())
}

pub(super) fn print_comments(comments: &Value) -> Outcome {
    for comment in comments.as_array().into_iter().flatten() {
        let author = comment["author"]["login"].as_str().unwrap_or_default();
        say!(
            "author:\t{author}\n--\n{}\n--",
            comment["body"].as_str().unwrap_or_default()
        );
    }
    Ok(())
}

pub(super) fn view(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &VIEW)?;
    let [text] = parsed.positional.as_slice() else {
        return fail("accepts 1 arg(s): an issue number or address");
    };
    let (repo, number) = target(&parsed, text)?;
    let raw = api.get(&repo.path(&format!("issues/{number}")))?;
    let names = parsed.list("json");
    if !names.is_empty() {
        let object = output::select(&names, |name| fields::issue(api, &repo, &raw, name))?;
        return output::emit(&object, &parsed);
    }
    if parsed.switch("comments") {
        print_comments(&fields::comments(api, &repo, &raw["number"])?)?;
    } else {
        print_text(&raw, &fields::upper(&raw["state"]))?;
    }
    Ok(())
}
