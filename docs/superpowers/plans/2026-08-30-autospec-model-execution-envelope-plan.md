# AutoSpec Model Execution Envelope Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Select measured local-model capacity and emit a validated neutral execution envelope without model-name heuristics.

**Architecture:** Extend model profiles with a `capacity` mapping, validate it centrally, generate a versioned JSON envelope, and reject or split initial task packets that exceed its trigger. Existing `ctx` labels remain task-size classifications.

**Tech Stack:** Bash, jq, existing YAML helpers, Bats, JSON Schema.

**Spec:** `/Users/wohlgemuth/IdeaProjects/autospec/docs/superpowers/specs/2026-08-30-pi-safe-context-execution-envelope-design.md`

## Global Constraints

- AutoSpec decides; the orchestrator carries/enforces.
- Local unattended profiles require measured capacity or an explicit conservative fallback.
- Never infer capacity from model names.
- Preserve cloud profiles and current `ctx` routing.

---

### Task 1: Validate measured capacity profiles

**Files:**
- Create: `schemas/model-execution-envelope.schema.json`
- Create: `scripts/validate-model-capacity.sh`
- Modify: `examples/model-profiles.yml`
- Test: `tests/model-capacity-profile.bats`

**Interfaces:**
- Produces a validated capacity mapping and envelope schema.

- [ ] **Step 1: Write failing valid/missing/invalid/cloud Bats cases**

```bash
run bash "$REPO_ROOT/scripts/validate-model-capacity.sh" --profiles-file "$profiles" --profile qwen-local
[ "$status" -eq 0 ]
```

- [ ] **Step 2: Run `bats tests/model-capacity-profile.bats` and verify RED**
- [ ] **Step 3: Implement positive-integer and arithmetic validation**

Require `trigger <= safe_prefill - max_output`, `safe_prefill <= advertised`, recovery attempts `0..1`, and measurement ID/date/client/version for local profiles.

- [ ] **Step 4: Run tests and commit**

```bash
git add schemas/model-execution-envelope.schema.json scripts/validate-model-capacity.sh examples/model-profiles.yml tests/model-capacity-profile.bats
git commit -m "Require measured capacity for local model profiles"
```

### Task 2: Build the execution envelope

**Files:**
- Create: `scripts/build-model-execution-envelope.sh`
- Modify: `skills/autospec-run/scripts/select-model-profile.sh`
- Test: `tests/model-execution-envelope.bats`
- Test: `tests/select-model-profile.bats`

**Interfaces:**
- Consumes the selected profile.
- Produces one `autospec.dev/v1alpha1` JSON envelope with exact capacity values.

- [ ] **Step 1: Write failing preservation and fail-closed tests**
- [ ] **Step 2: Run the two Bats files and verify RED**
- [ ] **Step 3: Implement the builder using existing dependencies**

```json
{"apiVersion":"autospec.dev/v1alpha1","capacity":{"advertised_context_tokens":32768,"safe_prefill_tokens":28672,"compaction_trigger_tokens":24576,"max_output_tokens":4096,"max_tool_calls_per_session":25,"capacity_recovery_attempts":1,"measured_profile_id":"m4pro-48gb-omlx-qwen38-27b-oq4-20260830"}}
```

- [ ] **Step 4: Run tests and commit**

```bash
git add scripts/build-model-execution-envelope.sh skills/autospec-run/scripts/select-model-profile.sh tests
git commit -m "Emit measured model execution envelopes"
```

### Task 3: Split oversized initial task packets

**Files:**
- Create: `scripts/check-task-packet-capacity.sh`
- Modify: `skills/autospec-run/SKILL.md`
- Modify: `skills/autospec-run/opencode/agent.md`
- Modify: `skills/autospec-run/codex/prompt.md`
- Test: `tests/task-packet-capacity.bats`

**Interfaces:**
- Consumes serialized packet and envelope trigger.
- Produces `fits` or a deterministic child-count split directive.

- [ ] **Step 1: Write failing below/exact/oversized/indivisible tests**
- [ ] **Step 2: Implement using the repository's existing token-estimation convention**
- [ ] **Step 3: Run the canonical skill-trio synchronization and `autospec validate`**
- [ ] **Step 4: Commit and run all four focused Bats suites**

```bash
bats tests/model-capacity-profile.bats tests/model-execution-envelope.bats tests/task-packet-capacity.bats tests/select-model-profile.bats
git add scripts/check-task-packet-capacity.sh skills/autospec-run tests/task-packet-capacity.bats
git commit -m "Split task packets before local context saturation"
```

