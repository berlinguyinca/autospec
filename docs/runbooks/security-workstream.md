# Security and compliance workstream

`scripts/security-workstream.sh` turns `autospec-secaudit` from a per-PR gate
into a proactive discovery tier. It ranks scanner output by exploitability ×
exposure, proposes `auto-implement,security,priority:high` issues for P0/P1
findings, gates dashboard security headers, and requires independent verifier
evidence before any security remediation is accepted.

## Cadence and per-PR scans

The `security-workstream` step of `.woodpecker.yml` runs on every pull request
and on every push to `main`. The PR path scans the diff against the base branch;
the `main` path scans the tree. Both write ranked JSONL under
`.autospec/security/` so the same evidence can feed issue creation or merge
gates. The GitHub Actions workflow that did this on a weekly schedule is retired.

To isolate the deterministic Rust `unsafe` comparison from external scanners,
pass the merge base to `rank`:

```bash
: > /tmp/security-findings.jsonl
bash scripts/security-workstream.sh rank \
  --findings /tmp/security-findings.jsonl \
  --root . \
  --base origin/main \
  --out /tmp/security-ranked.jsonl
```

The command fails closed when Git cannot resolve or read the baseline. PR mode
compares syntax across renames and reports only net-new unsafe constructs;
scheduled tree mode continues to inspect every Rust file.

## High-severity issue proposals

```bash
bash scripts/security-workstream.sh propose-issue \
  --findings .autospec/security/security-ranked.jsonl \
  --out .autospec/security/issues
```

The generated issue body carries the dedupe key, exploitability, exposure,
remediation guidance, and a lint-clean primary smoke test. CVE rows explicitly
instruct agents to dedupe against the dependency/debt workstream before filing a
second dependency issue.

## Dashboard header baseline

`docs/site/_headers` is the dashboard header baseline. Regressions in CSP,
`frame-ancestors`, HSTS, `X-Content-Type-Options: nosniff`, or `Referrer-Policy`
fail the workflow and local validation.

## Independent verifier gate

Security fixes must write a small JSON plan with `author`, `verifier`,
`touched_domains`, and `evidence`, then run:

```bash
bash scripts/security-workstream.sh verifier-gate --plan reports/security-verifier-plan.json
```

Anything touching auth, secrets, money, or migrations also requires
`human_approved_by`; a bot cannot self-approve the remediation.
