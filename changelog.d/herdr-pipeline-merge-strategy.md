### Changed

- The review-quorum merge gate reads `.herdr/pipeline.yaml` from the default
  branch. In a repository enrolled at `mode: on` the autonomous executor arms
  native auto-merge (`gh pr merge --auto`) and leaves the merge to the required
  checks, instead of merging with `--admin`. Script-contract-version-2 callers
  (`scripts/autospec-guarded-merge.sh` and the shell drain paths), which can
  only merge directly, are refused there. An unreadable pipeline file blocks
  the merge; a forge outage is a retry. `merge-gate` JSON gains
  `herdr_pipeline` and `merge_strategy`. Repositories without the file, or at
  `mode: off` / `shadow`, behave as before.

### Fixed

- `tests/engine/test_doctor.py` no longer pins the doctor check count to 8;
  the `python-suites` gate was red on `main` since the ninth check landed.
