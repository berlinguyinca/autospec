### Fixed

- Listing a heartbeat directory on Windows no longer reads the kernel's reply
  through a struct reference, which was undefined behaviour for an unaligned
  entry, and no longer rejects a last entry with a one-character name.
- All 47 `unsafe` sites that kept the security gate red on `main` are reviewed:
  hand-written `geteuid` and `flock` bindings are replaced by safe calls, and
  every site that stays records why it is sound.
