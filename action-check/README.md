# selagraph/action-check

A reusable GitHub Action that runs the Selagraph engine's `check` verb over
your `.sel` documents and uploads the SARIF 2.1.0 report to GitHub code
scanning. The check is the engine itself: no rule of Selagraph is
reimplemented in the action.

This directory is the source of the `selagraph/action-check` repository; it
is also usable from this repository as `uses: ./action-check`.

## Usage

```yaml
name: Check Selagraph documents

on: [push, pull_request]

permissions:
  contents: read
  security-events: write

jobs:
  selagraph:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: selagraph/action-check@v1
        with:
          files: docs
          version: "0.0.21"
```

Diagnostics appear in the repository's Security > Code scanning alerts, and
the job fails when `selagraph check` reports a diagnostic (`exit-code` 1).

Use a preinstalled engine (for example from `cargo build` or the
[install script](https://github.com/selagraph/selagraph-rs#installation)) by
passing `engine-path`; then nothing is downloaded and `version` is ignored:

```yaml
      - uses: selagraph/action-check@v1
        with:
          files: project/document.sel project/clauses
          engine-path: ./target/release/selagraph
```

## Inputs

| Input | Default | Description |
|---|---|---|
| `files` | `.` | Documents or directories to check, space-separated. Directories are walked for `.sel` documents. |
| `version` | `""` | `selagraph-cli` release version to install (`selagraph-cli-v<version>`). Empty uses a preinstalled `selagraph` on PATH, or the latest `selagraph-cli` release. |
| `engine-path` | `""` | Path to an already installed `selagraph` binary; skips installation. |
| `sarif-file` | `selagraph.sarif` | Path the SARIF 2.1.0 report is written to. |
| `upload-sarif` | `true` | Upload the report with `github/codeql-action/upload-sarif`. Set to `false` to keep the file as an artifact only. |

## Outputs

| Output | Description |
|---|---|
| `sarif` | Path of the written SARIF report. |
| `exit-code` | Exit code of `selagraph check` (0 clean, 1 diagnostics). |

## Installation and verification

When the action downloads the engine it fetches
`selagraph-<target>.tar.gz` from the `selagraph-cli-v<version>` release of
[`selagraph/selagraph-rs`](https://github.com/selagraph/selagraph-rs) and
verifies its SHA-256 checksum against the release's `SHA256SUMS` before
extracting it. Its shell entry point is `check.sh`, which can also be run
locally:

```sh
INPUT_FILES=docs INPUT_ENGINE_PATH=target/debug/selagraph \
  GITHUB_OUTPUT=/tmp/out bash action-check/check.sh
cat selagraph.sarif
```

The action itself is a composite action (`action.yml`): `check.sh` runs
`selagraph check --format sarif`, writes the report, the action uploads it
and re-exits with the check's exit code.

The repository needs `permissions: security-events: write` for the SARIF
upload (code scanning is available on public repositories; on private
repositories with GitHub Advanced Security). With `upload-sarif: false` no
such permission is needed; combine the action with
`actions/upload-artifact` to keep the SARIF file.
