# Scoped roadmap runner

Target the native AutoSpec CLI and Rust conductor on feat/scoped-roadmap-runner. Preserve operator policy, branch protection, issue holds and exact claim ownership. Validate with read-only GitHub calls and local tests. No live merge or deployment.

| ID | Requirement | Evidence required | Status |
| --- | --- | --- | --- |
| A1 | Pin repository, checkout, token ceiling, mode and expiry | Private grant, revocation, replacement, and CLI refusal tests | Passed locally |
| A2 | Require independent exact-head review | Reject identity collisions and stale verdicts | Passed locally |
| A3 | Recover work without creating duplicate PRs | Unique ready PR, ambiguous links, drift and exact draft tests | Passed locally |
| A4 | Identify dependencies and rank blocking PRs | Read-only preflight against a real issue graph, including external dependencies | Passed locally |
| A5 | Bound concurrency and token reservations | Concurrent ledger writers, retry, worker overlap and path conflict tests | Passed locally |
| A6 | Preserve unrelated queue progress | Hold and failure cap tests | Passed locally |
| A7 | Verify merged issues and bound repairs | Positive and negative merge audit, receipt replay tests | Read-only audit passed. No live repairs or deployment. |
| D1 | Compile all targets | cargo build --workspace --all-targets | Passed locally |
| D2 | Test workspace and shell validation | cargo test --workspace --no-fail-fast and AutoSpec validation | In progress |
| D3 | Check Woodpecker | Check exact PR revision | Pending |
