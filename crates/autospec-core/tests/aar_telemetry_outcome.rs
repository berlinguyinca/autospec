//! AAR spec sections 14 and 15: telemetry records and outcome optimization.

use autospec_core::aar::classify::TaskClass;
use autospec_core::aar::outcome::{
    apply_policy_override, recommend, score_outcome, ExecutionOutcome, HardPolicy, OutcomeSignals,
    ProfileStats, QualityThreshold,
};
use autospec_core::aar::telemetry::{
    ExecutionTelemetry, FailureCategory, ReviewOutcome, REDACTED, TELEMETRY_SCHEMA_VERSION,
};

fn telemetry() -> ExecutionTelemetry {
    ExecutionTelemetry {
        task_id: "task-1".to_string(),
        spec_id: "spec-1".to_string(),
        repository: "berlinguyinca/autospec".to_string(),
        base_revision: "af8591e".to_string(),
        role: "implementer".to_string(),
        harness: "pi".to_string(),
        model_id: "qwen3.8-27b".to_string(),
        node_id: "node-1".to_string(),
        prompt_tokens: 10_000,
        cached_prompt_tokens: 8_000,
        new_prefill_tokens: 2_000,
        output_tokens: 900,
        tests_run: 12,
        tests_passed: 12,
        review_outcome: ReviewOutcome::Approved,
        success: true,
        ..ExecutionTelemetry::default()
    }
}

#[test]
fn a_record_carries_its_schema_version() {
    assert_eq!(telemetry().schema_version, TELEMETRY_SCHEMA_VERSION);
}

/// Section 11 requires total, cached and newly-prefilled tokens to be
/// distinguishable; a record where they cannot add up is rejected.
#[test]
fn token_accounting_must_add_up() {
    assert!(telemetry().validate().is_ok());

    let inconsistent = ExecutionTelemetry {
        cached_prompt_tokens: 8_000,
        new_prefill_tokens: 5_000,
        ..telemetry()
    };

    assert!(inconsistent
        .validate()
        .unwrap_err()
        .contains("!= prompt_tokens"));
}

#[test]
fn the_cache_hit_rate_is_derivable_from_the_record() {
    assert_eq!(telemetry().cache_hit_rate(), 0.8);
    assert_eq!(
        ExecutionTelemetry::default().cache_hit_rate(),
        0.0,
        "an empty prompt must not divide by zero"
    );
}

#[test]
fn a_successful_record_may_not_carry_a_failure_category() {
    let contradictory = ExecutionTelemetry {
        failure_category: FailureCategory::TestsFailed,
        ..telemetry()
    };

    assert!(contradictory
        .validate()
        .unwrap_err()
        .contains("failure category"));
}

#[test]
fn a_failed_record_must_carry_a_failure_category() {
    let unexplained = ExecutionTelemetry {
        success: false,
        ..telemetry()
    };

    assert!(unexplained
        .validate()
        .unwrap_err()
        .contains("must carry a failure category"));
}

#[test]
fn more_tests_passing_than_ran_is_rejected() {
    let impossible = ExecutionTelemetry {
        tests_run: 3,
        tests_passed: 5,
        ..telemetry()
    };

    assert!(impossible.validate().is_err());
}

#[test]
fn free_text_is_redacted_before_export() {
    let record = ExecutionTelemetry {
        success: false,
        failure_category: FailureCategory::TestsFailed,
        failure_detail: "panicked at src/secret_path.rs: token=abc".to_string(),
        ..telemetry()
    };

    let redacted = record.redacted();

    assert_eq!(redacted.failure_detail, REDACTED);
    assert!(!redacted.to_json_line().expect("serializes").contains("abc"));
}

#[test]
fn a_record_serializes_to_one_jsonl_line() {
    let line = telemetry().to_json_line().expect("serializes");

    assert!(line.ends_with('\n'));
    assert_eq!(line.matches('\n').count(), 1);
    assert!(line.contains("\"model_id\":\"qwen3.8-27b\""));
    assert!(line.contains("\"review_outcome\":\"approved\""));
}

#[test]
fn a_clean_success_scores_near_the_top() {
    let score = score_outcome(
        &ExecutionOutcome {
            success: true,
            tests_passed: true,
            review_passed: true,
            prompt_tokens: 10_000,
            cached_prompt_tokens: 9_000,
            ..ExecutionOutcome::default()
        },
        &OutcomeSignals {
            acceptance_criteria_total: 4,
            acceptance_criteria_met: 4,
            ..OutcomeSignals::default()
        },
    );

    assert_eq!(score.quality, 1.0);
    assert!(score.efficiency > 0.9);
}

