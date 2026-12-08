# Shell-ratchet allowlist: admit the #4727–#4738 evidence gate

Two entries move, both to exactly their measured counts:

    scripts/qa-finding-to-issue.sh        128 -> 158
    tests/qa/test_finding_to_issue.bats   (new) 109

The ratchet's rule is that an entry may only fall and a raise needs a stated
reason, so it is stated here. No logic moved out of Rust into shell.

## Why the raise

`qa-finding-to-issue.sh` gains a 21-line guard that refuses to file a finding
whose `evidence` names a path that does not exist. Twelve auto-filed issues,
#4727 through #4738, all cite `tests/x.spec.ts` — a path this repository does
not contain — because the script passed `.evidence` through to the issue body
without ever resolving it. Each ticket's Reproduction section says to re-run
the probe that produced the finding, and there was no probe output to re-run.

The script is the pipeline's ticket-filing boundary. Moving it into Rust would
mean replacing its `gh issue create` call, its dedup cache and its body
templating, which is the porting work this ratchet already tracks separately
and which is not what #4727–#4738 asked for. The 30 added lines here are one
existence check plus the comment that explains it.

The new bats file is the test for that guard, following the pattern of
`tests/qa/test_finding_filter.bats` beside it. It is test surface, not
pipeline logic: 6 cases, written red-first against the unfixed script.

## What the gate does and does not catch

It resolves only strings that look like a repository path — one carrying a
`/` or a file extension — and skips URLs, `#issue` references and bare
tokens. Gating a bare token would have broken `test_heal_loop.bats`' dedup
fixture, which uses `"evidence": "e"`; that is a legitimate unresolvable
pointer, not a missing file, and silencing it would cost a real test to save
one bad ticket. An empty evidence field is untouched: that is a separate,
already-visible gap (the body renders `_no evidence reference recorded_`).

Verified against the real finding:

    $ qa-finding-to-issue.sh --dry-run --finding '{… "evidence":"tests/x.spec.ts" …}'
    refusing to file -- evidence path does not exist: tests/x.spec.ts
    exit 2

## Not addressed here

The drift check was already red on `main` before this change, from #4810's
three unlisted hive scripts. Those findings are left to their own PR; raising
an unrelated entry to absorb them would hide the real cause.