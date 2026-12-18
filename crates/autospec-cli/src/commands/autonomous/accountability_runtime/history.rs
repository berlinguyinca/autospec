use super::*;

pub(in crate::commands::autonomous) fn accountability_root(
    layout: &RunLayout,
    explicit_epic: Option<u64>,
) -> Result<PathBuf, CommandFailure> {
    let primary = layout.state_dir.join("accountability");
    let Some(epic) = explicit_epic else {
        return Ok(primary);
    };
    if primary.exists() {
        let store = accountability::AccountabilityStore::open(&primary)
            .map_err(|error| CommandFailure::diagnostic(error.to_string()))?;
        if store.status().epic_number == Some(epic) {
            return Ok(primary);
        }
    }
    Ok(layout
        .state_dir
        .join("accountability-resumes")
        .join(format!("epic-{epic}")))
}

pub(in crate::commands::autonomous) fn archive_accountability_root(
    layout: &RunLayout,
    root: &Path,
) -> Result<(), CommandFailure> {
    let store = accountability::AccountabilityStore::open(root)
        .map_err(|error| CommandFailure::diagnostic(error.to_string()))?;
    let run_id = store
        .status()
        .run_id
        .unwrap_or_else(|| "unbound".to_string());
    drop(store);
    let history = layout.state_dir.join("accountability-history");
    fs::create_dir_all(&history).map_err(|error| {
        CommandFailure::diagnostic(format!("cannot create {}: {error}", history.display()))
    })?;
    #[cfg(unix)]
    fs::set_permissions(&history, fs::Permissions::from_mode(0o700)).map_err(|error| {
        CommandFailure::diagnostic(format!("cannot privatize {}: {error}", history.display()))
    })?;
    let serial = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let destination = history.join(format!("{}-{serial}", &run_id[..run_id.len().min(16)]));
    fs::rename(root, &destination).map_err(|error| {
        CommandFailure::diagnostic(format!(
            "cannot archive prior accountability run {}: {error}",
            root.display()
        ))
    })
}