#[test]
fn regressions_and_human_corrections_reduce_quality() {
    let clean = score_outcome(
        &ExecutionOutcome {
            success: true,
            tests_passed: true,
            review_passed: true,
            ..ExecutionOutcome::default()
        },
        &OutcomeSignals::default(),
    );
    let messy = score_outcome(
        &ExecutionOutcome {
            success: true,
            tests_passed: true,
            review_passed: true,
            ..ExecutionOutcome::default()
        },
        &OutcomeSignals {
            regressions_introduced: 1,
            human_corrections: 2,
            ..OutcomeSignals::default()
        },
    );

    assert!(messy.quality < clean.quality);
    assert!(messy
        .reasons
        .iter()
        .any(|reason| reason.contains("regression")));
}

/// The reason lines are the audit trail: they are what an operator reads to
/// understand a score. Each quality axis contributes one, carrying the weight
/// that was applied, so the text must name the axis and the number must match.
#[test]
fn each_quality_axis_emits_its_own_labelled_reason() {
    let score = score_outcome(
        &ExecutionOutcome {
            success: true,
            tests_passed: true,
            review_passed: true,
            ..ExecutionOutcome::default()
        },
        &OutcomeSignals {
            acceptance_criteria_total: 2,
            acceptance_criteria_met: 1,
            ..OutcomeSignals::default()
        },
    );

    assert!(
        score
            .reasons
            .contains(&"task succeeded (+0.40)".to_string()),
        "reasons: {:?}",
        score.reasons
    );
    assert!(
        score.reasons.contains(&"tests passed (+0.20)".to_string()),
        "reasons: {:?}",
        score.reasons
    );
    assert!(
        score
            .reasons
            .contains(&"independent review passed (+0.20)".to_string()),
        "reasons: {:?}",
        score.reasons
    );
    assert!(
        score
            .reasons
            .iter()
            .any(|r| r.starts_with("acceptance coverage 0.50")),
        "reasons: {:?}",
        score.reasons
    );
}

/// The cache bonus and the churn penalty are both on the efficiency axis and
/// neither had a test. Each moves efficiency by a known amount.
#[test]
fn cache_hits_raise_and_edit_churn_lowers_efficiency() {
    // The baseline carries retries so its efficiency sits below the 1.0 clamp.
    // A clean baseline is already at the clamp, where the cache bonus has no
    // room to show — which is exactly why this case was missing.
    let base = score_outcome(
        &ExecutionOutcome {
            success: true,
            retries: 2,
            ..ExecutionOutcome::default()
        },
        &OutcomeSignals::default(),
    );

    let cached = score_outcome(
        &ExecutionOutcome {
            success: true,
            retries: 2,
            prompt_tokens: 1_000,
            cached_prompt_tokens: 500,
            ..ExecutionOutcome::default()
        },
        &OutcomeSignals::default(),
    );
    assert!(
        cached.efficiency > base.efficiency,
        "a 0.50 cache rate must raise efficiency: {} vs {}",
        cached.efficiency,
        base.efficiency
    );
    assert!(
        cached
            .reasons
            .iter()
            .any(|r| r.contains("cache hit rate 0.50")),
        "reasons: {:?}",
        cached.reasons
    );

    // Churn is measured against a clean baseline, because the comparison has
    // to hold everything else constant — the cache baseline above carries
    // retries, which would confound it.
    let clean = score_outcome(
        &ExecutionOutcome {
            success: true,
            ..ExecutionOutcome::default()
        },
        &OutcomeSignals::default(),
    );
    let churny = score_outcome(
        &ExecutionOutcome {
            success: true,
            ..ExecutionOutcome::default()
        },
        &OutcomeSignals {
            edits: 10,
            unnecessary_changes: 5,
            ..OutcomeSignals::default()
        },
    );
    assert!(
        churny.efficiency < clean.efficiency,
        "churn 0.50 must lower efficiency: {} vs {}",
        churny.efficiency,
        clean.efficiency
    );
    assert!(
        churny.reasons.iter().any(|r| r.contains("edit churn 0.50")),
        "reasons: {:?}",
        churny.reasons
    );
}

