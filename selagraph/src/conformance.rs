//! The conformance runner (Selagraph R8, *Conformance suite*).
//!
//! The suite is the directory tree `selagraph/testsuite`: one file per clause
//! under `cases/<document>/`, every file a `cases` sequence of test cases.
//! [`run_suite`] reads every case, runs it against the engine and reports the
//! cases that failed with their identifier, their clause and a message.
//! [`run_suite_for_class`] runs the cases of one [`ConformanceClass`] of R8
//! (`reader`, `evaluator`, `validator`, `projector` or `engine`);
//! [`run_suite_from_files`] and [`run_suite_from_files_for_class`] run the
//! same suites given in memory, for targets without a filesystem
//! (`wasm32-unknown-unknown`).
//!
//! A case whose expectation the engine cannot satisfy yet is a failure of that
//! case with a clear message, never a panic and never an error of the run.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_yaml_ng::{Mapping, Value as Yaml};

use crate::core::{Diagnostic, Document, Node, Value};

/// The expectation keys a `read` case (or an evaluated document) may name.
const READ_EXPECT_KEYS: &[&str] = &["node", "title", "depth", "id", "locale", "slots", "inlines"];

/// The expectation keys a `canonical` case may name.
const CANONICAL_EXPECT_KEYS: &[&str] = &["text", "file", "fixed_point", "codes", "capabilities"];

/// The expectation keys a canonical LML interchange `diagnose` case may name.
const INTERCHANGE_DIAGNOSE_EXPECT_KEYS: &[&str] = &["codes", "capabilities"];

/// A conformance test case (Selagraph R8, *Test cases*).
#[derive(Debug, Clone, PartialEq)]
pub struct Case {
    /// The test identifier: `<document>/<clause>/<nnn>`.
    pub id: String,
    /// The clause the case tests: `<document>#<clause>`.
    pub clause: String,
    /// The kind of case: `read`, `diagnose`, `evaluate`, `project` or
    /// `canonical`.
    pub kind: String,
    /// The Selagraph document the case reads.
    pub input: String,
    /// The fixture document the case reads, relative to the suite root
    /// (`input_file`; canonical LML interchange cases). When present the
    /// case reads this file instead of `input`.
    pub input_file: Option<String>,
    /// The models loaded for the case.
    pub modules: Vec<String>,
    /// The schema files the case loads.
    pub schemas: Vec<String>,
    /// The profile manifest files the case loads, relative to the suite root
    /// (`profiles`; canonical LML interchange cases).
    pub profiles: Vec<String>,
    /// Values bound for the evaluation, by name (R8, *A test case*).
    pub inputs: BTreeMap<String, Value>,
    /// The graph a diff or a merge compares against (R8, *A test case*).
    pub base: Option<String>,
    /// The expression an `evaluate` case computes over the input.
    pub expr: Option<String>,
    /// The target a `project` case projects to.
    pub target: Option<String>,
    /// What a conforming processor produces.
    pub expect: Yaml,
}

/// A failing conformance case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// The test identifier of the case.
    pub id: String,
    /// The clause the case tests.
    pub clause: String,
    /// Why the case failed.
    pub message: String,
}

/// The result of running a conformance suite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The number of cases that passed.
    pub passed: usize,
    /// The number of cases that failed.
    pub failed: usize,
    /// The failing cases, in test identifier order.
    pub failures: Vec<Failure>,
}

/// A conformance class of Selagraph R8, *Conformance classes*.
///
/// A conformance class is the set of clauses an implementation claims. The
/// classes are cumulative: each class runs every case of the class before it
/// and adds the cases of its own scope. The scope of a class is read from the
/// document of the case's clause (`<document>#<clause>`) and the case's
/// `kind`:
///
/// | Class | Document | Kind |
/// |---|---|---|
/// | `reader` | Core I (`core-1`), R7 (`r7`) | `read`, `diagnose` |
/// | `evaluator` | Core I (`core-1`), Core II (`core-2`) | `evaluate` |
/// | `validator` | Core II (`core-2`), Extension 5 (`ext-rules`) | `diagnose` (validation) |
/// | `projector` | Extension 3 (`ext-projections`) and every other document | `project` |
/// | `engine` | every document | every kind |
///
/// R8 names four kinds — `read`, `diagnose`, `evaluate` and `project` — and no
/// separate `validate` kind: validation reports diagnostics, so a *validation
/// case* is a `diagnose` case, and the validator adds the `diagnose` cases of
/// Core II and Extension 5. The projector adds the project cases of
/// Extension 3; the suite tags a projection by `kind: project` wherever its
/// clause lives (the shipped suite carries its project case in Extension 1,
/// `ext-model/model-library/006`, the model-file projection to JSON-LD), so
/// the projector runs every `project` case and takes any Extension 3 case
/// automatically. The engine is the four classes together: it implements all
/// four capabilities and runs every case of the suite, including the cases of
/// the extension documents outside the individual class scopes and the
/// canonical LML interchange cases of the `interchange` document (their
/// `canonical` kind belongs to the engine class alone).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConformanceClass {
    /// Reads documents: the `read` and `diagnose` cases of Core I and R7.
    Reader,
    /// Reads and evaluates: adds the `evaluate` cases of Core I and Core II.
    Evaluator,
    /// Evaluates and validates: adds the validation cases of Core II and
    /// Extension 5.
    Validator,
    /// Projects the graph: adds the project cases of Extension 3.
    Projector,
    /// The four classes together: every case of the suite.
    Engine,
}

impl ConformanceClass {
    /// Every conformance class, narrowest first (`engine` last).
    ///
    /// Because the classes are cumulative, a case in class `i` is also in
    /// every class after `i`.
    pub const ALL: [ConformanceClass; 5] = [
        ConformanceClass::Reader,
        ConformanceClass::Evaluator,
        ConformanceClass::Validator,
        ConformanceClass::Projector,
        ConformanceClass::Engine,
    ];

    /// The name of the class as Selagraph R8 spells it: `reader`, `evaluator`,
    /// `validator`, `projector` or `engine`.
    pub fn name(self) -> &'static str {
        match self {
            ConformanceClass::Reader => "reader",
            ConformanceClass::Evaluator => "evaluator",
            ConformanceClass::Validator => "validator",
            ConformanceClass::Projector => "projector",
            ConformanceClass::Engine => "engine",
        }
    }

    /// Parse a conformance class by its R8 name; `None` when the name is not
    /// one of `reader`, `evaluator`, `validator`, `projector` or `engine`.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|class| class.name() == name)
    }

    /// Whether `case` is in the class: the case's scope or the scope of a
    /// narrower class the class includes.
    fn covers(self, case: &Case) -> bool {
        let document = case_document(case);
        match self {
            ConformanceClass::Reader => {
                matches!(case.kind.as_str(), "read" | "diagnose")
                    && matches!(document, "core-1" | "r7")
            }
            ConformanceClass::Evaluator => {
                ConformanceClass::Reader.covers(case)
                    || (case.kind == "evaluate" && matches!(document, "core-1" | "core-2"))
            }
            ConformanceClass::Validator => {
                ConformanceClass::Evaluator.covers(case)
                    || (case.kind == "diagnose" && matches!(document, "core-2" | "ext-rules"))
            }
            ConformanceClass::Projector => {
                ConformanceClass::Validator.covers(case) || case.kind == "project"
            }
            ConformanceClass::Engine => true,
        }
    }
}

/// The document a case belongs to: the `<document>` of its clause
/// (`<document>#<clause>`), or the `<document>` of its identifier
/// (`<document>/<clause-file>/<nnn>`) when the clause names no document.
fn case_document(case: &Case) -> &str {
    if let Some((document, _)) = case.clause.split_once('#') {
        return document;
    }
    case.id.split('/').next().unwrap_or_default()
}

/// The narrowest conformance class whose set contains `case`.
///
/// Because the classes are cumulative, a case of `reader` is also a case of
/// `evaluator`, `validator`, `projector` and `engine`; `class_of` names the
/// first class that claims it. A case of an extension document outside the
/// scopes R8 names for the individual classes belongs only to
/// [`ConformanceClass::Engine`].
pub fn class_of(case: &Case) -> ConformanceClass {
    ConformanceClass::ALL
        .into_iter()
        .find(|class| class.covers(case))
        .unwrap_or(ConformanceClass::Engine)
}

/// Whether a runner of `class` runs `case` (Selagraph R8, *Conformance
/// classes*): the class claims the case when it is at least as broad as
/// [`class_of`].
pub fn case_in_class(case: &Case, class: ConformanceClass) -> bool {
    class.covers(case)
}

/// Load every case of a conformance suite directory, in test identifier order.
///
/// The suite is the directory's `cases/**/*.yaml`, sorted by path; every file
/// is a YAML mapping whose `cases` sequence holds the test cases (R8, *The
/// suite*).
pub fn load_suite(directory: &Path) -> Result<Vec<Case>, String> {
    let cases_dir = directory.join("cases");
    if !crate::vfs::is_dir(&cases_dir).unwrap_or_else(|| cases_dir.is_dir()) {
        return Err(format!("{}: no cases directory", cases_dir.display()));
    }
    let mut files = Vec::new();
    collect_yaml_files(&cases_dir, &mut files)?;
    files.sort();
    let mut cases = Vec::new();
    for path in files {
        let text = match crate::vfs::read_to_string(&path) {
            Some(text) => text,
            None => {
                fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?
            }
        };
        let value: Yaml = serde_yaml_ng::from_str(&text)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let mapping = value
            .as_mapping()
            .ok_or_else(|| format!("{}: expected a mapping", path.display()))?;
        let entries = mapping
            .get("cases")
            .and_then(Yaml::as_sequence)
            .ok_or_else(|| format!("{}: expected a `cases` sequence", path.display()))?;
        for (index, entry) in entries.iter().enumerate() {
            let case = case_from_yaml(entry)
                .map_err(|message| format!("{}: case {}: {message}", path.display(), index + 1))?;
            cases.push(case);
        }
    }
    cases.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(cases)
}

