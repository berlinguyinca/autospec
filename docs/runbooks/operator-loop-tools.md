# Operator-loop tools index

The single index of the tools the operator loop runs, each with the host
it lives on (issue #3978). A tool that is not in this index is not part
of the loop; a row whose entry point does not resolve is a broken row, and
the row's runbook says where the tool actually is.

Entry points are documented per tool so that a location claim never loses
its scope qualifier: a path that is not resolvable from the repository
root is a deployment path and is named as such.

- **Repo-relative entry points** resolve from the repository checkout on
  the local (merge) host.
- **Deployment paths** (`<llm>/...`) live in the deployment directory on
  the named host, not in this repository.

| Tool | Entry point | Host | Cadence | Role | Runbook |
|---|---|---|---|---|---|
| refresh-queue | `scripts/refresh-queue.sh` | local workspace (authenticated) | */10 | regenerates the dispatch queue from the live tracker; stages missing specs | [refresh-queue-sweep](refresh-queue-sweep.md) |
| topup | `<llm>/topup.sh` | deployment host (authenticated) | */10 | consumes the queue artifact, produces dispatch requests | — |
| dispatch-agent | `<llm>/dispatch-gw.sh` | shared cluster (no credential) | */10 | dispatches agents from dispatch requests | — |
| convert | `autospec convert --apply --free-slots <reported>` | local workspace (authenticated) | */10 | the patch-to-PR conversion pass: converts finished agent patches, records a HELD line for failures, archives retired patches, and reports the conversion buffer (waiting patches, blocked queue entries) with an alarm when the blocked entries exceed the free agent slots (#4558) | — |
| needs-classify sweep | `skills/autospec-classify/SKILL.md` | local workspace (authenticated) | 0 3 * * * | promotes `needs-classify` issues onto the implementation queue | [needs-classify-sweep](needs-classify-sweep.md) |
| queue-gap reconcile | `autospec dispatch queue-gap` | local workspace (authenticated) | */10 | reports `eligible` / `queued` / `has_branch_or_pr` / `missing` on every run, and fails on a required component with no implementation (#4450) | [refresh-queue-sweep](refresh-queue-sweep.md) |
| safety-review | `autospec queue review-safety --limit <n>` | local workspace (authenticated) | */10 | writes the `safety:reviewed` label that `queue ready` admits on; a required admission stage, and the backlog it has not cleared is reported by `refresh-queue.sh` as `unreviewed=` (#4658) | [refresh-queue-sweep](refresh-queue-sweep.md) |

Per-hop liveness is reported by `autospec dispatch status`
(`docs/cli-reference.md`); the heartbeat rules the scheduled hops follow
are in `docs/runbooks/log-status-observation.md`.
