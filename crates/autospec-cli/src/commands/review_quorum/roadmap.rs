//! Operator-owned, narrowly scoped grants. Never read from a checkout or from
//! environment overrides. Only the executor can consume the per-grant key.
use crate::commands::review_quorum::{gate, herdr};
use autospec_core::autonomous::review_quorum::sha256_hex;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[path = "roadmap/budget.rs"]
pub(crate) mod budget;

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct Grant {
    pub repo: String,
    pub root: PathBuf,
    pub mode: String,
    pub issues: Vec<u64>,
    pub expires: u64,
    pub budget: u64,
    pub reserve: u64,
    pub workflow: Option<String>,
    pub check: Option<PathBuf>,
    pub check_digest: Option<String>,
    pub repair_limit: u8,
    pub id: String,
}

fn directory(base: &Path, repo: &str) -> Result<PathBuf, String> {
    let (host, org, name) = gate::parse_repo(repo)?;
    let identity = format!("{host}/{org}/{name}").to_ascii_lowercase();
    Ok(base.join("roadmaps").join(sha256_hex(identity.as_bytes())))
}

pub(super) fn private_entry(path: &Path, dir: bool) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.uid() != nix::unistd::Uid::current().as_raw()
        || meta.mode() & 0o077 != 0
        || (if dir {
            !meta.is_dir()
        } else {
            !meta.is_file() || meta.nlink() != 1
        })
    {
        return Err(format!("insecure roadmap state {}", path.display()));
    }
    Ok(())
}

fn publish(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())
}

pub(crate) fn save(grant: Grant) -> Result<(), String> {
    save_to(gate::default_state_root()?, grant)
}

fn save_to(base: PathBuf, mut grant: Grant) -> Result<(), String> {
    let dir = directory(&base, &grant.repo)?;
    for p in [&base, &base.join("roadmaps"), &dir] {
        herdr::private_dir(p)?;
        if p != &base {
            private_entry(p, true)?;
        }
    }
    if dir
        .canonicalize()
        .map_err(|e| e.to_string())?
        .starts_with(&grant.root)
    {
        return Err("roadmap state must remain outside the checkout".into());
    }
    let mut entropy = [0u8; 32];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut entropy))
        .map_err(|e| e.to_string())?;
    let key = sha256_hex(&entropy);
    grant.id = sha256_hex(key.as_bytes());
    budget::initialize(&base, &grant)?;
    if matches!(grant.mode.as_str(), "merge" | "deploy") {
        publish(&dir.join(&grant.id), key.as_bytes())?;
    }
    let tmp = dir.join(format!("{}.tmp", grant.id));
    publish(
        &tmp,
        &serde_json::to_vec(&grant).map_err(|e| e.to_string())?,
    )?;
    fs::rename(&tmp, dir.join("active.json")).map_err(|e| e.to_string())
}

pub(crate) fn load(root: &Path, repo: &str) -> Result<Option<Grant>, String> {
    let base = gate::default_state_root()?;
    load_from(&base, root, repo, gate::now_secs())
}

fn load_from(base: &Path, root: &Path, repo: &str, now: u64) -> Result<Option<Grant>, String> {
    if !base
        .join("roadmaps")
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        return Ok(None);
    }
    let dir = directory(base, repo)?;
    let file = dir.join("active.json");
    for path in [base.join("roadmaps"), dir.clone()] {
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            _ => private_entry(&path, true)?,
        }
    }
    herdr::private_dir(base)?;
    private_entry(&file, false)?;
    let mut grant: Grant = serde_json::from_slice(&fs::read(file).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if !grant.repo.eq_ignore_ascii_case(repo)
        || grant.root != root.canonicalize().map_err(|e| e.to_string())?
        || grant.expires <= now
        || grant.issues.is_empty()
        || grant.issues.contains(&0)
        || grant.budget == 0
        || grant.reserve == 0
        || grant.repair_limit > 3
        || (grant.repair_limit > 0 && (grant.mode == "supervised" || grant.check.is_none()))
        || grant.check.is_some() != grant.check_digest.is_some()
        || (grant.mode == "deploy") != grant.workflow.is_some()
        || (grant.mode == "deploy" && grant.check.is_none())
        || !matches!(grant.mode.as_str(), "supervised" | "merge" | "deploy")
        || grant.id.len() != 64
        || !grant.id.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(
            "roadmap authorization revoked, expired or outside this repository checkout".into(),
        );
    }
    for round in 0..grant.repair_limit {
        let record = dir.join(format!("{}.repair-{round}", grant.id));
        if !record.try_exists().map_err(|e| e.to_string())? {
            break;
        }
        private_entry(&record, false)?;
        let issue = fs::read_to_string(record)
            .map_err(|e| e.to_string())?
            .parse::<u64>()
            .map_err(|_| "invalid repair receipt")?;
        if issue == 0 || grant.issues.contains(&issue) {
            return Err("duplicate repair receipt".into());
        }
        grant.issues.push(issue);
    }
    Ok(Some(grant))
}

