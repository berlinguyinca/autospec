//! Merging, which stays off until the operator switches it on.

use serde_json::json;

use super::api::Api;
use super::args::{Parsed, Spec};
use super::pull_write::delete_head;
use super::repo::pull_target;
use super::{fail, Outcome};

/// States in which `gh` merges without the admin flag. The API would let an administrator's token merge
/// past branch protection without being asked.
const MERGEABLE: &[&str] = &["clean", "unstable", "has_hooks"];

/// Set to `1` by the operator to let this session merge.
const SWITCH: &str = "AUTOSPEC_GH_MERGE";

const MERGE: Spec = Spec {
    values: &["repo|R", "subject|t", "body|b", "match-head-commit"],
    switches: &[
        "squash|s",
        "merge|m",
        "rebase|r",
        "admin",
        "auto",
        "delete-branch|d",
    ],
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
    let chosen = ["squash", "merge", "rebase"]
        .into_iter()
        .filter(|name| parsed.switch(name));
    match chosen.collect::<Vec<_>>().as_slice() {
        [one] => Ok(one),
        _ => fail("exactly one of --merge, --rebase, or --squash is required"),
    }
}

fn may_merge(state: &str, is_admin: bool) -> bool {
    is_admin || MERGEABLE.contains(&state)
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
            return fail(format!(
                "the head is {head}, not {expected}; nothing was merged"
            ));
        }
        if parsed.switch("delete-branch") {
            eprintln!("gh-rest: the branch is not deleted, because the merge comes later");
        }
        api.send(
            "PUT",
            &format!("{path}/ccr/auto_merge"),
            &json!({"merge_method": method}),
        )?;
        return Ok(());
    }
    let state = pull["mergeable_state"].as_str().unwrap_or("unknown");
    if !may_merge(state, parsed.switch("admin")) {
        return fail(format!(
            "the merge state of #{number} is {state}; nothing was merged"
        ));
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

fn is_merge_route(word: &str) -> bool {
    let word = word.to_ascii_lowercase();
    let path = word
        .split('?')
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    path.ends_with("/merges")
        || (path.contains("pulls/") && (path.ends_with("/merge") || path.ends_with("/auto_merge")))
        || word.contains("mergepullrequest")
        || word.contains("enablepullrequestautomerge")
}

/// `gh api` turns into a POST by itself when it gets fields, so on a merge route only a call made
/// of flags known to be harmless counts as a read.
fn is_read(args: &[String]) -> bool {
    const HARMLESS: &[&str] = &[
        "-q",
        "--jq",
        "-i",
        "--include",
        "--silent",
        "-H",
        "--header",
    ];
    let mut words = args.iter().map(String::as_str);
    while let Some(word) = words.next() {
        let fine = match word {
            "-X" | "--method" => words
                .next()
                .is_some_and(|method| method.eq_ignore_ascii_case("get")),
            _ => !word.starts_with('-') || HARMLESS.contains(&word),
        };
        if !fine {
            return false;
        }
    }
    true
}

fn is_merge_call(args: &[String]) -> bool {
    args.iter().any(|word| is_merge_route(word)) && !is_read(args)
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
    fn a_blocked_or_unknown_state_needs_the_admin_flag() {
        assert!(may_merge("clean", false) && may_merge("unstable", false));
        for state in ["blocked", "behind", "dirty", "draft", "unknown"] {
            assert!(
                !may_merge(state, false) && may_merge(state, true),
                "{state}"
            );
        }
    }

    #[test]
    fn recognises_raw_merges_and_leaves_reads_alone() {
        assert!(merges("api -X PUT repos/a/b/pulls/3/merge"));
        assert!(merges("api -XPUT /repos/a/b/pulls/3/merge?x=1"));
        assert!(merges("api --method=put repos/a/b/pulls/3/ccr/auto_merge"));
        assert!(merges("api --method POST repos/a/b/merges"));
        assert!(merges("api repos/a/b/merges -f base=main -f head=x"));
        assert!(merges("api -X=PUT repos/a/b/pulls/3/merge"));
        assert!(merges("api -iXPUT repos/a/b/pulls/3/merge"));
        assert!(merges("api repos/a/b/pulls/3/merge --input body.json"));
        assert!(merges(
            "api graphql -f query=mutation{mergePullRequest(input:{})}"
        ));
        assert!(!merges("api repos/a/b/pulls/3/merge"));
        assert!(!merges("api -X GET repos/a/b/pulls/3/merge -i"));
        assert!(!merges("api -X POST repos/a/b/pulls"));
    }
}
