# Benchmarks and the performance report

This directory holds the published performance report of selagraph-rs and the
history of its runs (selagraph/selagraph-rs#153). The measurement kernel is
`selagraph/examples/bench_report.rs`; the driver that records hardware,
memory, history and the baseline comparison is `scripts/bench-report.py`; the
incumbent-toolchain comparison is `scripts/bench-incumbent.py`.

## Artifacts

| File | What it is |
|---|---|
| `report.md` | The site-ready Markdown report: commit, hardware and toolchain, methodology, memory, parse/evaluate/project/LSP tables, LSP request round-trips, the incumbent comparison and the history table. |
| `report.json` | The machine-readable report. It is also the baseline the next run compares against (`--baseline`). |
| `history.json` | One summary row per run (generated at, commit, CPU, total parse/project/LSP means, peak RSS). The report embeds it; `--update-history` appends to it (the last 30 runs are kept). |
| `incumbent.json` | The end-to-end comparison against Asciidoctor (and Metanorma when available) on the equivalent AsciiDoc of `rice.sel`. |

The committed `report.md`, `report.json`, `history.json` and
`incumbent.json` are a generated example; the run's hardware, commit and
toolchain are recorded in the report itself. The benchmark workflow
refreshes them on its pinned runner and uploads them as the
`benchmark-report` artifact. The CI workflow
`.github/workflows/benchmark.yml` runs the
same driver on a pinned runner (`ubuntu-22.04`), with a pinned toolchain
(`1.89.0`, the workspace MSRV), on a weekly schedule, on demand and on pull
requests touching the engine, the CLI or the benchmark scripts. Every run
downloads the previous successful `main` run's `benchmark-report` artifact
as its baseline and history, runs the comparison with `--enforce`, posts
`report.md` to the job summary, checks the generated report with
`scripts/check-bench-report.py` and uploads the four artifacts. A regression
past the threshold fails the job.

## What is measured

- **parse** — `parse_with_base` over the 21 syntax-v2 samples and the
  reference document `rice.sel` (22 documents, `testsuite/samples`).
- **evaluate** — `selagraph::eval::evaluate` over every sample that parses.
- **project** — `selagraph::projections::project` for every target of
  `selagraph::projections::TARGETS` (20 targets) over the evaluated
  `templating` sample and, when it evaluates, `rice.sel`.
- **lsp** — the language server's library paths per sample:
  `fmt::format_with_base` (`format`) and `parse_recovering` plus
  `check::check` (`diagnose`).
- **lsp-rpc** — the real `selagraph lsp` process driven over framed JSON-RPC
  with `templating.sel` open and the samples directory as workspace root:
  `hover`, `definition`, `completion`, `documentSymbol`,
  `semanticTokens/full`, `inlayHint`, `documentLink`, `references` and
  `workspace/symbol`; each request measured for `--lsp-iterations` round
  trips.
- **memory** — the peak resident set size (`ru_maxrss` of the process,
  recorded by the driver with `os.wait4`) of each mode process and of the
  language-server process.

## Methodology

Each operation warms up once, then runs iterations until at least
`--min-ms` (default 25 ms) of samples are collected or `--max-iterations`
(default 50) is reached. The report records the mean, median and minimum
nanoseconds of a single operation, the iteration count and the document size
in bytes. Empty or failed operations are recorded with an `error` field
instead of being dropped.

The kernel is built in release mode (`cargo build --release -p selagraph
--example bench_report`). The hardware (CPU model, logical cores, memory,
OS, runner name), the commit, and the toolchain (`rustc`, `cargo`,
`selagraph --version`) are recorded alongside the numbers. The run is
reproducible:

```sh
cargo build --release -p selagraph --example bench_report
cargo build --release -p selagraph-cli --bin selagraph
python3 scripts/bench-report.py \
  --max-iterations 50 --min-ms 25 --lsp-iterations 5 \
  --update-history
```

### Regression threshold

`scripts/bench-report.py --baseline <previous report.json> --threshold 1.5
--enforce` compares every measurement key present in both reports (key
forms: `parse/<document>`, `evaluate/<document>`,
`project/<document>/<target>`, `lsp/<document>/<operation>`,
`lsp_rpc/<request>`):

- a measurement whose baseline mean is below `--min-time-ms` (default 0.01
  ms) is **ignored** — it is noise on shared runners;
- `current / baseline > threshold` (default 1.5x) is a **REGRESSED**
  measurement and `--enforce` exits 1;
- `current / baseline < 1 / threshold` is **faster**; anything else is
  `ok`;
- measurements present in only one report are `new` or `missing`.

The existing Criterion guard `scripts/bench-compare.py` (default 2.0x) stays
available for local A/B runs; the report's threshold is the scheduled CI
gate.

## Incumbent toolchain comparison

`scripts/bench-incumbent.py` compares Selagraph with at least one incumbent
renderer on the same ISO-style document:

- the document is `testsuite/samples/rice.sel` (the 40 kB reference
  document);
- the equivalent AsciiDoc is produced with the engine's own
  `selagraph convert testsuite/samples/rice.sel --to asciidoc --out
  <path>` unless `--adoc` names an existing file;
- Selagraph runs its release CLI (`parse`, `evaluate`, `project --target
  html`) over `rice.sel`; Asciidoctor runs `asciidoctor -b html5 -o /dev/null
  <adoc>`; Metanorma runs `metanorma compile -t iso -x html <adoc>` when it
  is on PATH and `--skip-metanorma` is not passed;
- every command is measured end-to-end (spawn to exit, wall-clock time and
  peak RSS), so startup is included for both sides.

The CI benchmark job installs Ruby 3.2 and Asciidoctor; scheduled and
manually dispatched runs also install Metanorma (`gem install metanorma-cli`
plus ImageMagick and librsvg) and run the comparison with Metanorma enabled,
merging the result into `report.md` under "Incumbent toolchain comparison".
Pull-request runs compare Asciidoctor only (to keep feedback fast) and record
Metanorma as unavailable with a reason. Reproduce it locally with:

```sh
cargo build --release -p selagraph-cli --bin selagraph
python3 scripts/bench-incumbent.py --iterations 5 --out benchmarks/incumbent.json
```

A toolchain that is missing or fails is recorded as unavailable (with the
reason) rather than failing the run; `scripts/check-bench-report.py` requires
the comparison to record all three toolchains and rejects an unexplained
Metanorma skip.

## Local machine vs. pinned runner

Numbers from a laptop are not comparable with numbers from the pinned CI
runner: the report records the hardware precisely and the history shows the
machine each row came from. Baseline comparison is meaningful between runs on
the same hardware class (the pinned `ubuntu-22.04` runner in CI). The
committed `report.md` and `report.json` record the exact hardware, commit and
toolchain they came from; the CI workflow refreshes the authoritative report
and its history on every scheduled run.

## Regression gate and up-to-date check

`scripts/bench-report.py --threshold 1.5 --enforce` is the regression gate:
a measurement whose baseline mean is at least `--min-time-ms` (0.01 ms) and
whose current/baseline ratio exceeds the threshold fails the run (exit 1).

`scripts/check-bench-report.py` checks the published report is complete and
up to date with the latest release:

- `report.json` has schema `selagraph-benchmark-report/1`, a commit, the
  hardware, toolchain and methodology, the `rice.sel` numbers for parse,
  evaluate and project, and the LSP JSON-RPC round-trips;
- `report.md` carries the methodology, hardware, commit, `rice.sel` numbers,
  incumbent comparison and history;
- `history.json` is non-empty and its latest row matches the report commit;
- `incumbent.json` records Selagraph, Asciidoctor and Metanorma;
- the report's Selagraph version equals the release version (`--release`,
  else `Cargo.toml`, else the latest `selagraph-v*` tag).

The `Distribution and Workflow Checks` CI job runs the check on every pull
request (`python3 scripts/check-bench-report.py`); the benchmark workflow
runs it on every generated report. A stale report or a Metanorma record
without a reason fails the check.

## Reproducing the baseline check locally

```sh
python3 scripts/bench-report.py --baseline benchmarks/report.json \
  --threshold 1.5 --enforce --out-json /tmp/report.json --out-md /tmp/report.md
python3 scripts/bench-incumbent.py --iterations 5 --out benchmarks/incumbent.json
python3 scripts/check-bench-report.py
```

## Site integration

The site repository `selagraph/selagraph.github.io` is a separate
repository. The requested site change is to publish the report from
`benchmarks/report.md` (or link to the file on GitHub) from the benchmarks
section of the site and to specify the same pinned-runner methodology. This
repository does not modify the website; the site integration request is
tracked for the owner to file against `selagraph/selagraph.github.io` (see
the pull request body for the draft issue text).
