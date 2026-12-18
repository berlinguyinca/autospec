//! Opt-in conductor authorization. Ordinary autonomous invocations keep
//! their existing operator policy. A scoped run must not widen that policy.
use super::gh_read::run_gh_read_with_retry;
use crate::commands::review_quorum::gate::roadmap::budget;
use crate::commands::review_quorum::gate::roadmap::load;
use std::{path::Path, process::Command};

pub(super) fn scope(root: &Path, repo: &str) -> Result<Option<Vec<u64>>, String> {
    Ok(load(root, repo)?.map(|g| g.issues))
}

pub(super) fn pinned(options: &Options, repo: &str) -> Result<Option<Grant>, String> {
    let current = load(Path::new(&options.repo_dir), repo)?;
    check_pin(
        options.roadmap_id.as_deref(),
        current.as_ref().map(|g| g.id.as_str()),
    )?;
    Ok(current)
}

fn check_pin(started: Option<&str>, current: Option<&str>) -> Result<(), String> {
    if started != current {
        return Err(
            "roadmap authorization changed. Restart with the approved checkout and scope".into(),
        );
    }
    Ok(())
}

#[test]
fn roadmap_conductor_stops_on_grant_replacement_or_loss() {
    assert!(check_pin(Some("first"), Some("replacement")).is_err());
    assert!(check_pin(Some("first"), None).is_err());
    assert!(check_pin(None, Some("first")).is_err());
    assert!(check_pin(Some("first"), Some("first")).is_ok());
    assert!(check_pin(None, None).is_ok());
}

fn read(args: &[&str]) -> Result<serde_json::Value, String> {
    let output = run_gh_read_with_retry(args, "read roadmap evidence").map_err(|e| e.message)?;
    serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
}

mod acceptance;
mod admission;
use super::{CommandFailure, Options, RunLayout};
use crate::commands::review_quorum::gate::{
    self,
    roadmap::{save, Grant},
};
pub(super) use acceptance::finish;
pub(super) use admission::{inventory, verify_issue};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const HELP:&str="autospec autonomous roadmap preflight|authorize --repo OWNER/REPO --repo-dir PATH --issues 12,16-19 --budget-tokens N [--mode supervised|merge|deploy] [--workflow release.yml] [--acceptance-check /absolute/path] [--repair-limit 0..3]
autospec autonomous roadmap audit --repo OWNER/REPO --repo-dir PATH --issues 12,16-19
autospec autonomous roadmap status|revoke --repo OWNER/REPO --repo-dir PATH
Authorize and revoke require interactive confirmation. Grants expire after seven days. Start using autospec autonomous start in the same checkout.";

fn issue_set(raw: &str) -> Result<Vec<u64>, String> {
    let mut out = BTreeSet::new();
    for part in raw.split(',') {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let start = a.parse::<u64>().map_err(|_| "invalid issue number")?;
        let end = b.parse::<u64>().map_err(|_| "invalid issue number")?;
        if start == 0 || end < start || end - start >= 1000 {
            return Err("invalid issue range".into());
        }
        out.extend(start..=end);
        if out.len() > 1000 {
            return Err("select at most 1000 issues".into());
        }
    }
    Ok(out.into_iter().collect())
}

pub(super) fn origin(root: &Path, repo: &str) -> Result<(), String> {
    let (host, owner, name) = gate::parse_repo(repo)?;
    if host != "github.com"
        || repo.matches('/').count() != 1
        || [owner.as_str(), name.as_str()]
            .iter()
            .any(|s| matches!(*s, "." | ".."))
    {
        return Err("expected GitHub OWNER/REPO".into());
    }
    let git = |args: &[&str]| -> Result<String, String> {
        let out = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err("cannot read origin or checkout".into());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().into())
    };
    if Path::new(&git(&["rev-parse", "--show-toplevel"])?)
        .canonicalize()
        .map_err(|e| e.to_string())?
        != root
    {
        return Err("use the root of the checkout".into());
    }
    for args in [
        &["remote", "get-url", "--all", "origin"][..],
        &["remote", "get-url", "--push", "--all", "origin"][..],
    ] {
        let url = git(args)?;
        if ![
            "git@github.com:",
            "https://github.com/",
            "ssh://git@github.com/",
        ]
        .iter()
        .any(|prefix| {
            url.trim_end_matches(".git")
                .eq_ignore_ascii_case(&format!("{prefix}{repo}"))
        }) {
            return Err("fetch and push origins must match the requested repository".into());
        }
    }
    Ok(())
}