/// Run every case of a conformance suite directory and report the failures.
///
/// Every case is run in a fresh state and a failing case never stops the
/// suite; failures are reported in test identifier order (R8, *The runner*).
/// This is [`run_suite_for_class`] with [`ConformanceClass::Engine`], every
/// case of the suite.
pub fn run_suite(directory: &Path) -> Result<Report, String> {
    run_suite_for_class(directory, ConformanceClass::Engine)
}

/// Run the cases of one conformance class of a suite directory and report the
/// failures (Selagraph R8, *Conformance classes* and *The runner*).
///
/// Only the cases the class claims are run ([`case_in_class`]);
/// [`ConformanceClass::Engine`] runs every case of the suite and so gives the
/// same report as [`run_suite`]. Every case is run in a fresh state and a
/// failing case never stops the suite; failures are reported in test
/// identifier order.
pub fn run_suite_for_class(directory: &Path, class: ConformanceClass) -> Result<Report, String> {
    // A suite run parses documents with bare `use` imports, which look up the
    // registry named by the process-wide `SELAGRAPH_REGISTRY`; serialize with
    // the registry tests that set that variable so a temporary registry is
    // not observed here.
    #[cfg(test)]
    let _env = crate::registry::ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    run_with_runner_stack(|| run_suite_for_class_inner(directory, class))
}

/// The stack reserved for a conformance-suite run on hosted targets: Windows
/// gives the main thread 1 MiB, which the recursive template and rule cases
/// of the suite can exhaust before the evaluation depth budget reports
/// `SG-Eval-003`. The suite runs on its own thread so every host runs it.
#[cfg(not(target_arch = "wasm32"))]
fn run_with_runner_stack<T: Send>(run: impl FnOnce() -> T + Send) -> T {
    const RUNNER_STACK: usize = 8 * 1024 * 1024;
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("selagraph-conformance".to_string())
            .stack_size(RUNNER_STACK)
            .spawn_scoped(scope, run)
            .expect("the conformance runner thread starts")
            .join()
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
    })
}

#[cfg(target_arch = "wasm32")]
fn run_with_runner_stack<T>(run: impl FnOnce() -> T) -> T {
    run()
}

fn run_suite_for_class_inner(directory: &Path, class: ConformanceClass) -> Result<Report, String> {
    let cases = load_suite(directory)?;
    let mut report = Report {
        passed: 0,
        failed: 0,
        failures: Vec::new(),
    };
    for case in cases.iter().filter(|case| case_in_class(case, class)) {
        match run_case(case, directory) {
            Ok(()) => report.passed += 1,
            Err(message) => {
                report.failed += 1;
                report.failures.push(Failure {
                    id: case.id.clone(),
                    clause: case.clause.clone(),
                    message,
                });
            }
        }
    }
    Ok(report)
}

/// Run a conformance suite given in memory: every entry of `files` is a path
/// relative to the suite root and the text of the file.
///
/// The suite runs exactly as [`run_suite`] runs a directory — the same cases,
/// the same expectations, the same report. A runtime whose target has no
/// filesystem (the wasm build) reads the suite with its host runtime and
/// passes the files in; on a host the map is a separate synthetic tree and
/// never shadows the real filesystem.
pub fn run_suite_from_files(files: &BTreeMap<String, String>) -> Result<Report, String> {
    run_suite_from_files_for_class(files, ConformanceClass::Engine)
}

/// Run the cases of one conformance class of a suite given in memory.
///
/// The class runs exactly as [`run_suite_for_class`] runs it on a directory:
/// the same files, the same cases of the class, the same report.
pub fn run_suite_from_files_for_class(
    files: &BTreeMap<String, String>,
    class: ConformanceClass,
) -> Result<Report, String> {
    let guard = crate::vfs::INSTALL_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = Path::new("suite");
    let map: BTreeMap<PathBuf, String> = files
        .iter()
        .map(|(path, text)| (root.join(path), text.clone()))
        .collect();
    crate::vfs::install(map);
    let report = run_suite_for_class(root, class);
    crate::vfs::install(BTreeMap::new());
    drop(guard);
    report
}

fn collect_yaml_files(directory: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if let Some(files) = crate::vfs::yaml_files_under(directory) {
        out.extend(files);
        return Ok(());
    }
    let entries =
        fs::read_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", directory.display()))?;
        paths.push(entry.path());
    }
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_yaml_files(&path, out)?;
        } else if path
            .extension()
            .is_some_and(|extension| extension == "yaml")
        {
            out.push(path);
        }
    }
    Ok(())
}

fn case_from_yaml(value: &Yaml) -> Result<Case, String> {
    let mapping = value
        .as_mapping()
        .ok_or_else(|| format!("expected a mapping, got {}", describe_yaml(value)))?;
    let id = required_string(mapping, "id")?;
    let clause = required_string(mapping, "clause")?;
    let kind = required_string(mapping, "kind")?;
    let inline_input = optional_string(mapping, "input")?;
    let input_file = optional_string(mapping, "input_file")?;
    let input = match (inline_input, &input_file) {
        (Some(input), None) => input,
        (None, Some(_)) => String::new(),
        (Some(_), Some(_)) => {
            return Err("a case names either `input` or `input_file`, not both".to_string())
        }
        (None, None) => return Err("missing string field `input`".to_string()),
    };
    let modules = optional_string_list(mapping, "modules")?;
    let schemas = optional_string_list(mapping, "schemas")?;
    let profiles = optional_string_list(mapping, "profiles")?;
    let inputs = optional_inputs(mapping, "inputs")?;
    let base = optional_string(mapping, "base")?;
    let expr = optional_string(mapping, "expr")?;
    let target = optional_string(mapping, "target")?;
    let expect = mapping
        .get("expect")
        .cloned()
        .ok_or_else(|| "missing field `expect`".to_string())?;
    Ok(Case {
        id,
        clause,
        kind,
        input,
        input_file,
        modules,
        schemas,
        profiles,
        inputs,
        base,
        expr,
        target,
        expect,
    })
}

fn required_string(mapping: &Mapping, key: &str) -> Result<String, String> {
    mapping
        .get(key)
        .and_then(Yaml::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("missing string field `{key}`"))
}

fn optional_string(mapping: &Mapping, key: &str) -> Result<Option<String>, String> {
    match mapping.get(key) {
        None | Some(Yaml::Null) => Ok(None),
        Some(Yaml::String(text)) => Ok(Some(text.clone())),
        Some(other) => Err(format!(
            "field `{key}` must be a string, got {}",
            describe_yaml(other)
        )),
    }
}

fn optional_string_list(mapping: &Mapping, key: &str) -> Result<Vec<String>, String> {
    match mapping.get(key) {
        None | Some(Yaml::Null) => Ok(Vec::new()),
        Some(value) => string_sequence(value, key),
    }
}

/// The external input bindings of a case: a mapping of names to values.
fn optional_inputs(mapping: &Mapping, key: &str) -> Result<BTreeMap<String, Value>, String> {
    match mapping.get(key) {
        None | Some(Yaml::Null) => Ok(BTreeMap::new()),
        Some(value) => {
            let entries = value.as_mapping().ok_or_else(|| {
                format!(
                    "field `{key}` must be a mapping of names to values, got {}",
                    describe_yaml(value)
                )
            })?;
            let mut inputs = BTreeMap::new();
            for (name, value) in entries {
                let Some(name) = name.as_str() else {
                    return Err(format!(
                        "field `{key}`: a binding name must be a string, got {}",
                        describe_yaml(name)
                    ));
                };
                inputs.insert(
                    name.to_string(),
                    input_value(value, &format!("{key}.{name}"))?,
                );
            }
            Ok(inputs)
        }
    }
}

/// A YAML value of a case's `inputs` as a core value.
fn input_value(value: &Yaml, field: &str) -> Result<Value, String> {
    match value {
        Yaml::Null => Ok(Value::Nil),
        Yaml::Bool(boolean) => Ok(Value::Boolean(*boolean)),
        Yaml::Number(number) => number
            .as_f64()
            .map(Value::Number)
            .ok_or_else(|| format!("{field}: the number is not representable")),
        Yaml::String(text) => Ok(Value::Text(text.clone())),
        Yaml::Sequence(items) => {
            let mut values = Vec::with_capacity(items.len());
            for (index, item) in items.iter().enumerate() {
                values.push(input_value(item, &format!("{field}[{index}]"))?);
            }
            Ok(Value::List(values))
        }
        Yaml::Mapping(mapping) => {
            let mut map = BTreeMap::new();
            for (key, item) in mapping {
                let Some(key) = key.as_str() else {
                    return Err(format!(
                        "{field}: a mapping key must be a string, got {}",
                        describe_yaml(key)
                    ));
                };
                map.insert(
                    key.to_string(),
                    input_value(item, &format!("{field}.{key}"))?,
                );
            }
            Ok(Value::Map(map))
        }
        Yaml::Tagged(tagged) => Err(format!(
            "{field}: a tagged value is not an input binding: {tagged:?}"
        )),
    }
}

fn string_sequence(value: &Yaml, field: &str) -> Result<Vec<String>, String> {
    let sequence = value.as_sequence().ok_or_else(|| {
        format!(
            "{field}: expected a sequence of strings, got {}",
            describe_yaml(value)
        )
    })?;
    let mut strings = Vec::with_capacity(sequence.len());
    for item in sequence {
        let text = item
            .as_str()
            .ok_or_else(|| format!("{field}: expected a string, got {}", describe_yaml(item)))?;
        strings.push(text.to_string());
    }
    Ok(strings)
}

fn run_case(case: &Case, directory: &Path) -> Result<(), String> {
    match case.kind.as_str() {
        "read" => check_read(case, directory),
        "diagnose" => check_diagnose(case, directory),
        "evaluate" => check_evaluate(case, directory),
        "project" => check_project(case, directory),
        "canonical" => check_canonical(case, directory),
        other => Err(format!("unknown case kind `{other}`")),
    }
}

