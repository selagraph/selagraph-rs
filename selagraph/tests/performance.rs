//! Performance budget smoke test (selagraph/selagraph-rs#74).
//!
//! These are time-budget assertions, not benchmarks: each budget is hundreds
//! of times the debug-build time on a laptop, so a shared, loaded CI runner
//! cannot flake, while a pathological regression — an accidental quadratic or
//! exponential path — fails the budget. The microbenchmarks in
//! `selagraph/benches/benchmarks.rs` and `scripts/bench-compare.py` are the
//! precision guards; this test is the always-on coarse guard.
//!
//! The budgets are overridden with `SELAGRAPH_PERF_BUDGET_SECS` (a float in
//! seconds, default 10) for a slower machine or to reproduce a failure.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use selagraph::projections::TARGETS;

const DEFAULT_BUDGET_SECS: f64 = 10.0;

fn budget() -> Duration {
    let seconds = std::env::var("SELAGRAPH_PERF_BUDGET_SECS")
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|seconds| *seconds > 0.0)
        .unwrap_or(DEFAULT_BUDGET_SECS);
    Duration::from_secs_f64(seconds)
}

fn samples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../testsuite/samples")
}

/// Every `.sel` sample of the conformance suite, by file stem, sorted.
fn samples() -> Vec<(String, String)> {
    let dir = samples_dir();
    let entries = fs::read_dir(&dir).unwrap_or_else(|error| {
        panic!(
            "{}: {error} — is the testsuite submodule checked out?",
            dir.display()
        )
    });
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "sel"))
        .collect();
    paths.sort();
    assert_eq!(
        paths.len(),
        22,
        "the sample corpus (21 syntax-v2 samples and the reference document rice.sel) has 22 documents"
    );
    paths
        .into_iter()
        .map(|path| {
            let name = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_default();
            let source = fs::read_to_string(&path).expect("the sample reads");
            (name, source)
        })
        .collect()
}

fn within<T>(label: &str, budget: Duration, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = work();
    let elapsed = start.elapsed();
    assert!(
        elapsed <= budget,
        "{label} took {elapsed:?}, over the {budget:?} performance budget"
    );
    result
}

#[test]
fn the_sample_corpus_stays_within_its_time_budgets() {
    let dir = samples_dir();
    let sources = samples();
    let budget = budget();

    within("parsing the sample corpus", budget, || {
        for (name, source) in &sources {
            selagraph::parser::parse_with_base(source, Some(&dir))
                .unwrap_or_else(|diagnostics| panic!("{name}: {diagnostics:?}"));
        }
    });

    within("formatting the sample corpus", budget, || {
        for (name, source) in &sources {
            selagraph::fmt::format_with_base(source, Some(&dir))
                .unwrap_or_else(|diagnostics| panic!("{name}: {diagnostics:?}"));
        }
    });

    let (sample_name, source) = sources
        .iter()
        .find(|(name, _)| name == "templating")
        .expect("the templating sample is in the corpus");
    let document = selagraph::parser::parse_with_base(source, Some(&dir))
        .unwrap_or_else(|diagnostics| panic!("{sample_name}: {diagnostics:?}"));
    let evaluated = within("evaluating the templating sample", budget, || {
        selagraph::eval::evaluate(&document)
            .unwrap_or_else(|diagnostics| panic!("{sample_name}: {diagnostics:?}"))
    });

    within(
        "projecting the evaluated sample to every target",
        budget,
        || {
            for target in TARGETS {
                selagraph::projections::project(&evaluated, target).unwrap_or_else(|diagnostics| {
                    panic!("{sample_name} -> {target}: {diagnostics:?}")
                });
                selagraph::projections::loss_report(&evaluated, target).unwrap_or_else(
                    |diagnostics| panic!("{sample_name} -> {target}: {diagnostics:?}"),
                );
            }
        },
    );
}
