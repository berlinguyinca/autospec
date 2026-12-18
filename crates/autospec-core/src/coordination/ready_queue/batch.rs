use super::*;

impl ReadyQueuePlan {
    /// Local failure caps are issue-specific. Re-use the exact serial/worker
    /// policy when looking past one. Keep the original rejection visible if
    /// there is no alternative.
    pub fn defer_capped(&mut self, capped: &BTreeSet<u64>, limit: usize) {
        if capped.is_empty() || self.ready.iter().all(|v| capped.contains(&v.issue.number)) {
            return;
        }
        self.defer_blocked(capped, limit, "failure_cap");
    }

    /// A roadmap may have only held pull requests. Never select a held fallback.
    pub fn defer_blocked(&mut self, capped: &BTreeSet<u64>, limit: usize, reason: &str) {
        self.ready.retain(|view| {
            if !capped.contains(&view.issue.number) {
                return true;
            }
            let mut blocked = view.clone();
            blocked.reason = Some(reason.into());
            blocked.readiness = None;
            self.blocked.push(blocked);
            false
        });
        self.batch = select_batch(&self.ready, limit.min(self.worker_cap.remaining));
        self.gate_counts = queue_gate_counts(
            self,
            self.gate_counts.open,
            self.gate_counts.candidate,
            self.gate_counts.reviewed,
        );
    }

    /// Parallel implementations require known, disjoint write sets. The
    /// compatibility queue may still select a pathless issue on its own.
    pub fn independent_batch(&self, limit: usize) -> Vec<&QueueIssueView> {
        let mut chosen: Vec<&QueueIssueView> = Vec::new();
        let mut protected = Vec::new();
        for active in &self.claimed {
            if !serialization_reasons(active).is_empty() {
                return Vec::new();
            }
            let Some(paths) = dispatch_paths(&active.body) else {
                return Vec::new();
            };
            protected.extend(paths);
        }
        for view in &self.ready {
            if chosen.len() >= limit.min(self.batch.len()) {
                break;
            }
            if self
                .claimed
                .iter()
                .any(|item| item.number == view.issue.number)
            {
                continue;
            }
            let paths = dispatch_paths(&view.issue.body);
            if view.parallel_safe != Some(true) || paths.is_none() {
                if chosen.is_empty() && self.claimed.is_empty() {
                    chosen.push(view);
                    break;
                }
                continue;
            }
            let paths = paths.unwrap_or_default();
            if paths.iter().any(|p| {
                protected
                    .iter()
                    .any(|other| p.starts_with(other) || other.starts_with(p))
            }) {
                continue;
            }
            protected.extend(paths);
            chosen.push(view);
        }
        chosen
    }
}

fn dispatch_paths(body: &str) -> Option<Vec<std::path::PathBuf>> {
    let mut paths = extract_paths(body);
    let mut resource = None;
    let mut domains = Vec::new();
    for line in markdown_section(body, "Concurrency").lines() {
        let line = line.trim();
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("parallel safe")
                && !value.trim().eq_ignore_ascii_case("yes")
            {
                return None;
            }
        }
        if let Some(section) = line.strip_prefix("### ") {
            resource = match section.trim().to_ascii_lowercase().as_str() {
                "conflict domains" => Some(true),
                "shared write surfaces" | "exclusive write ownership" => Some(false),
                _ => None,
            };
        } else if let (Some(domain), Some(entry)) = (resource, line.strip_prefix(['-', '*'])) {
            let entry = entry.trim().trim_matches('`').to_ascii_lowercase();
            if domain {
                domains.push(std::path::PathBuf::from(format!("/domain/{entry}")));
            } else {
                paths.push(entry);
            }
        }
    }
    // Include root-level files too. Refuse unknown globs or noncanonical
    // paths instead of treating an incomplete footprint as independent.
    for line in markdown_section(body, "Files touched")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        paths.push(
            line.strip_prefix(['-', '*'])
                .unwrap_or(line)
                .trim()
                .trim_matches('`')
                .to_owned(),
        );
    }
    if paths.is_empty() {
        return None;
    }
    let mut writes = paths
        .into_iter()
        .map(|path| {
            let p = std::path::PathBuf::from(path.to_ascii_lowercase());
            (!path.is_empty()
                && !path.contains(['*', '?', '[', ']', '\\'])
                && !path.chars().any(char::is_whitespace)
                && p.components()
                    .all(|part| matches!(part, std::path::Component::Normal(_))))
            .then_some(p)
        })
        .collect::<Option<Vec<_>>>()?;
    writes.extend(domains);
    Some(writes)
}
