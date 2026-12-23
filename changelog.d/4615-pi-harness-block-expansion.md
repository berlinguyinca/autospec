### Fixed

- `install.sh` now expands skill-block markers for the `pi` harness (#4615). The block-expansion
  pass had branches for `claude`, `codex` and `opencode` only, so every pi-installed `SKILL.md`
  kept the literal `<!-- autospec-block:startup-self-update ... -->` marker and pi never ran the
  startup self-update. A Rust test now runs the real installer against a hermetic copy of the
  repository for every harness the `--harness` validator accepts and fails if any installed
  skill body still carries a marker.
