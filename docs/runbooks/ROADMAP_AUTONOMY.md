# Run an authorized roadmap

AutoSpec can work from a list of GitHub issue numbers in one clean, dedicated checkout. A GitHub Project is optional. The issue list, checkout, token ceiling, mode, expiry, and optional acceptance check belong to the authorization. They leave the account's review settings unchanged. Use a dedicated operator account with a protected home directory. A process with the same operating system privileges can read operator files. Run untrusted executors in isolation.

## Inspect before granting permission

Use a build that includes `autospec autonomous roadmap --help`. The examples use a sample repository. Substitute the exact checkout and issue IDs.

```sh
autospec autonomous roadmap preflight --repo example/project --repo-dir /work/project --issues 12,16-19 --budget-tokens 1200000
autospec autonomous roadmap status --repo example/project --repo-dir /work/project
```

Preflight reads GitHub and local state without changing labels, generating keys, or starting work. It checks fetch and push origins, permissions, baseline CI, checkout cleanliness, review configuration, harness selection, labels and open PRs. An available executable does not prove a provider credential or gateway is working. Read the fields separately.

| Field | Meaning |
| --- | --- |
| `authorization_matches` | The stored grant matches the requested scope and options. Preflight alone grants no permission. |
| `checks.ready` | Launch prerequisites passed. The queue still checks dependencies, issue safety, resource limits and exact claim ownership. |
| `checks.capacity` | The external spend ledger, local launch reservations, remaining allowance and worker slots. Slot count describes capacity even when the queue has no eligible work. |
| `checks.eligible_issues` | Issue IDs with acceptable labels, PR evidence and no unresolved direct dependencies. Other queue gates can still defer them. |
| `checks.dependency_impact` | Prerequisites ranked by how many issues each would unblock alone. Each row names the issue, its PR when known, the count and affected issue IDs. A held prerequisite can rank first. Only the operator can release a human hold. |
| `unmet_dependencies` | Direct prerequisites still open, including those outside the requested scope. Reading them does not authorize changes. |
| `checks.recovering_drafts` | Drafts with matching local executor state, authorization, active claim, branch and commit. Recovery preserves ownership. New claims cannot adopt drafts. |
| `status` on each issue | `adopt` identifies a unique linked PR, `fresh` has no match, and `blocked` explains ambiguous or unsafe evidence. |
| `queue_eligible` and `queue_blockers` | The current labels and PR allow consideration, or the listed holds need attention. A recoverable PR can still be held. |

An existing PR must be open, ready for review, on a same-repository `feat/` branch, target the default branch and close exactly the selected issue. Conflicts, forks, changed commits and changed closing evidence stop adoption. An inventory of 100 open PRs reaches the current scan limit and requires attention. AutoSpec checks the adopted work and its closeout evidence before using it.

## Authorize once and launch

The default mode is supervised. Review the displayed grant and confirm it at the terminal. Starting an authorized conductor can claim issues, publish work and update tracking records.

```sh
autospec autonomous roadmap authorize --repo example/project --repo-dir /work/project --issues 12,16-19 --budget-tokens 1200000 --mode supervised
autospec autonomous start --repo example/project --repo-dir /work/project
```

| Mode | Authority |
| --- | --- |
| `supervised` | Prepare PRs and retain the maintainer merge decision. Dependent work waits for its prerequisites. |
| `merge` | Require a separate reviewer on a different known provider, a valid signed review for the exact head, normal merge gates and repository protections. The scoped path uses no administrator override. A separate operator signing policy can block this mode. |
| `deploy` | Add a single GitHub Actions dispatch after all merge and acceptance checks pass. Supply both `--workflow release.yml` and `--acceptance-check /absolute/path`. |

The grant expires after seven days. Start without a budget override or use the exact authorized ceiling. Only explicit terminal authorization can replace it. Grant files and per-grant keys live under the operator's private `~/.autospec/state/roadmaps` directory. A changed grant invalidates earlier worker bindings. Use `autospec autonomous stop` for an active run and `autospec autonomous roadmap revoke --repo example/project --repo-dir /work/project` to invalidate future use. Revocation leaves a record so a restart cannot fall back to broader authority.

## Capacity and recovery

For parallel execution, set `AUTOSPEC_AUTONOMOUS_PARALLEL=1` on the continuous conductor. It runs up to three independent implementation workers, two simultaneous reviews and one merge at a time. Unknown or overlapping write paths force serialization. Workers persist their own claim and invocation state. The repository lease and spend ledger are shared.
Set `AUTOSPEC_AUTONOMOUS_TOKEN_CAP` before authorization to size the reservation for each implementation or review invocation. The default is 500,000 tokens. Each retry that launches a model incurs a new reservation. Reattaching to an existing process uses the original one. The grant pins this amount. Budget for both implementation and review before choosing parallelism.

AutoSpec locks and syncs a private reservation ledger before each launch. The admission check adds these reservations to usage reported by the external spend ledger. Overlapping accounting can stop work early. A lost response earns no automatic refund. The reservation is an estimate. Enforce a hard token limit at the provider for workloads that require one. The grant ledger survives restarts. A new authorization starts a new reservation ledger, so account for any usage missing from the external ledger before granting a new budget.

Keep the provider environment consistent between preflight and the run. Gateway pressure signals including HTTP 429 and 503 delay new parallel dispatch for 60 seconds. Follow issue-specific blocker messages in the conductor log. Held PRs and capped candidates can yield to unrelated work. Missing claim proof, invalid policy or a hard budget limit can stop the run.

## Verify the outcome

```sh
autospec autonomous roadmap audit --repo example/project --repo-dir /work/project --issues 12,16-19
```

Audit reads the merge evidence only. Each issue must be closed by a merged PR in the same repo on the default branch. The conductor also fast-forwards the clean default checkout, checks CI and verifies the current SHA. A drained queue alone cannot satisfy acceptance.

Use `--acceptance-check` for product-specific checks. The executable must be owner-controlled outside the checkout. AutoSpec records its digest and invokes it from the checkout with the repository and SHA as arguments. It must write one JSON object to stdout. Exit 0 with `{"sha":"<exact SHA>","passed":true}` to pass. Exit 1 with `{"sha":"<exact SHA>","passed":false,"repair":{"title":"…","body":"…"}}` for an actionable gap. Contradictory output or a changed SHA stops processing.

Repairs default to zero. In merge or deploy mode, `--repair-limit 1` through `3` allows the checker to propose that many additional issues. Each body must pass AutoSpec issue lint. The new issue must pass normal queue checks. A pending publication or deployment receipt prevents automatic replay after an uncertain remote response. Inspect GitHub before any fresh authorization.

Deployment requires an active, trusted workflow that accepts `expected_sha`, checks that value against its checkout and enforces its own release protections. A successful dispatch confirms the request only. Verify workflow completion and release health separately.