fn for_issue(root: &Path, repo: &str, issue: u64) -> Result<Option<Grant>, String> {
    let grant = load(root, repo)?;
    if grant.as_ref().is_some_and(|g| !g.issues.contains(&issue)) {
        return Err(format!("issue #{issue} outside authorized roadmap"));
    }
    Ok(grant)
}

pub(crate) fn roadmap_access(
    root: &Path,
    repo: &str,
    issue: u64,
) -> Result<Option<String>, String> {
    Ok(for_issue(root, repo, issue)?.map(|g| g.mode))
}

pub(super) fn key_path(root: &Path, repo: &str, issue: u64) -> Result<Option<String>, String> {
    let Some(g) = for_issue(root, repo, issue)? else {
        return Ok(None);
    };
    if g.mode == "supervised" {
        return Err("supervised roadmap requires maintainer merge".into());
    }
    let file = directory(&gate::default_state_root()?, repo)?.join(&g.id);
    private_entry(&file, false)?;
    let path = file.to_str().ok_or("invalid key path")?;
    let key = gate::load_attestation_key(path, Some(root))?;
    if sha256_hex(&key) != g.id {
        return Err("roadmap key changed".into());
    }
    Ok(Some(path.into()))
}

pub(crate) fn roadmap_key(root: &Path, repo: &str, issue: u64) -> Result<Option<Vec<u8>>, String> {
    key_path(root, repo, issue)?
        .map(|p| gate::load_attestation_key(&p, Some(root)))
        .transpose()
}

/// Write-once receipts prevent an uncertain GitHub response triggering a second mutation.
pub(crate) fn receipt(g: &Grant, kind: &str, contents: &str) -> Result<(), String> {
    let dir = directory(&gate::default_state_root()?, &g.repo)?;
    let path = dir.join(format!("{}.{kind}", g.id));
    publish(&path, contents.as_bytes())
        .map_err(|e| format!("cannot reserve {kind} ({e}). Inspect remote state before retrying"))
}

pub(crate) fn next_repair(g: &Grant) -> Result<u8, String> {
    let dir = directory(&gate::default_state_root()?, &g.repo)?;
    for round in 0..g.repair_limit {
        if !dir
            .join(format!("{}.repair-{round}", g.id))
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            return Ok(round);
        }
    }
    Err("acceptance failed and no authorized repair rounds remain".into())
}

#[test]
fn grants_are_private_scoped_expiring_and_revocable() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "roadmap-grant-{}-{}",
        std::process::id(),
        gate::now_secs()
    ));
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let root = dir.join("checkout");
    fs::create_dir(&root).unwrap();
    let base = dir.join("state");
    let repo = "example/repo";
    let mut grant = Grant {
        repo: repo.into(),
        root: root.clone(),
        mode: "merge".into(),
        issues: vec![7],
        expires: 123,
        budget: 99,
        reserve: 30,
        workflow: None,
        check: Some(dir.join("checker")),
        check_digest: Some("a".repeat(64)),
        repair_limit: 1,
        id: String::new(),
    };
    save_to(base.clone(), grant.clone()).unwrap();
    let read = || load_from(&base, &root, repo, 122);
    let active = read().unwrap().unwrap();
    assert_eq!(active.issues, [7]);
    budget::test_contention(&base, &active);
    assert!(load_from(&base, &root, repo, 123).is_err());
    assert!(load_from(&base, &dir, repo, 122).is_err());
    assert!(load_from(&base, &root, "elsewhere/repo", 122)
        .unwrap()
        .is_none());
    let state = directory(&base, repo).unwrap();
    let key = state.join(&active.id);
    private_entry(&key, false).unwrap();
    assert_eq!(sha256_hex(&fs::read(key).unwrap()), active.id);
    let receipt = state.join(format!("{}.repair-0", active.id));
    publish(&receipt, b"17").unwrap();
    assert!(publish(&receipt, b"23").is_err());
    assert_eq!(read().unwrap().unwrap().issues, [7, 17]);
    fs::write(receipt, b"7").unwrap();
    assert!(read().is_err());
    grant.mode = "supervised".into();
    grant.repair_limit = 0;
    save_to(base.clone(), grant.clone()).unwrap();
    assert!(!state.join(read().unwrap().unwrap().id).exists());
    fs::set_permissions(state.join("active.json"), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(read().is_err());
    grant.mode = "revoked".into();
    save_to(base, grant).unwrap();
    assert!(load_from(&dir.join("state"), &root, repo, 122).is_err());
    fs::remove_dir_all(dir).unwrap();
}
