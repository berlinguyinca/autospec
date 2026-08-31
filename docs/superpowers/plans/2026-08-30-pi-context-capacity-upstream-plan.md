# Pi Context Capacity Upstream Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Validate Pi 0.84.4's between-tool-turn compaction and upstream measured-prefill policy, oMLX capacity classification, and structured recovery evidence.

**Architecture:** Fork `earendil-works/pi` at `main`. Preserve upstream `_compactBeforeNextAssistantResponse()`, extend model configuration with optional safe-prefill and trigger limits, normalize capacity failures in `pi-ai`, and expose content-free lifecycle events.

**Tech Stack:** TypeScript, pnpm, Vitest, Pi workspace packages.

**Spec:** `/Users/wohlgemuth/IdeaProjects/autospec/docs/superpowers/specs/2026-08-30-pi-safe-context-execution-envelope-design.md`

## Global Constraints

- Base on Pi 0.84.4 or newer; do not duplicate its pre-continuation hook.
- Optional fields preserve existing behavior when absent.
- Recovery retries once and never re-executes completed tools.
- Events contain counts/actions, never prompt text or chain-of-thought.

---

### Task 1: Fork and prove the upstream baseline

**Files:**
- Test: `packages/coding-agent/test/agent-session-compaction.test.ts`
- Inspect/modify only if the test exposes a defect: `packages/coding-agent/src/core/agent-session.ts`

**Interfaces:**
- Consumes: `_compactBeforeNextAssistantResponse(context: AgentContext)`.
- Produces: regression proof that a tool-result continuation compacts before its next request.

- [ ] **Step 1: Fork, clone, and branch**

```bash
cd /Users/wohlgemuth/IdeaProjects
gh repo fork earendil-works/pi --clone --remote --default-branch-only
cd pi
git remote rename origin fork
git remote add upstream https://github.com/earendil-works/pi.git
git fetch upstream main
git switch -c fix/context-capacity-preflight upstream/main
```

- [ ] **Step 2: Add the regression test**

```ts
it("compacts between tool rounds before the next provider request", async () => {
  // 100-token model window, 40-token reserve.
  // First assistant calls a tool; result pushes context above 60.
  // Assert request two contains a summary and tool execution count is one.
});
```

- [ ] **Step 3: Run the focused test**

Run: `pnpm --filter @earendil-works/pi-coding-agent test -- agent-session-compaction.test.ts`

Expected: PASS on 0.84.4. If it fails, implement the smallest correction in `_compactBeforeNextAssistantResponse()`.

- [ ] **Step 4: Commit**

```bash
git add packages/coding-agent/test/agent-session-compaction.test.ts packages/coding-agent/src/core/agent-session.ts
git commit -m "Prove compaction before autonomous tool continuation"
```

### Task 2: Add measured context-capacity policy

**Files:**
- Modify: `packages/ai/src/types.ts`
- Modify: `packages/coding-agent/src/core/model-config.ts`
- Modify: `packages/coding-agent/src/core/provider-composer.ts`
- Modify: `packages/coding-agent/src/core/compaction/compaction.ts`
- Test: `packages/coding-agent/test/compaction.test.ts`
- Test: `packages/coding-agent/test/model-runtime-modify-models-compat.test.ts`

**Interfaces:**
- Produces optional `safePrefillTokens` and `compactionTriggerTokens`.
- Produces `effectiveCompactionTrigger(model, settings): number`.

- [ ] **Step 1: Write failing arithmetic and schema tests**

```ts
expect(effectiveCompactionTrigger(
  { contextWindow: 81920, maxTokens: 4096, safePrefillTokens: 32768, compactionTriggerTokens: 24576 },
  { enabled: true, reserveTokens: 8192, keepRecentTokens: 8000 },
)).toBe(24576);
```

Also reject non-positive values and `trigger > safePrefill - maxTokens`; prove legacy models retain `contextWindow - reserveTokens`.

- [ ] **Step 2: Run tests and verify RED**

Run: `pnpm --filter @earendil-works/pi-coding-agent test -- compaction.test.ts model-runtime-modify-models-compat.test.ts`

- [ ] **Step 3: Implement the minimal helper and model fields**

```ts
return Math.min(
  model.compactionTriggerTokens ?? Infinity,
  model.safePrefillTokens === undefined ? Infinity : model.safePrefillTokens - model.maxTokens,
  model.contextWindow - settings.reserveTokens,
);
```

- [ ] **Step 4: Run focused tests and commit**

```bash
git add packages/ai/src/types.ts packages/coding-agent/src/core packages/coding-agent/test
git commit -m "Separate safe prefill capacity from model context"
```

### Task 3: Classify and recover oMLX capacity failures

**Files:**
- Modify: `packages/ai/src/utils/overflow.ts`
- Modify: `packages/ai/src/index.ts`
- Modify: `packages/coding-agent/src/core/agent-session.ts`
- Test: `packages/ai/test/context-overflow.test.ts`
- Test: `packages/coding-agent/test/agent-session-compaction.test.ts`

**Interfaces:**
- Produces `CapacityFailureKind = "protocol_context_overflow" | "prefill_capacity_exceeded"`.
- Consumes `effectiveCompactionTrigger()`.

- [ ] **Step 1: Write failing classification and retry tests**

```ts
expect(classifyCapacityFailure(errorMessage(
  "oMLX prefill memory guard rejected this prompt: Prefill context too large for available memory"
))).toBe("prefill_capacity_exceeded");
```

Assert one compaction, one retry, one tool execution, and terminal failure on the second capacity rejection.

- [ ] **Step 2: Run focused tests and verify RED**

Run: `pnpm --filter @earendil-works/pi-ai test -- context-overflow.test.ts` and the coding-agent compaction test.

- [ ] **Step 3: Implement bounded message fallback and effective-trigger enforcement**

Add `/prefill context too large for available memory/i` after structured error classification; keep `isContextOverflow()` backward compatible.

- [ ] **Step 4: Run tests and commit**

```bash
git add packages/ai packages/coding-agent/src/core/agent-session.ts packages/coding-agent/test/agent-session-compaction.test.ts
git commit -m "Recover local prefill capacity as context pressure"
```

### Task 4: Emit events and open the upstream PR

**Files:**
- Modify: `packages/coding-agent/src/core/agent-session.ts`
- Modify: `packages/coding-agent/src/core/extensions/types.ts`
- Test: `packages/coding-agent/test/agent-session-runtime-events.test.ts`
- Modify: `packages/coding-agent/CHANGELOG.md`

**Interfaces:**
- Produces `context_capacity` and `capacity_recovery` events.

- [ ] **Step 1: Write failing event-shape tests**
- [ ] **Step 2: Implement content-free events**
- [ ] **Step 3: Run `pnpm --filter @earendil-works/pi-ai test`, coding-agent tests, and `pnpm check`**
- [ ] **Step 4: Commit, push, and open the PR**

```bash
git push -u fork fix/context-capacity-preflight
gh pr create --repo earendil-works/pi --base main \
  --head berlinguyinca:fix/context-capacity-preflight \
  --title "Handle measured prefill capacity during autonomous tool loops" \
  --body-file /tmp/pi-context-capacity-pr.md
```

The PR body records the 0.84.3 reproduction, 0.84.4 baseline, test evidence, backward compatibility, and why the oMLX guard stays enabled.