fn parse_grant(args: &[String]) -> Result<Grant, String> {
    let mut values = BTreeMap::new();
    for pair in args.chunks(2) {
        if pair.len() != 2
            || !matches!(
                pair[0].as_str(),
                "--repo"
                    | "--repo-dir"
                    | "--mode"
                    | "--issues"
                    | "--budget-tokens"
                    | "--workflow"
                    | "--acceptance-check"
                    | "--repair-limit"
            )
            || values.insert(pair[0].as_str(), pair[1].as_str()).is_some()
        {
            return Err(format!(
                "unknown, missing or repeated roadmap option {}",
                pair[0]
            ));
        }
    }
    let repo = values
        .get("--repo")
        .ok_or("--repo is required")?
        .to_string();
    let root = Path::new(values.get("--repo-dir").unwrap_or(&"."))
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let mode = values.get("--mode").unwrap_or(&"supervised").to_string();
    let workflow = values.get("--workflow").map(|s| s.to_string());
    if !matches!(mode.as_str(), "supervised" | "merge" | "deploy")
        || (mode == "deploy") != workflow.is_some()
        || workflow.as_ref().is_some_and(|w| {
            w.starts_with(['-', '.'])
                || !(w.ends_with(".yml") || w.ends_with(".yaml"))
                || !w
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        })
    {
        return Err(
            "choose supervised, merge or deploy. Only deploy requires a workflow filename".into(),
        );
    }
    let issues = values
        .get("--issues")
        .map(|v| issue_set(v))
        .transpose()?
        .unwrap_or_default();
    let budget = values
        .get("--budget-tokens")
        .unwrap_or(&"0")
        .parse()
        .map_err(|_| "invalid token budget")?;
    let repair_limit = values
        .get("--repair-limit")
        .unwrap_or(&"0")
        .parse::<u8>()
        .map_err(|_| "invalid repair limit")?;
    let check = values.get("--acceptance-check").map(PathBuf::from);
    if mode == "deploy" && check.is_none() {
        return Err("deployment requires an independent acceptance check".into());
    }
    if repair_limit > 3 || (repair_limit > 0 && (mode == "supervised" || check.is_none())) {
        return Err("repairs require a check, merge permission and a limit of 1 to 3".into());
    }
    let check_digest = check.as_deref().map(|p| check_hash(p, &root)).transpose()?;
    let expires = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs()
        + 7 * 86400;
    Ok(Grant {
        repo,
        root,
        mode,
        issues,
        budget,
        reserve: super::resilience::dispatch_limits(&Options::default())
            .map_err(|e| super::command_error(super::resilience_admission_error(e)))?
            .2,
        workflow,
        expires,
        id: String::new(),
        check,
        check_digest,
        repair_limit,
    })
}

fn check_hash(path: &Path, root: &Path) -> Result<String, String> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !path.is_absolute()
        || !meta.is_file()
        || meta.uid() != nix::unistd::Uid::current().as_raw()
        || meta.mode() & 0o122 != 0o100
        || path
            .canonicalize()
            .map_err(|e| e.to_string())?
            .starts_with(root)
    {
        return Err(
            "acceptance check must be a private owner-controlled executable outside the checkout"
                .into(),
        );
    }
    Ok(autospec_core::autonomous::review_quorum::sha256_hex(
        &fs::read(path).map_err(|e| e.to_string())?,
    ))
}

