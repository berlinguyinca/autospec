//! The merge gate's side of the head-bound review quorum: may `promote-pr` trust
//! `review-quorum.json`?
//!
//! Who decides that the quorum is REQUIRED must not be the PR being promoted, so the
//! requirement comes only from TRUSTED sources: the operator's own config
//! (`~/.autospec/autospec.yml`, or `--operator-config`) and the default branch's copy of
//! `.autospec/autospec.yml` as the FORGE serves it for the repository's default branch, fetched
//! fresh at gate time (`gh api`, explicit `--repo`, never a local `refs/remotes/*`, which a
//! worker with `.git` write access can move with `git update-ref`). The checkout under review
//! may only ADD a requirement, never remove one. A trusted source that exists but cannot be
//! read or parsed, or a default branch that cannot be fetched, means "required" (fail closed).
//! In `strict` mode (the merge path) "no trusted source states a policy" is also "required":
//! only an explicit `review_quorum: {required: false}` opts out.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use autospec_core::autonomous::review_quorum::{
    canonical_commit, canonical_target, hmac_sha256_hex, report_attestation_message,
};
use yaml_edit::Document;

use super::herdr;
#[path = "roadmap.rs"]
pub(crate) mod roadmap;
pub(crate) use roadmap::{roadmap_access, roadmap_key};

pub const REPORT_SOURCE: &str = "head-bound-review-quorum";
const DEFAULT_MAX_AGE_SECONDS: u64 = 900;
const MAX_FUTURE_SKEW_SECONDS: u64 = 60;

/// What one YAML source says about the quorum.
#[derive(Debug, Default, PartialEq)]
pub struct Opinion {
    pub required: bool,
    pub key_file: Option<String>,
    pub max_age: Option<u64>,
    pub herdr_enabled: bool,
    /// The source has a `review_quorum` key at all (a stated policy, either way).
    pub stated: bool,
}

fn plain_scalar(node: &yaml_edit::YamlNode) -> Option<String> {
    let scalar = node.as_scalar()?;
    (!scalar.is_quoted()).then(|| herdr::ws(&scalar.value()).to_string())
}

fn is_explicit_false(node: &yaml_edit::YamlNode) -> bool {
    matches!(
        plain_scalar(node).as_deref(),
        Some("false" | "False" | "FALSE")
    )
}

/// Read `review_quorum:` and `herdr:` out of a YAML document with a real YAML parser.
/// Anything under `review_quorum` other than an explicit `required: false` (or a bare
/// `review_quorum: false`) makes the quorum required: `"true"`, `yes`, `True`, an inline map,
/// a missing `required`, a duplicate key, a null.
pub fn read_opinion(text: &str) -> Result<Opinion, String> {
    let blank = text.lines().all(|l| {
        let t = herdr::ws(l);
        t.is_empty() || t.starts_with('#') || t == "---"
    });
    if blank {
        return Ok(Opinion::default());
    }
    // A trusted file the parser might half-read is "required", not "opted out": tabs (even as
    // a separator), unbalanced flow brackets and stray closers are refused outright.
    if text.contains('\t') {
        return Err("tabs are not allowed in a trusted config".to_string());
    }
    for (open, close) in [('{', '}'), ('[', ']')] {
        if text.matches(open).count() != text.matches(close).count() {
            return Err(format!("unbalanced `{open}{close}` in a trusted config"));
        }
    }
    let parsed = yaml_edit::YamlFile::parse(text);
    if !parsed.errors().is_empty() {
        return Err(format!("not valid YAML: {}", parsed.errors().join("; ")));
    }
    let doc: Document = text.parse().map_err(|e| format!("not valid YAML: {e:?}"))?;
    let map = doc
        .as_mapping()
        .ok_or("the top level of the config is not a mapping")?;
    let mut op = Opinion::default();
    let entries: Vec<_> = map.find_all_entries_by_key("review_quorum").collect();
    // `stated` means the source carries the KEY. It used to be
    // `!entries.is_empty() || text.contains("review_quorum")`, which folded in a
    // raw substring test over the whole file: a comment, a value, or a nested
    // key under something else all counted as the operator stating a policy.
    //
    // The substring is not redundant with the key test — it answers a different
    // question — and the assume-the-worst rule below is what handles a mention
    // that is not a key. Keeping both meant two places decided the same thing by
    // different means, and only their agreement kept the opt-out path closed.
    op.stated = !entries.is_empty();
    if entries.len() > 1 {
        op.required = true;
    }
    if let Some(entry) = entries.first() {
        match entry.value_node() {
            None => op.required = true,
            Some(node) if node.as_mapping().is_none() => op.required |= !is_explicit_false(&node),
            Some(node) => {
                let block = node.as_mapping().ok_or("review_quorum is not a mapping")?;
                let flags: Vec<_> = block.find_all_entries_by_key("required").collect();
                op.required |= !(flags.len() == 1
                    && flags[0].value_node().is_some_and(|n| is_explicit_false(&n)));
                let single = |key: &str| -> Result<Option<String>, String> {
                    let found: Vec<_> = block.find_all_entries_by_key(key).collect();
                    match found.as_slice() {
                        [] => Ok(None),
                        [one] => one
                            .value_node()
                            .and_then(|n| n.as_scalar().map(|s| s.as_string()))
                            .map(Some)
                            .ok_or_else(|| format!("review_quorum.{key} must be a scalar")),
                        _ => Err(format!("review_quorum.{key} is duplicated")),
                    }
                };
                op.key_file = single("attestation_key_file")?.filter(|s| !s.is_empty());
                op.max_age = single("max_report_age_seconds")?
                    .map(|v| {
                        herdr::ws(&v)
                            .parse::<u64>()
                            .ok()
                            .filter(|n| (1..=604_800).contains(n))
                            .ok_or("review_quorum.max_report_age_seconds must be 1..604800")
                    })
                    .transpose()?;
            }
        }
    }
    // A lenient parser can read garbage as "no such key": if the name is in the
    // text but not a key we found, assume the worst. This is the only place a
    // stray mention is handled, and it makes the source `required` — so a mention
    // can never reach the opt-out branch in `verify`, which needs `!required`.
    // Pinned by `a_mention_that_is_not_a_key_is_required_not_opted_out`.
    if entries.is_empty() && text.contains("review_quorum") {
        op.required = true;
    }
    // ONE parser decides whether Herdr is enabled: the strict reader `herdr` itself uses. A
    // `herdr:` block it cannot read is treated as enabled (fail closed), never as absent.
    op.herdr_enabled = match herdr::parse_config(text) {
        Ok(cfg) => cfg.enabled,
        Err(_) => true,
    };
    // Live re-evaluation against Herdr is part of the requirement once the operator enabled it.
    op.required = op.required || op.herdr_enabled;
    Ok(op)
}

