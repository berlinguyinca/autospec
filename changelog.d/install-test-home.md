### Fixed

- `tests/install/test_install_schemas.sh` runs the installer in a temporary home.
  It installed skills, edited shell startup files and wrote `~/.claude/CLAUDE.md`
  in the home of whoever ran the install tests or `autospec validate`.
- Convert tests that run several passes at once give each its own build folder.
  In a shared one, cargo can reuse the build of another crate with the same name
  and version, and a pass then counted zero tests.
- The `safe_publish` tests wait until `tail` has opened the file.