fn confirm(action: &str, g: &Grant) -> Result<(), String> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        return Err("operator confirmation requires a terminal".into());
    }
    let phrase = format!("{action} {} {}", g.repo, g.mode);
    eprintln!(
        "Checkout {}. Scope {:?}. Token ceiling {}. Reserve {} per model call. Type {phrase} to confirm.",
        g.root.display(),
        g.issues,
        g.budget, g.reserve
    );
    eprintln!(
        "Workflow {:?}. Acceptance check {:?}. Repair limit {}. Expiry {} UTC epoch seconds.",
        g.workflow, g.check, g.repair_limit, g.expires
    );
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.trim() != phrase {
        return Err("no changes made".into());
    }
    Ok(())
}

pub(super) fn cli(args: &[String]) -> Result<(), CommandFailure> {
    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return Ok(());
    }
    execute(args).map_err(CommandFailure::diagnostic)
}
fn execute(args: &[String]) -> Result<(), String> {
    let mut g = parse_grant(&args[1..])?;
    match args[0].as_str() {
        "status" => {
            println!("{}", json!({"authorization":load(&g.root,&g.repo)?}));
            return Ok(());
        }
        "revoke" => {
            let mut active = load(&g.root, &g.repo)?.ok_or("no active authorization")?;
            confirm("revoke", &active)?;
            active.mode = "revoked".into();
            return save(active);
        }
        "audit" => {
            if g.issues.is_empty() {
                return Err("provide --issues".into());
            }
            origin(&g.root, &g.repo)?;
            let branch = super::gh_default_branch(&g.repo)?;
            acceptance::prove_merges(&g, &branch)?;
            println!(
                "{}",
                json!({"merged":g.issues, "base":branch, "repo":g.repo})
            );
            return Ok(());
        }
        "authorize" | "preflight" => {}
        _ => return Err(HELP.into()),
    }
    if g.issues.is_empty() || g.budget == 0 {
        return Err("provide --issues and a positive --budget-tokens limit".into());
    }
    origin(&g.root, &g.repo)?;
    let active = load(&g.root, &g.repo).ok().flatten();
    let current = active.as_ref().is_some_and(|a| {
        a.mode == g.mode
            && a.budget == g.budget
            && a.reserve == g.reserve
            && a.issues == g.issues
            && a.check_digest == g.check_digest
            && a.workflow == g.workflow
            && a.repair_limit == g.repair_limit
    });
    let facts = if current && args[0] == "preflight" {
        preflight(active.as_ref().ok_or("roadmap authorization unavailable")?)?
    } else {
        preflight(&g)?
    };
    println!(
        "{}",
        json!({"authorization_matches":current,"checks":facts,"scope":g.issues,"mode":g.mode,"budget_tokens":g.budget})
    );
    if facts["ready"] != true {
        return Err("roadmap prerequisites failed".into());
    }
    if args[0] == "authorize" {
        confirm("authorize", &g)?;
        g.root = g.root.canonicalize().map_err(|e| e.to_string())?;
        save(g)?;
        println!("Authorization stored. Start the conductor in this checkout.");
    }
    Ok(())
}

fn owned_drafts(
    g: &Grant,
    options: &Options,
    layout: &RunLayout,
    inventory: &[Value],
    branch: &str,
) -> Result<Vec<u64>, String> {
    if g.id.is_empty() {
        return Ok(Vec::new());
    }
    let scope = super::foreground_scope(options, layout);
    let canonical = super::foreground_state_path(layout, scope);
    let mut paths = vec![canonical.clone()];
    paths.extend((0..3).map(|n| canonical.with_extension(format!("worker-{n}.json"))));
    let mut recovered = Vec::new();
    for path in paths {
        let Some(lease) = super::read_claim_acquisition_receipt(&path)? else {
            continue;
        };
        if !inventory.iter().any(|item| {
            item["issue"] == lease.issue
                && item["queue_blockers"] == json!(["pull request blocked"])
        }) {
            continue;
        }
        if super::load_foreground_state(&path, layout, scope)?.selected_issue() != Some(lease.issue)
        {
            continue;
        }
        if super::executor_bridge::recoverable_draft(
            &layout.state_dir.join("executor"),
            &lease,
            g,
            branch,
        )? && crate::commands::claim::recover_for_conductor(&g.repo, lease.issue, &lease)
            .map_err(super::command_error)?
            .is_some()
        {
            recovered.push(lease.issue);
        }
    }
    Ok(recovered)
}

