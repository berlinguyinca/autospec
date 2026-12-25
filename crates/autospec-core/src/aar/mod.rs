//! Adaptive Agent Runtime (AAR).
//!
//! AAR turns a work item into an execution policy:
//!
//! ```text
//! task -> classify -> retrieve minimum context -> choose topology
//!      -> choose model -> choose reasoning budget -> execute
//!      -> measure -> evaluate -> learn
//! ```
//!
//! The division of responsibility is deliberate and load-bearing. AutoSpec
//! decides what intelligence is required; a harness (Pi first) executes the
//! agent loop; InferWeave finds eligible inference capacity; the engine runs
//! the model; AAR measures the outcome and improves the next decision. Nothing
//! in this module is Pi- or Qwen-specific: adapters live at the edges.
//!
//! Every module here is pure. Callers perform I/O with the plans these
//! functions return, which keeps policy testable without a model, a node, or a
//! worktree.

pub mod admission_obligation;
pub mod admission_throughput;
pub mod capsule;
pub mod classify;
pub mod context;
pub mod dashboard;
pub mod dispatch_fit;
pub mod escalation;
pub mod event_ledger;
pub mod execution_profile;
pub mod guards;
pub mod inferweave;
pub mod isolation;
pub mod knowledge;
pub mod liveness_bound;
pub mod memory;
pub mod metric;
pub mod outcome;
pub mod pi;
pub mod pi_events;
pub mod policy;
pub mod profile;
pub mod reasoning;
pub mod repair_controller;
pub mod result_target;
pub mod scheduling_contract;
pub mod stuck_sampling;
pub mod telemetry;
pub mod topology;
pub mod vertical_slice;

pub use admission_obligation::{
    check_covers, provisional_status, CheckPlacement, ConditionBehavior, MisplacedCheck,
    ProvisionalStatus, DEFAULT_MEASUREMENT_WINDOW_SECS,
};
pub use admission_throughput::{
    decide_admission, nonce_prefix, probe_prompt, prompt_shape, AdmissionBranch, AdmissionDecision,
    ProbeMeasurement, PromptShape,
};
pub use capsule::{RolePolicy, TaskCapsule};
pub use classify::{
    classify, Capability, ClassificationInput, Complexity, Risk, TaskClass, TaskClassification,
};
pub use context::{
    check_context_fit, context_policy_for, CacheFriendlyPrompt, ContextPolicy, ContextSegment,
    PromptBlock, RetrievalStrategy,
};
pub use dashboard::{
    advise, elapsed_ratio, percentile_nearest_rank, summarize_history, AdviceConfig, AdviceSource,
    HistorySummary, IssueSample, LiveWorkItem, Liveness, ProfileSample, RoutingAdvice,
    DEFAULT_LIVENESS_THRESHOLD_MS, DEFAULT_LOCKED_MODEL_FAMILY, DEFAULT_MIN_SAMPLES,
    LIVE_CARD_FIELDS, MIN_SUCCESS_RATE,
};
pub use dispatch_fit::{
    dispatch, mismatched_workers, parse_context_class, redispatch, slots_for_prompt,
    status_json_with_grant, status_json_with_prompt_size, ContextClass, ContextGrant,
    DispatchGrant, DispatchVerdict, Endpoint, MismatchedWorker, NO_ENDPOINT_LARGE_ENOUGH,
};
pub use escalation::{
    next_attempt, Attempt, EscalationContext, EscalationOutcome, EscalationPolicy, EscalationStep,
    QuotaState,
};
pub use event_ledger::{audit_ledger, to_ledger_lines, LedgerAudit, DISPATCH_RECORD_TYPE};
pub use execution_profile::{
    default_registry, family_slug, ExecutionBudgets, ExecutionProfile, ExecutionProfileRegistry,
    REGISTRY_VERSION, TIERS,
};
pub use guards::{
    evaluate_stop, EditAction, EditGuard, EditGuardViolation, EditPolicy, ExecutionProgress,
    StepEvent, StopPolicy, StopReason, ThrashDetector, ThrashFinding, ThrashResponse, ThrashSignal,
};
pub use inferweave::{
    route, CapabilityRequest, LatencyPriority, NodeOffer, RoutingDecision, SessionSeat,
};
pub use isolation::{
    IsolationViolation, ObservedEdits, ReviewVerdict, SessionArtifact, SessionGrant,
    SessionIsolation,
};
pub use knowledge::{
    affected_test_crates, digest_of, language_for, resolve_stages, scan_module, KnowledgeCache,
    Language, ModuleRecord, RefreshReport, Stage, StagePlan, StageProgress, StageStatus,
    KNOWLEDGE_DIR, KNOWLEDGE_FILE, REPOSITORY_TEST_COMMAND,
};
pub use memory::{MemoryEntry, MemoryFile, WorktreeMemory};
pub use metric::{Metric, MetricValue, UNKNOWN};
pub use outcome::{
    apply_policy_override, recommend, score_outcome, ExecutionOutcome, HardPolicy, OutcomeScore,
    ProfileStats, QualityThreshold, Recommendation,
};
pub use pi::{
    build_pi_argv, fold_events, parse_pi_event, pi_thinking_level, pi_tools_for, PiEvent, PiSessionSpec, WORKING_RULES,
};
// `EventKind` deliberately stays at `aar::pi_events::EventKind`: the aar level
// already re-exports `scheduling_contract::EventKind`.
pub use pi_events::{
    normalize_event, normalize_jsonl, PiEventRecord, SessionIdentity, EVENT_ALIASES,
    EVENT_RECORD_TYPE, EVENT_SCHEMA_VERSION, PI_HARNESS, ROUTING_LEDGER,
};
pub use policy::{
    decide, decide_for_classification, DecisionRecord, ExecutionPolicy, PolicyConfig,
    PolicyDecision,
};
pub use profile::{
    CapabilityScores, ModelProfile, ModelProfileRegistry, ModelRequirements, ProfileObservations,
};
pub use reasoning::{
    select_reasoning, ReasoningBudget, ReasoningHistory, ReasoningLimits, ReasoningSelection,
    SamplingProfile, SamplingRegistry,
};
pub use repair_controller::{
    AttemptRecord, BlockedHandoff, BuilderTier, FailureClass, RepairAction, RepairController,
    RepairPolicy, RepairRejection, RepairRequest, REPAIR_SCHEMA_VERSION,
};
pub use result_target::{
    evaluate_result_target, median_wall_ms, GateStatus, GateVerdict, ResultTarget,
};
pub use scheduling_contract::{
    admit, admit_interactive, cancellation_release_status, order_queue, ActiveDispatch, Admission,
    AffinityBinding, AffinityTable, CancellationReleaseStatus, CapacityLimits, DispatchPriority,
    EventKind, EventLog, InteractiveRefusal, NodeCapacity, PendingDispatch, RefusalReason,
    SchedulingEvent,
};
pub use telemetry::{ExecutionTelemetry, FailureCategory, ReviewOutcome};
pub use topology::{
    enforce_separation, select_topology, AgentRole, AgentTopology, Handoff, RoleAssignment,
    SeparationPolicy, SeparationVerdict,
};
pub use vertical_slice::{
    SliceBudget, SliceLedger, SliceRequest, SliceRun, Termination, LEDGER_FIELDS, LEDGER_FILE_NAME,
    MANDATORY_LEDGER_FIELDS, SLICE_LEDGER_SCHEMA_VERSION,
};