fn expect_mapping(case: &Case) -> Result<&Mapping, String> {
    case.expect.as_mapping().ok_or_else(|| {
        format!(
            "expect: expected a mapping, got {}",
            describe_yaml(&case.expect)
        )
    })
}

fn check_expect_keys(expect: &Mapping, allowed: &[&str], kind: &str) -> Result<(), String> {
    for key in expect.keys() {
        let Some(name) = key.as_str() else {
            return Err(format!(
                "{kind} expectation key {} is not a string",
                describe_yaml(key)
            ));
        };
        if !allowed.contains(&name) {
            return Err(format!("unsupported {kind} expectation key `{name}`"));
        }
    }
    Ok(())
}

/// The parse options of a case: the suite directory is the base of the
/// document (model imports, schemas and collection members resolve relative
/// to it), and the case names the modules and schema files the document
/// loads.
fn parse_options<'a>(case: &'a Case, directory: &'a Path) -> crate::parser::ParseOptions<'a> {
    crate::parser::ParseOptions {
        base: Some(directory),
        modules: &case.modules,
        schemas: &case.schemas,
    }
}

fn parse_document(case: &Case, directory: &Path) -> Result<Document, String> {
    let options = parse_options(case, directory);
    let input = case_input(case, directory)?;
    crate::parser::parse_with_options(&input, &options).map_err(|diagnostics| {
        format!(
            "the document does not parse: {}",
            diagnostics_summary(&diagnostics)
        )
    })
}

/// The document text a case reads: its inline `input`, or the fixture its
/// `input_file` names, relative to the suite root.
fn case_input(case: &Case, directory: &Path) -> Result<String, String> {
    match &case.input_file {
        Some(relative) => read_fixture(directory, relative),
        None => Ok(case.input.clone()),
    }
}

/// Read a fixture named by a case (relative to the suite root), through the
/// in-memory file map first and the filesystem second. Line endings are
/// normalized to LF: a checkout on Windows may write the LF fixtures with
/// CRLF, while the canonical LML form and the suite's expected bytes use LF.
fn read_fixture(directory: &Path, relative: &str) -> Result<String, String> {
    let path = directory.join(relative);
    let text = crate::vfs::read_text(&path).ok_or_else(|| {
        format!(
            "{}: fixture does not exist or cannot be read",
            path.display()
        )
    })?;
    Ok(text.replace("\r\n", "\n"))
}

/// Whether text is a canonical LML document: its first non-empty line declares
/// the LML version (`lml "1.0"`). No Selagraph document begins that way.
fn is_canonical_lml_source(text: &str) -> bool {
    text.trim_start().starts_with("lml \"")
}

fn diagnostics_summary(diagnostics: &[Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.message))
        .collect::<Vec<_>>()
        .join("; ")
}

fn diagnostic_codes(diagnostics: &[Diagnostic]) -> Vec<String> {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.clone())
        .collect()
}

fn check_read(case: &Case, directory: &Path) -> Result<(), String> {
    let expect = expect_mapping(case)?;
    let document = parse_document(case, directory)?;
    check_read_expectation(&document, expect, "read")
}

fn check_read_expectation(document: &Document, expect: &Mapping, kind: &str) -> Result<(), String> {
    check_expect_keys(expect, READ_EXPECT_KEYS, kind)?;
    if let Some(expected_inlines) = expect.get("inlines") {
        check_inlines(document, expected_inlines)?;
    }
    let Some(expected_node) = expect.get("node") else {
        let names_fields = expect.keys().any(|key| {
            matches!(
                key.as_str(),
                Some("title" | "depth" | "id" | "locale" | "slots")
            )
        });
        if names_fields || !expect.contains_key("inlines") {
            return Err("the expectation names no node (`node` is missing)".to_string());
        }
        return Ok(());
    };
    let type_value = expected_node.as_str().ok_or_else(|| {
        format!(
            "expect.node: expected a string, got {}",
            describe_yaml(expected_node)
        )
    })?;
    let node = find_node(&document.root, type_value)
        .ok_or_else(|| format!("expected node {type_value:?}, got none"))?;
    if let Some(expected) = expect.get("title") {
        compare_field("title", node.slots.get("title"), expected)?;
    }
    if let Some(expected) = expect.get("depth") {
        compare_field("depth", node.slots.get("depth"), expected)?;
    }
    if let Some(expected) = expect.get("id") {
        compare_optional_string("id", node.id.as_deref(), expected)?;
    }
    if let Some(expected) = expect.get("locale") {
        compare_optional_string("locale", node.locale.as_deref(), expected)?;
    }
    if let Some(expected) = expect.get("slots") {
        check_slots(node, expected)?;
    }
    Ok(())
}

fn check_inlines(document: &Document, expected: &Yaml) -> Result<(), String> {
    let sequence = expected.as_sequence().ok_or_else(|| {
        format!(
            "expect.inlines: expected a sequence, got {}",
            describe_yaml(expected)
        )
    })?;
    let actual = crate::inline::inlines(document);
    if actual.len() != sequence.len() {
        return Err(format!(
            "inlines: expected {} inline constructs, got {}",
            sequence.len(),
            actual.len()
        ));
    }
    for (index, (inline, expected_item)) in actual.iter().zip(sequence).enumerate() {
        let mapping = expected_item.as_mapping().ok_or_else(|| {
            format!(
                "expect.inlines[{index}]: expected a mapping, got {}",
                describe_yaml(expected_item)
            )
        })?;
        for (key, value) in mapping {
            let Some(key) = key.as_str() else {
                return Err(format!(
                    "expect.inlines[{index}]: key {} is not a string",
                    describe_yaml(key)
                ));
            };
            match key {
                "type" => {
                    let expected_type = value.as_str().ok_or_else(|| {
                        format!(
                            "expect.inlines[{index}].type: expected a string, got {}",
                            describe_yaml(value)
                        )
                    })?;
                    if inline.type_value != expected_type {
                        return Err(format!(
                            "inlines[{index}].type: expected {expected_type:?}, got {:?}",
                            inline.type_value
                        ));
                    }
                }
                "content" => {
                    let expected_content = value.as_str().ok_or_else(|| {
                        format!(
                            "expect.inlines[{index}].content: expected a string, got {}",
                            describe_yaml(value)
                        )
                    })?;
                    let actual_content = inline.content.as_deref().unwrap_or("");
                    if actual_content != expected_content {
                        return Err(format!(
                            "inlines[{index}].content: expected {expected_content:?}, got {actual_content:?}"
                        ));
                    }
                }
                other => return Err(format!("unsupported inline expectation key `{other}`")),
            }
        }
    }
    Ok(())
}

fn check_slots(node: &Node, expected: &Yaml) -> Result<(), String> {
    let mapping = expected.as_mapping().ok_or_else(|| {
        format!(
            "expect.slots: expected a mapping, got {}",
            describe_yaml(expected)
        )
    })?;
    for (key, expected_value) in mapping {
        let Some(key) = key.as_str() else {
            return Err(format!(
                "expect.slots: key {} is not a string",
                describe_yaml(key)
            ));
        };
        match lookup_slot(node, key) {
            Some(actual) => compare_value(actual, expected_value)
                .map_err(|message| format!("slot `{key}`: {message}"))?,
            None => {
                return Err(format!(
                    "slot `{key}`: expected {}, got nothing",
                    describe_yaml(expected_value)
                ))
            }
        }
    }
    Ok(())
}

/// Follow a slot path through nested nodes and maps.
///
/// The path is a slot name, optionally dotted (`verification.method`): the
/// first segment names a slot of the node, and each remaining segment is read
/// from the nested node's slots or the map's entries.
fn lookup_slot<'a>(node: &'a Node, path: &str) -> Option<&'a Value> {
    if let Some(value) = node.slots.get(path) {
        return Some(value);
    }
    let (head, rest) = path.split_once('.')?;
    lookup_in_value(node.slots.get(head)?, rest)
}

fn lookup_in_value<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    match value {
        Value::Node(node) => lookup_slot(node, path),
        Value::Map(map) => {
            if let Some(value) = map.get(path) {
                return Some(value);
            }
            let (head, rest) = path.split_once('.')?;
            lookup_in_value(map.get(head)?, rest)
        }
        _ => None,
    }
}

fn find_node<'a>(node: &'a Node, type_value: &str) -> Option<&'a Node> {
    if node.type_value == type_value {
        return Some(node);
    }
    for value in &node.content {
        if let Some(found) = find_node_in_value(value, type_value) {
            return Some(found);
        }
    }
    for value in node.slots.values() {
        if let Some(found) = find_node_in_value(value, type_value) {
            return Some(found);
        }
    }
    None
}

fn find_node_in_value<'a>(value: &'a Value, type_value: &str) -> Option<&'a Node> {
    match value {
        Value::Node(node) => find_node(node, type_value),
        Value::List(items) => items
            .iter()
            .find_map(|item| find_node_in_value(item, type_value)),
        Value::Map(map) => map
            .values()
            .find_map(|value| find_node_in_value(value, type_value)),
        _ => None,
    }
}

fn node_contains_text(node: &Node, needle: &str) -> bool {
    node.slots
        .values()
        .any(|value| value_contains_text(value, needle))
        || node
            .content
            .iter()
            .any(|value| value_contains_text(value, needle))
}

fn value_contains_text(value: &Value, needle: &str) -> bool {
    match value {
        Value::Text(text) => text.contains(needle),
        Value::List(items) => items.iter().any(|item| value_contains_text(item, needle)),
        Value::Map(map) => map.values().any(|value| value_contains_text(value, needle)),
        Value::Node(node) => node_contains_text(node, needle),
        _ => false,
    }
}