fn preflight(g: &Grant) -> Result<Value, String> {
    let repo = &g.repo;
    let mut blockers = Vec::new();
    let details = read(&[
        "repo",
        "view",
        repo,
        "--json",
        "viewerPermission,defaultBranchRef,nameWithOwner",
    ])?;
    if !details["nameWithOwner"]
        .as_str()
        .is_some_and(|s| s.eq_ignore_ascii_case(repo))
        || !matches!(
            details["viewerPermission"].as_str(),
            Some("ADMIN" | "MAINTAIN" | "WRITE")
        )
    {
        blockers.push("repository identity or write permission is missing".to_string());
    }
    let branch = details["defaultBranchRef"]["name"]
        .as_str()
        .ok_or("no default branch")?;
    let options = Options {
        repo: g.repo.clone(),
        budget_tokens: Some(g.budget),
        repo_dir: g.root.to_str().ok_or("invalid checkout path")?.to_owned(),
        ..Options::default()
    };
    let config = super::load_autonomous_config(&options.repo_dir)?;
    let layout = RunLayout::new(&options)?;
    let health = super::load_main_health(&layout, &options, &config)?;
    if health.branch != branch
        || health.outcome != super::MainlineHealthOutcome::Continue
        || health.evidence.is_empty()
    {
        blockers.push(format!(
            "CI on {branch} has no verified green baseline ({})",
            health.diagnostic.as_str()
        ));
    }
    let policy = gate::trusted(
        &g.root,
        None,
        &gate::base_for(Some(repo), &gate::Gh::default()),
    );
    if !policy.problems.is_empty() {
        blockers.push("cannot establish trusted review policy".into())
    }
    if policy.key_file.is_some() && g.mode != "supervised" {
        blockers.push("existing external signing policy requires its own attested report".into());
    }
    if let Some(path) = &g.check {
        if Some(check_hash(path, &g.root)?) != g.check_digest {
            return Err("acceptance check changed".into());
        }
    }
    if let Some(workflow) = &g.workflow {
        let state = read(&["api", &format!("repos/{repo}/actions/workflows/{workflow}")])?;
        if state["state"] != "active" {
            blockers.push("deployment workflow inactive".into())
        }
    }
    let reviewers = match super::executor_bridge::roadmap_review_preflight(&g.root) {
        Ok(info) => Some(info),
        Err(reason) => {
            blockers.push(reason);
            None
        }
    };
    let inventory = admission::inventory(repo, &g.issues, branch)?;
    let (eligible, impact) = admission::dependency_summary(&inventory)?;
    let recovering = owned_drafts(g, &options, &layout, &inventory, branch)?;
    if !inventory.iter().any(|i| i["queue_eligible"] == true)
        && recovering.is_empty()
        && inventory.iter().any(|i| i["state"] != "CLOSED")
    {
        blockers
            .push("no open issue is admitted. Inspect dependency_impact and queue_blockers".into());
    }
    let diagnostic = |err| super::command_error(super::resilience_admission_error(err));
    let mut spent = super::resilience::spend_status(repo).map_err(diagnostic)?;
    let (tokens, issues, _) = super::resilience::dispatch_limits(&options).map_err(diagnostic)?;
    let reserve = g.reserve;
    if reserve == 0 {
        return Err("roadmap requires a positive token reservation".into());
    }
    let ledger = spent.tokens;
    let active = if g.id.is_empty() {
        load(&g.root, repo).ok().flatten()
    } else {
        Some(g.clone())
    };
    let reserved = active
        .as_ref()
        .map(budget::charged)
        .transpose()?
        .unwrap_or(0);
    spent.tokens = ledger.saturating_add(reserved);
    let parallel = std::env::var("AUTOSPEC_AUTONOMOUS_PARALLEL").as_deref() == Ok("1");
    let remaining = tokens.saturating_sub(spent.tokens);
    let slots = super::scheduling::width(&spent, (tokens, issues, reserve)).min(if parallel {
        3
    } else {
        1
    });
    if slots == 0 && inventory.iter().any(|item| item["state"] == "OPEN") {
        blockers.push("remaining lifetime budget cannot fund another worker".into());
    }
    let capacity = json!({"ledger_tokens":ledger,"reserved_tokens":reserved,"remaining_tokens":remaining,
        "parallel":parallel,"worker_slots":slots,"parallel_reserve_tokens":reserve,
        "charged_issues":spent.budget_issues,"issue_limit":issues});
    let status = Command::new("git")
        .current_dir(&g.root)
        .args(["status", "--porcelain", "--untracked-files=normal"])
        .output()
        .map_err(|e| e.to_string())?;
    if !status.status.success() || !status.stdout.is_empty() {
        blockers.push("use a clean dedicated checkout".into())
    }
    let private = gate::default_state_root()?;
    if private.starts_with(&g.root)
        || private.exists()
            && fs::metadata(&private)
                .map_err(|e| e.to_string())?
                .permissions()
                .readonly()
    {
        blockers.push("private conductor state unavailable".into())
    }
    Ok(
        json!({"ready":blockers.is_empty(),"blockers":blockers,"permission":details["viewerPermission"],
        "base":branch,"checks":health.evidence.len(),"review":reviewers,"pull_requests":inventory,
        "eligible_issues":eligible,"dependency_impact":impact,"recovering_drafts":recovering,
        "budget_tokens":g.budget,"mode":g.mode,"capacity":capacity,"per_issue_average":remaining / (g.issues.len() as u64)}),
    )
}

