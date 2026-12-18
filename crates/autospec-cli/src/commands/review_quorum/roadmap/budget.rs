//! Write-ahead reservations. A launch can consume its whole allowance even if
//! the host loses the response. Never infer a refund from missing telemetry.
use super::*;
use std::io::{Seek, SeekFrom};

fn path(base: &Path, grant: &Grant) -> Result<PathBuf, String> {
    Ok(directory(base, &grant.repo)?.join(format!("{}.reservations", grant.id)))
}

pub(super) fn initialize(base: &Path, grant: &Grant) -> Result<(), String> {
    publish(&path(base, grant)?, b"")
}

fn update(
    base: &Path,
    grant: &Grant,
    external: u64,
    attempt: Option<(u64, &str, &str)>,
) -> Result<u64, String> {
    let file_path = path(base, grant)?;
    private_entry(&file_path, false)?;
    let mut ledger = fs::OpenOptions::new()
        .read(true)
        .append(true)
        .open(&file_path)
        .map_err(|err| format!("cannot open roadmap reservations: {err}"))?;
    ledger.lock().map_err(|e| e.to_string())?;
    let mut text = String::new();
    ledger
        .seek(SeekFrom::Start(0))
        .and_then(|_| ledger.read_to_string(&mut text))
        .map_err(|e| e.to_string())?;
    if !text.is_empty() && !text.ends_with('\n') {
        return Err("incomplete roadmap token reservation".into());
    }
    let mut total = 0u64;
    for (i, line) in text.lines().enumerate() {
        let (sequence, issue, phase, _identity, tokens): (usize, u64, String, String, u64) =
            serde_json::from_str(line).map_err(|_| "invalid roadmap token reservation")?;
        if sequence != i + 1
            || !grant.issues.contains(&issue)
            || !matches!(phase.as_str(), "implementation" | "review")
            || tokens != grant.reserve
            || tokens == 0
        {
            return Err("inconsistent roadmap token reservation".into());
        }
        total = total.checked_add(tokens).ok_or("reservation overflow")?;
    }
    if let Some((issue, phase, invocation)) = attempt {
        if !grant.issues.contains(&issue)
            || !matches!(phase, "implementation" | "review")
            || grant.reserve == 0
        {
            return Err("invalid roadmap launch reservation".into());
        }
        total = total
            .checked_add(grant.reserve)
            .ok_or("reservation overflow")?;
        if total.checked_add(external).is_none_or(|n| n > grant.budget) {
            return Err("roadmap budget exhausted before model launch".into());
        }
        let record = (
            text.lines().count() + 1,
            issue,
            phase,
            sha256_hex(invocation.as_bytes()),
            grant.reserve,
        );
        let row = serde_json::to_string(&record).map_err(|e| e.to_string())?;
        writeln!(ledger, "{row}")
            .and_then(|_| ledger.sync_all())
            .map_err(|e| e.to_string())?;
    }
    Ok(total)
}

pub(crate) fn charged(grant: &Grant) -> Result<u64, String> {
    update(&gate::default_state_root()?, grant, 0, None)
}

pub(crate) fn reserve(
    grant: &Grant,
    external: u64,
    issue: u64,
    phase: &str,
    invocation: &str,
) -> Result<(), String> {
    update(
        &gate::default_state_root()?,
        grant,
        external,
        Some((issue, phase, invocation)),
    )
    .map(|_| ())
}

#[cfg(test)]
pub(super) fn test_contention(base: &Path, grant: &Grant) {
    let launch = || update(base, grant, 9, Some((7, "review", "worker")));
    let successes = std::thread::scope(|s| {
        let threads: Vec<_> = (0..8).map(|_| s.spawn(launch)).collect();
        threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(Result::is_ok)
            .count()
    });
    assert_eq!(successes, 3);
    assert_eq!(update(base, grant, 0, None).unwrap(), 90);
    assert!(launch().is_err());
    let mut ledger = fs::OpenOptions::new()
        .append(true)
        .open(path(base, grant).unwrap())
        .unwrap();
    ledger.write_all(b"[").unwrap();
    assert!(update(base, grant, 0, None).is_err());
}
