//! Deterministic fuzz smoke test (selagraph/selagraph-rs#74).
//!
//! This test is the portable fuzz smoke run of CI: a fixed-seed mutator
//! (SplitMix64 — no external RNG, no nightly, no process spawning) mutates
//! the conformance sample corpus and the small expression, message and schema
//! corpora and feeds every mutant to the parsers, the evaluator, the
//! projections and the data schema validators. It asserts one thing: no
//! input panics or hangs. Every evaluation and template call is bounded by
//! [`common::small_limits`], and a document that declares its own `limits`
//! node is not evaluated (its budgets would override the base).
//!
//! The default round count is small so the test is quick in every test
//! matrix leg; set `SELAGRAPH_FUZZ_ROUNDS` to run more rounds (the CI fuzz
//! job raises it):
//!
//! ```sh
//! cargo test -p selagraph --test fuzz_smoke
//! SELAGRAPH_FUZZ_ROUNDS=64 cargo test -p selagraph --test fuzz_smoke
//! ```
//!
//! The `cargo-fuzz` targets under `fuzz/` exercise the same entry points
//! with libFuzzer and coverage guidance; see `fuzz/README.md`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value as Json};

use selagraph::core::Value;
use selagraph::data::schema::{validate_json_schema, validate_xsd};
use selagraph::data::xml;
use selagraph::eval::expr;
use selagraph::message;
use selagraph::parser::{parse, parse_recovering, ParseOptions};
use selagraph::projections::{loss_report, project, TARGETS};

/// The fixed seed of the mutator: the issue number, so a run is always the
/// same sequence of inputs.
const SEED: u64 = 0x5E1A_0000_0000_004A;

/// Mutants larger than this are truncated: the smoke run bounds its work by
/// the input length as well as by the iteration count.
const MAX_INPUT: usize = 4096;

/// Default rounds per corpus entry. The smoke run is kept small for every
/// test matrix leg; the CI fuzz job raises the count with
/// `SELAGRAPH_FUZZ_ROUNDS`.
const DEFAULT_ROUNDS: usize = 4;

/// Fragments the mutator splices into inputs: the syntax starts of the block
/// and expression layers, plus escaping hazards.
const TOKENS: &[&str] = &[
    "limits",
    "type: ",
    "repeat ",
    "for ",
    "view ",
    "template ",
    "if ",
    "else ",
    "{ type: ",
    "~~ ",
    "= ",
    "\"",
    "\\",
    "```",
    "[[",
    "]]",
    "| ",
    ":",
    "#",
    "??",
    "|>",
    "(",
    ")",
    "[",
    "]",
    "\r\n",
    "\t",
    "\u{0}",
];

const EXPRESSION_CORPUS: &[&str] = &[
    "1 + 2",
    "count * 3",
    "count + count * 2 - 1",
    "2.5 µg",
    "30 %",
    "1 m/s²",
    "(1 + 2) * (3 - 4) / 5",
    "count > 2 and flag",
    "if flag then 1 else 2",
    "name ?? \"fallback\"",
    "numbers[? this > 1]",
    "numbers[0]",
    "sections[? type ~= \"*.clause\"]",
    "numbers map n => n + 1",
    "numbers filter n => n > 1",
    "numbers sort by this",
    "match count { 1 => \"one\", _ => \"many\" }",
    "this.count",
    "parent.count",
    "doc.count",
    "count in numbers",
    "count..10",
    "count |> add(1)",
    "not flag",
    "-count",
    "count ^ 2",
    "count % 2",
    "count == 1 or flag",
];

const MESSAGE_CORPUS: &[&str] = &[
    r#"message(plural(1) { one: "1 clause", other: "{n} clauses" })"#,
    r#"message(plural(count) { zero: "none", one: "{n} clause", other: "{n} clauses" })"#,
    r#"message(select(obligation) { normative: "shall", recommended: "should", other: "may" })"#,
    r#"message(plural(count) { one: "one", other: message(select(obligation) { normative: "shall", other: "{n} others" }) })"#,
    r#"message(select(2) { 1: "one", 2: "two", other: "other" })"#,
];

const JSON_SCHEMA: &str = r#"{"type":"object","required":["id","n"],"properties":{"id":{"type":"string","pattern":"^[a-z]+$"},"n":{"type":"number"},"tags":{"type":"array","items":{"type":"string"}}},"additionalProperties":false}"#;

