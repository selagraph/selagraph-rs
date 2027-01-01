//! The reproducible benchmark report runner (selagraph/selagraph-rs#153).
//!
//! This example is the measurement kernel behind `scripts/bench-report.py`:
//! it measures, in a release build, the engine paths the performance report
//! publishes — parsing, evaluating, projecting and the language server's
//! format/diagnose paths — over the conformance samples and the reference
//! document `rice.sel`. It prints one JSON object with the timing statistics
//! of every measurement; the Python driver adds the commit, the hardware, the
//! peak memory of each process and the baseline comparison, and writes the
//! Markdown report and the history.
//!
//! ```sh
//! cargo build --release -p selagraph --example bench_report
//! target/release/examples/bench_report --mode parse
//! target/release/examples/bench_report --mode evaluate --max-iterations 100
//! target/release/examples/bench_report --mode project
//! target/release/examples/bench_report --mode lsp
//! ```
//!
//! `--samples-dir <dir>` (or `SELAGRAPH_SAMPLES_DIR`) names the sample
//! corpus; the default is the `testsuite/samples` submodule beside the crate.
//! `SELAGRAPH_RICE_SEL` adds `rice.sel` when the corpus does not carry it.
//!
//! Each measurement warms up once, then runs iterations until at least
//! `--min-ms` milliseconds of samples (or `--max-iterations`) are collected
//! and reports the mean, median and minimum nanoseconds of one operation.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use selagraph::parser::ParseOptions;
use selagraph::projections::TARGETS;

/// One timing summary of a measured operation.
struct Stats {
    iterations: usize,
    mean_ns: f64,
    median_ns: f64,
    min_ns: f64,
}

/// Measure `work`: one warm-up call, then iterations until `min_time` of
/// samples have been collected or `max_iterations` is reached.
fn measure<T>(max_iterations: usize, min_time: Duration, mut work: impl FnMut() -> T) -> Stats {
    let _ = work();
    let mut samples: Vec<f64> = Vec::new();
    let mut total = 0usize;
    let started = Instant::now();
    while total < max_iterations.max(1) {
        let iteration_started = Instant::now();
        let result = work();
        let elapsed = iteration_started.elapsed().as_nanos() as f64;
        std::hint::black_box(result);
        samples.push(elapsed);
        total += 1;
        if started.elapsed() >= min_time && total >= 3 {
            break;
        }
    }
    samples.sort_by(|left, right| left.total_cmp(right));
    let mean_ns = samples.iter().sum::<f64>() / samples.len() as f64;
    let median_ns = samples[samples.len() / 2];
    Stats {
        iterations: total,
        mean_ns,
        median_ns,
        min_ns: samples[0],
    }
}

fn stats_json(document: &str, bytes: usize, stats: &Stats) -> Value {
    json!({
        "document": document,
        "bytes": bytes,
        "iterations": stats.iterations,
        "mean_ns": stats.mean_ns,
        "median_ns": stats.median_ns,
        "min_ns": stats.min_ns
    })
}

fn samples_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SELAGRAPH_SAMPLES_DIR") {
        return PathBuf::from(dir);
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../testsuite/samples")
}

/// The sample corpus: every `.sel` file of the samples directory by file
/// stem, sorted, plus `rice.sel` from `SELAGRAPH_RICE_SEL` or a sibling
/// checkout when the corpus does not carry it.
fn sample_sources() -> Vec<(String, PathBuf, String)> {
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
    let mut samples: Vec<(String, PathBuf, String)> = paths
        .into_iter()
        .map(|path| {
            let name = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_default();
            let source = fs::read_to_string(&path).expect("the sample reads");
            (name, path, source)
        })
        .collect();
    if !samples.iter().any(|(name, _, _)| name == "rice") {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(path) = std::env::var_os("SELAGRAPH_RICE_SEL") {
            candidates.push(PathBuf::from(path));
        }
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        for ancestor in manifest.ancestors().take(6) {
            candidates.push(ancestor.join("selagraph/rice.sel"));
            candidates.push(ancestor.join("docs/samples/rice.sel"));
        }
        if let Some(path) = candidates.into_iter().find(|path| path.is_file()) {
            if let Ok(source) = fs::read_to_string(&path) {
                samples.push(("rice".to_string(), path, source));
            }
        }
    }
    samples
}

fn mode_parse(
    samples: &[(String, PathBuf, String)],
    max_iterations: usize,
    min_time: Duration,
) -> Vec<Value> {
    samples
        .iter()
        .map(|(name, path, source)| {
            let base = path.parent().unwrap_or_else(|| Path::new("."));
            let parsed = selagraph::parser::parse_with_base(source, Some(base)).is_ok();
            let stats = measure(max_iterations, min_time, || {
                selagraph::parser::parse_with_base(std::hint::black_box(source), Some(base))
            });
            let mut value = stats_json(name, source.len(), &stats);
            if !parsed {
                value["error"] = json!("parse reported diagnostics");
            }
            value
        })
        .collect()
}

fn mode_evaluate(
    samples: &[(String, PathBuf, String)],
    max_iterations: usize,
    min_time: Duration,
) -> Vec<Value> {
    let mut results = Vec::new();
    for (name, path, source) in samples {
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let Ok(document) = selagraph::parser::parse_with_base(source, Some(base)) else {
            results.push(json!({"document": name, "bytes": source.len(), "error": "parse failed"}));
            continue;
        };
        let evaluated = selagraph::eval::evaluate(&document).is_ok();
        let stats = measure(max_iterations, min_time, || {
            selagraph::eval::evaluate(std::hint::black_box(&document))
        });
        let mut value = stats_json(name, source.len(), &stats);
        if !evaluated {
            value["error"] = json!("evaluate reported diagnostics");
        }
        results.push(value);
    }
    results
}

