# Shell-ratchet allowlist: tighten 18 entries that sat above their counts

Eighteen allowlist entries carried headroom over their file's measured
non-blank line count (298 lines in total), which a later change could spend
without a documented raise. Each is lowered to exactly its count; no shell
was added or removed. A new test,
`the_shipped_allowlist_carries_no_slack_above_the_measured_counts`, keeps
entries equal to reality from now on: a change that deletes shell lowers the
matching entries in the same commit.

    install.sh                                              1684 -> 1624
    scripts/classify-language.sh                             488 -> 460
    scripts/classify-model-fit.sh                            317 -> 257
    skills/autospec-project/install.sh                       230 -> 223
    skills/autospec-run/tests/reviewer-tier.bats              61 -> 58
    skills/autospec-shared/scripts/ensure-tool.sh            250 -> 241
    skills/autospec-shared/tests/integration/lang-matrix.bats 303 -> 302
    skills/autospec-shared/tests/unit/ensure-tool.bats       280 -> 270
    tests/autonomous/test_accessibility_workstream.bats       94 -> 93
    tests/autospec-run-agent-env-contract.bats                55 -> 54
    tests/ci-wait.bats                                       239 -> 234
    tests/classify-model-fit.bats                             73 -> 70
    tests/install/test_autospec_bin_path.sh                  208 -> 199
    tests/install/test_ecosystem_bootstrap_dry_run.sh         21 -> 15
    tests/install/test_star_prompt.sh                        161 -> 155
    tests/resume/test_watchdog_gc.bats                       206 -> 128
    tests/unit/test_classify_language.bats                   385 -> 377
    tests/unit/test_spec_pr_auto_merge.bats                   82 -> 79