const JSON_DATA: &str = r#"{"id":"sample","n":2.5,"tags":["a","b"]}"#;

const XSD_SCHEMA: &str = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema"><xs:simpleType name="code"><xs:restriction base="xs:string"><xs:pattern value="[A-Z]{2}-[0-9]+"/></xs:restriction></xs:simpleType><xs:element name="sample"><xs:complexType><xs:sequence><xs:element name="mass" type="xs:decimal"/><xs:element name="code" type="code"/></xs:sequence></xs:complexType></xs:element></xs:schema>"#;

const XML_DATA: &str = r#"<sample><mass>2.5</mass><code>AB-12</code></sample>"#;

/// A SplitMix64 generator: deterministic, dependency-free, identical on every
/// platform.
struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Rng { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.state;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.next_u64() % bound as u64) as usize
        }
    }

    fn byte(&mut self) -> u8 {
        match self.below(4) {
            0 => TOKEN_BYTES[self.below(TOKEN_BYTES.len())],
            1 => b' ' + (self.below(95) as u8),
            _ => self.next_u64() as u8,
        }
    }
}

/// The single-byte version of [`TOKENS`] plus syntax punctuation.
const TOKEN_BYTES: &[u8] = b"~{}|#\"\\\n=[]:*.-_0123456789abcxyz\x00\xff\xc2\xb5";

fn rounds() -> usize {
    std::env::var("SELAGRAPH_FUZZ_ROUNDS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_ROUNDS)
}

fn samples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../testsuite/samples")
}

/// The sample corpus as byte vectors: every `.sel` sample, sorted by name.
fn sample_corpus() -> Vec<(String, Vec<u8>)> {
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
            let bytes = fs::read(&path).expect("the sample reads");
            (name, bytes)
        })
        .collect()
}

fn pick<'a>(corpus: &'a [Vec<u8>], rng: &mut Rng) -> &'a [u8] {
    &corpus[rng.below(corpus.len())]
}

/// Mutate `input` with a bounded number of byte-level operations: flips,
/// insertions, deletions, duplications, splices from a donor and token
/// insertions.
fn mutate(rng: &mut Rng, input: &[u8], donors: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = input.to_vec();
    let operations = 1 + rng.below(4);
    for _ in 0..operations {
        if bytes.is_empty() {
            bytes.push(rng.byte());
            continue;
        }
        match rng.below(8) {
            0 => {
                let index = rng.below(bytes.len());
                bytes[index] ^= (rng.next_u64() as u8) | 1;
            }
            1 => {
                let index = rng.below(bytes.len());
                bytes.remove(index);
            }
            2 => {
                let index = rng.below(bytes.len() + 1);
                bytes.insert(index, rng.byte());
            }
            3 => {
                let token = TOKENS[rng.below(TOKENS.len())];
                let index = rng.below(bytes.len() + 1);
                bytes.splice(index..index, token.bytes());
            }
            4 => {
                let start = rng.below(bytes.len());
                let length = 1 + rng.below(bytes.len() - start);
                bytes.drain(start..start + length);
            }
            5 => {
                let start = rng.below(bytes.len());
                let length = 1 + rng.below(bytes.len() - start);
                let chunk = bytes[start..start + length].to_vec();
                let index = rng.below(bytes.len() + 1);
                bytes.splice(index..index, chunk);
            }
            6 => {
                let start = rng.below(bytes.len());
                let length = 1 + rng.below(bytes.len() - start);
                for slot in &mut bytes[start..start + length] {
                    *slot = rng.byte();
                }
            }
            _ => {
                let donor = pick(donors, rng);
                if !donor.is_empty() {
                    let start = rng.below(donor.len());
                    let length = 1 + rng.below(donor.len() - start);
                    let index = rng.below(bytes.len() + 1);
                    bytes.splice(index..index, donor[start..start + length].to_vec());
                }
            }
        }
        if bytes.len() > MAX_INPUT {
            bytes.truncate(MAX_INPUT);
        }
    }
    bytes
}