fn check_diagnose(case: &Case, directory: &Path) -> Result<(), String> {
    let expect = expect_mapping(case)?;
    let input = case_input(case, directory)?;
    if is_interchange_diagnose(case, expect, &input) {
        return check_interchange_diagnose(case, directory, expect, &input);
    }
    check_expect_keys(expect, &["codes", "path", "nodes", "preserved"], "diagnose")?;
    let codes_value = expect
        .get("codes")
        .ok_or_else(|| "expect.codes is required for a diagnose case".to_string())?;
    let expected_codes = string_sequence(codes_value, "expect.codes")?;

    let options = parse_options(case, directory);
    let (document, diagnostics) = match crate::parser::parse_recovering(&input, &options) {
        Ok(output) => {
            if output.diagnostics.is_empty() {
                diagnose_parsed(case, output.document)
            } else {
                (Some(output.document), output.diagnostics)
            }
        }
        Err(diagnostics) => (None, diagnostics),
    };
    let codes = diagnostic_codes(&diagnostics);
    if codes != expected_codes {
        return Err(format!(
            "expected codes {}, got {}",
            render_codes(&expected_codes),
            render_codes(&codes)
        ));
    }
    if let Some(expected_path) = expect.get("path") {
        check_diagnostic_paths(&diagnostics, expected_path)?;
    }

    if let Some(nodes_value) = expect.get("nodes") {
        let expected_nodes = string_sequence(nodes_value, "expect.nodes")?;
        let Some(document) = &document else {
            return Err(format!(
                "expected nodes {}, but the document did not parse",
                render_codes(&expected_nodes)
            ));
        };
        for type_value in &expected_nodes {
            if find_node(&document.root, type_value).is_none() {
                return Err(format!("expected node {type_value:?}, got none"));
            }
        }
    }
    if let Some(preserved_value) = expect.get("preserved") {
        let preserved = preserved_value.as_str().ok_or_else(|| {
            format!(
                "expect.preserved: expected a string, got {}",
                describe_yaml(preserved_value)
            )
        })?;
        let Some(document) = &document else {
            return Err(format!(
                "expected preserved text {preserved:?}, but the document did not parse"
            ));
        };
        if !node_contains_text(&document.root, preserved) {
            return Err(format!("expected preserved text {preserved:?}, got none"));
        }
    }
    Ok(())
}

/// Whether a `diagnose` case exercises the canonical LML interchange contract:
/// it names profile manifests, expects capabilities, or reads a canonical LML
/// document.
fn is_interchange_diagnose(case: &Case, expect: &Mapping, input: &str) -> bool {
    !case.profiles.is_empty()
        || expect.contains_key("capabilities")
        || is_canonical_lml_source(input)
}

/// Diagnose a canonical LML interchange case: validate the profile manifests
/// the case loads, parse and validate the canonical LML document and resolve
/// its profile requirements against the loaded manifests (then the built-in
/// profiles). Report the diagnostics codes and the capability outcome of each
/// named profile.
fn check_interchange_diagnose(
    case: &Case,
    directory: &Path,
    expect: &Mapping,
    input: &str,
) -> Result<(), String> {
    check_expect_keys(expect, INTERCHANGE_DIAGNOSE_EXPECT_KEYS, "diagnose")?;
    let codes_value = expect
        .get("codes")
        .ok_or_else(|| "expect.codes is required for a diagnose case".to_string())?;
    let expected_codes = string_sequence(codes_value, "expect.codes")?;
    let (manifests, mut diagnostics) = load_profile_manifests(case, directory)?;
    match crate::canonical_lml::CanonicalLml::parse(input) {
        Ok(parsed) => {
            diagnostics.extend(
                crate::canonical_lml::validate_document(&parsed.document)
                    .into_iter()
                    .filter(|diagnostic| !diagnostic.code.starts_with("SG-Profile-")),
            );
            for raw in &parsed.document.requires {
                let requirement = crate::profile::parse_requirement(raw);
                if let Err(diagnostic) = crate::profile::resolve_with(&requirement, &manifests) {
                    diagnostics.push(diagnostic);
                }
            }
        }
        Err(errors) => diagnostics.extend(errors),
    }
    let codes = diagnostic_codes(&diagnostics);
    if codes != expected_codes {
        return Err(format!(
            "expected codes {}, got {} ({})",
            render_codes(&expected_codes),
            render_codes(&codes),
            diagnostics_summary(&diagnostics)
        ));
    }
    check_capabilities(expect, &manifests)
}

/// Check a `canonical` case: read the LML document (`input` or `input_file`),
/// canonicalize it through the engine's canonical LML reader and serializer,
/// and compare the result with `expect.file` or `expect.text`. A
/// `expect.fixed_point: true` also verifies that the canonical form and the
/// expected text are fixed points; `expect.codes` compares the parse and
/// manifest diagnostics, and `expect.capabilities` the capability outcome of
/// each named profile.
fn check_canonical(case: &Case, directory: &Path) -> Result<(), String> {
    let expect = expect_mapping(case)?;
    check_expect_keys(expect, CANONICAL_EXPECT_KEYS, "canonical")?;
    if !expect.contains_key("text") && !expect.contains_key("file") {
        return Err("a canonical case expects `text` or `file`".to_string());
    }
    let input = case_input(case, directory)?;
    let (manifests, mut diagnostics) = load_profile_manifests(case, directory)?;
    let parsed = match crate::canonical_lml::CanonicalLml::parse(&input) {
        Ok(parsed) => Some(parsed),
        Err(errors) => {
            diagnostics.extend(errors);
            None
        }
    };
    if let Some(codes_value) = expect.get("codes") {
        let expected_codes = string_sequence(codes_value, "expect.codes")?;
        let codes = diagnostic_codes(&diagnostics);
        if codes != expected_codes {
            return Err(format!(
                "expected codes {}, got {} ({})",
                render_codes(&expected_codes),
                render_codes(&codes),
                diagnostics_summary(&diagnostics)
            ));
        }
    }
    let parsed = parsed.ok_or_else(|| {
        format!(
            "the canonical LML document does not parse: {}",
            diagnostics_summary(&diagnostics)
        )
    })?;
    let expected_text = canonical_expected_text(expect, directory)?;
    if parsed.canonical != expected_text {
        return Err(format!(
            "canonical LML: {}",
            describe_text_mismatch(&expected_text, &parsed.canonical)
        ));
    }
    if let Some(fixed_point) = expect.get("fixed_point") {
        if !matches!(fixed_point, Yaml::Bool(true)) {
            return Err(format!(
                "expect.fixed_point: expected true, got {}",
                describe_yaml(fixed_point)
            ));
        }
        if !crate::canonical_lml::fixed_point_of(&parsed.canonical) {
            return Err(
                "the canonical LML form is not a fixed point: re-formatting it differs".to_string(),
            );
        }
        if !crate::canonical_lml::fixed_point_of(&expected_text) {
            return Err("the expected canonical LML text is not a fixed point".to_string());
        }
    }
    check_capabilities(expect, &manifests)
}

/// The expected canonical LML text of a `canonical` case: `expect.text`, or
/// the fixture `expect.file` names relative to the suite root.
fn canonical_expected_text(expect: &Mapping, directory: &Path) -> Result<String, String> {
    if let Some(expected) = expect.get("text") {
        return expected.as_str().map(str::to_string).ok_or_else(|| {
            format!(
                "expect.text: expected a string, got {}",
                describe_yaml(expected)
            )
        });
    }
    let relative = expect
        .get("file")
        .and_then(Yaml::as_str)
        .ok_or_else(|| "expect.file: expected a string".to_string())?;
    read_fixture(directory, relative)
}

/// Describe the first difference between two texts (line by line), or their
/// sizes when one is a prefix of the other.
fn describe_text_mismatch(expected: &str, actual: &str) -> String {
    for (index, (expected_line, actual_line)) in expected.lines().zip(actual.lines()).enumerate() {
        if expected_line != actual_line {
            return format!(
                "line {}: expected {:?}, got {:?}",
                index + 1,
                expected_line,
                actual_line
            );
        }
    }
    format!(
        "expected {} bytes on {} lines, got {} bytes on {} lines",
        expected.len(),
        expected.lines().count(),
        actual.len(),
        actual.lines().count()
    )
}

/// Load the profile manifests a case names, validating each manifest. A
/// malformed manifest is reported as a diagnostic (`SG-Profile-001`) and is
/// not part of the loaded manifests.
fn load_profile_manifests(
    case: &Case,
    directory: &Path,
) -> Result<(Vec<crate::profile::ProfileManifest>, Vec<Diagnostic>), String> {
    let mut manifests = Vec::new();
    let mut diagnostics = Vec::new();
    for relative in &case.profiles {
        let text = read_fixture(directory, relative)?;
        match crate::profile::ProfileManifest::from_lml(&text) {
            Ok(manifest) => manifests.push(manifest),
            Err(errors) => diagnostics.extend(errors),
        }
    }
    Ok((manifests, diagnostics))
}

/// Compare the `expect.capabilities` mapping with the capability outcome of
/// each named profile: `native` when the engine evaluates the profile's
/// semantics itself, `delegated` when the manifest names an external
/// evaluator, `refused` when the profile is unknown to the processor.
fn check_capabilities(
    expect: &Mapping,
    manifests: &[crate::profile::ProfileManifest],
) -> Result<(), String> {
    let Some(expected) = expect.get("capabilities") else {
        return Ok(());
    };
    let mapping = expected.as_mapping().ok_or_else(|| {
        format!(
            "expect.capabilities: expected a mapping, got {}",
            describe_yaml(expected)
        )
    })?;
    for (key, value) in mapping {
        let Some(profile) = key.as_str() else {
            return Err(format!(
                "expect.capabilities: key {} is not a string",
                describe_yaml(key)
            ));
        };
        let expected_outcome = value.as_str().ok_or_else(|| {
            format!(
                "expect.capabilities.{profile}: expected a string, got {}",
                describe_yaml(value)
            )
        })?;
        let actual = capability_outcome(profile, manifests);
        if actual != expected_outcome {
            return Err(format!(
                "capability `{profile}`: expected {expected_outcome:?}, got {actual:?}"
            ));
        }
    }
    Ok(())
}

