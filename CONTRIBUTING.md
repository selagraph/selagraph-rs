# Contributing to selagraph-rs

Thank you for your interest in contributing to selagraph-rs! This document
gives the setup, the process and the gates.

## Code of Conduct

This project follows the [Rust Code of Conduct](https://www.rust-lang.org/policies/code-of-conduct).

## Getting started

1. Clone the repository with its suite: `git clone --recurse-submodules https://github.com/selagraph/selagraph-rs.git`
2. Create a branch: `git checkout -b my-feature`
3. Install the native prerequisites (below)
4. Build, test, lint, format:

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --all-targets -- -D warnings
cargo fmt --all -- --check
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
cargo bench --no-run                   # the benchmarks compile
python3 testsuite/tools/validate.py   # the conformance suite is well-formed
```

### Native prerequisites

The security layer delegates cryptography to the native `enprot` crate,
which links Botan 3 on every native target and — on Unix, through
`vendored-rnp` — compiles librnp and its own Botan from source under
`target/`. `cargo build` and `cargo test` on a native target need a C/C++
toolchain, `cmake`, `python3`, `git`, `pkg-config` and Botan 3:

- **Linux and macOS**: install a Botan 3 development package (`brew install
  botan pkgconf` on macOS), or build the pinned minimal Botan into
  `target/ci-stack` with the CI scripts:

  ```sh
  bash scripts/ci/prepare-botan-src.sh
  bash scripts/ci/install-botan.sh
  source target/ci-env.sh
  ```

  `prepare-botan-src.sh` sets `BOTAN_CONFIGURE_AMALGAMATION=1` and
  `BOTAN_CONFIGURE_ENABLE_MODULES="$(cat scripts/ci/botan-modules)"` and
  wraps `configure.py` with `--minimized-build`, so the first `vendored-rnp`
  build takes a couple of minutes instead of tens of minutes (the script
  records them in `target/ci-env.sh`).
- **Windows**: run `pwsh scripts/ci/install-windows.ps1` (it builds the
  static MSVC stack: Botan, json-c, zlib, bzip2, librnp) and load
  `. .\target\ci-env.ps1`, which exports `RNP_INCLUDE_DIR`, `RNP_LIB_DIR`,
  `PREFIX` and `RUSTFLAGS`.
- **WebAssembly** targets exclude enprot and need no native stack.

CI performs the same setup in `.github/actions/setup-enprot-stack` and
caches it; see the README for the details.

## Benchmarks, fuzzing and property tests

- **Benchmarks**: `cargo bench --no-run` compiles the Criterion benchmarks in
  `selagraph/benches/benchmarks.rs`; `cargo bench` runs them and
  `cargo bench --bench benchmarks -- --test` is the one-pass smoke run CI
  executes. To guard a change against a baseline:

  ```sh
  cargo bench -- --save-baseline main
  cargo bench -- --baseline main
  python3 scripts/bench-compare.py --baseline main --current new
  ```

  `scripts/bench-compare.py` exits 1 when a benchmark's mean regresses past
  `--threshold` (default 2.0x).
- **Property tests**: `selagraph/tests/properties.rs` (proptest) runs as part
  of `cargo test --workspace`; `selagraph/tests/performance.rs` asserts
  generous time budgets on the sample corpus.
- **Fuzzing**: the `cargo-fuzz` targets live under `fuzz/` (see
  `fuzz/README.md`); `cargo test -p selagraph --test fuzz_smoke` runs the
  deterministic fuzz smoke with a fixed iteration count
  (`SELAGRAPH_FUZZ_ROUNDS`), as CI does.

## The rules of the repository

- **Rust-first.** The language is implemented once, here. Every runtime — Ruby,
  Python, TypeScript — binds to the engine through `selagraph-ffi` (the C ABI)
  or its WebAssembly build. A pull request that re-implements a rule of the
  language in a runtime is rejected: fix the engine or the binding.
- **One conformance suite.** `testsuite/` is the submodule of
  [selagraph/testsuite](https://github.com/selagraph/testsuite). Every case a
  runtime conforms to is there; a behaviour change updates a case, never a
  test only in this repository.
- **Specification first.** A behaviour the Core and Extension series do not
  state is a specification bug: an issue on
  [selagraph/docs](https://github.com/selagraph/docs) comes before the code.
- **A diagnostic is stable.** A diagnostic has a code of the R3 catalogue; a
  new code is added to R3 in the same change.

## Commit messages

Conventional commits drive the changelog and the version (release-plz):

```
<type>(<scope>): <subject>
```

`feat`, `fix`, `docs`, `refactor`, `test`, `chore`, `perf`, `ci`. A breaking
change is `feat!:` or `fix!:`. No attribution trailers.

## Pre-commit hooks

The hooks mirror the CI gates. Either:

```sh
pip install pre-commit
pre-commit install
```

or copy the shell hook:

```sh
cp .githooks/pre-commit .git/hooks/pre-commit
chmod +x .git/hooks/pre-commit
```

They run `cargo fmt --check`, `cargo clippy`, `cargo doc`, `cargo machete`,
`typos` and `python3 testsuite/tools/validate.py`. Skip them for one commit
with `SKIP_PRECOMMIT=1` or for a session with a `.skip-precommit` file.

## Pull request process

1. Branch from `main`; never commit to `main`.
2. Make the change with its tests and, where the specification moves, its
   specification change in selagraph/docs.
3. Open the pull request; every gate of `ci.yml` must be green: typos,
   security (cargo-audit, cargo-deny), format and lint, rustdoc, cargo-machete,
   the multi-platform test matrix (stable, MSRV, beta), coverage, the C ABI
   smoke, the suite validation, the benchmark compile and smoke and the fuzz
   smoke.
4. A pull request invited to merge is labelled `auto-merge`; once approved and
   green it merges itself.
5. The version number is the owner's decision: a released change goes through
   the release workflow (`release-plz`), never a hand-edited version.

## Releasing

Releases are prepared by `release-plz` on `main`. Merged conventional commits
open a release pull request; the workflow publishes the crates, creates the
GitHub release and its tag, and the release-binary workflow attaches the
`selagraph` CLI binaries.