/// Run the engine entry points a document reaches: parse (recovering),
/// check, inline, matrix, canonical, bounded evaluation, one projection
/// target (the rounds rotate over [`TARGETS`] so every target is exercised)
/// and its loss report. A document that parses cleanly is also formatted.
fn exercise_document(source: &str, target: &str) {
    let options = ParseOptions::default();
    let recovered = parse_recovering(source, &options);
    let Ok(output) = recovered else {
        return;
    };
    let document = &output.document;
    if output.diagnostics.is_empty() {
        let _ = selagraph::fmt::format(source);
    }
    let _ = selagraph::canonical::canonical(document);
    let _ = selagraph::check::check(document);
    let _ = selagraph::inline::inlines(document);
    let _ = selagraph::projections::matrix(document);
    // The security boundary, path confinement declarations, accessibility
    // reports and localization interchange (selagraph/selagraph-rs#152,
    // #150) over every mutant.
    let _ = selagraph::security::classify(document);
    let _ =
        selagraph::security::validate(document, &selagraph::security::SecurityOptions::default());
    let _ = selagraph::security::default_view(document);
    let _ = selagraph::confine::declared_paths(source);
    if matches!(target, "html" | "svg" | "pdf" | "epub") {
        if let Ok(report) = selagraph::a11y::check_document(document, target) {
            let _ = report.to_json();
        }
    }
    if target == "html" {
        let _ = selagraph::localization::export_xliff(document);
        let _ = selagraph::localization::mf2_for_locale(document, "en");
    }
    if common::declares_limits(document) {
        return;
    }
    let limits = common::small_limits();
    let evaluated = selagraph::eval::evaluate_with_limits(document, &limits);
    let _ = project(document, target);
    let _ = loss_report(document, target);
    if let Ok(evaluated) = &evaluated {
        let _ = project(evaluated, target);
        let _ = loss_report(evaluated, target);
        if matches!(target, "html" | "svg" | "pdf" | "epub") {
            let _ = selagraph::a11y::check_document(evaluated, target);
        }
        if target == "html" || target == "epub" {
            let bytes = project(evaluated, target).unwrap_or_default();
            let options = selagraph::provenance::ProvenanceOptions::default()
                .with_timestamp("1970-01-01T00:00:00Z");
            if let Ok(manifest) =
                selagraph::provenance::create_manifest(evaluated, target, &bytes, &options)
            {
                let _ = selagraph::provenance::verify_manifest(
                    &manifest,
                    &selagraph::provenance::VerifyOptions {
                        projection: Some(bytes),
                        source_canonical: Some(selagraph::canonical::canonical(evaluated)),
                        public_key: None,
                    },
                );
            }
        }
    }
}

#[test]
fn the_sample_corpus_mutants_never_panic() {
    let corpus = sample_corpus();
    let donors: Vec<Vec<u8>> = corpus.iter().map(|(_, bytes)| bytes.clone()).collect();
    let mut rng = Rng::new(SEED);
    let rounds = rounds();
    for (index, (name, sample)) in corpus.iter().enumerate() {
        for round in 0..rounds {
            let mutant = mutate(&mut rng, sample, &donors);
            let source = String::from_utf8_lossy(&mutant).into_owned();
            let target = TARGETS[(index + round) % TARGETS.len()];
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                exercise_document(&source, target);
            }));
            if let Err(payload) = outcome {
                let message = payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|text| text.to_string()))
                    .unwrap_or_default();
                panic!("{name} round {round}: {message}\ninput: {source:?}");
            }
        }
    }
}

#[test]
fn the_expression_and_quantity_parsers_never_panic() {
    let corpus: Vec<Vec<u8>> = EXPRESSION_CORPUS
        .iter()
        .map(|text| text.as_bytes().to_vec())
        .collect();
    let document = parse("count: 3\nflag: true\nname: rice\nnumbers: [1, 2, 3]\n")
        .expect("the fixture parses");
    let mut rng = Rng::new(SEED ^ 0xE1);
    for _ in 0..rounds() * 8 {
        let base = pick(&corpus, &mut rng);
        let mutant = mutate(&mut rng, base, &corpus);
        let source = String::from_utf8_lossy(&mutant).into_owned();
        let parsed = expr::parse(&source);
        if let Ok(expression) = parsed {
            let mut context = expr::Context::new(&document);
            context.limits = common::small_limits();
            if let Ok(Value::Quantity(quantity)) = expression.evaluate(&context) {
                let _ = quantity.render();
            }
        }
    }
}