pub fn home_dir() -> Option<PathBuf> {
    nix::unistd::User::from_uid(nix::unistd::Uid::current())
        .ok()
        .flatten()
        .map(|u| u.dir)
}

/// The operator's config: under `$HOME` when it is set (the same file the shell scripts read,
/// so the two cannot disagree), else under the passwd home.
pub fn default_operator_config() -> Option<PathBuf> {
    // Release builds read the passwd home only: a process environment is not a trust anchor.
    // Debug builds (the test harness) also honor `$HOME` so fixtures can state a policy.
    let env_home = cfg!(debug_assertions)
        .then(|| std::env::var_os("HOME").map(PathBuf::from))
        .flatten()
        .filter(|h| h.is_absolute());
    env_home
        .or_else(home_dir)
        .map(|h| h.join(".autospec/autospec.yml"))
}

/// The operator's state directory root (outside every repository and worktree).
pub fn default_state_root() -> Result<PathBuf, String> {
    home_dir()
        .map(|h| h.join(".autospec/state"))
        .ok_or_else(|| {
            "cannot find the operator's home directory; pass --state-dir/--scratch-dir".to_string()
        })
}

/// Why something the gate needed could not be determined.
///
/// The distinction used to be re-derived after the fact by testing message text:
/// a `transient` closure asked whether a reason *contained* `"cannot run gh"` or
/// started with `"default branch config of "`. That inverts the information — the
/// code knows at the failure whether `gh` could not be reached or the operator
/// refused the merge, and then throws the answer away and reconstructs it from
/// prose. A reworded message silently changes the retry decision, and a message
/// that happens to contain one of those phrases classifies as a transport
/// failure when it is a policy refusal.
///
/// The class is now decided once, where the failure happens, and carried with the
/// problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureClass {
    /// The check could not be performed: `gh` did not run, the forge did not
    /// answer, a file could not be opened. Retrying may succeed, so the gate
    /// reports `retry` rather than a verdict.
    Transport,
    /// The check ran and the answer is no: a malformed config, a missing report,
    /// a stale attestation. Retrying changes nothing.
    Policy,
}

/// A problem with a trusted source, classified at the point it was found.
#[derive(Debug, Clone)]
pub struct SourceProblem {
    pub class: FailureClass,
    pub message: String,
}

impl SourceProblem {
    fn transport(message: impl Into<String>) -> Self {
        Self {
            class: FailureClass::Transport,
            message: message.into(),
        }
    }

    fn policy(message: impl Into<String>) -> Self {
        Self {
            class: FailureClass::Policy,
            message: message.into(),
        }
    }

    /// Whether a retry could plausibly clear this problem.
    fn is_transient(&self) -> bool {
        self.class == FailureClass::Transport
    }

    /// Whether a reason already covers this situation. Compared on the whole
    /// message rather than on a phrase found inside it, so a reason that merely
    /// mentions the same words does not suppress a different problem.
    fn covers(&self, other: &Self) -> bool {
        self.message == other.message
    }
}

impl PartialEq for SourceProblem {
    fn eq(&self, other: &Self) -> bool {
        self.message == other.message
    }
}

impl std::fmt::Display for SourceProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// The wire format of a reason is its message and nothing else. The class is
/// internal: a caller reading `reasons` from the JSON sees the same array of
/// strings it always did, and cannot branch on the class by parsing prose.
impl serde::Serialize for SourceProblem {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.message)
    }
}

enum Source {
    /// No such source (or no file in it): it has no opinion.
    Absent,
    Text(String),
    /// It exists but cannot be read: treated as "required". The class says
    /// whether a retry could clear it.
    Unreadable(SourceProblem),
}

fn read_operator(path: &Path) -> Source {
    match fs::read_to_string(path) {
        Ok(text) => Source::Text(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Source::Absent,
        // An unreadable operator config is a local file problem, not a forge
        // outage: retrying will not make it readable.
        Err(e) => Source::Unreadable(SourceProblem::policy(format!(
            "operator config {}: {e}",
            path.display()
        ))),
    }
}

/// How to run `gh`. Every call is scrubbed: `GH_HOST`, `GH_REPO`, `GH_CONFIG_DIR`, the
/// enterprise token variables and every `GIT_*` variable are removed so the process
/// environment cannot re-point the query at another host or repository; `GH_TOKEN` /
/// `GITHUB_TOKEN` pass through unchanged because they are how `gh` authenticates here. The
/// repository and host always come from the explicit `--repo`.
#[derive(Clone, Default, Debug)]
pub struct Gh {
    pub program: Option<PathBuf>,
    pub env: Vec<(std::ffi::OsString, std::ffi::OsString)>,
}

pub fn gh_cmd(gh: &Gh) -> Command {
    let mut cmd = Command::new(gh.program.as_deref().unwrap_or(Path::new("gh")));
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy();
        if n.starts_with("GIT_")
            || matches!(
                n.as_ref(),
                "GH_HOST"
                    | "GH_REPO"
                    | "GH_CONFIG_DIR"
                    | "GH_ENTERPRISE_TOKEN"
                    | "GITHUB_ENTERPRISE_TOKEN"
            )
        {
            cmd.env_remove(&name);
        }
    }
    cmd.envs(gh.env.iter().map(|(k, v)| (k, v)));
    cmd
}

