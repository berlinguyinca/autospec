### Fixed

- `tests/install/test_install_schemas.sh` runs the installer in a temporary home.
  It installed skills, edited shell startup files and wrote `~/.claude/CLAUDE.md`
  in the home of whoever ran the install tests or `autospec validate`.
