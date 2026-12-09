### Changed

Shell ratchet: added `tests/install/test_bin_path_target_dir.bats` (69 lines)
and raised `tests/install/test_autospec_bin_path.sh` from 199 to 207 lines.
Both raises are the same change and both are documented here.

`test_bin_path_target_dir.bats` is a new file, so it enters the ratchet at its
measured count. It pins the two properties of the bin-path test's target dir
that #4740 turned on: the default is no longer under `TMPDIR` (which the OS
reaps, making every fresh image cold and every run pay a full workspace
`cargo build --release`), and the dir it points at is still gitignored, so the
repository scans keep skipping build output. The first property goes red
against the previous default -- verified by reverting it and watching the test
fail -- so the raise buys a regression guard, not headroom.

`test_autospec_bin_path.sh` grew 199 -> 207 because the comment explaining
why that dir is not under `TMPDIR` has to live next to the line it explains.
Eight comment lines, no new control flow. It is raised rather than left to
drift because the ratchet compares exact counts and an entry may only fall.

Neither raise adds shell logic. The file it guards is the one whose silent
multi-minute build made `check_install_tests` look like a failure with no
reason rather than a slow one.