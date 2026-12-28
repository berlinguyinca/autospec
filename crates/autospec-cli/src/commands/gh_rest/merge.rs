//! Merging, which stays off until the operator switches it on.

use serde_json::json;

use super::api::Api;
use super::args::{Parsed, Spec};
use super::pull_write::delete_head;
use super::repo::pull_target;
use super::{fail, Outcome};

/// Set to `1` by the operator to let this session merge.
const SWITCH: &str = "AUTOSPEC_GH_MERGE";

const MERGE: Spec = Spec {
    values: &["repo|R", "subject|t", "body|b", "match-head-commit"],
    switches: &["squash|s", "merge|m", "rebase|r", "admin", "auto", "delete-branch|d"],
};

fn allowed() -> Outcome {
    if std::env::var(SWITCH).is_ok_and(|value| value == "1") {
        return Ok(());
    }
    fail(format!(
        "gh-rest: merging is switched off here, so nothing was merged. Leave the pull request open \
         and report it. Only the operator turns merging on, with {SWITCH}=1 in the environment."
    ))
}

fn method(parsed: &Parsed) -> Outcome<&'static str> {
    let chosen = ["squash", "merge", "rebase"].into_iter().filter(|name| parsed.switch(name));
    match chosen.collect::<Vec<_>>().as_slice() {
        [one] => Ok(one),
        _ => fail("exactly one of --merge, --rebase, or --squash is required"),
    }
}

pub(super) fn merge(api: &Api, args: &[String]) -> Outcome {
    let parsed = Parsed::parse(args, &MERGE)?;
    allowed()?;
    let method = method(&parsed)?;
    let (repo, number) = pull_target(api, &parsed)?;
    let path = repo.path(&format!("pulls/{number}"));
    let pull = api.get(&path)?;
    // Without an expected commit, pin what was just read, so a later push cannot slip in.
    let head = pull["head"]["sha"].as_str().unwrap_or_default();
    let expected = parsed.value("match-head-commit").unwrap_or(head);
    if parsed.switch("auto") {
        if expected != head {
            return fail(format!("the head is {head}, not {expected}; nothing was merged"));
        }
        api.send("PUT", &format!("{path}/ccr/auto_merge"), &json!({"merge_method": method}))?;
        return Ok(());
    }
    let mut request = json!({"merge_method": method, "sha": expected});
    for (flag, key) in [("subject", "commit_title"), ("body", "commit_message")] {
        if let Some(text) = parsed.value(flag) {
            request[key] = json!(text);
        }
    }
    api.send("PUT", &format!("{path}/merge"), &request)?;
    if parsed.switch("delete-branch") {
        delete_head(api, &repo, &pull)?;
    }
    Ok(())
}

fn is_merge_call(args: &[String]) -> bool {
    let route = args.iter().any(|word| {
        let path = word.split('?').next().unwrap_or_default().trim_end_matches('/');
        path.contains("pulls/") && (path.ends_with("/merge") || path.ends_with("/auto_merge"))
            || path.ends_with("/merges")
    });
    // Reading whether a pull request is merged uses the same address.
    let writes = args.iter().any(|word| {
        let word = word.to_ascii_uppercase();
        ["PUT", "POST"].iter().any(|method| {
            word == *method || word == format!("-X{method}") || word == format!("--METHOD={method}")
        })
    });
    route && writes
}

/// The same switch for a merge sent through `gh api`.
pub(super) fn guard_raw_call(args: &[String]) -> Outcome {
    if is_merge_call(args) {
        return allowed();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merges(line: &str) -> bool {
        is_merge_call(&line.split(' ').map(str::to_owned).collect::<Vec<_>>())
    }

    #[test]
    fn recognises_raw_merges_and_leaves_reads_alone() {
        assert!(merges("api -X PUT repos/a/b/pulls/3/merge"));
        assert!(merges("api -XPUT /repos/a/b/pulls/3/merge?x=1"));
        assert!(merges("api --method=put repos/a/b/pulls/3/ccr/auto_merge"));
        assert!(merges("api --method POST repos/a/b/merges"));
        assert!(!merges("api repos/a/b/pulls/3/merge"));
        assert!(!merges("api -X POST repos/a/b/pulls"));
    }
}
