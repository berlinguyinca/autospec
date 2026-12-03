# Runtime install rejects a corrupt binary; autospec-env diagnoses one

On 2026-12-03 `cp` of the built binary produced a same-size all-zero file (suspected
OpenZFS SEEK_HOLE race, openzfs#15526). The receipt hashed the copy, so verification passed,
the pointer was published and every `claude`/`codex` launch died with `Exec format error`.

- The installer hashes the built binary, copies with `cp --sparse=never` (plain `cp` on BSD),
  requires the staged copy's sha256 to match (`error:runtime-install:copy-mismatch`) and
  smoke-executes it (`binary-not-runnable`) before writing the receipt.
- A generation whose binary has no executable header is rejected by verification and never
  republished (`generation-binary-corrupt`); an existing generation is smoke-executed before
  its pointer is republished. The current pointer is left alone.
- The `autospec-env`/`agent-env` wrapper pre-flights the binary. On failure it prints what
  failed, the path, the likely cause and the fix, then offers `Run <cmd> without autospec? [y/N]`
  on a TTY, or runs the command only when `AUTOSPEC_ENV_FALLBACK=1` is set non-interactively.

Shell is kept for the wrapper deliberately (it must run when the Rust binary cannot) and for
the installer, whose receipt/verify logic already lives in shell. Ratchet entries raised
to the measured counts: refresh 350->364, runtime-install 467->490, the two bats files, and
one new bats file (126).