/// Composite is 0.75 quality + 0.25 efficiency. No test asserted that
/// weighting.
///
/// The first version of this test used a high-quality / low-efficiency case and
/// still let a swapped-weights mutant through — because both axes happened to
/// land on 0.8, where any weighting gives the same answer. The case below keeps
/// them far apart (quality 0.4, efficiency 0.1) so the weights are observable.
#[test]
fn composite_weights_quality_above_efficiency() {
    let skewed = score_outcome(
        // success only, no tests, no review: quality 0.4
        &ExecutionOutcome {
            success: true,
            retries: 6, // efficiency 1.0 - 0.90 = 0.1
            ..ExecutionOutcome::default()
        },
        &OutcomeSignals::default(),
    );

    assert!(
        skewed.composite > skewed.efficiency,
        "quality is weighted more heavily, so composite {} must sit above efficiency {}",
        skewed.composite,
        skewed.efficiency
    );
    assert!(
        skewed.composite < skewed.quality,
        "composite {} must sit below quality {}",
        skewed.composite,
        skewed.quality
    );
    // The weighting itself. Not an interpolation: 0.75*quality + 0.25*efficiency
    // is a fixed-weight blend, and asserting it with the axes far apart is what
    // makes a swapped pair visible.
    let blended = skewed.quality * 0.75 + skewed.efficiency * 0.25;
    assert!(
        (skewed.composite - blended).abs() < 1e-9,
        "composite {} != 0.75*{} + 0.25*{} = {}",
        skewed.composite,
        skewed.quality,
        skewed.efficiency,
        blended
    );
}

/// Each penalty is a separate table entry with its own weight. A mutant that
/// zeroes one is invisible unless that signal alone is exercised.
#[test]
fn each_penalty_lowers_quality_by_its_own_weight() {
    let base = score_outcome(
        &ExecutionOutcome {
            success: true,
            ..ExecutionOutcome::default()
        },
        &OutcomeSignals::default(),
    );

    let cases: [(OutcomeSignals, &str, f64); 4] = [
        (
            OutcomeSignals {
                regressions_introduced: 1,
                ..Default::default()
            },
            "regression",
            0.25,
        ),
        (
            OutcomeSignals {
                human_corrections: 1,
                ..Default::default()
            },
            "human correction",
            0.15,
        ),
        (
            OutcomeSignals {
                policy_violations: 1,
                ..Default::default()
            },
            "policy violation",
            0.20,
        ),
        (
            // edits 0 keeps the churn penalty out of this comparison.
            OutcomeSignals {
                unnecessary_changes: 1,
                ..Default::default()
            },
            "unnecessary change",
            0.05,
        ),
    ];

    for (signals, label, expected_deduction) in cases {
        let score = score_outcome(
            &ExecutionOutcome {
                success: true,
                ..Default::default()
            },
            &signals,
        );
        assert!(
            score.reasons.iter().any(|r| r.contains(label)),
            "{label} produced no reason line: {:?}",
            score.reasons
        );
        assert!(
            (score.quality - (base.quality - expected_deduction)).abs() < 1e-9,
            "{label} at count 1 should deduct {expected_deduction:.2}; quality was {} not {}",
            score.quality,
            base.quality - expected_deduction
        );
    }
}

/// Quality floors at 0.0. The four positive axes sum to exactly 1.0, so the
/// upper clamp is unreachable and only the lower one can bite — when a failure
/// outweighs whatever success earned.
#[test]
fn quality_floors_at_zero_rather_than_going_negative() {
    let score = score_outcome(
        &ExecutionOutcome::default(), // nothing earned
        &OutcomeSignals {
            policy_violations: 20, // 20 * 0.20 = 4.0 deducted
            ..OutcomeSignals::default()
        },
    );

    assert_eq!(score.quality, 0.0, "quality must floor at 0, not -4.00");
    assert_eq!(
        score.efficiency, 1.0,
        "the floor applies to quality alone, not efficiency"
    );
}

#[test]
fn retries_reduce_efficiency() {
    let score = score_outcome(
        &ExecutionOutcome {
            success: true,
            retries: 3,
            ..ExecutionOutcome::default()
        },
        &OutcomeSignals::default(),
    );

    assert!(score.efficiency < 0.6);
}

/// The Wilson lower bound is what stops a lucky three-run profile from
/// outranking a hundred-run one.
#[test]
fn a_small_perfect_sample_ranks_below_a_large_good_one() {
    let lucky = ProfileStats {
        profile_key: "lucky".to_string(),
        task_class: TaskClass::Bugfix,
        reasoning_budget: "normal".to_string(),
        samples: 3,
        successes: 3,
        mean_latency_ms: 1_000,
        mean_cost_micros: 0,
    };
    let proven = ProfileStats {
        profile_key: "proven".to_string(),
        samples: 100,
        successes: 92,
        ..lucky.clone()
    };

    assert!(lucky.success_lower_bound() < proven.success_lower_bound());
}

