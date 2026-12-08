# Shell-ratchet allowlist: admit #4811 and #4812 shell growth (#4814)

#4811 (disk-hygiene) and #4812 (context-monitor) landed shell without the
matching allowlist bump, so the ratchet's drift check
(`the_shipped_allowlist_keeps_the_real_repository_scan_green`) has been red
on main: 228976 counted lines against an allowlist of 227163, 20 findings.

This is a deliberate raise, recorded per the ratchet's rule that an entry
may only fall and a raise needs a stated reason. Every entry is set to
exactly its currently measured count, never above it. No shell logic was
added or removed here; porting to Rust is tracked separately.

#4811 (disk-hygiene: guarded worktree cleanup, shared cargo target, docker
labels, disk pre-flight) -- new entries:

    scripts/autospec-timeout.sh                      46
    scripts/disk-hygiene.sh                         409
    tests/disk-hygiene/test_disk_hygiene.bats       168
    tests/disk-hygiene/test_review_fixes.bats       231
    tests/disk-hygiene/test_round2_fixes.bats       240
    tests/disk-hygiene/test_round3_fixes.bats        93
    tests/disk-hygiene/test_round5_fixes.bats       239
    tests/disk-hygiene/test_round6_fixes.bats       221

#4811 -- raised entries:

    scripts/autospec-autonomous-run-drain.sh        332 -> 343
    scripts/autospec-watchdog.sh                    790 -> 1006
    scripts/dispatch-implementer.sh                 132 -> 202
    scripts/explore-qa-gate.sh                      228 -> 252
    scripts/gen-implementer-prompt.sh               209 -> 227
    scripts/lib/autospec-loop.sh                   3491 -> 3519
    scripts/qa-brute-force-sweep.sh                 766 -> 767
    scripts/worktree-guard.sh                       488 -> 517
    tests/autospec-run/test_parallel_dispatch.bats  165 -> 166
    tests/gen-implementer-prompt.bats               179 -> 192
    tests/ship-completeness.bats                    264 -> 286

#4812 (context-monitor: skip Herdr-managed sessions) -- raised entry:

    tests/autospec-session.bats                     130 -> 161