/// The documents the projection benchmark projects: the `templating` sample
/// (or the first sample that parses and evaluates) and `rice.sel` when it
/// evaluates.
fn projection_subjects(
    samples: &[(String, PathBuf, String)],
) -> Vec<(String, selagraph::Document)> {
    let mut subjects = Vec::new();
    let mut ordered: Vec<&(String, PathBuf, String)> = Vec::new();
    if let Some(sample) = samples.iter().find(|(name, _, _)| name == "templating") {
        ordered.push(sample);
    }
    ordered.extend(samples.iter().filter(|(name, _, _)| name != "templating"));
    for (name, path, source) in ordered {
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let Ok(document) = selagraph::parser::parse_with_base(source, Some(base)) else {
            continue;
        };
        let Ok(evaluated) = selagraph::eval::evaluate(&document) else {
            continue;
        };
        subjects.push((name.clone(), evaluated));
        break;
    }
    if let Some((name, path, source)) = samples.iter().find(|(name, _, _)| name == "rice") {
        if name != "templating" && !subjects.iter().any(|(subject, _)| subject == name) {
            let base = path.parent().unwrap_or_else(|| Path::new("."));
            if let Ok(document) = selagraph::parser::parse_with_base(source, Some(base)) {
                if let Ok(evaluated) = selagraph::eval::evaluate(&document) {
                    subjects.push((name.clone(), evaluated));
                }
            }
        }
    }
    subjects
}

fn mode_project(
    samples: &[(String, PathBuf, String)],
    max_iterations: usize,
    min_time: Duration,
) -> Vec<Value> {
    let mut results = Vec::new();
    for (name, document) in projection_subjects(samples) {
        for target in TARGETS {
            let projected = selagraph::projections::project(&document, target).is_ok();
            let stats = measure(max_iterations, min_time, || {
                selagraph::projections::project(std::hint::black_box(&document), target)
            });
            let mut value = stats_json(&name, 0, &stats);
            value["target"] = json!(target);
            if !projected {
                value["error"] = json!("projection reported diagnostics");
            }
            results.push(value);
        }
    }
    results
}

fn mode_lsp(
    samples: &[(String, PathBuf, String)],
    max_iterations: usize,
    min_time: Duration,
) -> Vec<Value> {
    let mut results = Vec::new();
    for (name, path, source) in samples {
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let format = measure(max_iterations, min_time, || {
            selagraph::fmt::format_with_base(std::hint::black_box(source), Some(base))
        });
        let mut formatted = stats_json(name, source.len(), &format);
        formatted["operation"] = json!("format");
        results.push(formatted);
        let diagnose = measure(max_iterations, min_time, || {
            let options = ParseOptions {
                base: Some(base),
                ..ParseOptions::default()
            };
            match selagraph::parser::parse_recovering(std::hint::black_box(source), &options) {
                Ok(output) => {
                    let mut diagnostics = output.diagnostics;
                    diagnostics.extend(selagraph::check::check(&output.document));
                    diagnostics
                }
                Err(diagnostics) => diagnostics,
            }
        });
        let mut diagnosed = stats_json(name, source.len(), &diagnose);
        diagnosed["operation"] = json!("diagnose");
        results.push(diagnosed);
    }
    results
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut mode = "parse".to_string();
    let mut max_iterations = 50usize;
    let mut min_ms = 25u64;
    let mut index = 0;
    while index < args.len() {
        let argument = args[index].as_str();
        match argument {
            "--mode" => {
                mode = args.get(index + 1).cloned().unwrap_or_default();
                index += 2;
            }
            "--max-iterations" => {
                max_iterations = args
                    .get(index + 1)
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(max_iterations);
                index += 2;
            }
            "--min-ms" => {
                min_ms = args
                    .get(index + 1)
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(min_ms);
                index += 2;
            }
            "--samples-dir" => {
                if let Some(dir) = args.get(index + 1) {
                    std::env::set_var("SELAGRAPH_SAMPLES_DIR", dir);
                }
                index += 2;
            }
            "--help" | "-h" => {
                println!(
                    "bench_report [--mode parse|evaluate|project|lsp] [--max-iterations N] [--min-ms N] [--samples-dir DIR]"
                );
                return;
            }
            other => {
                eprintln!("bench_report: unknown argument `{other}`");
                std::process::exit(2);
            }
        }
    }
    let min_time = Duration::from_millis(min_ms);
    let samples = sample_sources();
    let results = match mode.as_str() {
        "parse" => mode_parse(&samples, max_iterations, min_time),
        "evaluate" => mode_evaluate(&samples, max_iterations, min_time),
        "project" => mode_project(&samples, max_iterations, min_time),
        "lsp" => mode_lsp(&samples, max_iterations, min_time),
        other => {
            eprintln!(
                "bench_report: unknown mode `{other}` (expected parse, evaluate, project or lsp)"
            );
            std::process::exit(2);
        }
    };
    let report = json!({
        "mode": mode,
        "samples": samples.len(),
        "max_iterations": max_iterations,
        "min_ms": min_ms,
        "results": results
    });
    println!(
        "{}",
        serde_json::to_string(&report).expect("the report serializes")
    );
}