fn capability_outcome(
    profile: &str,
    manifests: &[crate::profile::ProfileManifest],
) -> &'static str {
    let manifest = manifests
        .iter()
        .find(|manifest| manifest.namespace == profile || manifest.name == profile)
        .or_else(|| crate::profile::registry().manifest(profile));
    match manifest {
        None => "refused",
        Some(manifest) if manifest.evaluator == crate::profile::SELM_EVALUATOR => "native",
        Some(_) => "delegated",
    }
}

/// The diagnostics a parsed document reports: the static check, the
/// evaluation (rules, assertions and expressions), the security declarations
/// and the review annotations, stopping at the first stage that reports.
/// An `expr` case evaluates its expression instead.
fn diagnose_parsed(case: &Case, document: Document) -> (Option<Document>, Vec<Diagnostic>) {
    if let Some(expression) = &case.expr {
        let diagnostics =
            match crate::eval::evaluate_expression_with_inputs(&document, expression, &case.inputs)
            {
                Ok(_) => Vec::new(),
                Err(diagnostics) => diagnostics,
            };
        return (Some(document), diagnostics);
    }
    let checked = crate::check::check(&document);
    if !checked.is_empty() {
        return (Some(document), checked);
    }
    match crate::eval::evaluate_with_inputs(&document, &case.inputs) {
        Err(diagnostics) => (Some(document), diagnostics),
        Ok(_) => {
            let mut diagnostics =
                crate::security::validate(&document, &crate::security::SecurityOptions::default());
            diagnostics.extend(crate::change::validate_review_annotations(&document));
            (Some(document), diagnostics)
        }
    }
}

/// Compare the `path` of the diagnostics with the expectation: a string is
/// the path of the first diagnostic, a sequence the paths in diagnostic
/// order.
fn check_diagnostic_paths(diagnostics: &[Diagnostic], expected: &Yaml) -> Result<(), String> {
    match expected {
        Yaml::String(path) => {
            let actual = diagnostics
                .first()
                .map(|diagnostic| diagnostic.path.as_str());
            if actual != Some(path.as_str()) {
                return Err(format!(
                    "expected diagnostic path {path:?}, got {}",
                    match actual {
                        Some(actual) => format!("{actual:?}"),
                        None => "no diagnostic".to_string(),
                    }
                ));
            }
            Ok(())
        }
        Yaml::Sequence(paths) => {
            if paths.len() != diagnostics.len() {
                return Err(format!(
                    "expected {} diagnostic paths, got {} diagnostics",
                    paths.len(),
                    diagnostics.len()
                ));
            }
            for (index, (diagnostic, expected_path)) in diagnostics.iter().zip(paths).enumerate() {
                let expected_path = expected_path.as_str().ok_or_else(|| {
                    format!(
                        "expect.path[{index}]: expected a string, got {}",
                        describe_yaml(expected_path)
                    )
                })?;
                if diagnostic.path != expected_path {
                    return Err(format!(
                        "diagnostics[{index}].path: expected {expected_path:?}, got {:?}",
                        diagnostic.path
                    ));
                }
            }
            Ok(())
        }
        other => Err(format!(
            "expect.path: expected a string or a sequence of strings, got {}",
            describe_yaml(other)
        )),
    }
}

fn check_evaluate(case: &Case, directory: &Path) -> Result<(), String> {
    let expect = expect_mapping(case)?;
    if let Some(expression) = &case.expr {
        check_expect_keys(expect, &["value"], "evaluate")?;
        let document = parse_document(case, directory)?;
        let value =
            crate::eval::evaluate_expression_with_inputs(&document, expression, &case.inputs)
                .map_err(|diagnostics| {
                    format!("evaluation failed: {}", diagnostics_summary(&diagnostics))
                })?;
        let expected = expect.get("value").ok_or_else(|| {
            "expect.value is required for an evaluate case with `expr`".to_string()
        })?;
        compare_value(&value, expected).map_err(|message| format!("value: {message}"))
    } else if let Some(expected_values) = expect.get("values") {
        check_expect_keys(expect, &["values"], "evaluate")?;
        let document = parse_document(case, directory)?;
        let values = crate::eval::interpolation_values_with_inputs(&document, &case.inputs)
            .map_err(|diagnostics| {
                format!("evaluation failed: {}", diagnostics_summary(&diagnostics))
            })?;
        compare_interpolation_values(&values, expected_values)
    } else {
        check_expect_keys(expect, READ_EXPECT_KEYS, "evaluate")?;
        let document = parse_document(case, directory)?;
        let evaluated =
            crate::eval::evaluate_with_inputs(&document, &case.inputs).map_err(|diagnostics| {
                format!("evaluation failed: {}", diagnostics_summary(&diagnostics))
            })?;
        check_read_expectation(&evaluated, expect, "evaluate")
    }
}

fn compare_interpolation_values(actual: &[Value], expected: &Yaml) -> Result<(), String> {
    let sequence = expected.as_sequence().ok_or_else(|| {
        format!(
            "expect.values: expected a sequence, got {}",
            describe_yaml(expected)
        )
    })?;
    if actual.len() != sequence.len() {
        return Err(format!(
            "values: expected {} values, got {}",
            sequence.len(),
            actual.len()
        ));
    }
    for (index, (value, expected_value)) in actual.iter().zip(sequence).enumerate() {
        match expected_value {
            Yaml::String(text) => {
                let rendered = crate::eval::render_value(value);
                if &rendered != text {
                    return Err(format!(
                        "values[{index}]: expected {text:?}, got {rendered:?}"
                    ));
                }
            }
            other => compare_value(value, other)
                .map_err(|message| format!("values[{index}]: {message}"))?,
        }
    }
    Ok(())
}

fn check_project(case: &Case, directory: &Path) -> Result<(), String> {
    let expect = expect_mapping(case)?;
    check_expect_keys(expect, &["text", "value"], "project")?;
    if !expect.contains_key("text") && !expect.contains_key("value") {
        return Err(
            "a project case expects the projected output: `text` or `value` is required"
                .to_string(),
        );
    }
    let target = case
        .target
        .as_deref()
        .ok_or_else(|| "a project case needs a `target`".to_string())?;
    let document = parse_document(case, directory)?;
    let bytes = if target == "diff" {
        let base = case
            .base
            .as_deref()
            .ok_or_else(|| "a project case with target `diff` needs a `base`".to_string())?;
        let options = parse_options(case, directory);
        let base_document =
            crate::parser::parse_with_options(base, &options).map_err(|diagnostics| {
                format!(
                    "the base document does not parse: {}",
                    diagnostics_summary(&diagnostics)
                )
            })?;
        crate::change::canonical_diff_between(&base_document, &document)
            .map_err(|diagnostics| {
                format!("the diff failed: {}", diagnostics_summary(&diagnostics))
            })?
            .into_bytes()
    } else {
        if case.base.is_some() {
            return Err(format!(
                "a project case's `base` is supported for target `diff`, not `{target}`"
            ));
        }
        crate::projections::project(&document, target).map_err(|diagnostics| {
            format!(
                "projection to {target:?} failed: {}",
                diagnostics_summary(&diagnostics)
            )
        })?
    };
    for key in ["text", "value"] {
        if let Some(expected) = expect.get(key) {
            let expected_text = expected.as_str().ok_or_else(|| {
                format!(
                    "expect.{key}: expected a string, got {}",
                    describe_yaml(expected)
                )
            })?;
            if bytes.as_slice() != expected_text.as_bytes() {
                return Err(format!(
                    "expected {}, got {}",
                    describe_yaml(expected),
                    describe_bytes(&bytes)
                ));
            }
        }
    }
    Ok(())
}

fn render_codes(codes: &[String]) -> String {
    format!("[{}]", codes.join(", "))
}

fn compare_field(field: &str, actual: Option<&Value>, expected: &Yaml) -> Result<(), String> {
    match actual {
        Some(value) => {
            compare_value(value, expected).map_err(|message| format!("{field}: {message}"))
        }
        None => Err(format!(
            "{field}: expected {}, got nothing",
            describe_yaml(expected)
        )),
    }
}

fn compare_optional_string(
    field: &str,
    actual: Option<&str>,
    expected: &Yaml,
) -> Result<(), String> {
    match (actual, expected) {
        (Some(actual), Yaml::String(expected)) if actual == expected => Ok(()),
        (None, Yaml::Null) => Ok(()),
        (Some(actual), _) => Err(format!(
            "{field}: expected {}, got {actual:?}",
            describe_yaml(expected)
        )),
        (None, _) => Err(format!(
            "{field}: expected {}, got nothing",
            describe_yaml(expected)
        )),
    }
}

/// Compare a core value against the YAML value an expectation names.
///
/// Text compares with a string, a number with a YAML number (integers and
/// floats numerically), a boolean with a boolean, nil with null, a list with a
/// sequence, a map or a localized value with a mapping, recursively.
fn compare_value(actual: &Value, expected: &Yaml) -> Result<(), String> {
    match (actual, expected) {
        (Value::Text(text), Yaml::String(expected_text)) if text == expected_text => Ok(()),
        (Value::Number(number), Yaml::Number(expected_number)) => match expected_number.as_f64() {
            Some(expected_number) if *number == expected_number => Ok(()),
            _ => Err(mismatch(expected, actual)),
        },
        (Value::Quantity(quantity), Yaml::String(expected_text))
            if quantity.render() == *expected_text =>
        {
            Ok(())
        }
        (Value::Temporal(temporal), Yaml::String(expected_text))
            if temporal.render() == *expected_text =>
        {
            Ok(())
        }
        (Value::Interval(interval), Yaml::String(expected_text))
            if interval.render() == *expected_text =>
        {
            Ok(())
        }
        (Value::Version(version), Yaml::String(expected_text))
            if version.render() == *expected_text =>
        {
            Ok(())
        }
        (Value::Formula(formula), Yaml::String(expected_text))
            if formula.render() == *expected_text =>
        {
            Ok(())
        }
        (Value::Boolean(boolean), Yaml::Bool(expected_boolean)) if boolean == expected_boolean => {
            Ok(())
        }
        (Value::Nil, Yaml::Null) => Ok(()),
        (Value::List(items), Yaml::Sequence(sequence)) => {
            if items.len() != sequence.len() {
                return Err(mismatch(expected, actual));
            }
            for (index, (item, expected_item)) in items.iter().zip(sequence).enumerate() {
                compare_value(item, expected_item)
                    .map_err(|message| format!("[{index}]: {message}"))?;
            }
            Ok(())
        }
        (Value::Map(map), Yaml::Mapping(mapping)) => {
            if map.len() != mapping.len() {
                return Err(mismatch(expected, actual));
            }
            for (key, expected_value) in mapping {
                let Some(key) = key.as_str() else {
                    return Err(format!(
                        "expected a string mapping key, got {}",
                        describe_yaml(key)
                    ));
                };
                let Some(actual_value) = map.get(key) else {
                    return Err(mismatch(expected, actual));
                };
                compare_value(actual_value, expected_value)
                    .map_err(|message| format!("{key}: {message}"))?;
            }
            Ok(())
        }
        (Value::Localized(map), Yaml::Mapping(mapping)) => {
            if map.len() != mapping.len() {
                return Err(mismatch(expected, actual));
            }
            for (key, expected_value) in mapping {
                let Some(key) = key.as_str() else {
                    return Err(format!(
                        "expected a string mapping key, got {}",
                        describe_yaml(key)
                    ));
                };
                match (map.get(key), expected_value) {
                    (Some(actual_text), Yaml::String(expected_text))
                        if actual_text == expected_text => {}
                    _ => return Err(mismatch(expected, actual)),
                }
            }
            Ok(())
        }
        _ => Err(mismatch(expected, actual)),
    }
}

