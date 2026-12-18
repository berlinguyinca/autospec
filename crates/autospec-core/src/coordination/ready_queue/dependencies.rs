use super::*;

pub(super) fn evaluate_dependencies(
    issue: &RemoteIssue,
    known: &BTreeMap<u64, RemoteIssue>,
    policy: &QueuePolicy,
) -> (Vec<u64>, Vec<u64>, Vec<NonBlockingReference>) {
    let mut unmet = Vec::new();
    let mut cycles = Vec::new();
    let mut refs = Vec::new();
    for dependency in dependency_numbers(&issue.body) {
        let target = known.get(&dependency).cloned().unwrap_or_else(|| {
            RemoteIssue::open(
                dependency,
                format!("issue-{dependency}"),
                "",
                Vec::new(),
                "",
            )
        });
        if target.closed {
            continue;
        }
        if target.labels.iter().any(|label| {
            policy
                .non_blocking_dependency_labels
                .contains(&label.to_ascii_lowercase())
        }) {
            refs.push(NonBlockingReference {
                issue: dependency,
                reason: "epic_label".to_string(),
                cycle: false,
            });
            continue;
        }
        if target_tracks_issue(&target.body, issue.number) {
            refs.push(NonBlockingReference {
                issue: dependency,
                reason: "children_back_edge".to_string(),
                cycle: true,
            });
            continue;
        }
        if dependency_reaches(&target, issue.number, known, &mut BTreeSet::new()) {
            cycles.push(dependency);
        }
        unmet.push(dependency);
    }
    (unmet, cycles, refs)
}

pub(super) fn dependency_reaches(
    issue: &RemoteIssue,
    target: u64,
    known: &BTreeMap<u64, RemoteIssue>,
    seen: &mut BTreeSet<u64>,
) -> bool {
    if !seen.insert(issue.number) {
        return false;
    }
    dependency_numbers(&issue.body)
        .into_iter()
        .any(|dependency| {
            dependency == target
                || known
                    .get(&dependency)
                    .is_some_and(|next| dependency_reaches(next, target, known, seen))
        })
}