pub(super) fn before_launch(options: &mut Options) -> Result<(), String> {
    let repo = super::resolve_repo(options);
    let root = Path::new(&options.repo_dir);
    let Some(g) = load(root, &repo)? else {
        return Ok(());
    };
    origin(&g.root, &g.repo)?;
    if options.issue.is_some_and(|n| !g.issues.contains(&n))
        || options.budget_tokens.is_some_and(|b| b != g.budget)
    {
        return Err(
            "requested issue or token ceiling does not match the roadmap authorization".into(),
        );
    }
    options.budget_tokens.get_or_insert(g.budget);
    options.roadmap_id = Some(g.id.clone());
    if g.mode != "supervised" {
        gate::roadmap_key(root, &repo, g.issues[0])?.ok_or("missing roadmap signer")?;
    }
    let mut requested = g.clone();
    requested.budget = options.budget_tokens.unwrap_or(g.budget);
    let checks = preflight(&requested)?;
    if checks["ready"] != true {
        return Err(format!("roadmap preflight failed: {}", checks["blockers"]));
    }
    Ok(())
}

#[test]
fn roadmap_cli_requires_explicit_bounded_authority() {
    assert_eq!(issue_set("7,5-8,2").unwrap(), [2, 5, 6, 7, 8]);
    for bad in ["", "0", "7-", "8-2", "1-1001", "7,", "1-1000,1001"] {
        assert!(issue_set(bad).is_err());
    }
    let parse = |suffix: &str| {
        parse_grant(
            &format!("--repo org/repo {suffix}")
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(parse("").unwrap().mode, "supervised");
    for bad in [
        "--mode admin",
        "--mode deploy",
        "--mode deploy --workflow ship.yml",
        "--mode merge --workflow ship.yml",
        "--mode merge --mode deploy",
        "--repair-limit 1",
        "--repair-limit 4",
        "--issues",
        "--repo other/repo",
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
}