/// Where the default branch's copy of the config is read from.
#[derive(Debug, Clone)]
pub enum Base {
    /// No PR/repo context at all (e.g. `--write-report`): the base has no opinion here.
    None,
    /// `host`, `owner`, `name` of the repository, from the caller's explicit `--repo`.
    Forge {
        host: String,
        owner: String,
        name: String,
        gh: Gh,
    },
    /// The base cannot be established: treated as "required", with the class
    /// saying whether a retry could clear it.
    Unavailable(SourceProblem),
}

/// `OWNER/REPO` or `HOST/OWNER/REPO` (the forms `gh --repo` accepts).
pub fn parse_repo(repo: &str) -> Result<(String, String, String), String> {
    let part_ok = |p: &str| {
        !p.is_empty()
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    let parts: Vec<&str> = repo.split('/').collect();
    let (host, owner, name) = match parts.as_slice() {
        [o, n] => ("github.com", *o, *n),
        [h, o, n] => (*h, *o, *n),
        _ => return Err("--repo must be OWNER/REPO".to_string()),
    };
    if [host, owner, name].iter().all(|p| part_ok(p)) {
        Ok((host.to_string(), owner.to_string(), name.to_string()))
    } else {
        Err("--repo must be OWNER/REPO".to_string())
    }
}

pub fn base_for(repo: Option<&str>, gh: &Gh) -> Base {
    match repo.map(parse_repo) {
        Some(Ok((host, owner, name))) => Base::Forge {
            host,
            owner,
            name,
            gh: gh.clone(),
        },
        // A malformed `--repo` is a caller error; retrying the same argument
        // will not make it parse.
        Some(Err(e)) => Base::Unavailable(SourceProblem::policy(e)),
        None => Base::Unavailable(SourceProblem::policy(
            "cannot fetch the default branch's config: pass --repo OWNER/REPO".to_string(),
        )),
    }
}

fn gh_api(gh: &Gh, host: &str, path: &str, raw: bool) -> Result<std::process::Output, String> {
    let mut cmd = gh_cmd(gh);
    // Neutral cwd: nothing in the checkout under review can steer which repository is asked.
    cmd.current_dir("/").args(["api", "--hostname", host]);
    if raw {
        cmd.args(["-H", "Accept: application/vnd.github.raw"]);
    }
    cmd.arg(path)
        .output()
        .map_err(|e| format!("cannot run gh: {e}"))
}

/// The default branch's `.autospec/autospec.yml`, fetched fresh from the forge NOW. A 404 on
/// the file only means "absent" if the repository itself is readable (a token without access
/// also answers 404); every other failure is unreadable, hence "required".
fn read_base(base: &Base) -> Source {
    let (host, owner, name, gh) = match base {
        Base::None => return Source::Absent,
        // `Base::Unavailable` is already classified by `base_for`; carry it.
        Base::Unavailable(problem) => return Source::Unreadable(problem.clone()),
        Base::Forge {
            host,
            owner,
            name,
            gh,
        } => (host, owner, name, gh),
    };
    let file = format!("repos/{owner}/{name}/contents/.autospec/autospec.yml");
    let out = match gh_api(gh, host, &file, true) {
        Ok(out) => out,
        // `gh_api` fails only when the process could not be run, which is a
        // transport failure by construction.
        Err(e) => {
            return Source::Unreadable(SourceProblem::transport(format!(
                "default branch config: {e}"
            )))
        }
    };
    if out.status.success() {
        return Source::Text(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    // `gh` reports the HTTP status on stderr. A 404 is the one status that
    // carries an answer: the file is not there. Everything else means the
    // request did not complete — a 502 gateway error, a 403 rate limit, a 5xx —
    // and those are outages a retry can clear, not refusals.
    //
    // Reading the status here is the classification decision, and it is made
    // once. Downstream code used to re-derive it from the message text, which is
    // how a reworded error could flip the gate from "retry" to "refused".
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if stderr.contains("HTTP 404") {
        return match gh_api(gh, host, &format!("repos/{owner}/{name}"), false) {
            Ok(repo) if repo.status.success() => Source::Absent,
            // The file is absent and the repository cannot be confirmed
            // readable, so absence cannot be established. Nothing about the
            // answer is retryable: the repository is not readable, full stop.
            _ => Source::Unreadable(SourceProblem::policy(format!(
                "default branch config: {owner}/{name} is not readable from the forge"
            ))),
        };
    }
    Source::Unreadable(SourceProblem::transport(format!(
        "default branch config of {owner}/{name}: {}",
        stderr.trim()
    )))
}

/// Validate and read an attestation key: absolute, a regular file (not a link), mode 0600 or
/// tighter, owned by us, and outside the repository and every git worktree.
pub fn load_attestation_key(path: &str, repo_root: Option<&Path>) -> Result<Vec<u8>, String> {
    load_attestation_key_as(path, repo_root, nix::unistd::Uid::current().as_raw())
}

/// The same, with the uid the key must belong to injected (a seam so the owner check is testable
/// without a second account).
pub fn load_attestation_key_as(
    path: &str,
    repo_root: Option<&Path>,
    owner_uid: u32,
) -> Result<Vec<u8>, String> {
    let file = Path::new(path);
    if !file.is_absolute() {
        return Err("attestation_key_file must be an absolute path".to_string());
    }
    let meta = fs::symlink_metadata(file).map_err(|e| format!("attestation key: {e}"))?;
    if !meta.file_type().is_file() {
        return Err("attestation key must be a regular file (not a symlink)".to_string());
    }
    if meta.permissions().mode() & 0o077 != 0 {
        return Err("attestation key must be chmod 600".to_string());
    }
    if meta.uid() != owner_uid {
        return Err("attestation key must be owned by the current user".to_string());
    }
    let real = fs::canonicalize(file).map_err(|e| format!("attestation key: {e}"))?;
    if let Some(root) = repo_root.and_then(|r| fs::canonicalize(r).ok()) {
        if real.starts_with(&root) {
            return Err("attestation key must live outside the repository".to_string());
        }
    }
    // Only a key that is TRACKED by an enclosing repository is refused (it would travel with
    // a push); an untracked key under e.g. a dotfiles-repo $HOME is fine. Inside the PR's own
    // repository root it is refused above, whatever git says.
    for dir in real.ancestors().skip(1) {
        if fs::symlink_metadata(dir.join(".git")).is_err()
            || !Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["rev-parse", "--git-dir"])
                .output()
                .is_ok_and(|o| o.status.success())
        {
            continue; // no repository here (an empty `.git` stub is not one)
        }
        let tracked = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["ls-files", "--error-unmatch", "--"])
            .arg(real.strip_prefix(dir).unwrap_or(&real))
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output();
        match tracked {
            Ok(o) if o.status.code() == Some(1) => {} // git answered: not tracked here
            _ => return Err("attestation key must not be tracked by a git repository".to_string()),
        }
    }
    let raw = fs::read(&real).map_err(|e| format!("attestation key: {e}"))?;
    let key: Vec<u8> = raw
        .iter()
        .copied()
        .skip_while(u8::is_ascii_whitespace)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .skip_while(u8::is_ascii_whitespace)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if key.len() < 32 || key.len() > 4096 {
        return Err("attestation key must be 32..4096 bytes".to_string());
    }
    Ok(key)
}

/// The trusted view used by BOTH `--write-report` and `verify-report`.
pub struct Trusted {
    pub required: bool,
    pub key_file: Option<String>,
    pub max_age: u64,
    pub herdr_enabled: bool,
    pub problems: Vec<SourceProblem>,
    pub operator_config: Option<PathBuf>,
    /// At least one trusted source has a `review_quorum` key (so a policy is stated).
    pub stated: bool,
    /// A readable trusted source (or the checkout) says `required: true`.
    pub explicit_required: bool,
}

pub fn trusted(root: &Path, operator: Option<&Path>, base: &Base) -> Trusted {
    let operator_path = operator
        .map(Path::to_path_buf)
        .or_else(default_operator_config);
    let mut sources: Vec<(&str, Source)> = Vec::new();
    if let Some(path) = &operator_path {
        sources.push(("operator", read_operator(path)));
    }
    sources.push(("base", read_base(base)));
    let mut out = Trusted {
        required: false,
        key_file: None,
        max_age: DEFAULT_MAX_AGE_SECONDS,
        herdr_enabled: false,
        problems: Vec::new(),
        operator_config: operator_path,
        stated: false,
        explicit_required: false,
    };
    let mut ages = Vec::new();
    for (name, source) in sources {
        let text = match source {
            Source::Absent => continue,
            Source::Unreadable(problem) => {
                out.required = true;
                out.problems.push(problem);
                continue;
            }
            Source::Text(t) => t,
        };
        match read_opinion(&text) {
            Ok(op) => {
                out.required |= op.required;
                out.explicit_required |= op.required;
                // Only the operator's own file may state a policy (and so opt out): the
                // default branch can add a requirement but never remove one, or a repo owner
                // could waive the quorum by merging a one-line file.
                if name == "operator" {
                    out.stated |= op.stated;
                }
                if name == "operator" {
                    out.herdr_enabled = op.herdr_enabled;
                }
                if out.key_file.is_none() {
                    out.key_file = op.key_file;
                }
                ages.extend(op.max_age);
            }
            Err(why) => {
                out.required = true;
                // A config the parser rejects is a policy answer: the file is
                // there and was read, and the answer is that it does not state a
                // usable policy.
                out.problems
                    .push(SourceProblem::policy(format!("{name} config: {why}")));
            }
        }
    }
    if let Some(age) = ages.into_iter().min() {
        out.max_age = age;
    }
    // The checkout under review can only make the gate stricter.
    if let Ok(text) = fs::read_to_string(root.join(".autospec/autospec.yml")) {
        if read_opinion(&text).is_ok_and(|op| op.required) {
            out.required = true;
            out.explicit_required = true;
        }
    }
    out
}

pub(super) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn evaluated_now() -> u64 {
    now_secs()
}

fn live_pr(
    root: &Path,
    pr: &str,
    repo: Option<&str>,
    gh: &Gh,
) -> Result<(String, String), SourceProblem> {
    let mut cmd = gh_cmd(gh);
    cmd.args(["pr", "view", pr, "--json", "headRefOid,url"]);
    match repo {
        // An explicit repo needs no checkout: do not let the checkout's remotes steer gh.
        Some(repo) => cmd.current_dir("/").args(["--repo", repo]),
        None => cmd.current_dir(root),
    };
    // Each failure is classified here, where the code knows what happened. The
    // old arrangement returned a bare `String` and re-classified it downstream by
    // testing whether the message contained "cannot run gh" or "gh pr view
    // failed" — so the retry decision depended on the wording, and a reworded
    // error silently changed whether the gate said "retry" or "refused".
    let out = cmd
        .output()
        .map_err(|e| SourceProblem::transport(format!("cannot run gh: {e}")))?;
    if !out.status.success() {
        // `gh` ran and answered with a failure, which is a transport failure:
        // the PR may well satisfy the quorum and the forge just did not say.
        return Err(SourceProblem::transport(format!(
            "gh pr view failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    // `gh` answered, so it is reachable: an unparseable answer is a refusal, not
    // an outage, and retrying the same call gets the same unparseable answer.
    let value: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| SourceProblem::policy(format!("gh answered invalid JSON: {e}")))?;
    let head = value["headRefOid"]
        .as_str()
        .and_then(canonical_commit)
        .ok_or_else(|| SourceProblem::policy("gh did not return a full head sha"))?;
    let url = url::Url::parse(value["url"].as_str().unwrap_or(""))
        .map_err(|e| SourceProblem::policy(format!("gh returned no PR url: {e}")))?;
    let segments: Vec<&str> = url
        .path_segments()
        .map(Iterator::collect)
        .unwrap_or_default();
    let (Some(host), [owner, name, "pull", number, ..]) = (url.host_str(), segments.as_slice())
    else {
        return Err(SourceProblem::policy("gh returned an unexpected PR url"));
    };
    Ok((
        head,
        format!("pr:{host}/{owner}/{name}#{number}").to_ascii_lowercase(),
    ))
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

pub struct VerifyArgs {
    pub root: PathBuf,
    pub report: Option<PathBuf>,
    pub pr: String,
    pub repo: Option<String>,
    pub expect_head: Option<String>,
    pub force_required: bool,
    pub no_live: bool,
    pub operator_config: Option<PathBuf>,
    pub scratch: Option<PathBuf>,
    /// The merge path: no stated policy means required, a required quorum must be attested
    /// (or confirmed live by Herdr), and the live head is always read and returned.
    pub strict: bool,
    pub gh: Gh,
}

/// Returns (ok, JSON). Never errors: every problem is a reason.
pub fn verify(args: &VerifyArgs) -> (bool, serde_json::Value) {
    verify_with_grant(args, None)
}

fn verify_with_grant(args: &VerifyArgs, grant_key: Option<&str>) -> (bool, serde_json::Value) {
    let root = fs::canonicalize(&args.root).unwrap_or_else(|_| args.root.clone());
    let base = base_for(args.repo.as_deref(), &args.gh);
    let mut trusted = trusted(&root, args.operator_config.as_deref(), &base);
    if let Some(key) = grant_key {
        trusted.stated = true;
        trusted.required = true;
        trusted.key_file = Some(key.into());
    }
    let required = args.force_required || trusted.required || (args.strict && !trusted.stated);
    let mut reasons: Vec<SourceProblem> = trusted.problems.clone();
    if args.strict && !trusted.stated && trusted.problems.is_empty() {
        // No source stated a policy. That is the operator's to fix, not a
        // transport failure a retry would clear.
        reasons.push(SourceProblem::policy(
            "no trusted config states a review_quorum policy (set review_quorum.required: false in the operator config to opt out)",
        ));
    }
    // The live head is read ONCE here and is what the report is bound to and what the merge
    // must be pinned to (`gh pr merge --match-head-commit`).
    let live_res: Option<Result<(String, String), SourceProblem>> =
        (!args.pr.is_empty()).then(|| live_pr(&root, &args.pr, args.repo.as_deref(), &args.gh));
    let mut warnings: Vec<String> = Vec::new();
    let report_path = args
        .report
        .clone()
        .unwrap_or_else(|| root.join(".autospec/reports/review-quorum.json"));
    let mut origin = "none";
    let mut live = "skipped";
    let mut live_head: Option<String> = None;
    let mut report_head: Option<String> = None;

    // A repository whose trusted config explicitly opts out does not read a stray report: it
    // cannot force the head-bound checks ("ours") nor block, in either direction.
    let opted_out = !required && trusted.stated && trusted.problems.is_empty();
    let loaded: Option<serde_json::Value> = match fs::symlink_metadata(&report_path) {
        _ if opted_out => None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if required {
                reasons.push(SourceProblem::policy(
                    "review quorum is required but review-quorum.json is missing".to_string(),
                ));
            }
            None
        }
        Err(e) => {
            reasons.push(SourceProblem::policy(format!(
                "review-quorum.json is unreadable: {e}"
            )));
            None
        }
        Ok(meta) if !meta.file_type().is_file() => {
            reasons.push(SourceProblem::policy(
                "review-quorum.json must be a regular file (not a symlink or directory)"
                    .to_string(),
            ));
            None
        }
        Ok(_) => {
            let inside = fs::canonicalize(&report_path)
                .map(|real| real.starts_with(&root))
                .unwrap_or(false);
            // The executor supplies the receipt-bound path. CLI reports retain
            // the original in-repository rule and cannot opt into grant signing.
            let safe_path = if grant_key.is_some() {
                !inside
                    && roadmap::private_entry(&report_path, false).is_ok()
                    && report_path
                        .parent()
                        .is_some_and(|dir| roadmap::private_entry(dir, true).is_ok())
            } else {
                inside
            };
            if !safe_path {
                reasons.push(SourceProblem::policy(
                    if grant_key.is_some() {
                        "scoped review must use private executor state"
                    } else {
                        "review-quorum.json must resolve inside the repository"
                    }
                    .to_string(),
                ));
                None
            } else {
                match fs::read_to_string(&report_path) {
                    Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
                        Ok(v) if v.as_object().is_some_and(|o| !o.is_empty()) => Some(v),
                        Ok(_) => {
                            reasons.push(SourceProblem::policy(
                                "review-quorum.json is empty or not an object".to_string(),
                            ));
                            None
                        }
                        Err(e) => {
                            reasons.push(SourceProblem::policy(format!(
                                "review-quorum.json is malformed: {e}"
                            )));
                            None
                        }
                    },
                    Err(e) => {
                        reasons.push(SourceProblem::policy(format!(
                            "review-quorum.json is unreadable: {e}"
                        )));
                        None
                    }
                }
            }
        }
    };

    if let Some(report) = &loaded {
        let verdict = report["verdict"].as_str().unwrap_or("");
        let ours = report["source"].as_str() == Some(REPORT_SOURCE);
        report_head = report["head"].as_str().and_then(canonical_commit);
        if !matches!(verdict, "pass" | "pass_with_warnings") {
            reasons.push(SourceProblem::policy(format!(
                "review quorum verdict is {}",
                if verdict.is_empty() {
                    "missing"
                } else {
                    verdict
                }
            )));
        }
        if report["blocking_findings"]
            .as_array()
            .is_some_and(|b| !b.is_empty())
        {
            reasons.push(SourceProblem::policy(
                "blocking specialist finding".to_string(),
            ));
        }
        if required || ours {
            if !ours {
                reasons.push(SourceProblem::policy(
                    "required review quorum report is not from the head-bound evaluator"
                        .to_string(),
                ));
            }
            if report["promotion_ready"].as_bool() != Some(true) || verdict != "pass" {
                reasons.push(SourceProblem::policy(
                    "report is not a head-bound pass".to_string(),
                ));
            }
            // freshness
            match report["evaluated_at"].as_u64() {
                None => reasons.push(SourceProblem::policy(
                    "report has no evaluated_at".to_string(),
                )),
                Some(at) => {
                    let now = now_secs();
                    if at > now + MAX_FUTURE_SKEW_SECONDS {
                        reasons.push(SourceProblem::policy(
                            "report evaluated_at is in the future".to_string(),
                        ));
                    } else if now.saturating_sub(at) > trusted.max_age {
                        reasons.push(SourceProblem::policy(format!(
                            "report is older than max_report_age_seconds ({})",
                            trusted.max_age
                        )));
                    }
                }
            }
            // origin
            if args.strict && trusted.key_file.is_none() && !trusted.herdr_enabled {
                reasons.push(SourceProblem::policy("a required review quorum needs origin proof: set review_quorum.attestation_key_file (or enable herdr) in a trusted config".to_string()));
            }
            if let Some(key_file) = &trusted.key_file {
                origin = "attested";
                match load_attestation_key(key_file, Some(&root)) {
                    Err(e) => reasons.push(SourceProblem::policy(e)),
                    Ok(key) => {
                        let expected = report_attestation_message(
                            report["target_id"].as_str().unwrap_or(""),
                            report["head"].as_str().unwrap_or(""),
                            verdict,
                            report["evaluated_at"].as_u64().unwrap_or(0),
                            report["votes_digest"].as_str().unwrap_or(""),
                        );
                        let mac = hmac_sha256_hex(&key, &expected);
                        let got = report["hmac"].as_str().unwrap_or("").to_ascii_lowercase();
                        if !constant_time_eq(&mac, &got) {
                            reasons.push(SourceProblem::policy(
                                "report attestation (hmac) is missing or invalid".to_string(),
                            ));
                        }
                    }
                }
            } else {
                origin = "unattested";
                warnings.push("origin: unattested (no review_quorum.attestation_key_file in a trusted config); anyone who can write the report file can forge it".to_string());
            }
            // binding to the live PR
            match &live_res {
                None => reasons.push(SourceProblem::policy(
                    "no --pr: cannot bind the report to a PR head".to_string(),
                )),
                Some(live_res) => {
                    match live_res.clone() {
                        Err(e) => {
                            // Keep the class of the underlying failure: a gh outage is
                            // retryable, an unparseable answer is not.
                            reasons.push(SourceProblem {
                                class: e.class,
                                message: format!("cannot verify the live PR head: {}", e.message),
                            });
                        }
                        Ok((head, target)) => {
                            if report_head.as_deref() != Some(head.as_str()) {
                                reasons.push(SourceProblem::policy(format!(
                                    "report head {} is not the live PR head {head}",
                                    report_head.as_deref().unwrap_or("<none>")
                                )));
                            }
                            if let Some(expect) = &args.expect_head {
                                if canonical_commit(expect).as_deref() != Some(head.as_str()) {
                                    reasons.push(SourceProblem::policy(format!(
                                        "live PR head {head} is not the expected head {expect}"
                                    )));
                                }
                            }
                            let report_target =
                                report["target_id"].as_str().and_then(canonical_target);
                            if report_target.as_deref() != Some(target.as_str()) {
                                reasons.push(SourceProblem::policy(format!(
                                    "report target {} is not {target}",
                                    report_target.as_deref().unwrap_or("<none>")
                                )));
                            }
                            live_head = Some(head);
                            // Herdr, at verify time: a later `blocked` for this head is seen here.
                            if trusted.herdr_enabled && !args.no_live {
                                live = "checked";
                                if let Err(e) = live_herdr(
                                    &trusted,
                                    &target,
                                    live_head.as_deref(),
                                    args.scratch.as_deref(),
                                ) {
                                    live = "error";
                                    reasons.push(e);
                                }
                            }
                        }
                    }
                }
            }
        }
    } else if required && trusted.herdr_enabled && !args.no_live {
        live = "skipped";
    }
    if args.strict {
        // Even with no report (quorum not required) the merge needs the live head to pin to.
        match &live_res {
            None => reasons.push(SourceProblem::policy(
                "no --pr: cannot read the live PR head".to_string(),
            )),
            Some(Err(e)) if !reasons.iter().any(|r| r.covers(&e)) => {
                reasons.push(SourceProblem {
                    class: e.class,
                    message: format!("cannot verify the live PR head: {}", e.message),
                });
            }
            Some(Ok((head, _))) => {
                if let Some(expect) = &args.expect_head {
                    let msg = format!("live PR head {head} is not the expected head {expect}");
                    if canonical_commit(expect).as_deref() != Some(head.as_str())
                        && !reasons.iter().any(|r| r.message == msg)
                    {
                        reasons.push(SourceProblem::policy(msg));
                    }
                }
                live_head = Some(head.clone());
            }
            Some(Err(_)) => {}
        }
    } else if live_head.is_none() {
        live_head = live_res.and_then(Result::ok).map(|(head, _)| head);
    }
    let ok = reasons.is_empty();
    // Retry when every reason is a transport failure, or when the only trusted-source problems
    // are transport failures and nothing readable demands the quorum: the remaining reasons
    // (no report, no key) are then just the fail-closed default for an unreadable forge.
    //
    // The class was previously re-derived here from message text — five substring
    // tests over the reason strings — which meant the decision depended on how a
    // message happened to be worded. It is now read off the class each problem
    // carries from the point it was raised.
    let outage_only = !trusted.problems.is_empty()
        && trusted.problems.iter().all(SourceProblem::is_transient)
        && !trusted.explicit_required;
    let retry = !ok
        && (reasons.iter().all(SourceProblem::is_transient)
            || (outage_only && reasons.iter().any(SourceProblem::is_transient)));
    // The only head a caller may pin a merge to: set when, and only when, the gate passed.
    let merge_head = if ok { live_head.clone() } else { None };
    (
        ok,
        serde_json::json!({"ok": ok, "required": required, "origin": origin, "live": live,
            "live_head": live_head, "merge_head": merge_head, "report_head": report_head, "retry": retry,
            "reasons": reasons, "warnings": warnings}),
    )
}

/// Ask Herdr for the quorum NOW and require `satisfied` at the live head.
fn live_herdr(
    trusted: &Trusted,
    target: &str,
    live_head: Option<&str>,
    scratch: Option<&Path>,
) -> Result<(), SourceProblem> {
    // "Could not ask Herdr" and "Herdr answered no" are different answers and
    // must stay distinguishable: the first is retryable, the second is a refusal.
    // They used to be told apart downstream by testing whether the message
    // contained "live Herdr check failed", which is a property of the wording
    // rather than of the failure.
    let path = trusted
        .operator_config
        .as_deref()
        .ok_or_else(|| SourceProblem::policy("live Herdr check: no operator config".to_string()))?;
    let cfg = herdr::load_config(path)
        .map_err(|e| SourceProblem::policy(format!("live Herdr check: {e}")))?;
    if !cfg.enabled {
        return Ok(());
    }
    let scratch = match scratch {
        Some(p) => p.to_path_buf(),
        None => default_state_root()
            .map_err(|e| SourceProblem::policy(format!("live Herdr check: {e}")))?
            .join("herdr-scratch"),
    };
    // `fetch_quorum` is the network call: reaching it and failing is an outage.
    let quorum = herdr::fetch_quorum(&cfg, &scratch, target)
        .map_err(|e| SourceProblem::transport(format!("live Herdr check failed: {e}")))?;
    let status = quorum["status"].as_str().unwrap_or("unknown");
    let head = quorum["head"].as_str().and_then(canonical_commit);
    if status != "satisfied" || head.as_deref() != live_head {
        // Herdr answered. The answer is no.
        return Err(SourceProblem::policy(format!(
            "Herdr says the quorum is {status} at {} (live head {})",
            head.as_deref().unwrap_or("<none>"),
            live_head.unwrap_or("<none>")
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn required(text: &str) -> bool {
        read_opinion(text).map_or(true, |o| o.required)
    }

    #[test]
    fn only_an_explicit_false_opts_out() {
        for text in [
            "review_quorum:\n  required: true\n",
            "review_quorum:\n  required: \"true\"\n",
            "review_quorum:\n  required: 'true'\n",
            "review_quorum:\n  required: True\n",
            "review_quorum:\n  required: yes\n",
            "review_quorum:\n  required:   true   # why\n",
            "review_quorum: {required: true}\n",
            "review_quorum: {required: \"false\"}\n",
            "review_quorum:\n  required: false\n  required: true\n",
            "review_quorum:\n  required: true\n  required: false\n",
            "review_quorum:\n  other: 1\n",
            "review_quorum:\n",
            "review_quorum: yes\n",
            "review_quorum: \"false\"\n",
            "review_quorum:\r\n  required: true\r\n",
            "review_quorum:\n  required: false\nreview_quorum:\n  required: false\n",
            "review_quorum: false\nherdr:\n  enabled: true\n",
            "herdr: {enabled: true}\n",
            "x: [\nreview_quorum: false\n",
            "- a\n- b\n",
        ] {
            assert!(required(text), "must be required: {text:?}");
        }
        for text in [
            "",
            "# nothing\n---\n",
            "version: 1\n",
            "review_quorum:\n  required: false\n",
            "review_quorum:\n  required: False\n",
            "review_quorum: {required: false}\n",
            "review_quorum: false\n",
            "review_quorum:\r\n  required: false\r\n",
            "review_quorum:\n  required: false # opted out\nother:\n  required: true\n",
            "herdr:\n  enabled: false\nreview_quorum:\n  required: false\n",
        ] {
            assert!(
                !required(text),
                "explicit opt-out must not be required: {text:?}"
            );
        }
    }

    #[test]
    fn a_mention_that_is_not_a_key_is_required_not_opted_out() {
        // The config text can contain the word `review_quorum` without containing
        // the key: a comment, a value, a nested key under something else. That is
        // not an operator stating a policy, and it must never read as an opt-out.
        //
        // `read_opinion` reaches this through two independent paths — the `stated`
        // flag and the assume-the-worst rule further down — and this pins that
        // they agree: a stray mention yields `required`, whatever `stated` says.
        for text in [
            "# review_quorum is configured elsewhere\nherdr:\n  enabled: false\n",
            "note: see review_quorum for details\n",
            "other:\n  review_quorum: 1\n",
        ] {
            let op = read_opinion(text).unwrap_or_default();
            assert!(
                op.required,
                "a stray mention must not opt out: {text:?} gave required={}",
                op.required
            );
            // And it must not be able to reach the opted-out branch, which is
            // `!required && stated`. Stating that directly rather than reasoning
            // about it from the two flags.
            assert!(
                op.required || !op.stated,
                "stray mention reached the opt-out path: {text:?}"
            );
        }
    }

    #[test]
    fn settings_are_read_from_the_block_and_validated() {
        let op = read_opinion(
            "review_quorum:\n  required: true\n  attestation_key_file: /etc/k\n  max_report_age_seconds: 60\n",
        )
        .unwrap();
        assert_eq!(op.key_file.as_deref(), Some("/etc/k"));
        assert_eq!(op.max_age, Some(60));
        for bad in [
            "review_quorum:\n  max_report_age_seconds: 0\n",
            "review_quorum:\n  max_report_age_seconds: soon\n",
            "review_quorum:\n  attestation_key_file: a\n  attestation_key_file: b\n",
            "review_quorum:\n  attestation_key_file: [a]\n",
        ] {
            assert!(read_opinion(bad).is_err(), "{bad:?}");
        }
    }
}

/// The merge gate for in-process merges (the executor bridge): the same strict check
/// `merge-gate` runs, with the caller's `gh`. `Ok` only when the quorum is satisfied (or
/// explicitly not required) at exactly `head`.
pub fn executor_gate(
    root: &Path,
    repo: &str,
    pr: u64,
    head: &str,
    operator_config: Option<&Path>,
    gh: Gh,
) -> Result<(), GateError> {
    let (ok, body) = verify(&VerifyArgs {
        root: root.to_path_buf(),
        report: None,
        pr: pr.to_string(),
        repo: Some(repo.to_string()),
        expect_head: Some(head.to_string()),
        force_required: false,
        no_live: false,
        operator_config: operator_config.map(Path::to_path_buf),
        scratch: None,
        strict: true,
        gh,
    });
    if ok {
        Ok(())
    } else if body["retry"] == true {
        Err(GateError::Unavailable(body["reasons"].to_string()))
    } else {
        Err(GateError::Refused(body["reasons"].to_string()))
    }
}

/// Why the in-process gate said no: `Refused` is policy (needs a human), `Unavailable` is a
/// transport failure that may succeed on retry.
#[derive(Debug)]
pub enum GateError {
    Refused(String),
    Unavailable(String),
}

#[cfg(test)]
mod owner_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_key_must_belong_to_the_expected_uid() {
        let dir = std::env::temp_dir().join(format!("gate-owner-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let key = dir.join("k.key");
        fs::write(&key, "k".repeat(40)).unwrap();
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
        let me = nix::unistd::Uid::current().as_raw();
        let path = key.to_str().unwrap();
        assert!(load_attestation_key_as(path, None, me).is_ok());
        let err = load_attestation_key_as(path, None, me.wrapping_add(1)).unwrap_err();
        assert!(err.contains("owned by the current user"), "{err}");
        fs::remove_dir_all(&dir).ok();
    }
}

/// Only the conductor can use a roadmap signature. Preserve external approval
/// requirements and any existing default report, including a blocking vote.
pub(crate) fn executor_gate_scoped(
    root: &Path,
    repo: &str,
    issue: u64,
    pr: u64,
    head: &str,
    report: &Path,
    gh: Gh,
) -> Result<(), GateError> {
    let key = roadmap::key_path(root, repo, issue)
        .map_err(GateError::Refused)?
        .ok_or_else(|| GateError::Refused("missing roadmap authorization".into()))?;
    let mut args = VerifyArgs {
        root: root.into(),
        report: None,
        pr: pr.to_string(),
        repo: Some(repo.into()),
        expect_head: Some(head.into()),
        force_required: true,
        no_live: false,
        operator_config: None,
        scratch: None,
        strict: true,
        gh,
    };
    let check = |(ok, body): (bool, serde_json::Value)| {
        if ok {
            Ok(())
        } else if body["retry"] == true {
            Err(GateError::Unavailable(body["reasons"].to_string()))
        } else {
            Err(GateError::Refused(body["reasons"].to_string()))
        }
    };
    let current = trusted(root, None, &base_for(Some(repo), &args.gh));
    if current.key_file.is_some()
        || !matches!(fs::symlink_metadata(root.join(".autospec/reports/review-quorum.json")),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
    {
        check(verify(&args))?;
    }
    args.report = Some(report.into());
    check(verify_with_grant(&args, Some(&key)))?;
    if roadmap::key_path(root, repo, issue)
        .map_err(GateError::Refused)?
        .as_deref()
        != Some(key.as_str())
    {
        return Err(GateError::Refused(
            "roadmap authorization changed during verification".into(),
        ));
    }
    Ok(())
}
