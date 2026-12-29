//! Criterion benchmarks for the Selagraph engine (selagraph/selagraph-rs#74).
//!
//! The bench groups cover the paths the issue names:
//!
//! - `parse/sample` — every syntax-v2 sample of the conformance suite, and
//!   `parse/rice` for the 40 kB reference document `rice.sel` when the corpus
//!   is found beside the repository (it lives in `selagraph/selagraph` and
//!   `selagraph/docs`, not in the suite submodule; the benchmark skips it with
//!   a notice when it is absent);
//! - `evaluate/sample` — the samples that evaluate without diagnostics, and
//!   `evaluate/rice` when `rice.sel` evaluates;
//! - `project/<target>` — every projection target of
//!   [`selagraph::projections::TARGETS`] over one evaluated document;
//! - `lsp/format` and `lsp/diagnose` — the formatting and diagnostics paths
//!   the language server serves (`fmt::format_with_base`, and
//!   `parse_recovering` followed by `check::check`).
//!
//! ```sh
//! cargo bench --no-run          # compile the benchmarks
//! cargo bench                   # run them all
//! cargo bench -- --test         # one-pass smoke run
//! cargo bench -- parse          # only the groups whose name matches `parse`
//! ```
//!
//! Set `SELAGRAPH_RICE_SEL=/path/to/rice.sel` to point the `rice` benchmarks
//! at a specific copy of the reference document.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};

use selagraph::core::Document;
use selagraph::parser::{parse_recovering, parse_with_base, ParseOptions};
use selagraph::projections::TARGETS;

/// The samples are small: keep each benchmark short so the full suite stays
/// within a couple of minutes on a laptop and in CI.
const SAMPLE_SIZE: usize = 30;

fn samples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../testsuite/samples")
}

/// Every `.sel` sample of the conformance suite, by file stem, sorted.
fn sample_sources() -> Vec<(String, String)> {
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

/// The reference corpus `rice.sel`, if this checkout can see it: the
/// `SELAGRAPH_RICE_SEL` environment variable, the suite's samples directory,
/// or a `selagraph`, `docs/samples` or `testsuite/samples` sibling of an
/// ancestor directory (the mirror and the main checkout both work).
fn rice_source() -> Option<(PathBuf, String)> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("SELAGRAPH_RICE_SEL") {
        candidates.push(PathBuf::from(path));
    }
    candidates.push(samples_dir().join("rice.sel"));
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest.ancestors().take(6) {
        candidates.push(ancestor.join("selagraph/rice.sel"));
        candidates.push(ancestor.join("docs/samples/rice.sel"));
        candidates.push(ancestor.join("testsuite/samples/rice.sel"));
    }
    for candidate in candidates {
        if candidate.is_file() {
            let source = fs::read_to_string(&candidate).ok()?;
            return Some((candidate, source));
        }
    }
    None
}

/// The parse of a sample with its own directory as the base of its model
/// imports.
fn parse_sample(source: &str, dir: &Path) -> Result<Document, Vec<selagraph::Diagnostic>> {
    parse_with_base(source, Some(dir))
}

fn benches_parse(c: &mut Criterion) {
    let dir = samples_dir();
    let samples = sample_sources();
    let mut group = c.benchmark_group("parse");
    group.sample_size(SAMPLE_SIZE);
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_secs(1));
    for (name, source) in &samples {
        group.throughput(Throughput::Bytes(source.len() as u64));
        group.bench_with_input(BenchmarkId::new("sample", name), source, |b, source| {
            b.iter(|| parse_sample(std::hint::black_box(source), &dir))
        });
    }
    if let Some((path, source)) = rice_source() {
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        group.throughput(Throughput::Bytes(source.len() as u64));
        group.bench_with_input(
            BenchmarkId::new("rice", "rice.sel"),
            &source,
            |b, source| b.iter(|| parse_sample(std::hint::black_box(source), base)),
        );
    } else {
        eprintln!("bench parse/rice: rice.sel not found (set SELAGRAPH_RICE_SEL to benchmark it)");
    }
    group.finish();
}

