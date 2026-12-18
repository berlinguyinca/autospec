use super::*;

mod review_binding;
pub(super) use review_binding::*;
mod review_dispatch;
pub(super) use review_dispatch::*;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ResolvedReviewPolicy {
    pub(crate) requirements: ReviewRequirements,
    pub(crate) reviewer_harness: HarnessKind,
    pub(crate) provider_diversified: bool,
    pub(crate) selection_reason: String,
}

pub(crate) fn resolve_review_policy(
    config: &HarnessConfig,
    requirements: ReviewRequirements,
    implementer_harness: HarnessKind,
    environment: &BTreeMap<String, OsString>,
) -> Result<ResolvedReviewPolicy, String> {
    let available = available_review_harnesses(config, environment);
    let implementer_available = available.contains(&implementer_harness);

    if let Some((reviewer_harness, provider_diversified, selection_reason)) = risk_review_selection(
        &requirements,
        &available,
        implementer_harness,
        implementer_available,
        environment,
    )? {
        return Ok(ResolvedReviewPolicy {
            requirements,
            reviewer_harness,
            provider_diversified,
            selection_reason: selection_reason.to_string(),
        });
    }

    let reviewer_harness = if implementer_available {
        implementer_harness
    } else {
        available.first().copied().ok_or_else(|| {
            "executor_harness_unknown: no configured reviewer harness is available on PATH"
                .to_string()
        })?
    };
    let selection_reason = if reviewer_harness == implementer_harness {
        "normal:implementer-provider"
    } else {
        "normal:available-provider"
    };
    Ok(ResolvedReviewPolicy {
        requirements,
        reviewer_harness,
        provider_diversified: providers_are_diverse(
            reviewer_harness,
            implementer_harness,
            environment,
        ),
        selection_reason: selection_reason_with_pi_provider(
            reviewer_harness,
            selection_reason,
            environment,
        ),
    })
}

fn risk_review_selection(
    requirements: &ReviewRequirements,
    available: &[HarnessKind],
    implementer: HarnessKind,
    implementer_available: bool,
    environment: &BTreeMap<String, OsString>,
) -> Result<Option<(HarnessKind, bool, String)>, String> {
    if !requirements.prefer_provider_diversity {
        return Ok(None);
    }
    if let Some(alternate) = alternate_provider_harness(available, implementer, environment) {
        return Ok(Some((
            alternate,
            true,
            selection_reason_with_pi_provider(alternate, "risk:provider-diversified", environment),
        )));
    }
    if requirements.require_provider_diversity {
        return Err(
            "critical review requires an alternate provider; none is configured and available"
                .to_string(),
        );
    }
    if implementer_available {
        return Ok(Some((
            implementer,
            false,
            selection_reason_with_pi_provider(
                implementer,
                "risk:same-provider-high-reasoning-fallback",
                environment,
            ),
        )));
    }
    Ok(None)
}

fn alternate_provider_harness(
    available: &[HarnessKind],
    implementer: HarnessKind,
    environment: &BTreeMap<String, OsString>,
) -> Option<HarnessKind> {
    available
        .iter()
        .copied()
        .find(|kind| providers_are_diverse(*kind, implementer, environment))
}

fn providers_are_diverse(
    left: HarnessKind,
    right: HarnessKind,
    environment: &BTreeMap<String, OsString>,
) -> bool {
    match (
        known_provider(left, environment),
        known_provider(right, environment),
    ) {
        (Some(left), Some(right)) => left != right,
        _ => false,
    }
}

pub(super) fn known_provider(
    kind: HarnessKind,
    environment: &BTreeMap<String, OsString>,
) -> Option<String> {
    match kind {
        HarnessKind::Claude => Some("anthropic".to_string()),
        HarnessKind::Codex => Some("openai".to_string()),
        // OpenCode is a harness, not a provider. Its configured model can be
        // backed by either provider, so treating it as independent would invent
        // evidence the runtime does not possess.
        HarnessKind::OpenCode => None,
        // Pi's provider is configurable; trust only the host's own declaration
        // via AUTOSPEC_PI_PROVIDER. Unset or blank means undeclared.
        HarnessKind::Pi => declared_pi_provider(environment),
    }
}

fn declared_pi_provider(environment: &BTreeMap<String, OsString>) -> Option<String> {
    environment
        .get("AUTOSPEC_PI_PROVIDER")
        .and_then(|value| value.to_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase)
}

fn selection_reason_with_pi_provider(
    reviewer: HarnessKind,
    base: &str,
    environment: &BTreeMap<String, OsString>,
) -> String {
    if reviewer == HarnessKind::Pi {
        if let Some(provider) = declared_pi_provider(environment) {
            return format!("{base}:{provider}");
        }
    }
    base.to_string()
}

fn available_review_harnesses(
    config: &HarnessConfig,
    environment: &BTreeMap<String, OsString>,
) -> Vec<HarnessKind> {
    let mut available = Vec::new();
    for alias in &config.aliases {
        if available.contains(&alias.kind) {
            continue;
        }
        if resolve_review_harness(config, alias.kind, environment).is_ok() {
            available.push(alias.kind);
        }
    }
    available
}

