# autospec-orchestrator Context Capacity Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Enforce AutoSpec's envelope through execution-private Pi configuration and durable capacity events.

**Architecture:** Add a neutral requirement to `orchestrator-core`, materialize it below the verified execution allocation, set `PI_CODING_AGENT_DIR` for Pi, and normalize capacity lifecycle events without selecting models or GPUs.

**Tech Stack:** Rust 2021, serde, Tokio, Docker Pi harness, JSONL reducer tests.

**Spec:** `/Users/wohlgemuth/IdeaProjects/autospec/docs/superpowers/specs/2026-08-30-pi-safe-context-execution-envelope-design.md`

## Global Constraints

- Never derive, enlarge, or replace the envelope.
- Pi configuration is execution-private.
- Recovery is durable and at most one attempt in `v1alpha1`.
- Terminal capacity failure is distinct from `ModelFailed`.

---

### Task 1: Add the neutral manifest contract

**Files:**
- Modify: `crates/orchestrator-core/src/manifest.rs`
- Modify: `crates/orchestrator-core/src/lib.rs`
- Modify: `examples/execution-manifest.yaml`
- Test: inline `validation_tests` in `manifest.rs`

**Interfaces:**
- Produces `ContextCapacityRequirement` and `ExecutionManifest.capacity`.

- [ ] **Step 1: Write failing serde/arithmetic tests**

```rust
assert!(capacity.compaction_trigger_tokens
    <= capacity.safe_prefill_tokens - capacity.max_output_tokens);
```

Cover zeros, safe-prefill above advertised, retries above one, and missing measured profile ID.

- [ ] **Step 2: Run `cargo test -p orchestrator-core manifest` and verify RED**
- [ ] **Step 3: Implement the type and validation without placement logic**
- [ ] **Step 4: Test and commit**

```bash
git add crates/orchestrator-core examples/execution-manifest.yaml
git commit -m "Carry measured context capacity in execution manifests"
```

### Task 2: Materialize private Pi configuration

**Files:**
- Modify: `crates/harness-pi/src/lib.rs`
- Modify: `crates/harness-pi/src/session.rs`
- Modify: `crates/orchestrator-worker/src/system.rs`
- Test: `crates/harness-pi/tests/pi_harness.rs`

**Interfaces:**
- Consumes `ContextCapacityRequirement`.
- Produces private `pi-agent/settings.json`/`models.json` and `PI_CODING_AGENT_DIR`.

- [ ] **Step 1: Write failing location, permissions, environment, resume-idempotence, and global-sentinel tests**
- [ ] **Step 2: Run `cargo test -p harness-pi --test pi_harness capacity` and verify RED**
- [ ] **Step 3: Atomically materialize exact values below `ExecutionLayout.session`**
- [ ] **Step 4: Wire through `VerifiedPiHarnessFactory`, test, and commit**

```bash
cargo test -p harness-pi --test pi_harness
git add crates/harness-pi crates/orchestrator-worker/src/system.rs
git commit -m "Isolate Pi context policy per execution"
```

### Task 3: Normalize capacity events

**Files:**
- Modify: `crates/orchestrator-core/src/error.rs`
- Modify: `crates/harness-pi/src/events.rs`
- Test: `crates/harness-pi/tests/pi_harness.rs`

**Interfaces:**
- Produces `FailureClass::ContextCapacityExceeded`.
- Consumes Pi `context_capacity`, `capacity_recovery`, and compaction events.

- [ ] **Step 1: Write failing recover/succeed and recover/exhaust reducer tests**
- [ ] **Step 2: Run focused tests and verify RED**
- [ ] **Step 3: Add durable reducer state; keep lifecycle events nonterminal during recovery**
- [ ] **Step 4: Test and commit**

```bash
cargo test -p harness-pi --test pi_harness
git add crates/orchestrator-core/src/error.rs crates/harness-pi/src/events.rs crates/harness-pi/tests/pi_harness.rs
git commit -m "Report exhausted context capacity distinctly"
```

### Task 4: End-to-end acceptance

**Files:**
- Modify: `crates/orchestrator-worker/tests/real_e2e.rs`
- Create: `docs/operations/pi-context-capacity.md`

**Interfaces:**
- Consumes Tasks 1–3 and the tested Pi fork.
- Produces stub-Pi recovery proof and opt-in real-oMLX evidence.

- [ ] **Step 1: Add a stub fixture that compacts, recovers, succeeds, and proves the task packet was written once**
- [ ] **Step 2: Run full Rust verification**

```bash
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

- [ ] **Step 3: Install the tested Pi fork and run the MANA Qwen evidence phase**

```bash
cd /Users/wohlgemuth/IdeaProjects/presentations
./mana2026-binbase-poster/run-model-comparison.zsh --qwen-only
```

Acceptance requires `checkpoints/evidence-ready.txt`, no oMLX prefill-memory rejection, and no manual phase restart.

- [ ] **Step 4: Commit evidence and pin the fork revision until upstream release**

```bash
git add crates/orchestrator-worker/tests/real_e2e.rs docs/operations/pi-context-capacity.md
git commit -m "Prove bounded Pi capacity recovery end to end"
```