#[test]
fn the_cheapest_profile_meeting_the_threshold_is_recommended() {
    let base = ProfileStats {
        profile_key: String::new(),
        task_class: TaskClass::Bugfix,
        reasoning_budget: "normal".to_string(),
        samples: 100,
        successes: 92,
        mean_latency_ms: 5_000,
        mean_cost_micros: 0,
    };
    let candidates = [
        ProfileStats {
            profile_key: "expensive-cloud".to_string(),
            successes: 99,
            mean_cost_micros: 50_000,
            mean_latency_ms: 2_000,
            ..base.clone()
        },
        ProfileStats {
            profile_key: "cheap-local".to_string(),
            mean_cost_micros: 0,
            ..base.clone()
        },
    ];

    let recommendation = recommend(&candidates, &QualityThreshold::default());

    assert_eq!(recommendation.profile_key.as_deref(), Some("cheap-local"));
    assert!(recommendation
        .rationale
        .iter()
        .any(|reason| reason.contains("cheapest configuration")));
}

#[test]
fn an_under_sampled_profile_is_not_recommended() {
    let candidates = [ProfileStats {
        profile_key: "new".to_string(),
        task_class: TaskClass::Bugfix,
        reasoning_budget: "normal".to_string(),
        samples: 2,
        successes: 2,
        mean_latency_ms: 100,
        mean_cost_micros: 0,
    }];

    let recommendation = recommend(&candidates, &QualityThreshold::default());

    assert_eq!(recommendation.profile_key, None);
    assert!(recommendation.rationale[0].contains("below minimum"));
}

#[test]
fn a_profile_below_the_quality_bar_is_not_recommended_however_cheap() {
    let candidates = [ProfileStats {
        profile_key: "free-but-bad".to_string(),
        task_class: TaskClass::Bugfix,
        reasoning_budget: "tiny".to_string(),
        samples: 100,
        successes: 40,
        mean_latency_ms: 10,
        mean_cost_micros: 0,
    }];

    let recommendation = recommend(&candidates, &QualityThreshold::default());

    assert_eq!(recommendation.profile_key, None);
}

/// Hard policy always overrides a learned recommendation.
#[test]
fn a_denied_profile_is_dropped_from_the_recommendation() {
    let candidates = [ProfileStats {
        profile_key: "denied".to_string(),
        task_class: TaskClass::Bugfix,
        reasoning_budget: "normal".to_string(),
        samples: 100,
        successes: 95,
        mean_latency_ms: 100,
        mean_cost_micros: 0,
    }];
    let recommendation = recommend(&candidates, &QualityThreshold::default());

    let overridden = apply_policy_override(
        recommendation,
        &HardPolicy {
            denied_profiles: vec!["denied".to_string()],
            ..HardPolicy::default()
        },
    );

    assert_eq!(overridden.profile_key, None);
    assert!(overridden.overridden_by_policy);
}

#[test]
fn a_pinned_profile_replaces_the_learned_recommendation() {
    let candidates = [ProfileStats {
        profile_key: "learned".to_string(),
        task_class: TaskClass::Bugfix,
        reasoning_budget: "normal".to_string(),
        samples: 100,
        successes: 95,
        mean_latency_ms: 100,
        mean_cost_micros: 0,
    }];
    let recommendation = recommend(&candidates, &QualityThreshold::default());

    let overridden = apply_policy_override(
        recommendation,
        &HardPolicy {
            pinned_profile: Some("operator-choice".to_string()),
            pinned_reasoning_budget: Some("complex".to_string()),
            ..HardPolicy::default()
        },
    );

    assert_eq!(overridden.profile_key.as_deref(), Some("operator-choice"));
    assert_eq!(overridden.reasoning_budget.as_deref(), Some("complex"));
    assert!(overridden.overridden_by_policy);
}

#[test]
fn a_policy_that_agrees_with_the_recommendation_is_not_marked_as_an_override() {
    let candidates = [ProfileStats {
        profile_key: "agreed".to_string(),
        task_class: TaskClass::Bugfix,
        reasoning_budget: "normal".to_string(),
        samples: 100,
        successes: 95,
        mean_latency_ms: 100,
        mean_cost_micros: 0,
    }];
    let recommendation = recommend(&candidates, &QualityThreshold::default());

    let overridden = apply_policy_override(
        recommendation,
        &HardPolicy {
            pinned_profile: Some("agreed".to_string()),
            pinned_reasoning_budget: Some("normal".to_string()),
            ..HardPolicy::default()
        },
    );

    assert!(!overridden.overridden_by_policy);
}
