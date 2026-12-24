### Fixed

- The installer no longer rewrites an installed script in place (#4616). `install.sh` copied
  new versions over `~/.autospec/scripts/**` with `cp`, which rewrites the existing inode; the
  startup self-update preflight runs from that directory, so after a successful install bash
  resumed the old script at a stale byte offset in the new file. It then died on a syntax error
  from a line it never contained, or exited 0 with the rest skipped, and never published
  `installed-version` or `last-update-check` -- so every later trigger re-ran the full install.
  Every script copy into the scripts directory (repo scripts, shared scripts and their mirror,
  runtime libs, `explore-research`, per-skill runtime scripts) now goes through `replace_file` /
  `replace_tree` in `scripts/lib/install-helpers.sh`, which publish by rename.
- Shell ratchet: `scripts/lib/install-helpers.sh` raised 69 -> 87 for those two helpers, with the
  reason recorded beside the entry. `install.sh` is unchanged in size.

### Known gap

- The per-skill installers (`skills/*/install.sh`, `install_one`) still `cp` their own runtime
  scripts in place. None of them ships the preflight, so the reported failure is closed, but a
  long-running script they install has the same exposure.
