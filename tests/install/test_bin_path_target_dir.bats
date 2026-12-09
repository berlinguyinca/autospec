#!/usr/bin/env bats
#
# tests/install/test_bin_path_target_dir.bats
#
# #4740 reported check_install_tests as "a reported failure without a reason and
# produced no output at all". Two of the causes behind that were measured
# separately; this file pins the cheaper one so it cannot come back.
#
# tests/install/test_autospec_bin_path.sh drives install.sh, whose
# install_autospec_runtime_binary runs `cargo build --release`. The target dir it
# builds into used to default to ${TMPDIR:-/tmp}, which the OS reaps: after a
# reboot, or on any fresh CI image, the dir is cold and the test pays a full
# workspace release build -- minutes -- before it reaches a single assertion.
# Issue #3739 asked for a *stable* dir for exactly this reason; a TMPDIR path is
# not stable, it is merely warm until someone cleans up.
#
# A build that slow inside a test is not a hang, but it is indistinguishable from
# one in a CI log, and it is the reason this check looked silent rather than slow.

setup() {
    REPO_ROOT="$(cd "$(dirname "$BATS_TEST_FILENAME")/../.." && pwd)"
    SCRIPT="$REPO_ROOT/tests/install/test_autospec_bin_path.sh"
}

@test "the bin-path test declares its target dir explicitly" {
    run grep -c 'AUTOSPEC_TEST_TARGET_DIR' "$SCRIPT"
    [ "$output" -ge 1 ]
}

@test "the default target dir is not under TMPDIR" {
    # A TMPDIR default is reaped, so it is cold on every fresh image and every
    # run pays a full workspace release build. The workspace target/ is the dir
    # #3739 meant and the dir the CI gates already warm.
    line="$(grep -E '^TEST_TARGET_DIR=' "$SCRIPT")"
    case "$line" in
        *TMPDIR*|*'/tmp'*)
            printf 'TEST_TARGET_DIR defaults under TMPDIR, so it is cold on a fresh image: %s\n' "$line" >&2
            return 1
            ;;
    esac
}

@test "the default target dir is the workspace target, which is gitignored" {
    line="$(grep -E '^TEST_TARGET_DIR=' "$SCRIPT")"
    case "$line" in
        *target*) : ;;
        *)
            printf 'TEST_TARGET_DIR no longer points at a cargo target dir: %s\n' "$line" >&2
            return 1
            ;;
    esac

    # Pointing a build at target/ is only safe while git ignores it; if that
    # ever stops being true the repository scans start hashing build output.
    #
    # The pattern is read from .gitignore rather than asked of check-ignore:
    # a linked checkout may hold target/ as a symlink into a shared build cache,
    # and git refuses to stat through it ("beyond a symbolic link"), so the
    # question would be about this machine's layout instead of the rule.
    run grep -qxE 'target/?' "$REPO_ROOT/.gitignore"
    [ "$status" -eq 0 ]
}

@test "the runner still installs a runtime binary the launcher can find" {
    # The wrappers this test asserts on resolve `autospec` from PATH at runtime,
    # so skipping the build outright (AUTOSPEC_SKIP_RUNTIME_BINARY=1) would turn
    # a slow test into a false pass. Pin that this file does not reach for it.
    run grep -c 'AUTOSPEC_SKIP_RUNTIME_BINARY' "$SCRIPT"
    [ "$output" -eq 0 ]
}