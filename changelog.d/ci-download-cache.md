### Fixed

- CI keeps the tools it has downloaded and verified on the CI host, so an outage
  of a download site no longer fails a whole pipeline. Every use still checks
  the pinned sha256.
