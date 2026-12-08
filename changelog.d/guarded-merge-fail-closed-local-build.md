# Guarded merge: fail closed when a Rust repo's local build cannot run

`autospec-guarded-merge.sh` warn-skipped the local build when invoked from a
cwd that was not the target's checkout (`local-build-skipped: no Cargo.toml in
'.'`), so neither the build nor the shell-ratchet test ran and main went red
after #4811/#4812. A skip is now only allowed when the PR head has no
Cargo.toml (an explicit HTTP 404 on the probe); for a Rust workspace, or when the probe fails for any other reason, it is an exit-2 refusal (use `--build-dir`,
or `--no-require-local-build` to opt out). After the build, a tree that
carries `shell_ratchet_allowlist.rs` also runs
`cargo test -p autospec-core --test shell_ratchet_allowlist`; a red test
blocks the merge like a failed build.

Deliberate allowlist raises (shell delta is the gate itself; the repo has no
Rust binary for this step, which is a bash function chain around `gh`/git):

    scripts/autospec-guarded-merge.sh               408 -> 437
    tests/autonomous/test_guarded_merge.bats        448 -> 561