fn mismatch(expected: &Yaml, actual: &Value) -> String {
    format!(
        "expected {}, got {}",
        describe_yaml(expected),
        describe_value(actual)
    )
}

fn describe_yaml(value: &Yaml) -> String {
    match value {
        Yaml::Null => "null".to_string(),
        Yaml::Bool(boolean) => boolean.to_string(),
        Yaml::Number(number) => number.to_string(),
        Yaml::String(text) => format!("{text:?}"),
        Yaml::Sequence(items) => format!(
            "[{}]",
            items
                .iter()
                .map(describe_yaml)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Yaml::Mapping(mapping) => {
            let entries: Vec<String> = mapping
                .iter()
                .map(|(key, value)| format!("{}: {}", describe_yaml(key), describe_yaml(value)))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
        Yaml::Tagged(tagged) => format!("{tagged:?}"),
    }
}

fn describe_value(value: &Value) -> String {
    match value {
        Value::Text(text) => format!("{text:?}"),
        Value::Number(number) => describe_number(*number),
        Value::Quantity(quantity) => format!("{:?}", quantity.render()),
        Value::Boolean(boolean) => boolean.to_string(),
        Value::Nil => "nil".to_string(),
        Value::Localized(map) => {
            let entries: Vec<String> = map
                .iter()
                .map(|(locale, text)| format!("{locale}: {text:?}"))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
        Value::List(items) => format!(
            "[{}]",
            items
                .iter()
                .map(describe_value)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Map(map) => {
            let entries: Vec<String> = map
                .iter()
                .map(|(key, value)| format!("{key}: {}", describe_value(value)))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
        Value::Reference(id) => format!("#{id}"),
        Value::Expression(text) => format!("= {text}"),
        Value::Temporal(temporal) => format!("{:?}", temporal.render()),
        Value::Interval(interval) => format!("{:?}", interval.render()),
        Value::Version(version) => format!("{:?}", version.render()),
        Value::Formula(formula) => format!("{:?}", formula.render()),
        Value::Node(node) => format!("node {}", node.type_value),
    }
}

fn describe_number(number: f64) -> String {
    if number.is_finite() && number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_992.0 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

fn describe_bytes(bytes: &[u8]) -> String {
    format!("{:?}", String::from_utf8_lossy(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temporary suite directory, removed when the guard drops.
    struct TempSuite {
        path: PathBuf,
    }

    impl TempSuite {
        fn new(label: &str, cases: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default();
            let path = std::env::temp_dir().join(format!(
                "selagraph-conformance-{}-{label}-{unique}",
                std::process::id()
            ));
            let case_dir = path.join("cases").join("core-1");
            fs::create_dir_all(&case_dir).expect("the temporary suite directory is created");
            fs::write(case_dir.join("probe.yaml"), cases).expect("the case file is written");
            TempSuite { path }
        }
    }

    impl Drop for TempSuite {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn a_suite_counts_passed_and_failed_cases() {
        let suite = TempSuite::new(
            "counts",
            r#"cases:
  - id: core-1/heading/001
    clause: core-1#heading
    kind: read
    input: |
      ~~ Scope
      type: iso-standard.section.scope
    expect:
      node: iso-standard.section.scope
      title: Scope
      depth: 2
  - id: core-1/heading/002
    clause: core-1#heading
    kind: read
    input: |
      ~~ Scope
      type: iso-standard.section.scope
    expect:
      node: iso-standard.section.scope
      title: Not the title
  - id: r7/recovery/001
    clause: r7#recovery-boundaries
    kind: diagnose
    input: |
      {
      type: rice.sample

      The block never closes.
    expect:
      codes: [SG-Lex-002]
  - id: r7/recovery/002
    clause: r7#recovery-boundaries
    kind: diagnose
    input: |
      ~~ Scope
      type: iso-standard.section.scope
    expect:
      codes: [SG-Lex-008]
"#,
        );
        let report = run_suite(&suite.path).expect("the suite runs");
        assert_eq!(report.passed, 2);
        assert_eq!(report.failed, 2);
        assert_eq!(
            report
                .failures
                .iter()
                .map(|failure| failure.id.as_str())
                .collect::<Vec<_>>(),
            vec!["core-1/heading/002", "r7/recovery/002"]
        );
        assert!(report.failures[0].message.contains("expected"));
        assert!(report.failures[0].message.contains("got"));
        assert_eq!(report.failures[0].clause, "core-1#heading");
    }

    #[test]
    fn a_dotted_slot_path_walks_nested_nodes() {
        let suite = TempSuite::new(
            "dotted",
            r#"cases:
  - id: core-1/declaration/004
    clause: core-1#nesting-style
    kind: read
    input: |
      nesting: indentation

      {
      type: rice.sample
      verification:
        method: inspection
      }
    expect:
      node: rice.sample
      slots:
        verification.method: inspection
"#,
        );
        let report = run_suite(&suite.path).expect("the suite runs");
        assert_eq!(report.failed, 0, "{:?}", report.failures);
        assert_eq!(report.passed, 1);
    }

    #[test]
    fn an_inlines_expectation_compares_inline_constructs() {
        let suite = TempSuite::new(
            "inlines",
            r#"cases:
  - id: core-1/inline/001
    clause: core-1#inline-constructs
    kind: read
    input: |
      The mass fraction of moisture{ type: footnote | determined as in ISO 712 }
      shall not exceed 15 %.
    expect:
      inlines:
        - type: footnote
          content: determined as in ISO 712
"#,
        );
        let report = run_suite(&suite.path).expect("the suite runs");
        assert_eq!(report.failed, 0, "{:?}", report.failures);
        assert_eq!(report.passed, 1);
    }

    #[test]
    fn an_inlines_expectation_that_differs_fails() {
        let suite = TempSuite::new(
            "inlines-mismatch",
            r#"cases:
  - id: core-1/inline/001
    clause: core-1#inline-constructs
    kind: read
    input: |
      The mass fraction of moisture{ type: footnote | determined as in ISO 712 }
      shall not exceed 15 %.
    expect:
      inlines:
        - type: footnote
          content: determined as in ISO 7301
"#,
        );
        let report = run_suite(&suite.path).expect("the suite runs");
        assert_eq!(report.passed, 0);
        assert_eq!(report.failed, 1);
        assert!(report.failures[0].message.contains("inlines[0].content"));
    }

    #[test]
    fn evaluate_cases_compare_expression_values() {
        let suite = TempSuite::new(
            "evaluate",
            r#"cases:
  - id: core-1/expression/001
    clause: core-1#predicates
    kind: evaluate
    input: |
      ~~ Normative references
      type: iso-standard.section.normref
      obligation: normative

      ~~ Terms
      type: iso-standard.section.terms
      obligation: informative
    expr: sections[? obligation == "normative"] |> count
    expect:
      value: 1
"#,
        );
        let report = run_suite(&suite.path).expect("the suite runs");
        assert_eq!(report.failed, 0, "{:?}", report.failures);
        assert_eq!(report.passed, 1);
    }

    #[test]
    fn values_compare_by_yaml_type() {
        assert!(compare_value(&Value::Number(2.0), &serde_yaml_ng::from_str("2").unwrap()).is_ok());
        assert!(compare_value(&Value::Text("Scope".into()), &Yaml::String("Scope".into())).is_ok());
        assert!(compare_value(&Value::Nil, &Yaml::Null).is_ok());
        assert!(compare_value(&Value::Number(2.0), &Yaml::String("2".into())).is_err());
        assert!(
            compare_value(&Value::Text("Scope ".into()), &Yaml::String("Scope".into())).is_err()
        );
    }

    fn collect_suite_files(root: &Path, directory: &Path, out: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(directory).expect("the suite directory reads") {
            let entry = entry.expect("the suite entry reads");
            let path = entry.path();
            if path.is_dir() {
                collect_suite_files(root, &path, out);
            } else if path.extension().is_some_and(|extension| {
                matches!(
                    extension.to_str(),
                    Some(
                        "yaml"
                            | "yml"
                            | "json"
                            | "xsd"
                            | "rng"
                            | "xml"
                            | "lml"
                            | "selm"
                            | "adoc"
                            | "rst"
                            | "md"
                            | "sel"
                            | "toml"
                            | "table"
                            | "cham"
                    )
                )
            }) {
                let relative = path
                    .strip_prefix(root)
                    .expect("the file is under the suite root");
                out.insert(
                    relative.to_string_lossy().replace('\\', "/"),
                    fs::read_to_string(&path).expect("the suite file reads"),
                );
            }
        }
    }

    fn suite_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../testsuite")
    }

    fn case(id: &str, clause: &str, kind: &str) -> Case {
        Case {
            id: id.to_string(),
            clause: clause.to_string(),
            kind: kind.to_string(),
            input: String::new(),
            input_file: None,
            modules: Vec::new(),
            schemas: Vec::new(),
            profiles: Vec::new(),
            inputs: BTreeMap::new(),
            base: None,
            expr: None,
            target: None,
            expect: Yaml::Null,
        }
    }

    fn write_fixture(suite: &TempSuite, relative: &str, text: &str) {
        let path = suite.path.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("the fixture directory is created");
        }
        fs::write(path, text).expect("the fixture is written");
    }

    #[test]
    fn a_project_case_without_expected_output_fails() {
        let suite = TempSuite::new(
            "project-empty",
            r#"cases:
  - id: ext-projections/project/001
    clause: ext-projections#wire-formats
    kind: project
    input: |
      ~~ Scope
      type: iso-standard.section.scope

      The scope.
    target: json
    expect: {}
"#,
        );
        let report = run_suite(&suite.path).expect("the suite runs");
        assert_eq!(report.passed, 0);
        assert_eq!(report.failed, 1);
        assert!(
            report.failures[0].message.contains("text"),
            "{}",
            report.failures[0].message
        );
        assert!(
            report.failures[0].message.contains("value"),
            "{}",
            report.failures[0].message
        );
    }

    #[test]
    fn a_diagnose_case_compares_the_expected_path() {
        let cases = |path: &str| {
            format!(
                r#"cases:
  - id: ext-rules/validation/001
    clause: ext-rules#the-constraints-checked
    kind: diagnose
    modules: [rice]
    input: |
      {{
      type: rice.sample
      id: sample-1
      }}
    expect:
      codes: [SG-Type-002]
      path: "{path}"
"#
            )
        };
        let matching = TempSuite::new("diagnose-path-ok", &cases("document.#sample-1"));
        let report = run_suite(&matching.path).expect("the suite runs");
        assert_eq!(report.failed, 0, "{:?}", report.failures);
        assert_eq!(report.passed, 1);

        let differing = TempSuite::new("diagnose-path-bad", &cases("document.other"));
        let report = run_suite(&differing.path).expect("the suite runs");
        assert_eq!(report.passed, 0);
        assert_eq!(report.failed, 1);
        assert!(
            report.failures[0].message.contains("diagnostic path"),
            "{}",
            report.failures[0].message
        );
    }

    #[test]
    fn a_diagnose_case_reports_evaluation_and_validation_diagnostics() {
        let suite = TempSuite::new(
            "diagnose-pipeline",
            r#"cases:
  - id: ext-rules/assertions/001
    clause: ext-rules#assertions
    kind: diagnose
    input: |
      ~~ Scope
      type: iso-standard.section.scope

      assert count(sections) == 99
    expect:
      codes: [SG-Eval-002]
  - id: ext-security/classification/001
    clause: ext-security#levels-and-scoping
    kind: diagnose
    input: |
      {
      type: clause
      id: clause-1
      classification: top-secret
      }
    expect:
      codes: [SG-Type-004]
      path: "document.#clause-1"
  - id: core-2/validation/001
    clause: core-2#validation-constraints
    kind: diagnose
    input: |
      ~~ Scope
      type: iso-standard.section.scope
    expect:
      codes: []
"#,
        );
        let report = run_suite(&suite.path).expect("the suite runs");
        assert_eq!(report.failed, 0, "{:?}", report.failures);
        assert_eq!(report.passed, 3);
    }

    #[test]
    fn evaluate_cases_bind_inputs() {
        let suite = TempSuite::new(
            "inputs",
            r#"cases:
  - id: core-2/bindings-let-and-fn/001
    clause: core-2#bindings-let-and-fn
    kind: evaluate
    input: |
      let a = 2
    inputs:
      b: 3
    expr: a + b
    expect:
      value: 5
  - id: core-2/bindings-let-and-fn/002
    clause: core-2#bindings-let-and-fn
    kind: evaluate
    input: |
      { type: note | { base } }
    inputs:
      base: "hello"
    expect:
      values: ["hello"]
  - id: core-2/bindings-let-and-fn/003
    clause: core-2#bindings-let-and-fn
    kind: evaluate
    input: |
      {
      type: note
      value: = base * 2
      }
    inputs:
      base: 21
    expect:
      node: note
      slots:
        value: 42
"#,
        );
        let report = run_suite(&suite.path).expect("the suite runs");
        assert_eq!(report.failed, 0, "{:?}", report.failures);
        assert_eq!(report.passed, 3);
    }

    #[test]
    fn a_project_case_with_base_projects_the_canonical_diff() {
        let suite = TempSuite::new(
            "diff-base",
            r#"cases:
  - id: ext-change/diff/001
    clause: ext-change#the-canonical-diff
    kind: project
    base: |
      ~~ Scope
      type: iso-standard.section.scope
      id: scope-1
      label: one

      Body.
    input: |
      ~~ Scope
      type: iso-standard.section.scope
      id: scope-1
      label: two

      Body.
    target: diff
    expect:
      text: '{"diff":[{"kind":"slot-changed","target":"document.#scope-1","slot":"label","from":"one","to":"two"}]}'
"#,
        );
        let report = run_suite(&suite.path).expect("the suite runs");
        assert_eq!(report.failed, 0, "{:?}", report.failures);
        assert_eq!(report.passed, 1);
    }

    #[test]
    fn a_suite_in_memory_equals_the_suite_on_disk() {
        let root = suite_root();
        let mut files = BTreeMap::new();
        collect_suite_files(&root, &root, &mut files);
        let from_disk = run_suite(&root).expect("the suite runs from disk");
        let from_memory = run_suite_from_files(&files).expect("the suite runs from memory");
        assert_eq!(from_memory, from_disk);
    }

    #[test]
    fn conformance_class_names_parse_and_round_trip() {
        for class in ConformanceClass::ALL {
            assert_eq!(ConformanceClass::parse(class.name()), Some(class));
        }
        let names: Vec<&str> = ConformanceClass::ALL
            .iter()
            .map(|class| class.name())
            .collect();
        assert_eq!(
            names,
            vec!["reader", "evaluator", "validator", "projector", "engine"]
        );
        assert_eq!(ConformanceClass::parse("Reader"), None);
        assert_eq!(ConformanceClass::parse("nope"), None);
        assert_eq!(ConformanceClass::parse(""), None);
    }

    #[test]
    fn conformance_class_membership_follows_document_and_kind() {
        let read_core_1 = case("core-1/heading/001", "core-1#heading", "read");
        let diagnose_core_1 = case("core-1/heading/003", "core-1#heading", "diagnose");
        let diagnose_r7 = case("r7/recovery/001", "r7#recovery-boundaries", "diagnose");
        let evaluate_core_1 = case("core-1/expression/001", "core-1#predicates", "evaluate");
        let evaluate_core_2 = case("core-2/expression/001", "core-2#evaluation", "evaluate");
        let validate_core_2 = case(
            "core-2/validation/001",
            "core-2#validation-constraints",
            "diagnose",
        );
        let validate_ext_rules = case(
            "ext-rules/validation/001",
            "ext-rules#validation",
            "diagnose",
        );
        let project_ext_projections = case(
            "ext-projections/project/001",
            "ext-projections#targets",
            "project",
        );
        let project_ext_model = case(
            "ext-model/model-library/006",
            "ext-model#the-model-file",
            "project",
        );
        let read_ext_domains = case(
            "ext-domains/document/001",
            "ext-domains#the-document-model",
            "read",
        );
        let evaluate_ext_domains = case(
            "ext-domains/document/002",
            "ext-domains#numbering-and-title-variants",
            "evaluate",
        );

        // Reader: the read and diagnose cases of Core I and R7.
        assert_eq!(class_of(&read_core_1), ConformanceClass::Reader);
        assert_eq!(class_of(&diagnose_core_1), ConformanceClass::Reader);
        assert_eq!(class_of(&diagnose_r7), ConformanceClass::Reader);
        assert!(case_in_class(&read_core_1, ConformanceClass::Reader));
        assert!(!case_in_class(&evaluate_core_1, ConformanceClass::Reader));
        assert!(!case_in_class(&project_ext_model, ConformanceClass::Reader));

        // Evaluator: adds the evaluate cases of Core I and Core II.
        assert_eq!(class_of(&evaluate_core_1), ConformanceClass::Evaluator);
        assert_eq!(class_of(&evaluate_core_2), ConformanceClass::Evaluator);
        assert!(case_in_class(&evaluate_core_1, ConformanceClass::Evaluator));
        assert!(case_in_class(&evaluate_core_2, ConformanceClass::Evaluator));
        assert!(case_in_class(&read_core_1, ConformanceClass::Evaluator));

        // Validator: adds the validation (diagnose) cases of Core II and
        // Extension 5.
        assert_eq!(class_of(&validate_core_2), ConformanceClass::Validator);
        assert_eq!(class_of(&validate_ext_rules), ConformanceClass::Validator);
        assert!(!case_in_class(
            &validate_core_2,
            ConformanceClass::Evaluator
        ));
        assert!(case_in_class(&validate_core_2, ConformanceClass::Validator));
        assert!(case_in_class(
            &validate_ext_rules,
            ConformanceClass::Validator
        ));
        assert!(case_in_class(&diagnose_core_1, ConformanceClass::Validator));

        // Projector: adds the project cases (Extension 3's included).
        assert_eq!(
            class_of(&project_ext_projections),
            ConformanceClass::Projector
        );
        assert_eq!(class_of(&project_ext_model), ConformanceClass::Projector);
        assert!(!case_in_class(
            &project_ext_model,
            ConformanceClass::Validator
        ));
        assert!(case_in_class(
            &project_ext_model,
            ConformanceClass::Projector
        ));
        assert!(case_in_class(
            &project_ext_projections,
            ConformanceClass::Projector
        ));

        // A case of an extension document outside the individual class scopes
        // belongs only to the engine.
        assert_eq!(class_of(&read_ext_domains), ConformanceClass::Engine);
        assert_eq!(class_of(&evaluate_ext_domains), ConformanceClass::Engine);
        assert!(!case_in_class(
            &read_ext_domains,
            ConformanceClass::Projector
        ));
        assert!(case_in_class(&read_ext_domains, ConformanceClass::Engine));
        assert!(case_in_class(
            &evaluate_ext_domains,
            ConformanceClass::Engine
        ));
    }

    #[test]
    fn the_conformance_classes_are_cumulative() {
        let cases = load_suite(&suite_root()).expect("the bundled suite loads");
        assert_eq!(cases.len(), 527);
        for case in &cases {
            let narrowest = class_of(case);
            for class in ConformanceClass::ALL {
                assert_eq!(
                    case_in_class(case, class),
                    class >= narrowest,
                    "{} ({}) in {}",
                    case.id,
                    case.kind,
                    class.name()
                );
            }
            assert!(case_in_class(case, ConformanceClass::Engine));
        }
        for (index, narrow) in ConformanceClass::ALL.iter().enumerate() {
            for broad in &ConformanceClass::ALL[index..] {
                for case in &cases {
                    if case_in_class(case, *narrow) {
                        assert!(
                            case_in_class(case, *broad),
                            "{} in {} must be in {}",
                            case.id,
                            narrow.name(),
                            broad.name()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_reader_class_excludes_evaluate_and_project_cases() {
        let cases = load_suite(&suite_root()).expect("the bundled suite loads");
        let reader: Vec<&Case> = cases
            .iter()
            .filter(|case| case_in_class(case, ConformanceClass::Reader))
            .collect();
        assert_eq!(reader.len(), 25);
        for case in &reader {
            assert!(
                matches!(case.kind.as_str(), "read" | "diagnose"),
                "{} has kind {}",
                case.id,
                case.kind
            );
            let document = case_document(case);
            assert!(
                matches!(document, "core-1" | "r7"),
                "{} tests {document}",
                case.id
            );
        }
        assert!(cases
            .iter()
            .any(|case| case.kind == "evaluate" && !case_in_class(case, ConformanceClass::Reader)));
        assert!(cases
            .iter()
            .any(|case| case.kind == "project" && !case_in_class(case, ConformanceClass::Reader)));
    }

    #[test]
    fn the_conformance_classes_run_the_bundled_suite() {
        let root = suite_root();
        let cases = load_suite(&root).expect("the bundled suite loads");
        let expected = [
            (ConformanceClass::Reader, 25),
            (ConformanceClass::Evaluator, 49),
            (ConformanceClass::Validator, 114),
            (ConformanceClass::Projector, 151),
            (ConformanceClass::Engine, 527),
        ];
        let mut previous = 0;
        for (class, count) in expected {
            assert!(count >= previous, "{} adds no cases", class.name());
            previous = count;
            let selected = cases
                .iter()
                .filter(|case| case_in_class(case, class))
                .count();
            assert_eq!(selected, count, "{} selects {selected} cases", class.name());
            let report = run_suite_for_class(&root, class).expect("the suite runs");
            assert_eq!(
                report.passed,
                count,
                "{}: {:?}",
                class.name(),
                report.failures
            );
            assert_eq!(report.failed, 0, "{}: {:?}", class.name(), report.failures);
            assert!(report.failures.is_empty());
        }
        let engine = run_suite_for_class(&root, ConformanceClass::Engine).expect("the suite runs");
        assert_eq!(
            engine,
            run_suite(&root).expect("the suite runs"),
            "the engine class is every case of the suite"
        );
        assert_eq!(engine.passed, 527);
        assert_eq!(engine.failed, 0);
    }

    #[test]
    fn a_suite_in_memory_equals_the_suite_on_disk_for_every_class() {
        let text = r#"cases:
  - id: core-1/heading/001
    clause: core-1#heading
    kind: read
    input: |
      ~~ Scope
      type: iso-standard.section.scope
    expect:
      node: iso-standard.section.scope
      title: Scope
  - id: core-1/expression/001
    clause: core-1#predicates
    kind: evaluate
    input: |
      ~~ Normative references
      type: iso-standard.section.normref
      obligation: normative

      ~~ Terms
      type: iso-standard.section.terms
      obligation: informative
    expr: sections[? obligation == "normative"] |> count
    expect:
      value: 1
  - id: core-2/validation/001
    clause: core-2#validation-constraints
    kind: diagnose
    modules: [rice]
    input: |
      {
      type: rice.sample
      id: sample-1
      }
    expect:
      codes: [SG-Type-002]
  - id: ext-domains/document/001
    clause: ext-domains#the-document-model
    kind: read
    input: |
      ~~ Scope
      type: iso-standard.section.scope
    expect:
      node: iso-standard.section.scope
      title: Scope
"#;
        let suite = TempSuite::new("memory-classes", text);
        let files = BTreeMap::from([("cases/core-1/probe.yaml".to_string(), text.to_string())]);
        for class in ConformanceClass::ALL {
            let from_disk =
                run_suite_for_class(&suite.path, class).expect("the suite runs from disk");
            let from_memory =
                run_suite_from_files_for_class(&files, class).expect("the suite runs from memory");
            assert_eq!(from_memory, from_disk, "{}", class.name());
            let count = match class {
                ConformanceClass::Reader => 1,
                ConformanceClass::Evaluator => 2,
                ConformanceClass::Validator => 3,
                ConformanceClass::Projector => 3,
                ConformanceClass::Engine => 4,
            };
            assert_eq!(from_disk.passed, count, "{}", class.name());
            assert_eq!(from_disk.failed, 0, "{}", class.name());
        }
    }

    #[test]
    fn canonical_cases_compare_the_expected_file_and_fixed_point() {
        let suite = TempSuite::new(
            "canonical",
            r#"cases:
  - id: core-1/interchange/001
    clause: core-1#interchange
    kind: canonical
    input_file: fixtures/interchange/canonical/form.input.lml
    expect:
      file: fixtures/interchange/canonical/form.canonical.lml
      fixed_point: true
      codes: []
  - id: core-1/interchange/002
    clause: core-1#interchange
    kind: canonical
    input_file: fixtures/interchange/canonical/form.input.lml
    expect:
      file: fixtures/interchange/canonical/other.canonical.lml
      fixed_point: true
      codes: []
"#,
        );
        let form =
            "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String\n  }\n}\n";
        let other = form.replace("Sample", "Other");
        write_fixture(
            &suite,
            "fixtures/interchange/canonical/form.input.lml",
            form,
        );
        write_fixture(
            &suite,
            "fixtures/interchange/canonical/form.canonical.lml",
            form,
        );
        write_fixture(
            &suite,
            "fixtures/interchange/canonical/other.canonical.lml",
            &other,
        );
        let report = run_suite(&suite.path).expect("the suite runs");
        assert_eq!(report.passed, 1, "{:?}", report.failures);
        assert_eq!(report.failed, 1, "{:?}", report.failures);
        assert_eq!(report.failures[0].id, "core-1/interchange/002");
        assert!(
            report.failures[0].message.contains("canonical LML"),
            "{}",
            report.failures[0].message
        );
    }

    #[test]
    fn interchange_diagnose_cases_compare_codes_and_capabilities() {
        let suite = TempSuite::new(
            "interchange-diagnose",
            r#"cases:
  - id: core-1/interchange/001
    clause: core-1#interchange
    kind: diagnose
    profiles:
      - fixtures/interchange/profiles/malformed/selm-missing-version.manifest.lml
    input: |
      lml "1.0"

      require "selm/1.0"
    expect:
      codes: [SG-Profile-001]
  - id: core-1/interchange/002
    clause: core-1#interchange
    kind: diagnose
    profiles:
      - fixtures/interchange/profiles/mismatched/selm-2.0.manifest.lml
    input: |
      lml "1.0"

      require "selm/1.0"
    expect:
      codes: [SG-Profile-002]
  - id: core-1/interchange/003
    clause: core-1#interchange
    kind: diagnose
    input: |
      lml "1.0"

      require "acme/1.0"

      namespace acme {
        uri "https://example.org/ns/acme#"
        prefix acme
      }
    expect:
      codes: [SG-Profile-003]
      capabilities:
        acme: refused
  - id: core-1/interchange/004
    clause: core-1#interchange
    kind: diagnose
    profiles:
      - fixtures/interchange/profiles/selm/1.0/manifest.lml
    input: |
      lml "1.0"

      require "selm/1.0"

      namespace selm {
        uri "https://www.selagraph.org/ns/selm#"
        prefix selm
      }
    expect:
      codes: []
      capabilities:
        selm: native
"#,
        );
        let manifest = |version: &str, with_version: bool| {
            let version_line = if with_version {
                format!("  version = \"{version}\"\n")
            } else {
                String::new()
            };
            format!(
                "lml \"1.0\"\n\nrequire \"selm/{version}\"\n\nselm::Profile \"selm\" {{\n  name = \"selm\"\n{version_line}  namespace = \"selm\"\n  uri = \"https://www.selagraph.org/ns/selm#\"\n  evaluator = \"selagraph\"\n  constructs = [\"document\", \"region\"]\n}}\n"
            )
        };
        write_fixture(
            &suite,
            "fixtures/interchange/profiles/selm/1.0/manifest.lml",
            &manifest("1.0", true),
        );
        write_fixture(
            &suite,
            "fixtures/interchange/profiles/mismatched/selm-2.0.manifest.lml",
            &manifest("2.0", true),
        );
        write_fixture(
            &suite,
            "fixtures/interchange/profiles/malformed/selm-missing-version.manifest.lml",
            &manifest("1.0", false),
        );
        let report = run_suite(&suite.path).expect("the suite runs");
        assert_eq!(report.passed, 4, "{:?}", report.failures);
        assert_eq!(report.failed, 0, "{:?}", report.failures);
    }
}
