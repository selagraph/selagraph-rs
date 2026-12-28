# Changelog

All notable changes to selagraph-rs are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/) and the project adheres to
[Semantic Versioning](https://semver.org/). Releases are prepared by release-plz
from conventional commits; see `release-plz.toml`.

## [Unreleased]

### Added

- The workspace, in the shape of parsanol-rs: `selagraph` (the engine: core
  graph, parser, evaluator, projections), `selagraph-ffi` (the C ABI every
  runtime binds to) and `selagraph-cli` (the `selagraph` command line).
- The edition-4 grammar baseline under `grammar/edition-4/`.
- The conformance suite as the `testsuite/` submodule (selagraph/testsuite).
- The gate stack: typos, preflight, security audit and cargo-deny, fmt, clippy,
  rustdoc, cargo-machete, a multi-platform test matrix with MSRV and beta,
  coverage, the C ABI smoke and the suite validation; release-plz releases,
  auto-merge, rustdoc Pages and CLI binary releases.