#[test]
fn the_message_parser_and_resolver_never_panic() {
    let corpus: Vec<Vec<u8>> = MESSAGE_CORPUS
        .iter()
        .map(|text| text.as_bytes().to_vec())
        .collect();
    let document = parse("obligation: normative\ncount: 2\n").expect("the fixture parses");
    let context = expr::Context::new(&document);
    let mut rng = Rng::new(SEED ^ 0xE2);
    for _ in 0..rounds() * 8 {
        let base = pick(&corpus, &mut rng);
        let mutant = mutate(&mut rng, base, &corpus);
        let source = String::from_utf8_lossy(&mutant).into_owned();
        if message::parse(&source).is_ok() {
            for locale in ["en", "fr", "ja", "ru", "ar", "pl"] {
                let _ = message::resolve(&Value::Text(source.clone()), locale, &context);
            }
        }
    }
}

#[test]
fn the_data_schema_validators_never_panic() {
    let schema_corpus = vec![JSON_SCHEMA.as_bytes().to_vec()];
    let data_corpus = vec![JSON_DATA.as_bytes().to_vec()];
    let mut rng = Rng::new(SEED ^ 0xE3);
    for _ in 0..rounds() * 8 {
        let schema = String::from_utf8_lossy(&mutate(&mut rng, &schema_corpus[0], &schema_corpus))
            .into_owned();
        let data =
            String::from_utf8_lossy(&mutate(&mut rng, &data_corpus[0], &data_corpus)).into_owned();
        let data: Json = serde_json::from_str(&data).unwrap_or(Json::Null);
        let _ = validate_json_schema(&schema, &data);
        // A schema that is itself valid JSON is also fed to the validator as
        // its own data: the validator then runs over every JSON shape.
        if let Ok(schema_json) = serde_json::from_str::<Json>(&schema) {
            let _ = validate_json_schema(&schema, &schema_json);
            let _ = validate_json_schema(&schema_json.to_string(), &schema_json);
        }
        let _ = validate_json_schema(
            &json!({
                "type": "array",
                "items": {"$ref": "#/definitions/item"},
                "definitions": {"item": {"type": "object", "required": ["id"]}}
            })
            .to_string(),
            &data,
        );
    }
    let xsd_corpus = vec![XSD_SCHEMA.as_bytes().to_vec()];
    let xml_corpus = vec![XML_DATA.as_bytes().to_vec()];
    let mut rng = Rng::new(SEED ^ 0xE4);
    for _ in 0..rounds() * 8 {
        let schema =
            String::from_utf8_lossy(&mutate(&mut rng, &xsd_corpus[0], &xsd_corpus)).into_owned();
        let data =
            String::from_utf8_lossy(&mutate(&mut rng, &xml_corpus[0], &xml_corpus)).into_owned();
        let _ = xml::parse(&schema);
        if let Ok(element) = xml::parse(&data) {
            let _ = validate_xsd(&schema, &element);
        }
        if let Ok(element) = xml::parse(&schema) {
            let _ = validate_xsd(&schema, &element);
            let _ = validate_xsd(XSD_SCHEMA, &element);
        }
    }
}

#[test]
fn the_interop_surfaces_never_panic() {
    use selagraph::interop::{convert, pandoc, read_sel, Surface};
    let corpus = sample_corpus();
    let donors: Vec<Vec<u8>> = corpus.iter().map(|(_, bytes)| bytes.clone()).collect();
    let mut rng = Rng::new(SEED ^ 0xE5);
    let surfaces = [
        Surface::AsciiDoc,
        Surface::Markdown,
        Surface::Rst,
        Surface::Cham,
        Surface::PandocJson,
    ];
    for (name, sample) in corpus.iter().take(8) {
        for round in 0..rounds() {
            let mutant = mutate(&mut rng, sample, &donors);
            let source = String::from_utf8_lossy(&mutant).into_owned();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                for surface in surfaces {
                    let _ = convert(&source, surface, Surface::Sel);
                    let _ = convert(&source, surface, Surface::AsciiDoc);
                }
                let _ = pandoc::parse(&source);
                if let Ok((document, _)) = read_sel(&source, None) {
                    for surface in [
                        Surface::AsciiDoc,
                        Surface::Markdown,
                        Surface::Rst,
                        Surface::Cham,
                    ] {
                        let _ = convert(&source, Surface::Sel, surface);
                        if let Ok(exported) = convert(&source, Surface::Sel, surface) {
                            let _ = selagraph::interop::round_trip(&document, surface);
                            let _ = convert(&exported.text, surface, Surface::Sel);
                        }
                    }
                }
            }));
            if let Err(payload) = outcome {
                let message = payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|text| text.to_string()))
                    .unwrap_or_default();
                panic!("{name} round {round}: {message}\ninput: {source:?}");
            }
        }
    }
}