fn benches_evaluate(c: &mut Criterion) {
    let dir = samples_dir();
    let samples = sample_sources();
    let evaluated: Vec<(String, Document)> = samples
        .iter()
        .filter_map(|(name, source)| {
            let document = parse_sample(source, &dir).ok()?;
            selagraph::eval::evaluate(&document)
                .ok()
                .map(|evaluated| (name.clone(), evaluated))
        })
        .collect();
    let mut group = c.benchmark_group("evaluate");
    group.sample_size(SAMPLE_SIZE);
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_secs(1));
    for (name, document) in &evaluated {
        group.bench_with_input(BenchmarkId::new("sample", name), document, |b, document| {
            b.iter(|| selagraph::eval::evaluate(std::hint::black_box(document)))
        });
    }
    if let Some((path, source)) = rice_source() {
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        if let Ok(document) = parse_sample(&source, base) {
            if let Ok(evaluated) = selagraph::eval::evaluate(&document) {
                group.bench_with_input(
                    BenchmarkId::new("rice", "rice.sel"),
                    &evaluated,
                    |b, document| {
                        b.iter(|| selagraph::eval::evaluate(std::hint::black_box(document)))
                    },
                );
            }
        }
    }
    group.finish();
}

/// The document the projection benchmarks project: an evaluated sample, so
/// the graph carries the spliced content and rules, not only text.
fn projection_subject() -> (String, Document) {
    let dir = samples_dir();
    let samples = sample_sources();
    let preferred = ["templating", "repeats", "data-structures"];
    let ordered: Vec<&(String, String)> = preferred
        .iter()
        .filter_map(|name| samples.iter().find(|(sample, _)| sample == name))
        .chain(samples.iter())
        .collect();
    for (name, source) in ordered {
        let Ok(document) = parse_sample(source, &dir) else {
            continue;
        };
        if let Ok(evaluated) = selagraph::eval::evaluate(&document) {
            return (name.clone(), evaluated);
        }
    }
    panic!("no sample parses and evaluates — is the testsuite submodule checked out?");
}

fn benches_project(c: &mut Criterion) {
    let (name, document) = projection_subject();
    let mut group = c.benchmark_group("project");
    group.sample_size(SAMPLE_SIZE);
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_secs(1));
    for target in TARGETS {
        group.bench_with_input(
            BenchmarkId::new(target.to_string(), name.as_str()),
            &document,
            |b, document| {
                b.iter(|| selagraph::projections::project(std::hint::black_box(document), target))
            },
        );
    }
    group.finish();
}

/// The formatting and diagnostics paths of the language server: the source it
/// formats with `fmt::format_with_base` and the diagnostics it publishes from
/// `parse_recovering` and `check::check` (selagraph-cli/src/lsp.rs).
fn benches_lsp(c: &mut Criterion) {
    let dir = samples_dir();
    let samples = sample_sources();
    let (_, source) = samples
        .iter()
        .find(|(name, _)| name == "templating")
        .or_else(|| samples.iter().max_by_key(|(_, source)| source.len()))
        .expect("the sample corpus is not empty");
    let base = dir.as_path();
    let mut group = c.benchmark_group("lsp");
    group.sample_size(SAMPLE_SIZE);
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_secs(1));
    group.bench_function("format", |b| {
        b.iter(|| selagraph::fmt::format_with_base(std::hint::black_box(source), Some(base)))
    });
    group.bench_function("diagnose", |b| {
        b.iter(|| {
            let options = ParseOptions {
                base: Some(base),
                ..ParseOptions::default()
            };
            match parse_recovering(std::hint::black_box(source), &options) {
                Ok(output) => {
                    let mut diagnostics = output.diagnostics;
                    diagnostics.extend(selagraph::check::check(&output.document));
                    diagnostics
                }
                Err(diagnostics) => diagnostics,
            }
        })
    });
    group.finish();
}

criterion_group!(
    benches,
    benches_parse,
    benches_evaluate,
    benches_project,
    benches_lsp
);
criterion_main!(benches);