fn resolve_review_harness(
    config: &HarnessConfig,
    kind: HarnessKind,
    environment: &BTreeMap<String, OsString>,
) -> Result<ResolvedHarness, String> {
    let mut selected_environment = environment.clone();
    selected_environment.insert(
        "AUTOSPEC_HANDOFF_DISPATCHER_KIND".to_string(),
        OsString::from(kind.as_str()),
    );
    config.resolve(&selected_environment)
}

/// Strengthen selection without changing the requirements digest already
/// sealed into integration evidence at the premerge stage.
pub(super) fn resolve_roadmap_reviewer(
    config: &HarnessConfig,
    requirements: ReviewRequirements,
    implementer: HarnessKind,
    environment: &BTreeMap<String, OsString>,
) -> Result<ResolvedReviewPolicy, String> {
    let reviewer = roadmap_reviewer_harness(config, implementer, environment)?.kind;
    Ok(ResolvedReviewPolicy {
        requirements,
        reviewer_harness: reviewer,
        provider_diversified: true,
        selection_reason: selection_reason_with_pi_provider(
            reviewer,
            "roadmap:provider-diversified",
            environment,
        ),
    })
}

pub(super) fn roadmap_reviewer_harness(
    config: &HarnessConfig,
    implementer: HarnessKind,
    environment: &BTreeMap<String, OsString>,
) -> Result<ResolvedHarness, String> {
    let original = resolve_review_harness(config, implementer, environment)?;
    for alias in &config.aliases {
        if !providers_are_diverse(alias.kind, implementer, environment) {
            continue;
        }
        if let Ok(candidate) = resolve_review_harness(config, alias.kind, environment) {
            if candidate.executable == original.executable {
                continue;
            }
            #[cfg(unix)]
            {
                let a = fs::metadata(&original.executable).map_err(|e| e.to_string())?;
                let b = fs::metadata(&candidate.executable).map_err(|e| e.to_string())?;
                if (a.dev(), a.ino()) == (b.dev(), b.ino()) {
                    continue;
                }
            }
            return Ok(candidate);
        }
    }
    Err("roadmap review requires an independent harness on a different known provider".into())
}

pub(super) fn resolve_independent_reviewer(
    request: &ExecutorBridgeRequest,
    state: &PersistedInvocation,
    environment: &BTreeMap<String, OsString>,
    artifact_root: &Path,
) -> Result<IndependentReviewer, String> {
    if environment.contains_key("AUTOSPEC_EXECUTOR_REVIEW_COMMAND") {
        return Err(
            "unstructured review commands cannot authorize production review; configure a structured harness alias"
                .to_string(),
        );
    }

    let config = HarnessConfig::load(&state.identity.repository_path, environment)?;
    let inventory = executor_review_inventory(state)?;
    let requirements = review_requirements_for_inventory(request, &inventory);
    let policy = if roadmap_review::mode(&request.state_path, state)?.is_some() {
        resolve_roadmap_reviewer(&config, requirements, state.harness, environment)?
    } else {
        resolve_review_policy(&config, requirements, state.harness, environment)?
    };
    let evidence = load_bound_review_evidence(state, &policy.requirements, inventory)?;
    let resolved = resolve_review_harness(&config, policy.reviewer_harness, environment)?;
    validate_external_reviewer_executable(state, &resolved.executable)?;
    ensure_private_directory(artifact_root)?;
    let artifact_root = fs::canonicalize(artifact_root)
        .map_err(|error| format!("canonicalize reviewer artifact root: {error}"))?;
    validate_external_reviewer_artifact_root(state, &artifact_root)?;
    let harness_artifact = artifact_root.join("harness-result.txt");
    if resolved.kind == HarnessKind::Codex {
        prepare_private_reviewer_result(&harness_artifact)?;
    }
    let prompt = bound_independent_reviewer_prompt(request, state, &policy, &evidence)?;
    let invocation =
        resolved.review_invocation(&state.identity.worktree, &harness_artifact, &prompt)?;
    let mut validated = validate_invocation(&invocation, &state.identity.worktree)?;
    validated.environment_overrides =
        sanitized_reviewer_environment(resolved.kind, environment, state, &artifact_root)?;
    let head = state
        .head_oid
        .as_deref()
        .ok_or_else(|| "executor structured review requires a stable head".to_string())?;
    let automatic = prepare_bound_reviewer_normalizer(
        resolved.kind,
        &validated,
        &artifact_root,
        head,
        &evidence.integration_citations(),
    )?;
    validate_external_reviewer_executable(state, &automatic.normalizer)?;
    Ok(IndependentReviewer {
        plan: DirectCommandPlan {
            commands: vec![DirectCommand::automatic_reviewer(
                vec![automatic.normalizer.display().to_string()],
                &automatic,
            )?],
        },
        automatic: Some(automatic),
        policy,
    })
}
