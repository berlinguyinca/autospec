use super::*;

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
