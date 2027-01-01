//! The C ABI of the Selagraph engine.
//!
//! Every runtime binds to the engine through this cdylib: Ruby, Python and the
//! other bindings load `libselagraph` and call the functions of
//! `include/selagraph.h`. The ABI is register-once with batch results: a caller
//! passes a document, receives a JSON result and frees it. No runtime
//! re-implements a rule of the language — Rust-first.
//!
//! The ABI originated in selagraph/selagraph#15. It exposes the engine
//! version, the parse, check, evaluate, project, format, diff, merge, review,
//! convert, render, protect, verify-chain, lock, materialize and conformance
//! entry points (the verbs of Selagraph G5, *The toolchain*).

use std::collections::BTreeMap;
use std::ffi::{c_char, c_uint, CStr, CString};
use std::path::{Path, PathBuf};

use serde_json::{json, Map as JsonMap, Value as Json};

use selagraph::change::MergePolicy;
use selagraph::core::Diagnostic;
use selagraph::projections::{HtmlOptions, ProjectOptions, Theme};

/// The base directory the C ABI resolves relative model imports against: the
/// working directory. On targets without a filesystem (the wasm build) the
/// files installed with [`selagraph_install_files`] are what the working
/// directory holds.
const WORKING_BASE: &str = "";

/// The major version of the C ABI compiled into this library: the value of
/// `SELAGRAPH_ABI_VERSION` in `include/selagraph.h`.
///
/// It is independent of the engine release version ([`selagraph_version`]):
/// add an export or a field in 1.x and the major stays 1; remove or rename an
/// export or field, or change its type or meaning, and it increments.
pub const ABI_VERSION: u32 = selagraph::ABI_VERSION;

/// The `SELAGRAPH_ABI_VERSION` macro of `include/selagraph.h`, read by
/// `build.rs`. The tests assert it equals [`ABI_VERSION`] and the value
/// [`selagraph_abi_version`] returns.
pub const HEADER_ABI_VERSION: u32 = include!(concat!(env!("OUT_DIR"), "/abi_version.rs"));

/// The major version of the C ABI the library implements.
///
/// A caller compares the returned value with `SELAGRAPH_ABI_VERSION` of the
/// header it was compiled against and refuses a library whose major differs.
/// The value is the ABI major (1 for the ABI of Edition 1.0), a different
/// value from the engine release version `selagraph_version()`.
#[no_mangle]
pub extern "C" fn selagraph_abi_version() -> c_uint {
    ABI_VERSION
}

/// The version of the engine, as the workspace declares it.
///
/// # Safety
///
/// The returned pointer is static and must not be freed.
#[no_mangle]
pub extern "C" fn selagraph_version() -> *const c_char {
    static VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "\0");
    VERSION.as_ptr() as *const c_char
}

/// Parse a Selagraph document.
///
/// Returns a JSON object the caller frees with [`selagraph_string_free`]:
/// `{"ok":true}` when the document reads, `{"ok":false,"diagnostics":[…]}`
/// when it does not, and null when `source` is null or not valid UTF-8.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_parse(source: *const c_char) -> *mut c_char {
    if source.is_null() {
        return std::ptr::null_mut();
    }
    let text = match CStr::from_ptr(source).to_str() {
        Ok(text) => text,
        Err(_) => return std::ptr::null_mut(),
    };
    let result = match parse_document(text) {
        Ok(_) => "{\"ok\":true}".to_string(),
        Err(diagnostics) => diagnostics_result(&diagnostics),
    };
    match CString::new(result) {
        Ok(text) => text.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Parse a Selagraph document and return its model graph as JSON.
///
/// Returns a JSON object the caller frees with [`selagraph_string_free`]:
/// `{"ok":true,"graph":{…}}` when the document reads,
/// `{"ok":false,"diagnostics":[…]}` when it does not, and null when `source`
/// is null or not valid UTF-8.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_parse_json(source: *const c_char) -> *mut c_char {
    if source.is_null() {
        return std::ptr::null_mut();
    }
    let text = match CStr::from_ptr(source).to_str() {
        Ok(text) => text,
        Err(_) => return std::ptr::null_mut(),
    };
    let result = match parse_document(text) {
        Ok(document) => format!(
            "{{\"ok\":true,\"graph\":{}}}",
            selagraph::projections::to_json(&document)
        ),
        Err(diagnostics) => diagnostics_result(&diagnostics),
    };
    match CString::new(result) {
        Ok(text) => text.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Check a Selagraph document: read it and evaluate its assertions.
///
/// Returns a JSON object the caller frees with [`selagraph_string_free`]:
/// `{"ok":true,"diagnostics":[]}` when the document is well-formed,
/// `{"ok":false,"diagnostics":[…]}` otherwise, and null when `source` is null
/// or not valid UTF-8.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_check(source: *const c_char) -> *mut c_char {
    if source.is_null() {
        return std::ptr::null_mut();
    }
    let text = match CStr::from_ptr(source).to_str() {
        Ok(text) => text,
        Err(_) => return std::ptr::null_mut(),
    };
    let result = match parse_document(text) {
        Err(diagnostics) => diagnostics_result(&diagnostics),
        Ok(document) => match selagraph::eval::evaluate(&document) {
            Err(diagnostics) => diagnostics_result(&diagnostics),
            Ok(_) => "{\"ok\":true,\"diagnostics\":[]}".to_string(),
        },
    };
    match CString::new(result) {
        Ok(text) => text.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Evaluate a Selagraph document and return its evaluated model graph as JSON.
///
/// `options_json` is optional: null (or an omitted pointer) evaluates with the
/// engine defaults. Otherwise it is a JSON object with the optional fields
/// `limits` (an object of numeric budgets `steps`, `iterations`, `depth` and
/// `output`, the baseline a `limits { … }` node of the document overrides, as
/// the engine's evaluator takes them) and `inputs` (an object of external
/// input name to JSON value: null, boolean, number, string, array and object
/// become the corresponding model values; objects are maps). A locale is not
/// an evaluation option: the document's own `locale` selects the message
/// locale, and diagnostics carry the engine's locale-neutral fields.
///
/// Returns `{"ok":true,"graph":{…}}` or `{"ok":false,"diagnostics":[…]}`;
/// `{"ok":false,"error":"…"}` when `options_json` is not a JSON object of
/// recognized options; and null when `source` (or a non-null `options_json`)
/// is null or not valid UTF-8.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string; `options_json`
/// must be null or a valid, null-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn selagraph_evaluate(
    source: *const c_char,
    options_json: *const c_char,
) -> *mut c_char {
    let Some(text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let options_text = if options_json.is_null() {
        None
    } else {
        match text_arg(options_json) {
            Some(options) => Some(options),
            None => return std::ptr::null_mut(),
        }
    };
    let parsed_options = match options_text.map(parse_evaluate_options).transpose() {
        Ok(options) => options,
        Err(message) => return result_string(error_result(&message)),
    };
    let result = match parse_document(text) {
        Err(diagnostics) => diagnostics_result(&diagnostics),
        Ok(document) => {
            let evaluated = match &parsed_options {
                Some(options) => selagraph::eval::evaluate_with_inputs_and_limits(
                    &document,
                    &options.inputs,
                    &options.limits,
                ),
                None => selagraph::eval::evaluate(&document),
            };
            match evaluated {
                Ok(evaluated) => format!(
                    "{{\"ok\":true,\"graph\":{}}}",
                    selagraph::projections::to_json(&evaluated)
                ),
                Err(diagnostics) => diagnostics_result(&diagnostics),
            }
        }
    };
    result_string(result)
}

/// Project a Selagraph document to a projection target.
///
/// Returns `{"ok":true,"output":"…"}` — the projected text when the bytes are
/// valid UTF-8 — `{"ok":true,"output":null,"output_hex":"…"}` with the
/// lowercase hex of the bytes for a binary target such as `epub` (the same
/// shape [`selagraph_render`] returns), or `{"ok":false,"diagnostics":[…]}`,
/// or null when `source` or `target` is null or not valid UTF-8.
///
/// # Safety
///
/// `source` and `target` must be valid, null-terminated UTF-8 strings or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_project(
    source: *const c_char,
    target: *const c_char,
) -> *mut c_char {
    if source.is_null() || target.is_null() {
        return std::ptr::null_mut();
    }
    let text = match CStr::from_ptr(source).to_str() {
        Ok(text) => text,
        Err(_) => return std::ptr::null_mut(),
    };
    let target = match CStr::from_ptr(target).to_str() {
        Ok(target) => target,
        Err(_) => return std::ptr::null_mut(),
    };
    let result = match parse_document(text) {
        Err(diagnostics) => diagnostics_result(&diagnostics),
        Ok(document) => match selagraph::eval::evaluate(&document) {
            Err(diagnostics) => diagnostics_result(&diagnostics),
            Ok(evaluated) => match selagraph::projections::project(&evaluated, target) {
                Ok(bytes) => {
                    let mut object = JsonMap::new();
                    object.insert("ok".to_string(), Json::Bool(true));
                    insert_output(&mut object, &bytes);
                    Json::Object(object).to_string()
                }
                Err(diagnostics) => diagnostics_result(&diagnostics),
            },
        },
    };
    match CString::new(result) {
        Ok(text) => text.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Format a Selagraph document in its canonical form (Core II, *Normalizations*).
///
/// Returns a JSON object the caller frees with [`selagraph_string_free`]:
/// `{"ok":true,"text":"…"}` — the canonical text — or
/// `{"ok":false,"diagnostics":[…]}` when the document does not parse, and
/// null when `source` is null or not valid UTF-8.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_fmt(source: *const c_char) -> *mut c_char {
    if source.is_null() {
        return std::ptr::null_mut();
    }
    let text = match CStr::from_ptr(source).to_str() {
        Ok(text) => text,
        Err(_) => return std::ptr::null_mut(),
    };
    let result = match selagraph::fmt::format_with_base(text, Some(Path::new(WORKING_BASE))) {
        Ok(formatted) => format!("{{\"ok\":true,\"text\":{}}}", json_string(&formatted)),
        Err(diagnostics) => diagnostics_result(&diagnostics),
    };
    match CString::new(result) {
        Ok(text) => text.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Run the conformance suite in `suite_dir` (Selagraph R8).
///
/// Returns a JSON object the caller frees with [`selagraph_string_free`]:
/// `{"ok":true,"passed":N,"failed":M,"failures":[{"id":"…","clause":"…","message":"…"}]}`
/// when the directory is a suite, or `{"ok":false,"error":"…"}` when it is
/// not, and null when `suite_dir` is null or not valid UTF-8.
///
/// # Safety
///
/// `suite_dir` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_test(suite_dir: *const c_char) -> *mut c_char {
    if suite_dir.is_null() {
        return std::ptr::null_mut();
    }
    let directory = match CStr::from_ptr(suite_dir).to_str() {
        Ok(directory) => directory,
        Err(_) => return std::ptr::null_mut(),
    };
    let result = suite_result(selagraph::conformance::run_suite(std::path::Path::new(
        directory,
    )));
    match CString::new(result) {
        Ok(text) => text.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Run a conformance suite given in memory (Selagraph R8).
///
/// `files_json` is a JSON object mapping each suite-relative path to the text
/// of the file (`{"cases/core-1/heading.yaml":"cases:\n…", …}`). The wasm
/// runtime, whose target has no filesystem, reads the suite with its host and
/// passes it in. Returns the same JSON result as [`selagraph_test`], and null
/// when `files_json` is null or not valid UTF-8.
///
/// # Safety
///
/// `files_json` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_test_files(files_json: *const c_char) -> *mut c_char {
    if files_json.is_null() {
        return std::ptr::null_mut();
    }
    let text = match CStr::from_ptr(files_json).to_str() {
        Ok(text) => text,
        Err(_) => return std::ptr::null_mut(),
    };
    let result = match serde_json::from_str::<std::collections::BTreeMap<String, String>>(text) {
        Ok(files) => suite_result(selagraph::conformance::run_suite_from_files(&files)),
        Err(error) => format!(
            "{{\"ok\":false,\"error\":{}}}",
            json_string(&format!(
                "the suite files are not a JSON object of path to text: {error}"
            ))
        ),
    };
    match CString::new(result) {
        Ok(text) => text.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Install a virtual file map for targets without a filesystem (the wasm
/// build): `files_json` is a JSON object mapping each path relative to the
/// working root to the text of the file (`{"models/m.selm":"lml \"1.0\"…"}`).
/// The files are what relative model imports, schemas and collection members
/// resolve to; an empty object clears the map.
///
/// Returns `{"ok":true,"files":N}` (the number of files installed) or
/// `{"ok":false,"error":"…"}` when `files_json` is not a JSON object of path
/// to text, and null when `files_json` is null or not valid UTF-8.
///
/// # Safety
///
/// `files_json` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_install_files(files_json: *const c_char) -> *mut c_char {
    let Some(text) = text_arg(files_json) else {
        return std::ptr::null_mut();
    };
    let result = match serde_json::from_str::<BTreeMap<String, String>>(text) {
        Ok(files) => {
            let count = files.len();
            let map: BTreeMap<PathBuf, String> = files
                .into_iter()
                .map(|(path, text)| (PathBuf::from(path), text))
                .collect();
            selagraph::vfs::install(map);
            format!("{{\"ok\":true,\"files\":{count}}}")
        }
        Err(error) => format!(
            "{{\"ok\":false,\"error\":{}}}",
            json_string(&format!(
                "the installed files are not a JSON object of path to text: {error}"
            ))
        ),
    };
    result_string(result)
}

/// Report the live diagnostics of a Selagraph document: parse it with
/// recovery, run the static check and evaluate it, collecting every
/// diagnostic in document order.
///
/// Returns `{"ok":true,"diagnostics":[]}` when the document is clean,
/// `{"ok":false,"diagnostics":[…]}` otherwise, and null when `source` is null
/// or not valid UTF-8. The static check and evaluation run only when parsing
/// reports no diagnostic, so a document being edited reports the parse
/// diagnostic without cascading.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_diagnostics(source: *const c_char) -> *mut c_char {
    let Some(text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let result = match selagraph::parser::parse_recovering(
        text,
        &selagraph::parser::ParseOptions {
            base: Some(Path::new(WORKING_BASE)),
            ..Default::default()
        },
    ) {
        Err(diagnostics) => diagnostics_result(&diagnostics),
        Ok(output) => {
            let mut diagnostics = output.diagnostics;
            if diagnostics.is_empty() {
                let static_diagnostics = selagraph::check::check(&output.document);
                if static_diagnostics.is_empty() {
                    if let Err(evaluation_diagnostics) = selagraph::eval::evaluate(&output.document)
                    {
                        diagnostics.extend(evaluation_diagnostics);
                    }
                } else {
                    diagnostics.extend(static_diagnostics);
                }
            }
            if diagnostics.is_empty() {
                "{\"ok\":true,\"diagnostics\":[]}".to_string()
            } else {
                diagnostics_result(&diagnostics)
            }
        }
    };
    result_string(result)
}

/// Generate the projection matrix of a Selagraph document (Selagraph R4, *The
/// projection matrix*) from the projection declarations of its loaded models.
///
/// Returns `{"ok":true,"matrix":[{"type","model","projection","target","served",…}]}`
/// (an empty array when the document's models declare no projection),
/// `{"ok":false,"diagnostics":[…]}`, and null when `source` is null or not
/// valid UTF-8.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_matrix(source: *const c_char) -> *mut c_char {
    let Some(text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let result = match parse_document(text) {
        Err(diagnostics) => diagnostics_result(&diagnostics),
        Ok(document) => {
            let rows: Vec<serde_json::Value> = selagraph::projections::matrix(&document)
                .into_iter()
                .map(|row| {
                    let mut entry = serde_json::json!({
                        "type": row.type_value,
                        "model": row.model,
                        "projection": row.projection,
                        "target": row.target,
                        "served": row.served,
                    });
                    if let Some(description) = row.description {
                        entry["description"] = serde_json::Value::String(description);
                    }
                    if let Some(diagnostic) = row.diagnostic {
                        entry["diagnostic"] = serde_json::Value::String(diagnostic.to_string());
                    }
                    if let Some(reason) = row.reason {
                        entry["reason"] = serde_json::Value::String(reason.to_string());
                    }
                    entry
                })
                .collect();
            format!(
                "{{\"ok\":true,\"matrix\":{}}}",
                serde_json::Value::Array(rows)
            )
        }
    };
    result_string(result)
}

/// Round-trip a Selagraph document through its canonical form (Core II,
/// *Round trip*).
///
/// Returns `{"ok":true,"lossless":true,"differences":[]}` when the canonical
/// form preserves the model graph, `{"ok":true,"lossless":false,
/// "differences":[…paths]}` naming every difference of a lossy round trip,
/// `{"ok":false,"diagnostics":[…]}` when the document does not parse, and
/// null when `source` is null or not valid UTF-8.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_round_trip(source: *const c_char) -> *mut c_char {
    let Some(text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let result = match selagraph::fmt::round_trip(text, Some(Path::new(WORKING_BASE))) {
        Ok(differences) => format!(
            "{{\"ok\":true,\"lossless\":{},\"differences\":{}}}",
            differences.is_empty(),
            json_string_list(&differences)
        ),
        Err(diagnostics) => diagnostics_result(&diagnostics),
    };
    result_string(result)
}

/// Describe a type value in a machine-readable form (Core II,
/// *Machine-readable model descriptions*).
///
/// `source` is the document whose resolved vocabulary answers the query; pass
/// null to query the vocabulary of the built-in modules. The result is
/// `{"ok":true,"description":{…}}` carrying the same shape the evaluator's
/// `model.describe(<type>)` computes: `type`, `slots`, `subtypes`,
/// `slot-details`, `mappings`, and `class`, `model`, `abstract` when the type
/// resolves to a class; `{"ok":false,"diagnostics":[…]}` when `source` does
/// not parse; and null when `type_value` is null or not valid UTF-8 or
/// `source` is not null and not valid UTF-8.
///
/// # Safety
///
/// `type_value` must be a valid, null-terminated UTF-8 string; `source` must
/// be null or a valid, null-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn selagraph_describe(
    type_value: *const c_char,
    source: *const c_char,
) -> *mut c_char {
    let Some(type_value) = text_arg(type_value) else {
        return std::ptr::null_mut();
    };
    let result = if source.is_null() {
        let description =
            selagraph::schema::describe(&selagraph::lml::Vocabulary::builtin(), type_value);
        format!("{{\"ok\":true,\"description\":{description}}}")
    } else {
        let Some(text) = text_arg(source) else {
            return std::ptr::null_mut();
        };
        match parse_document(text) {
            Err(diagnostics) => diagnostics_result(&diagnostics),
            Ok(document) => {
                let value = selagraph::eval::describe(&document, type_value);
                let description = selagraph::schema::value_to_json(&value);
                format!("{{\"ok\":true,\"description\":{description}}}")
            }
        }
    };
    result_string(result)
}

/// List the type values a document has available (`types.available`): the
/// type values its nodes carry, then those of its resolved vocabulary.
///
/// `source` is the document; pass null to list the type values of the
/// built-in modules. Returns `{"ok":true,"types":[…]}`, or
/// `{"ok":false,"diagnostics":[…]}` when `source` does not parse, and null
/// when `source` is not null and not valid UTF-8.
///
/// # Safety
///
/// `source` must be null or a valid, null-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn selagraph_types(source: *const c_char) -> *mut c_char {
    let result = if source.is_null() {
        let types = selagraph::lml::Vocabulary::builtin().type_values();
        format!("{{\"ok\":true,\"types\":{}}}", json_string_list(&types))
    } else {
        let Some(text) = text_arg(source) else {
            return std::ptr::null_mut();
        };
        match parse_document(text) {
            Err(diagnostics) => diagnostics_result(&diagnostics),
            Ok(document) => {
                let types = selagraph::eval::available_types(&document);
                format!("{{\"ok\":true,\"types\":{}}}", json_string_list(&types))
            }
        }
    };
    result_string(result)
}

/// Materialize the typed nodes of a Selagraph document into the classes of
/// its imported models and write each through the model's own wire mapping
/// (Extension 3, *Materialization*).
///
/// `format` names a wire format a model's mappings declare (`json`, `yaml`,
/// `xml`, `toml`). Returns `{"ok":true,"instances":[{"path","type","text"}]}`,
/// `{"ok":false,"diagnostics":[…]}`, and null when `source` or `format` is
/// null or not valid UTF-8.
///
/// # Safety
///
/// `source` and `format` must be valid, null-terminated UTF-8 strings or
/// null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_materialize(
    source: *const c_char,
    format: *const c_char,
) -> *mut c_char {
    let Some(text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let Some(format) = text_arg(format) else {
        return std::ptr::null_mut();
    };
    let result = match parse_document(text) {
        Err(diagnostics) => diagnostics_result(&diagnostics),
        Ok(document) => match selagraph::eval::evaluate(&document) {
            Err(diagnostics) => diagnostics_result(&diagnostics),
            Ok(evaluated) => match selagraph::materialize::materialize(&evaluated, format) {
                Err(diagnostics) => diagnostics_result(&diagnostics),
                Ok(instances) => {
                    let items: Vec<serde_json::Value> = instances
                        .into_iter()
                        .map(|item| {
                            serde_json::json!({
                                "path": item.path,
                                "type": item.type_value,
                                "text": item.text,
                            })
                        })
                        .collect();
                    format!(
                        "{{\"ok\":true,\"instances\":{}}}",
                        serde_json::Value::Array(items)
                    )
                }
            },
        },
    };
    result_string(result)
}

/// Compute the semantic diff of two Selagraph documents (Extension 10, *The
/// diff*).
///
/// Nodes are matched by identity and slots by name; every change is one
/// operation in the canonical order of Extension 10. Returns a JSON object the
/// caller frees with [`selagraph_string_free`]:
/// `{"ok":true,"equal":true,"diff":[]}` when the two graphs are equal,
/// `{"ok":true,"equal":false,"diff":[{"kind":"slot-changed","target":…,
/// "slot":…,"from":…,"to":…}, …]}` when they differ (the `diff` list of the
/// canonical diff form, deterministic), `{"ok":false,"diagnostics":[…]}` when
/// a document does not parse or the two graphs do not share a root type
/// (`SG-Diff-004`), and null when `base` or `source` is null or not valid
/// UTF-8.
///
/// # Safety
///
/// `base` and `source` must be valid, null-terminated UTF-8 strings or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_diff(base: *const c_char, source: *const c_char) -> *mut c_char {
    let Some(base_text) = text_arg(base) else {
        return std::ptr::null_mut();
    };
    let Some(source_text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let base_document = match parse_document(base_text) {
        Ok(document) => document,
        Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
    };
    let source_document = match parse_document(source_text) {
        Ok(document) => document,
        Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
    };
    let result = match selagraph::change::diff(&base_document, &source_document) {
        Ok(changes) => json!({
            "ok": true,
            "equal": changes.is_empty(),
            "diff": changes_json(&changes),
        })
        .to_string(),
        Err(diagnostics) => diagnostics_result(&diagnostics),
    };
    result_string(result)
}

/// Merge two Selagraph documents, `ours` and `theirs`, against a common
/// `base` (Extension 10, *Three-way merge*).
///
/// `policy` is optional: null (or an empty string) leaves every conflict
/// unresolved; `ours`, `theirs` or `both` resolves each conflict with that
/// side's value, the other side's value, or both values (a slot conflict
/// becomes the list of both values, a content conflict the concatenation, a
/// removal conflict keeps the changed node). An unknown policy returns
/// `{"ok":false,"error":"…"}`.
///
/// Returns a JSON object the caller frees with [`selagraph_string_free`]:
/// * a clean or policy-resolved merge: `{"ok":true,"conflicts":[{id, target,
///   slot, ours, theirs, resolution}, …],"text":"…","document":{…}}` — the
///   conflicts (including resolved ones, `resolution` a policy name or null),
///   the graph's text projection, and the merged graph as the canonical graph
///   JSON object;
/// * unresolved conflicts: `{"ok":false,"diagnostics":[…SG-Diff-002…],
///   "conflicts":[{…}]}` — one diagnostic per unresolved conflict naming both
///   sides, and the unresolved conflicts; no merged document is returned;
/// * a document that does not parse, a side whose root type differs from the
///   base (`SG-Diff-004`): `{"ok":false,"diagnostics":[…]}`;
/// * null when `base`, `ours`, `theirs`, or a non-null `policy` is null or not
///   valid UTF-8.
///
/// # Safety
///
/// `base`, `ours`, `theirs` and `policy` must be valid, null-terminated UTF-8
/// strings or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_merge(
    base: *const c_char,
    ours: *const c_char,
    theirs: *const c_char,
    policy: *const c_char,
) -> *mut c_char {
    let Some(base_text) = text_arg(base) else {
        return std::ptr::null_mut();
    };
    let Some(ours_text) = text_arg(ours) else {
        return std::ptr::null_mut();
    };
    let Some(theirs_text) = text_arg(theirs) else {
        return std::ptr::null_mut();
    };
    let policy = if policy.is_null() {
        None
    } else {
        let Some(name) = text_arg(policy) else {
            return std::ptr::null_mut();
        };
        match name.trim() {
            "" => None,
            "ours" => Some(MergePolicy::Ours),
            "theirs" => Some(MergePolicy::Theirs),
            "both" => Some(MergePolicy::Both),
            other => {
                return result_string(error_result(&format!(
                    "unknown merge policy `{other}` (expected ours, theirs or both)"
                )))
            }
        }
    };
    let base_document = match parse_document(base_text) {
        Ok(document) => document,
        Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
    };
    let ours_document = match parse_document(ours_text) {
        Ok(document) => document,
        Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
    };
    let theirs_document = match parse_document(theirs_text) {
        Ok(document) => document,
        Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
    };
    // A side whose root type differs cannot be compared against the base and
    // the merge would drop it silently; compare first, as the CLI does.
    for side in [&ours_document, &theirs_document] {
        if let Err(diagnostics) = selagraph::change::diff(&base_document, side) {
            return result_string(diagnostics_result(&diagnostics));
        }
    }
    let result = selagraph::change::merge(&base_document, &ours_document, &theirs_document, policy);
    let conflicts: Json = Json::Array(result.conflicts.iter().map(conflict_json).collect());
    let unresolved: Vec<&selagraph::change::Conflict> = result
        .conflicts
        .iter()
        .filter(|conflict| conflict.resolution.is_none())
        .collect();
    if !unresolved.is_empty() {
        let diagnostics: Vec<Diagnostic> = unresolved
            .iter()
            .map(|conflict| Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Diff-002".to_string(),
                path: conflict.target.clone(),
                slot: conflict.slot.clone(),
                value: Some(conflict.id.clone()),
                message: format!(
                    "the merge conflict `{}` at `{}` is unresolved: ours {}, theirs {}",
                    conflict.id,
                    conflict.target,
                    selagraph::change::value_json(&conflict.ours),
                    selagraph::change::value_json(&conflict.theirs)
                ),
                span: None,
            })
            .collect();
        let unresolved_json: Json = Json::Array(
            unresolved
                .iter()
                .map(|conflict| conflict_json(conflict))
                .collect(),
        );
        return result_string(
            json!({
                "ok": false,
                "diagnostics": diagnostics_array(&diagnostics),
                "conflicts": unresolved_json,
            })
            .to_string(),
        );
    }
    let canonical = selagraph::canonical::canonical(&result.document);
    let document: Json = serde_json::from_str(&canonical).unwrap_or(Json::Null);
    result_string(
        json!({
            "ok": true,
            "conflicts": conflicts,
            "text": selagraph::projections::to_text(&result.document),
            "document": document,
        })
        .to_string(),
    )
}

/// List the review annotations of a document (Extension 10, *Review
/// annotation*).
///
/// `source` is the reviewed document; `base` is an optional baseline
/// document. When both are given, the result also carries the semantic diff
/// from `base` to `source` (`equal` and `diff`, as [`selagraph_diff`] reports
/// it) so a review of a revision can be read beside its changes. When
/// `source` is null and `base` is not, `base` is reviewed alone (and no diff
/// is computed). Both null returns null.
///
/// Returns a JSON object the caller frees with [`selagraph_string_free`]:
/// `{"ok":true,"reviews":[{path, reviewer, date, target, state, text}, …]}`
/// (a missing field is null), with `equal` and `diff` added when a baseline
/// was given; `{"ok":false,"diagnostics":[…],"reviews":[…],"diff":[…]}`
/// where a review annotation's state is missing or outside `open`, `accepted`,
/// `rejected` and `resolved` (`SG-Diff-003`), or where a document does not
/// parse or the baseline and the source do not share a root type
/// (`SG-Diff-004`); and null when a required pointer is null or not valid
/// UTF-8.
///
/// # Safety
///
/// `base` and `source` must be valid, null-terminated UTF-8 strings or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_review(
    base: *const c_char,
    source: *const c_char,
) -> *mut c_char {
    let (reviewed_text, baseline_text) = if !source.is_null() {
        let Some(reviewed) = text_arg(source) else {
            return std::ptr::null_mut();
        };
        let baseline = if base.is_null() {
            None
        } else {
            match text_arg(base) {
                Some(text) => Some(text),
                None => return std::ptr::null_mut(),
            }
        };
        (reviewed, baseline)
    } else if !base.is_null() {
        let Some(reviewed) = text_arg(base) else {
            return std::ptr::null_mut();
        };
        (reviewed, None)
    } else {
        return std::ptr::null_mut();
    };
    let reviewed = match parse_document(reviewed_text) {
        Ok(document) => document,
        Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
    };
    let annotations = selagraph::change::review_annotations(&reviewed);
    let reviews = reviews_json(&annotations);
    let mut result = JsonMap::new();
    if let Some(baseline_text) = baseline_text {
        let baseline = match parse_document(baseline_text) {
            Ok(document) => document,
            Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
        };
        match selagraph::change::diff(&baseline, &reviewed) {
            Ok(changes) => {
                result.insert("equal".to_string(), Json::Bool(changes.is_empty()));
                result.insert("diff".to_string(), changes_json(&changes));
            }
            Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
        }
    }
    let diagnostics = selagraph::change::validate_review_annotations(&reviewed);
    result.insert("ok".to_string(), Json::Bool(diagnostics.is_empty()));
    result.insert("reviews".to_string(), reviews);
    if !diagnostics.is_empty() {
        result.insert("diagnostics".to_string(), diagnostics_array(&diagnostics));
    }
    result_string(Json::Object(result).to_string())
}

/// Convert a document between surfaces (Extension 2, *Surfaces and data*):
/// the engine's `selagraph convert` verb.
///
/// `from_surface` and `to_surface` name a surface: `sel`, `asciidoc` (`adoc`),
/// `markdown` (`md`), `rst`, `cham`, `pandoc-json` (`pandoc`), `niso-sts`,
/// `jats`, `dita`, `s1000d`, `iirds`, `aas-json` (`aas`), `linkml`, `shacl`,
/// `owl` (`turtle`) or `xliff`. Importing (any surface, `--to sel`)
/// produces a Selagraph document; projecting (`--from sel` to any export
/// surface) projects the model graph back to the surface. `to_surface` may
/// be null or empty, defaulting to `sel` as the CLI does. An unknown surface
/// returns `{"ok":false, "error":"…"}`.
///
/// Returns a JSON object the caller frees with [`selagraph_string_free`]:
/// `{"ok":true,"text":"…","losses":[{"path","reason"}, …],"diagnostics":[…]}` —
/// the converted text, the loss report of the conversion and any diagnostics
/// the source parse recovered from; `{"ok":false,"diagnostics":[…]}` when the
/// conversion fails; and null when `source` or `from_surface` (or a non-null
/// `to_surface`) is null or not valid UTF-8.
///
/// # Safety
///
/// `source`, `from_surface` and `to_surface` must be valid, null-terminated
/// UTF-8 strings or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_convert(
    source: *const c_char,
    from_surface: *const c_char,
    to_surface: *const c_char,
) -> *mut c_char {
    let Some(source_text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let Some(from_name) = text_arg(from_surface) else {
        return std::ptr::null_mut();
    };
    let Some(from) = selagraph::interop::Surface::parse_name(from_name) else {
        return result_string(error_result(&format!(
            "unknown surface `{from_name}` (expected {})",
            selagraph::interop::Surface::names()
        )));
    };
    let to = if to_surface.is_null() {
        selagraph::interop::Surface::Sel
    } else {
        let Some(to_name) = text_arg(to_surface) else {
            return std::ptr::null_mut();
        };
        if to_name.trim().is_empty() {
            selagraph::interop::Surface::Sel
        } else {
            match selagraph::interop::Surface::parse_name(to_name) {
                Some(surface) => surface,
                None => {
                    return result_string(error_result(&format!(
                        "unknown surface `{to_name}` (expected {})",
                        selagraph::interop::Surface::names()
                    )))
                }
            }
        }
    };
    let result = match selagraph::interop::convert_with_base(
        source_text,
        from,
        to,
        Some(Path::new(WORKING_BASE)),
    ) {
        Err(diagnostics) => diagnostics_result(&diagnostics),
        Ok(output) => {
            let losses: Json = Json::Array(
                output
                    .losses
                    .iter()
                    .map(|loss| json!({"path": loss.path, "reason": loss.reason}))
                    .collect(),
            );
            json!({
                "ok": true,
                "text": output.text,
                "losses": losses,
                "diagnostics": diagnostics_array(&output.diagnostics),
            })
            .to_string()
        }
    };
    result_string(result)
}

/// Render a Selagraph document to a projection target with the options of the
/// CLI's `selagraph render` verb.
///
/// `target` names a projection target (`json`, `yaml`, `xml`, `csv`, `text`,
/// `jsonld`, `html`, `pdf`, `svg`, `toml`, `lml`, `urn`, `rdf`, `mathml`,
/// `latex`, `omml`, `openmath`, `cml`, `skos`, `rxl`, `niso-sts`, `jats`,
/// `dita`, `s1000d`, `iirds`, `aas-json`, `linkml`, `shacl`, `owl`, `xliff`). `options_json` is
/// optional: null renders with the defaults. Otherwise it is a JSON object
/// with any of:
///
/// * `theme` — `default`, `light`, `dark` or `print`: the stylesheet the
///   `html` target embeds (an unknown name is an error);
/// * `highlight` — boolean: syntax-highlight code blocks in the `html` target;
/// * `stream` — boolean: project as a stream of chunks (the concatenated
///   output equals the batch projection); the result also carries `chunks`;
/// * `source_map` — boolean: include the projection's source map as
///   `source_map` (the shape `SourceMap::to_json` writes); it cannot be
///   combined with `stream`;
/// * `locale` — a locale tag: localize diagnostic messages in that catalogue
///   (`en`, `ja`, `fr`); without it diagnostic messages are the engine's;
/// * `view` — `full`, `protected` or `sanitized`: apply a security
///   materialization view (any of `view`, `holder`, `capabilities`, `keys`,
///   `now` makes the view explicit and defaults it to `protected`, as the CLI
///   does);
/// * `holder` — the active holder; `capabilities` — an object of capability
///   name to holder or holders (`{"reader":["alice"]}`) or an array of
///   `role=holder` strings; `keys` — an object of key name to key material;
///   `now` — the evaluation instant (ISO date or RFC 3339).
///
/// Unknown options and malformed option values return
/// `{"ok":false,"error":"…"}`. Returns a JSON object the caller frees with
/// [`selagraph_string_free`]:
/// `{"ok":true,"output":"…","losses":[{"path","reason"}, …]}` — the projected
/// output text when the bytes are valid UTF-8 (otherwise `output` is null and
/// `output_hex` is the lowercase hex of the bytes), and the loss report
/// (empty for a lossless target) — with `source_map` or `chunks` where
/// requested; `{"ok":false,"diagnostics":[…]}` when a document does not parse
/// or evaluate, the target is unknown (`SG-Unresolved-006`), or a view fails;
/// and null when `source`, `target`, or a non-null `options_json` is null or
/// not valid UTF-8.
///
/// # Safety
///
/// `source`, `target` and `options_json` must be valid, null-terminated UTF-8
/// strings or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_render(
    source: *const c_char,
    target: *const c_char,
    options_json: *const c_char,
) -> *mut c_char {
    let Some(source_text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let Some(target_text) = text_arg(target) else {
        return std::ptr::null_mut();
    };
    let options_text = if options_json.is_null() {
        None
    } else {
        match text_arg(options_json) {
            Some(text) => Some(text),
            None => return std::ptr::null_mut(),
        }
    };
    let render = match parse_render_options(options_text) {
        Ok(render) => render,
        Err(message) => return result_string(error_result(&message)),
    };
    if render.stream && render.source_map {
        return result_string(error_result(
            "the render option `stream` cannot be combined with `source_map`",
        ));
    }
    let locale = render.locale.as_deref();
    let document = match parse_document(source_text) {
        Ok(document) => document,
        Err(diagnostics) => {
            return result_string(diagnostics_result_with_locale(locale, &diagnostics))
        }
    };
    let evaluated = match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => evaluated,
        Err(diagnostics) => {
            return result_string(diagnostics_result_with_locale(locale, &diagnostics))
        }
    };
    let viewed = if render.security.explicit {
        let view = render
            .security
            .view
            .unwrap_or(selagraph::security::View::Protected);
        match selagraph::security::materialize_view(&evaluated, view, &render.security.options) {
            Ok(viewed) => viewed,
            Err(diagnostics) => {
                return result_string(diagnostics_result_with_locale(locale, &diagnostics))
            }
        }
    } else {
        evaluated
    };
    let losses = match selagraph::projections::loss_report(&viewed, target_text) {
        Ok(losses) => losses,
        Err(diagnostics) => {
            return result_string(diagnostics_result_with_locale(locale, &diagnostics))
        }
    };
    let options = ProjectOptions {
        html: HtmlOptions {
            theme: render.theme,
            highlight: render.highlight,
        },
    };
    let mut result = JsonMap::new();
    result.insert("ok".to_string(), Json::Bool(true));
    result.insert(
        "losses".to_string(),
        Json::Array(
            losses
                .iter()
                .map(|loss| json!({"path": loss.path, "reason": loss.reason}))
                .collect(),
        ),
    );
    if render.stream {
        let stream = match selagraph::projections::project_stream_with_options(
            &viewed,
            target_text,
            &options,
        ) {
            Ok(stream) => stream,
            Err(diagnostics) => {
                return result_string(diagnostics_result_with_locale(locale, &diagnostics))
            }
        };
        let mut output = String::new();
        let mut chunks = Vec::new();
        for event in stream {
            let (kind, span) = match &event {
                selagraph::projections::StreamEvent::Start(_) => ("start", None),
                selagraph::projections::StreamEvent::Node(chunk) => ("node", chunk.span.as_ref()),
                selagraph::projections::StreamEvent::End(_) => ("end", None),
            };
            output.push_str(event.chunk());
            chunks.push(json!({
                "event": kind,
                "path": event.path(),
                "span": span.map(span_json),
                "chunk": event.chunk(),
            }));
        }
        result.insert("output".to_string(), Json::String(output));
        result.insert("chunks".to_string(), Json::Array(chunks));
    } else if render.source_map {
        let (bytes, map) = match selagraph::projections::project_with_options_and_map(
            &viewed,
            target_text,
            &options,
        ) {
            Ok(projected) => projected,
            Err(diagnostics) => {
                return result_string(diagnostics_result_with_locale(locale, &diagnostics))
            }
        };
        let map_value: Json = serde_json::from_str(&map.to_json()).unwrap_or(Json::Null);
        insert_output(&mut result, &bytes);
        result.insert("source_map".to_string(), map_value);
    } else {
        let bytes =
            match selagraph::projections::project_with_options(&viewed, target_text, &options) {
                Ok(bytes) => bytes,
                Err(diagnostics) => {
                    return result_string(diagnostics_result_with_locale(locale, &diagnostics))
                }
            };
        insert_output(&mut result, &bytes);
    }
    result_string(Json::Object(result).to_string())
}

/// Protect a document (Extension 7): classify its nodes, encrypt protected
/// content, mute muted content into the declared store and sign its chain
/// anchors — the engine's `selagraph protect` verb.
///
/// `options_json` is optional: null protects with the defaults. Otherwise it
/// is a JSON object with any of `holder` (the active holder), `capabilities`
/// (an object of capability name to holder or holders, or an array of
/// `role=holder` strings), `keys` (an object of key name to key material),
/// `now` (the evaluation instant, ISO date or RFC 3339) and `target` (the
/// projection target of the protected document, `json` by default). Unknown
/// options return `{"ok":false,"error":"…"}`.
///
/// Returns a JSON object the caller frees with [`selagraph_string_free`]:
/// `{"ok":true,"target":"…","output":"…","classifications":{path: level},
/// "anchors":[{"id","path","ok","reason"}, …],"muted":{path: address},
/// "protected":[path, …]}` where `output` is the protected document projected
/// to `target` (output text when the bytes are valid UTF-8, otherwise
/// `output` is null and `output_hex` holds the lowercase hex of the bytes);
/// `{"ok":false,"diagnostics":[…]}` when the
/// document does not parse or evaluate, a security declaration fails
/// validation, a key is missing (`SG-Security-011`) or the target is unknown;
/// and null when `source` (or a non-null `options_json`) is null or not valid
/// UTF-8.
///
/// WebAssembly targets run the full protection pipeline with the pure-Rust
/// cryptographic backend. Passphrases are the same as on native targets;
/// signing keys on WebAssembly use the `selagraph-secret-v1:` /
/// `selagraph-public-v1:` key envelopes documented in the engine's
/// `security` module rather than PEM keys.
///
/// # Safety
///
/// `source` and `options_json` must be valid, null-terminated UTF-8 strings or
/// null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_protect(
    source: *const c_char,
    options_json: *const c_char,
) -> *mut c_char {
    let Some(source_text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let options_text = if options_json.is_null() {
        None
    } else {
        match text_arg(options_json) {
            Some(text) => Some(text),
            None => return std::ptr::null_mut(),
        }
    };
    let object = match options_object(options_text, "protect") {
        Ok(object) => object,
        Err(message) => return result_string(error_result(&message)),
    };
    let parsed = match security_options(&object, "protect", false, true) {
        Ok(parsed) => parsed,
        Err(message) => return result_string(error_result(&message)),
    };
    let target = match object.get("target") {
        Some(Json::String(target)) => target.clone(),
        Some(other) => {
            return result_string(error_result(&format!(
                "the protect option `target` must be a string, got {}",
                json_kind(other)
            )))
        }
        None => "json".to_string(),
    };
    let document = match parse_document(source_text) {
        Ok(document) => document,
        Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
    };
    let evaluated = match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => evaluated,
        Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
    };
    let protected = match selagraph::security::protect(&evaluated, &parsed.options) {
        Ok(protected) => protected,
        Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
    };
    let bytes = match selagraph::projections::project(&protected.document, &target) {
        Ok(bytes) => bytes,
        Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
    };
    let classifications: JsonMap<String, Json> = protected
        .classifications
        .iter()
        .map(|(path, level)| (path.clone(), Json::String(level.as_str().to_string())))
        .collect();
    let anchors: Json = Json::Array(
        protected
            .anchors
            .iter()
            .map(|anchor| {
                json!({
                    "id": anchor.id,
                    "path": anchor.path,
                    "ok": anchor.ok,
                    "reason": anchor.reason,
                })
            })
            .collect(),
    );
    let muted: JsonMap<String, Json> = protected
        .muted
        .iter()
        .map(|(path, address)| (path.clone(), Json::String(address.clone())))
        .collect();
    let mut result = JsonMap::new();
    result.insert("ok".to_string(), Json::Bool(true));
    result.insert("target".to_string(), Json::String(target));
    insert_output(&mut result, &bytes);
    result.insert("classifications".to_string(), Json::Object(classifications));
    result.insert("anchors".to_string(), anchors);
    result.insert("muted".to_string(), Json::Object(muted));
    result.insert(
        "protected".to_string(),
        Json::Array(
            protected
                .protected
                .iter()
                .cloned()
                .map(Json::String)
                .collect(),
        ),
    );
    result_string(Json::Object(result).to_string())
}

/// Verify the chain anchors of a document (Extension 7): parents, signer,
/// payload hash, signature and monotonic timestamps — the engine's
/// `selagraph verify-chain` verb.
///
/// `options_json` is optional: null verifies with the defaults. Otherwise it
/// is a JSON object with any of `holder`, `capabilities`, `keys` and `now`, in
/// the shape [`selagraph_protect`] documents. Unknown options return
/// `{"ok":false,"error":"…"}`.
///
/// Returns a JSON object the caller frees with [`selagraph_string_free`]:
/// `{"ok":true,"anchors":[{"id","path","ok":true,"reason":null}, …]}` (an
/// empty array when the document carries no chain anchor);
/// `{"ok":false,"diagnostics":[…SG-Security-007…]}` when an anchor fails
/// verification; and null when `source` (or a non-null `options_json`) is
/// null or not valid UTF-8.
///
/// WebAssembly targets verify chain anchors with the pure-Rust cryptographic
/// backend, using the `selagraph-public-v1:` / `selagraph-secret-v1:` key
/// envelopes documented in the engine's `security` module.
///
/// # Safety
///
/// `source` and `options_json` must be valid, null-terminated UTF-8 strings or
/// null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_verify_chain(
    source: *const c_char,
    options_json: *const c_char,
) -> *mut c_char {
    let Some(source_text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let options_text = if options_json.is_null() {
        None
    } else {
        match text_arg(options_json) {
            Some(text) => Some(text),
            None => return std::ptr::null_mut(),
        }
    };
    let object = match options_object(options_text, "verify_chain") {
        Ok(object) => object,
        Err(message) => return result_string(error_result(&message)),
    };
    let parsed = match security_options(&object, "verify_chain", false, false) {
        Ok(parsed) => parsed,
        Err(message) => return result_string(error_result(&message)),
    };
    let document = match parse_document(source_text) {
        Ok(document) => document,
        Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
    };
    let evaluated = match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => evaluated,
        Err(diagnostics) => return result_string(diagnostics_result(&diagnostics)),
    };
    match selagraph::security::verify_chain(&evaluated, &parsed.options) {
        Ok(statuses) => {
            let anchors: Json = Json::Array(
                statuses
                    .iter()
                    .map(|status| {
                        json!({
                            "id": status.id,
                            "path": status.path,
                            "ok": status.ok,
                            "reason": status.reason,
                        })
                    })
                    .collect(),
            );
            result_string(json!({"ok": true, "anchors": anchors}).to_string())
        }
        Err(diagnostics) => result_string(diagnostics_result(&diagnostics)),
    }
}

/// Resolve the model imports of a document into the lockfile content the CLI
/// `selagraph lock` verb would write, without writing any file.
///
/// The document is parsed (its model imports resolved against the working
/// directory; the installed virtual files on a target without a filesystem),
/// an existing `selagraph.lock` in the working directory is read when present
/// and its entries are verified against the resolved models, and the new
/// entries are rendered as the deterministic lockfile text. Nothing is
/// written: the caller receives the lockfile content and the entries, so the
/// engine stays free of side effects and works on WebAssembly.
///
/// Returns a JSON object the caller frees with [`selagraph_string_free`]:
/// `{"ok":true,"lock":"<yaml>","entries":{<module>:{"version","location",
/// "checksum"}, …}}`; `{"ok":false,"diagnostics":[…]}` when the document does
/// not parse, a model does not resolve or verify against the lockfile
/// (`SG-Model-*`, `SG-IO-*`), or the existing lockfile is malformed
/// (`SG-IO-003`); and null when `source` is null or not valid UTF-8.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_lock(source: *const c_char) -> *mut c_char {
    let Some(source_text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    result_string(lock_with_options(source_text, None))
}

/// Resolve the model imports of a document into lockfile content with the
/// registry options of `options_json`, without writing any file.
///
/// `options_json` is optional (NULL for the environment configuration).
/// Otherwise it is a JSON object with any of `"registry"` (local registry
/// directory), `"registry_url"` (remote registry base URL), `"cache_dir"`
/// (content-addressed cache directory) and `"offline"` (boolean). The result
/// has the same shape as [`selagraph_lock`]. NULL when `source` or a non-NULL
/// `options_json` is NULL or not valid UTF-8; unknown or ill-typed options
/// return `{"ok":false,"error":"…"}`.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null;
/// `options_json` must be null or a valid, null-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn selagraph_lock_options(
    source: *const c_char,
    options_json: *const c_char,
) -> *mut c_char {
    let Some(source_text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let config = if options_json.is_null() {
        None
    } else {
        let Some(text) = text_arg(options_json) else {
            return std::ptr::null_mut();
        };
        match registry_config_from_json(text, &[]) {
            Ok(config) => Some(config),
            Err(error) => {
                return result_string(json!({"ok": false, "error": error}).to_string());
            }
        }
    };
    result_string(lock_with_options(source_text, config))
}

fn lock_with_options(
    source_text: &str,
    config: Option<selagraph::registry::RegistryConfig>,
) -> String {
    let run = || {
        let document = match parse_document(source_text) {
            Ok(document) => document,
            Err(diagnostics) => return diagnostics_result(&diagnostics),
        };
        let base = Path::new(WORKING_BASE);
        let mut diagnostics = Vec::new();
        let existing = selagraph::registry::read_lockfile_for(Some(base), &mut diagnostics);
        if !diagnostics.is_empty() {
            return diagnostics_result(&diagnostics);
        }
        let entries =
            match selagraph::registry::resolve_lock_entries(Some(base), &document, &existing) {
                Ok(entries) => entries,
                Err(diagnostics) => return diagnostics_result(&diagnostics),
            };
        let lock_path = selagraph::registry::lockfile_path(base);
        let lock = match selagraph::registry::lockfile_text(&lock_path, &entries) {
            Ok(text) => text,
            Err(diagnostics) => return diagnostics_result(&diagnostics),
        };
        let entry_json: JsonMap<String, Json> = entries
            .iter()
            .map(|(module, entry)| {
                (
                    module.clone(),
                    json!({
                        "version": entry.version,
                        "location": entry.location,
                        "checksum": entry.checksum,
                    }),
                )
            })
            .collect();
        json!({
            "ok": true,
            "lock": lock,
            "entries": Json::Object(entry_json),
        })
        .to_string()
    };
    match config {
        Some(config) => selagraph::registry::with_config(config, run),
        None => run(),
    }
}

fn registry_config_from_json(
    text: &str,
    extra_keys: &[&str],
) -> Result<selagraph::registry::RegistryConfig, String> {
    let value: Json = serde_json::from_str(text)
        .map_err(|error| format!("the registry options are not valid JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "the registry options must be a JSON object".to_string())?;
    let allowed = |key: &str| {
        matches!(key, "registry" | "registry_url" | "cache_dir" | "offline")
            || extra_keys.contains(&key)
    };
    for key in object.keys() {
        if !allowed(key.as_str()) {
            return Err(format!("unknown registry option `{key}`"));
        }
    }
    let string_field = |key: &str| -> Result<Option<String>, String> {
        match object.get(key) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::String(value)) => Ok(Some(value.clone())),
            Some(_) => Err(format!("`{key}` must be a string")),
        }
    };
    let local = string_field("registry")?.map(PathBuf::from);
    let url = string_field("registry_url")?;
    let cache_dir = string_field("cache_dir")?.map(PathBuf::from);
    let offline = match object.get("offline") {
        None | Some(Json::Null) => None,
        Some(Json::Bool(value)) => Some(*value),
        Some(_) => return Err("`offline` must be a boolean".to_string()),
    };
    Ok(selagraph::registry::RegistryConfig::from_env()
        .with_overrides(local, url, cache_dir, offline))
}

/// Resolve one model through the configured registry (remote lookup, local
/// registry, lockfile pin or cache) and return the resolution report.
///
/// `request_json` is a JSON object with the required `"module"` string, the
/// optional `"constraint"` string, the optional `"base"` directory, and the
/// registry options `"registry"`, `"registry_url"`, `"cache_dir"` and
/// `"offline"` as [`selagraph_lock_options`] documents. Returns
/// `{"ok":true,"module":"…","version":"…","location":"…","checksum":"…",
/// "path":"…","source":"…","transparency":"…","cached":false,…}` or
/// `{"ok":false,"diagnostics":[…]}`; `{"ok":false,"error":"…"}` for an
/// unknown or ill-typed request field; NULL when `request_json` is NULL or
/// not valid UTF-8.
///
/// # Safety
///
/// `request_json` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_registry_resolve(request_json: *const c_char) -> *mut c_char {
    let Some(text) = text_arg(request_json) else {
        return std::ptr::null_mut();
    };
    let value: Json = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => {
            return result_string(
                json!({"ok": false, "error": format!("the request is not valid JSON: {error}")})
                    .to_string(),
            );
        }
    };
    let Some(object) = value.as_object() else {
        return result_string(
            json!({"ok": false, "error": "the request must be a JSON object"}).to_string(),
        );
    };
    let config = match registry_config_from_json(text, &["module", "constraint", "base"]) {
        Ok(config) => config,
        Err(error) => return result_string(json!({"ok": false, "error": error}).to_string()),
    };
    let Some(module) = object.get("module").and_then(Json::as_str) else {
        return result_string(
            json!({"ok": false, "error": "`module` is a required string"}).to_string(),
        );
    };
    let constraint = match object.get("constraint") {
        None | Some(Json::Null) => None,
        Some(Json::String(value)) => Some(value.clone()),
        Some(_) => {
            return result_string(
                json!({"ok": false, "error": "`constraint` must be a string"}).to_string(),
            );
        }
    };
    let base = match object.get("base") {
        None | Some(Json::Null) => PathBuf::from(WORKING_BASE),
        Some(Json::String(value)) => PathBuf::from(value),
        Some(_) => {
            return result_string(
                json!({"ok": false, "error": "`base` must be a string"}).to_string(),
            );
        }
    };
    let mut diagnostics = Vec::new();
    let lock = selagraph::registry::read_lockfile_for(Some(&base), &mut diagnostics);
    if !diagnostics.is_empty() {
        return result_string(diagnostics_result(&diagnostics));
    }
    match selagraph::registry::resolve_module_with_config(
        module,
        constraint.as_deref(),
        Some(&base),
        &lock,
        &config,
    ) {
        Ok(resolution) => {
            let mut payload = selagraph::registry::resolution_json(&resolution);
            if let Some(map) = payload.as_object_mut() {
                map.insert("ok".to_string(), Json::Bool(true));
            }
            result_string(payload.to_string())
        }
        Err(diagnostic) => result_string(diagnostics_result(&[diagnostic])),
    }
}

/// Verify the configured registry index, transparency record and optional
/// model, returning the verification report.
///
/// `request_json` is a JSON object with the optional `"module"` and
/// `"constraint"` strings, the optional `"base"` directory and the registry
/// options. Returns `{"ok":true,"verification":{…}}` or
/// `{"ok":false,"diagnostics":[…]}`; `{"ok":false,"error":"…"}` for an
/// unknown or ill-typed request field; NULL when `request_json` is NULL or
/// not valid UTF-8.
///
/// # Safety
///
/// `request_json` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_registry_verify(request_json: *const c_char) -> *mut c_char {
    let Some(text) = text_arg(request_json) else {
        return std::ptr::null_mut();
    };
    let value: Json = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => {
            return result_string(
                json!({"ok": false, "error": format!("the request is not valid JSON: {error}")})
                    .to_string(),
            );
        }
    };
    let Some(object) = value.as_object() else {
        return result_string(
            json!({"ok": false, "error": "the request must be a JSON object"}).to_string(),
        );
    };
    let config = match registry_config_from_json(text, &["module", "constraint", "base"]) {
        Ok(config) => config,
        Err(error) => return result_string(json!({"ok": false, "error": error}).to_string()),
    };
    let module = match object.get("module") {
        None | Some(Json::Null) => None,
        Some(Json::String(value)) => Some(value.clone()),
        Some(_) => {
            return result_string(
                json!({"ok": false, "error": "`module` must be a string"}).to_string(),
            );
        }
    };
    let constraint = match object.get("constraint") {
        None | Some(Json::Null) => None,
        Some(Json::String(value)) => Some(value.clone()),
        Some(_) => {
            return result_string(
                json!({"ok": false, "error": "`constraint` must be a string"}).to_string(),
            );
        }
    };
    let base = match object.get("base") {
        None | Some(Json::Null) => PathBuf::from(WORKING_BASE),
        Some(Json::String(value)) => PathBuf::from(value),
        Some(_) => {
            return result_string(
                json!({"ok": false, "error": "`base` must be a string"}).to_string(),
            );
        }
    };
    match selagraph::registry::verify_registry(
        module.as_deref(),
        constraint.as_deref(),
        Some(&base),
        &config,
    ) {
        Ok(report) => result_string(
            json!({
                "ok": true,
                "verification": selagraph::registry::verification_json(&report),
            })
            .to_string(),
        ),
        Err(diagnostic) => result_string(diagnostics_result(&[diagnostic])),
    }
}

/// Inspect the content-addressed registry cache: list cached models and
/// registry indexes and report corrupt entries.
///
/// `request_json` is optional (NULL for the environment configuration) or a
/// JSON object with the registry options. Returns `{"ok":true,"cache":{…}}`
/// (or `{"ok":false,"cache":{…}}` when a cached file does not match its
/// content address); `{"ok":false,"error":"…"}` for an unknown or ill-typed
/// option; NULL when a non-NULL `request_json` is not valid UTF-8.
///
/// # Safety
///
/// `request_json` must be null or a valid, null-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn selagraph_registry_cache(request_json: *const c_char) -> *mut c_char {
    let config = if request_json.is_null() {
        selagraph::registry::RegistryConfig::from_env()
    } else {
        let Some(text) = text_arg(request_json) else {
            return std::ptr::null_mut();
        };
        match registry_config_from_json(text, &[]) {
            Ok(config) => config,
            Err(error) => {
                return result_string(json!({"ok": false, "error": error}).to_string());
            }
        }
    };
    let report = selagraph::registry::cache_report(&config);
    result_string(
        json!({
            "ok": report.corrupt.is_empty(),
            "cache": selagraph::registry::cache_report_json(&report),
        })
        .to_string(),
    )
}

struct EvaluateOptions {
    limits: selagraph::eval::Limits,
    inputs: BTreeMap<String, selagraph::core::Value>,
}

fn parse_evaluate_options(text: &str) -> Result<EvaluateOptions, String> {
    let object = options_object(Some(text), "evaluate")?;
    check_options(&object, &["limits", "inputs"], "evaluate")?;
    let mut limits = selagraph::eval::Limits::default();
    let mut inputs = BTreeMap::new();
    for (key, value) in &object {
        match key.as_str() {
            "limits" => limits = parse_limits(value)?,
            "inputs" => inputs = parse_inputs(value)?,
            _ => unreachable!("the option keys were checked above"),
        }
    }
    Ok(EvaluateOptions { limits, inputs })
}

fn parse_limits(value: &Json) -> Result<selagraph::eval::Limits, String> {
    let Json::Object(object) = value else {
        return Err(format!(
            "the evaluate option `limits` must be a JSON object of numeric budgets, got {}",
            json_kind(value)
        ));
    };
    let mut limits = selagraph::eval::Limits::default();
    for (key, value) in object {
        let Some(number) = value.as_u64() else {
            return Err(format!(
                "the evaluate option `limits.{key}` must be a non-negative integer, got {}",
                json_kind(value)
            ));
        };
        let number = usize::try_from(number).map_err(|_| {
            format!("the evaluate option `limits.{key}` is out of range for this target")
        })?;
        match key.as_str() {
            "steps" => limits.steps = number,
            "iterations" => limits.iterations = number,
            "depth" => limits.depth = number,
            "output" => limits.output = number,
            other => return Err(format!("unknown evaluation limit `{other}`")),
        }
    }
    Ok(limits)
}

fn parse_inputs(value: &Json) -> Result<BTreeMap<String, selagraph::core::Value>, String> {
    let Json::Object(object) = value else {
        return Err(format!(
            "the evaluate option `inputs` must be a JSON object of input name to JSON value, got {}",
            json_kind(value)
        ));
    };
    Ok(object
        .iter()
        .map(|(name, value)| (name.clone(), json_to_value(value)))
        .collect())
}

fn json_to_value(value: &Json) -> selagraph::core::Value {
    match value {
        Json::Null => selagraph::core::Value::Nil,
        Json::Bool(flag) => selagraph::core::Value::Boolean(*flag),
        Json::Number(number) => selagraph::core::Value::Number(number.as_f64().unwrap_or(0.0)),
        Json::String(text) => selagraph::core::Value::Text(text.clone()),
        Json::Array(items) => {
            selagraph::core::Value::List(items.iter().map(json_to_value).collect())
        }
        Json::Object(map) => selagraph::core::Value::Map(
            map.iter()
                .map(|(key, item)| (key.clone(), json_to_value(item)))
                .collect(),
        ),
    }
}

#[derive(Default)]
struct SecurityJson {
    view: Option<selagraph::security::View>,
    options: selagraph::security::SecurityOptions,
    explicit: bool,
}

struct RenderJson {
    theme: Theme,
    highlight: bool,
    stream: bool,
    source_map: bool,
    locale: Option<String>,
    security: SecurityJson,
}

fn parse_render_options(text: Option<&str>) -> Result<RenderJson, String> {
    let object = options_object(text, "render")?;
    check_options(
        &object,
        &[
            "theme",
            "highlight",
            "stream",
            "source_map",
            "locale",
            "view",
            "holder",
            "capabilities",
            "keys",
            "now",
        ],
        "render",
    )?;
    let mut render = RenderJson {
        theme: Theme::Default,
        highlight: false,
        stream: false,
        source_map: false,
        locale: None,
        security: SecurityJson::default(),
    };
    for (key, value) in &object {
        match key.as_str() {
            "theme" => {
                let name = string_option(value, "render", "theme")?;
                render.theme = Theme::from_name(&name).ok_or_else(|| {
                    format!("unknown theme `{name}` (expected default, light, dark or print)")
                })?;
            }
            "highlight" => render.highlight = bool_option(value, "render", "highlight")?,
            "stream" => render.stream = bool_option(value, "render", "stream")?,
            "source_map" => render.source_map = bool_option(value, "render", "source_map")?,
            "locale" => render.locale = Some(string_option(value, "render", "locale")?),
            _ => {
                parse_security_field(&mut render.security, key, value, "render")?;
            }
        }
    }
    Ok(render)
}

fn security_options(
    object: &JsonMap<String, Json>,
    verb: &str,
    allow_view: bool,
    allow_target: bool,
) -> Result<SecurityJson, String> {
    let mut allowed = vec!["holder", "capabilities", "keys", "now"];
    if allow_view {
        allowed.push("view");
    }
    if allow_target {
        allowed.push("target");
    }
    check_options(object, &allowed, verb)?;
    let mut parsed = SecurityJson::default();
    for (key, value) in object {
        parse_security_field(&mut parsed, key, value, verb)?;
    }
    Ok(parsed)
}

fn parse_security_field(
    parsed: &mut SecurityJson,
    key: &str,
    value: &Json,
    verb: &str,
) -> Result<bool, String> {
    match key {
        "holder" => {
            parsed.options.holder = Some(string_option(value, verb, "holder")?);
            parsed.explicit = true;
            Ok(true)
        }
        "capabilities" => {
            apply_capabilities(&mut parsed.options.capabilities, value, verb)?;
            parsed.explicit = true;
            Ok(true)
        }
        "keys" => {
            apply_keys(&mut parsed.options.keys, value, verb)?;
            parsed.explicit = true;
            Ok(true)
        }
        "now" => {
            parsed.options.now = Some(string_option(value, verb, "now")?);
            parsed.explicit = true;
            Ok(true)
        }
        "view" => {
            let name = string_option(value, verb, "view")?;
            let view = selagraph::security::View::parse(&name).ok_or_else(|| {
                format!("unknown view `{name}` for {verb} (expected full, protected or sanitized)")
            })?;
            parsed.view = Some(view);
            parsed.explicit = true;
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn apply_capabilities(
    capabilities: &mut BTreeMap<String, Vec<String>>,
    value: &Json,
    verb: &str,
) -> Result<(), String> {
    match value {
        Json::Object(map) => {
            for (role, holders) in map {
                let entry = capabilities.entry(role.clone()).or_default();
                match holders {
                    Json::String(holder) => entry.push(holder.clone()),
                    Json::Array(items) => {
                        for item in items {
                            let Some(holder) = item.as_str() else {
                                return Err(format!(
                                    "the {verb} option `capabilities.{role}` must be a string or an array of strings, got {} in the array",
                                    json_kind(item)
                                ));
                            };
                            entry.push(holder.to_string());
                        }
                    }
                    other => {
                        return Err(format!(
                            "the {verb} option `capabilities.{role}` must be a string or an array of strings, got {}",
                            json_kind(other)
                        ))
                    }
                }
            }
            Ok(())
        }
        Json::Array(items) => {
            for item in items {
                let Some(spec) = item.as_str() else {
                    return Err(format!(
                        "the {verb} option `capabilities` array must hold `role=holder` strings, got {}",
                        json_kind(item)
                    ));
                };
                let Some((role, holder)) = spec.split_once('=') else {
                    return Err(format!(
                        "the {verb} capability `{spec}` needs <role>=<holder>"
                    ));
                };
                capabilities
                    .entry(role.to_string())
                    .or_default()
                    .push(holder.to_string());
            }
            Ok(())
        }
        other => Err(format!(
            "the {verb} option `capabilities` must be an object of role to holder or holders, or an array of `role=holder` strings, got {}",
            json_kind(other)
        )),
    }
}

fn apply_keys(keys: &mut BTreeMap<String, String>, value: &Json, verb: &str) -> Result<(), String> {
    let Json::Object(map) = value else {
        return Err(format!(
            "the {verb} option `keys` must be a JSON object of key name to key material, got {}",
            json_kind(value)
        ));
    };
    for (name, material) in map {
        let Some(material) = material.as_str() else {
            return Err(format!(
                "the {verb} option `keys.{name}` must be a string, got {}",
                json_kind(material)
            ));
        };
        keys.insert(name.clone(), material.to_string());
    }
    Ok(())
}

fn options_object(text: Option<&str>, verb: &str) -> Result<JsonMap<String, Json>, String> {
    let Some(text) = text else {
        return Ok(JsonMap::new());
    };
    match serde_json::from_str::<Json>(text) {
        Ok(Json::Object(object)) => Ok(object),
        Ok(other) => Err(format!(
            "the {verb} options must be a JSON object, got {}",
            json_kind(&other)
        )),
        Err(error) => Err(format!("the {verb} options are not valid JSON: {error}")),
    }
}

fn check_options(
    object: &JsonMap<String, Json>,
    allowed: &[&str],
    verb: &str,
) -> Result<(), String> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("unknown {verb} option `{key}`"));
        }
    }
    Ok(())
}

fn string_option(value: &Json, verb: &str, key: &str) -> Result<String, String> {
    value.as_str().map(str::to_string).ok_or_else(|| {
        format!(
            "the {verb} option `{key}` must be a string, got {}",
            json_kind(value)
        )
    })
}

fn bool_option(value: &Json, verb: &str, key: &str) -> Result<bool, String> {
    value.as_bool().ok_or_else(|| {
        format!(
            "the {verb} option `{key}` must be a boolean, got {}",
            json_kind(value)
        )
    })
}

fn json_kind(value: &Json) -> &'static str {
    match value {
        Json::Null => "null",
        Json::Bool(_) => "a boolean",
        Json::Number(_) => "a number",
        Json::String(_) => "a string",
        Json::Array(_) => "an array",
        Json::Object(_) => "an object",
    }
}

fn error_result(message: &str) -> String {
    json!({"ok": false, "error": message}).to_string()
}

fn changes_json(changes: &[selagraph::change::Change]) -> Json {
    let canonical: Json =
        serde_json::from_str(&selagraph::change::canonical_diff(changes, None, None))
            .unwrap_or(Json::Null);
    canonical
        .get("diff")
        .cloned()
        .unwrap_or_else(|| Json::Array(Vec::new()))
}

fn conflict_json(conflict: &selagraph::change::Conflict) -> Json {
    json!({
        "id": conflict.id,
        "target": conflict.target,
        "slot": conflict.slot,
        "ours": selagraph::change::value_json(&conflict.ours),
        "theirs": selagraph::change::value_json(&conflict.theirs),
        "resolution": conflict.resolution.map(MergePolicy::as_str),
    })
}

fn reviews_json(annotations: &[selagraph::change::ReviewAnnotation]) -> Json {
    Json::Array(
        annotations
            .iter()
            .map(|annotation| {
                json!({
                    "path": annotation.path,
                    "reviewer": annotation.reviewer,
                    "date": annotation.date,
                    "target": annotation.target,
                    "state": annotation.state,
                    "text": annotation.text,
                })
            })
            .collect(),
    )
}

fn diagnostics_array(diagnostics: &[Diagnostic]) -> Json {
    Json::Array(diagnostics.iter().map(diagnostic_value).collect())
}

fn diagnostic_value(diagnostic: &Diagnostic) -> Json {
    let mut object = JsonMap::new();
    object.insert("code".to_string(), Json::String(diagnostic.code.clone()));
    object.insert("path".to_string(), Json::String(diagnostic.path.clone()));
    if let Some(slot) = &diagnostic.slot {
        object.insert("slot".to_string(), Json::String(slot.clone()));
    }
    if let Some(value) = &diagnostic.value {
        object.insert("value".to_string(), Json::String(value.clone()));
    }
    if let Some(constraint) = &diagnostic.constraint {
        object.insert("constraint".to_string(), Json::String(constraint.clone()));
    }
    object.insert(
        "message".to_string(),
        Json::String(diagnostic.message.clone()),
    );
    if let Some(suggestion) = &diagnostic.suggestion {
        object.insert("suggestion".to_string(), Json::String(suggestion.clone()));
    }
    Json::Object(object)
}

fn diagnostics_result_with_locale(locale: Option<&str>, diagnostics: &[Diagnostic]) -> String {
    match locale {
        Some(locale) if !locale.trim().is_empty() => {
            let localized = selagraph::locales::localize_all(locale, diagnostics);
            diagnostics_result(&localized)
        }
        _ => diagnostics_result(diagnostics),
    }
}

fn span_json(span: &selagraph::core::Span) -> Json {
    json!({
        "start": span.start,
        "end": span.end,
        "line": span.line,
        "column": span.column,
    })
}

fn insert_output(object: &mut JsonMap<String, Json>, bytes: &[u8]) {
    match std::str::from_utf8(bytes) {
        Ok(text) => {
            object.insert("output".to_string(), Json::String(text.to_string()));
        }
        Err(_) => {
            object.insert("output".to_string(), Json::Null);
            object.insert("output_hex".to_string(), Json::String(hex_encode(bytes)));
        }
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn parse_document(text: &str) -> Result<selagraph::core::Document, Vec<Diagnostic>> {
    selagraph::parser::parse_with_base(text, Some(Path::new(WORKING_BASE)))
}

unsafe fn text_arg<'a>(pointer: *const c_char) -> Option<&'a str> {
    if pointer.is_null() {
        return None;
    }
    CStr::from_ptr(pointer).to_str().ok()
}

fn result_string(result: String) -> *mut c_char {
    match CString::new(result) {
        Ok(text) => text.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

fn json_string_list(values: &[String]) -> String {
    let items: Vec<String> = values.iter().map(|value| json_string(value)).collect();
    format!("[{}]", items.join(","))
}

fn suite_result(result: Result<selagraph::conformance::Report, String>) -> String {
    match result {
        Ok(report) => {
            let failures: Vec<String> = report
                .failures
                .iter()
                .map(|failure| {
                    format!(
                        "{{\"id\":{},\"clause\":{},\"message\":{}}}",
                        json_string(&failure.id),
                        json_string(&failure.clause),
                        json_string(&failure.message)
                    )
                })
                .collect();
            format!(
                "{{\"ok\":true,\"passed\":{},\"failed\":{},\"failures\":[{}]}}",
                report.passed,
                report.failed,
                failures.join(",")
            )
        }
        Err(message) => format!("{{\"ok\":false,\"error\":{}}}", json_string(&message)),
    }
}

fn diagnostics_result(diagnostics: &[Diagnostic]) -> String {
    let items: Vec<String> = diagnostics.iter().map(diagnostic_json).collect();
    format!("{{\"ok\":false,\"diagnostics\":[{}]}}", items.join(","))
}

/// Allocate `len` bytes of engine memory.
///
/// The caller writes text into the block and passes its pointer to
/// [`selagraph_parse`]; it frees the block with [`selagraph_free`]. On wasm32
/// the JavaScript runtime uses this to write a string into linear memory.
///
/// # Safety
///
/// The returned block must be freed with [`selagraph_free`] and the same
/// `len`.
#[no_mangle]
pub extern "C" fn selagraph_alloc(len: usize) -> *mut u8 {
    let size = len.max(1);
    match std::alloc::Layout::from_size_align(size, 1) {
        Ok(layout) => unsafe { std::alloc::alloc(layout) },
        Err(_) => std::ptr::null_mut(),
    }
}

/// Free a block returned by [`selagraph_alloc`].
///
/// # Safety
///
/// `ptr` must come from [`selagraph_alloc`] with the same `len` and not have
/// been freed.
#[no_mangle]
pub unsafe extern "C" fn selagraph_free(ptr: *mut u8, len: usize) {
    if ptr.is_null() {
        return;
    }
    let size = len.max(1);
    if let Ok(layout) = std::alloc::Layout::from_size_align(size, 1) {
        std::alloc::dealloc(ptr, layout);
    }
}

/// Parse canonical LML 1.0 text and return its canonical interchange report.
///
/// Returns a JSON object the caller frees with [`selagraph_string_free`]:
/// `{"ok":true,"canonical":"…","is_canonical":bool,"fixed_point":bool,
/// "coverage":{…},"requires":[…],"namespaces":[…],"diagnostics":[…]}` or
/// `{"ok":false,"diagnostics":[…]}` when the text does not parse; null when
/// `source` is null or not valid UTF-8.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_import_lml(source: *const c_char) -> *mut c_char {
    let Some(text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let result = match selagraph::canonical_lml::CanonicalLml::parse(text) {
        Ok(parsed) => parsed.report().to_string(),
        Err(diagnostics) => diagnostics_result(&diagnostics),
    };
    result_string(result)
}

/// Export a Selagraph document to canonical LML text (load → dump fixed point).
///
/// Returns a JSON object the caller frees with [`selagraph_string_free`]:
/// `{"ok":true,"output":"…","fixed_point":bool}` or
/// `{"ok":false,"diagnostics":[…]}`; null when `source` is null or not valid
/// UTF-8.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_export_lml(source: *const c_char) -> *mut c_char {
    let Some(text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let result = match parse_document(text) {
        Err(diagnostics) => diagnostics_result(&diagnostics),
        Ok(document) => match selagraph::eval::evaluate(&document) {
            Err(diagnostics) => diagnostics_result(&diagnostics),
            Ok(evaluated) => {
                let canonical = selagraph::canonical_lml::to_canonical_lml(&evaluated);
                let fixed_point = selagraph::canonical_lml::fixed_point_of(&canonical);
                format!(
                    "{{\"ok\":true,\"output\":{},\"fixed_point\":{fixed_point}}}",
                    json_string(&canonical)
                )
            }
        },
    };
    result_string(result)
}

/// Verify a canonical LML load → dump → load round-trip.
///
/// Returns `{"ok":true,"canonical":"…","fixed_point":bool,
/// "graph_preserved":bool}` or `{"ok":false,"diagnostics":[…]}`; null when
/// `source` is null or not valid UTF-8.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_lml_round_trip(source: *const c_char) -> *mut c_char {
    let Some(text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let result = match selagraph::canonical_lml::round_trip(text) {
        Ok(round_trip) => format!(
            "{{\"ok\":true,\"canonical\":{},\"fixed_point\":{},\"graph_preserved\":{}}}",
            json_string(&round_trip.canonical),
            round_trip.fixed_point,
            round_trip.graph_preserved
        ),
        Err(diagnostics) => diagnostics_result(&diagnostics),
    };
    result_string(result)
}

/// Inspect a built-in canonical LML profile (`selm` or `primmel`): manifest,
/// manifest LML, model LML and capabilities.
///
/// Returns `{"ok":true,"profile":{…},"manifest_lml":"…","model_lml":"…",
/// "capabilities":{…}}` or `{"ok":false,"diagnostics":[…]}`; null when `name`
/// is null or not valid UTF-8.
///
/// # Safety
///
/// `name` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_profile_info(name: *const c_char) -> *mut c_char {
    let Some(text) = text_arg(name) else {
        return std::ptr::null_mut();
    };
    let result = match selagraph::profile::profile_info(text) {
        Some(info) => {
            let mut object = match info {
                Json::Object(object) => object,
                _ => JsonMap::new(),
            };
            object.insert("ok".to_string(), json!(true));
            object.insert("diagnostics".to_string(), json!([]));
            Json::Object(object).to_string()
        }
        None => {
            let diagnostic = Diagnostic {
                constraint: Some("canonical LML profile contract".to_string()),
                suggestion: None,
                code: "SG-Profile-003".to_string(),
                path: "profile".to_string(),
                slot: Some("name".to_string()),
                value: Some(text.to_string()),
                message: format!("unknown profile `{text}` (expected selm or primmel)"),
                span: None,
            };
            diagnostics_result(&[diagnostic])
        }
    };
    result_string(result)
}

/// Validate a canonical LML profile manifest or profile-aware document.
///
/// Returns the JSON validation report or `{"ok":false,"diagnostics":[…]}`;
/// null when `source` is null or not valid UTF-8.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_profile_validate(source: *const c_char) -> *mut c_char {
    let Some(text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let result = match selagraph::profile::validate_text(text) {
        Ok(report) => report.to_string(),
        Err(diagnostics) => diagnostics_result(&diagnostics),
    };
    result_string(result)
}

/// Delegate check/coverage/verdict/evaluation to the external evaluator.
///
/// `options_json` is optional (null for defaults): a JSON object with
/// `query` (`check`, `coverage`, `verdict`, `evaluate`), `provider`
/// (`primmel` by default; `external:primmel` is accepted as the legacy
/// spelling), `subject`, and `roots` (an array of root
/// directories for path confinement). Returns the structured evaluator outcome
/// (`{ok, status, provider, query, results, diagnostics, provenance}`),
/// including the explicit degraded diagnostic `SG-Evaluator-001` when the
/// evaluator is unavailable; null when `source` or a non-null `options_json`
/// is null or not valid UTF-8.
///
/// # Safety
///
/// `source` and `options_json` must be valid, null-terminated UTF-8 strings or
/// null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_evaluator_check(
    source: *const c_char,
    options_json: *const c_char,
) -> *mut c_char {
    let Some(text) = text_arg(source) else {
        return std::ptr::null_mut();
    };
    let options: Json = if options_json.is_null() {
        json!({})
    } else {
        let Some(options_text) = text_arg(options_json) else {
            return std::ptr::null_mut();
        };
        match serde_json::from_str(options_text) {
            Ok(value) => value,
            Err(_) => return std::ptr::null_mut(),
        }
    };
    let query = options
        .get("query")
        .and_then(Json::as_str)
        .unwrap_or("check");
    let provider = options
        .get("provider")
        .and_then(Json::as_str)
        .unwrap_or(selagraph::profile::PRIMMEL_EVALUATOR);
    let subject = options
        .get("subject")
        .and_then(Json::as_str)
        .map(str::to_string);
    let roots: Vec<PathBuf> = options
        .get("roots")
        .and_then(Json::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Json::as_str)
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default();
    let Some(query) = selagraph::evaluator::EvaluatorQuery::parse(query) else {
        let diagnostic = Diagnostic {
            constraint: Some("evaluator protocol".to_string()),
            suggestion: None,
            code: "SG-Evaluator-002".to_string(),
            path: "evaluator".to_string(),
            slot: Some("query".to_string()),
            value: Some(query.to_string()),
            message: format!("unknown evaluator query `{query}`"),
            span: None,
        };
        return result_string(diagnostics_result(&[diagnostic]));
    };
    let adapter = selagraph::evaluator::EvaluatorAdapter {
        provider: provider.to_string(),
        program: None,
        roots: roots.clone(),
        timeout: std::time::Duration::from_secs(selagraph::evaluator::EVALUATOR_TIMEOUT_SECS),
    };
    let outcome = adapter.invoke(&selagraph::evaluator::EvaluatorRequest {
        provider: provider.to_string(),
        query: query.as_str().to_string(),
        source: text.to_string(),
        subject,
        path: None,
        roots,
    });
    result_string(outcome.to_json().to_string())
}

/// Free a string the engine returned.
///
/// # Safety
///
/// `text` must be a pointer returned by this library and not yet freed, or
/// null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_string_free(text: *mut c_char) {
    if !text.is_null() {
        drop(CString::from_raw(text));
    }
}

fn diagnostic_json(diagnostic: &Diagnostic) -> String {
    let slot = diagnostic
        .slot
        .as_deref()
        .map(|slot| format!(",\"slot\":{}", json_string(slot)))
        .unwrap_or_default();
    let value = diagnostic
        .value
        .as_deref()
        .map(|value| format!(",\"value\":{}", json_string(value)))
        .unwrap_or_default();
    let constraint = diagnostic
        .constraint
        .as_deref()
        .map(|constraint| format!(",\"constraint\":{}", json_string(constraint)))
        .unwrap_or_default();
    let suggestion = diagnostic
        .suggestion
        .as_deref()
        .map(|suggestion| format!(",\"suggestion\":{}", json_string(suggestion)))
        .unwrap_or_default();
    format!(
        "{{\"code\":{},\"path\":{}{slot}{value}{constraint},\"message\":{}{suggestion}}}",
        json_string(&diagnostic.code),
        json_string(&diagnostic.path),
        json_string(&diagnostic.message)
    )
}

fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if (control as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", control as u32))
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The virtual file map is process-wide: tests that install files or run
    /// an in-memory suite take this lock so they never clear each other's map.
    static VFS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn take(raw: *mut c_char) -> String {
        assert!(!raw.is_null());
        // SAFETY: the pointer is a string the engine returned; it is freed once.
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        // SAFETY: the pointer is a string this library returned and not yet freed.
        unsafe { selagraph_string_free(raw) };
        text
    }

    #[test]
    fn the_version_is_the_workspace_version() {
        // SAFETY: the pointer is static and null-terminated.
        let version = unsafe { CStr::from_ptr(selagraph_version()) };
        assert_eq!(version.to_str().unwrap(), env!("CARGO_PKG_VERSION"));
    }

    /// The exports of ABI 1.x: every one keeps its symbol and signature within
    /// the major; new exports may be added (selagraph-rs#177).
    const ABI_1_EXPORTS: &[&str] = &[
        "selagraph_abi_version",
        "selagraph_version",
        "selagraph_parse",
        "selagraph_parse_json",
        "selagraph_check",
        "selagraph_evaluate",
        "selagraph_project",
        "selagraph_fmt",
        "selagraph_test",
        "selagraph_test_files",
        "selagraph_install_files",
        "selagraph_diagnostics",
        "selagraph_matrix",
        "selagraph_round_trip",
        "selagraph_describe",
        "selagraph_types",
        "selagraph_materialize",
        "selagraph_diff",
        "selagraph_merge",
        "selagraph_review",
        "selagraph_convert",
        "selagraph_render",
        "selagraph_protect",
        "selagraph_verify_chain",
        "selagraph_lock",
        "selagraph_import_lml",
        "selagraph_export_lml",
        "selagraph_lml_round_trip",
        "selagraph_profile_info",
        "selagraph_profile_validate",
        "selagraph_evaluator_check",
        "selagraph_string_free",
        "selagraph_alloc",
        "selagraph_free",
    ];

    #[test]
    fn the_header_abi_version_matches_the_compiled_abi() {
        let header = include_str!("../include/selagraph.h");
        let macro_value = header
            .lines()
            .filter_map(|line| line.trim().strip_prefix("#define SELAGRAPH_ABI_VERSION"))
            .map(str::trim)
            .find(|rest| {
                !rest.is_empty() && rest.chars().next().is_some_and(|c| c.is_ascii_digit())
            })
            .expect("include/selagraph.h declares SELAGRAPH_ABI_VERSION");
        let header_version: u32 = macro_value.parse().expect("an integer constant");
        assert_eq!(
            header_version, HEADER_ABI_VERSION,
            "build.rs read the header"
        );
        assert_eq!(
            header_version, ABI_VERSION,
            "the header matches the compiled crate"
        );
        assert_eq!(header_version, 1, "1 is the ABI major of Edition 1.0");
        assert_eq!(selagraph_abi_version(), ABI_VERSION);
        // The ABI major is independent of the engine release version: the
        // release is a semver string, the ABI major an integer.
        // SAFETY: the pointer is static and null-terminated.
        let version = unsafe { CStr::from_ptr(selagraph_version()) }
            .to_str()
            .unwrap();
        assert_eq!(version, env!("CARGO_PKG_VERSION"));
        assert!(version
            .split('.')
            .all(|part| part.chars().all(|c| c.is_ascii_digit())));
    }

    #[test]
    fn every_abi_1_export_stays_declared_by_the_header() {
        // The 1.x policy is additive: a new export or field may be added and a
        // caller ignores what it does not know, while an existing export
        // keeps its symbol, parameter types and return type.
        let header = include_str!("../include/selagraph.h");
        for export in ABI_1_EXPORTS {
            assert!(
                header.contains(&format!("{export}(")),
                "the ABI 1 export `{export}` is declared in include/selagraph.h"
            );
        }
        // Every function the header declares with an exported name carries
        // the C ABI prefix, so a rename cannot sneak past the contract.
        for line in header.lines() {
            let trimmed = line.trim();
            if let Some((_, rest)) = trimmed
                .split_once("char *selagraph_")
                .or_else(|| trimmed.split_once("unsigned int selagraph_"))
            {
                let name = rest.split('(').next().unwrap_or("");
                assert!(
                    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                    "the header declares a named selagraph export: {line}"
                );
            }
        }
    }

    #[test]
    fn a_project_encodes_binary_targets_as_output_hex_like_render() {
        let source = CString::new("~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
        let epub = CString::new("epub").unwrap();
        // SAFETY: all are valid null-terminated strings; the result is freed.
        let projected = parsed(unsafe { selagraph_project(source.as_ptr(), epub.as_ptr()) });
        assert_eq!(projected["ok"], true, "{projected}");
        assert!(projected["output"].is_null(), "{projected}");
        let hex = projected["output_hex"]
            .as_str()
            .expect("a binary projection carries output_hex");
        let bytes = decode_hex(hex);
        assert_eq!(
            &bytes[..4],
            &[0x50, 0x4b, 0x03, 0x04],
            "an EPUB is a ZIP archive"
        );
        assert!(
            bytes
                .windows(b"application/epub+zip".len())
                .any(|window| window == b"application/epub+zip"),
            "the EPUB carries its mimetype"
        );
        // SAFETY: all are valid/null strings; the result is freed.
        let rendered =
            parsed(unsafe { selagraph_render(source.as_ptr(), epub.as_ptr(), std::ptr::null()) });
        assert_eq!(rendered["ok"], true, "{rendered}");
        assert_eq!(rendered["output"], serde_json::Value::Null);
        assert_eq!(
            rendered["output_hex"], projected["output_hex"],
            "project and render return the same bytes for a binary target"
        );
    }

    #[test]
    fn a_valid_document_reads() {
        let source = CString::new("~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let raw = unsafe { selagraph_parse(source.as_ptr()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { selagraph_string_free(raw) };
        assert_eq!(text, "{\"ok\":true}");
    }

    #[test]
    fn a_parse_json_returns_the_graph() {
        let source = CString::new("~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let raw = unsafe { selagraph_parse_json(source.as_ptr()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { selagraph_string_free(raw) };
        assert!(
            text.starts_with("{\"ok\":true,\"graph\":{\"type\":\"document\""),
            "got {text}"
        );
        assert!(text.contains("\"type\":\"iso-standard.section.scope\""));
    }

    #[test]
    fn a_check_reports_no_diagnostics_for_a_well_formed_document() {
        let source = CString::new("~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let raw = unsafe { selagraph_check(source.as_ptr()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { selagraph_string_free(raw) };
        assert_eq!(text, "{\"ok\":true,\"diagnostics\":[]}");
    }

    #[test]
    fn a_diagnostic_json_carries_constraint_and_suggestion() {
        let diagnostic = Diagnostic {
            constraint: Some(
                "iso-standard.requirement.obligation: enum(normative, informative)".to_string(),
            ),
            suggestion: Some("Use \"normative\".".to_string()),
            code: "SG-Type-004".to_string(),
            path: "document.requirement.obligation".to_string(),
            slot: Some("obligation".to_string()),
            value: Some("shall".to_string()),
            message: "The value \"shall\" is not an obligation of iso-standard.requirement."
                .to_string(),
            span: None,
        };
        assert_eq!(
            diagnostic_json(&diagnostic),
            r#"{"code":"SG-Type-004","path":"document.requirement.obligation","slot":"obligation","value":"shall","constraint":"iso-standard.requirement.obligation: enum(normative, informative)","message":"The value \"shall\" is not an obligation of iso-standard.requirement.","suggestion":"Use \"normative\"."}"#
        );
        let bare = Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Lex-002".to_string(),
            path: "document".to_string(),
            slot: None,
            value: None,
            message: "an unclosed block".to_string(),
            span: None,
        };
        assert_eq!(
            diagnostic_json(&bare),
            r#"{"code":"SG-Lex-002","path":"document","message":"an unclosed block"}"#
        );
    }

    #[test]
    fn a_diagnostic_value_carries_constraint_and_suggestion() {
        let diagnostic = Diagnostic {
            constraint: Some(
                "iso-standard.requirement.obligation: enum(normative, informative)".to_string(),
            ),
            suggestion: Some("Use \"normative\".".to_string()),
            code: "SG-Type-004".to_string(),
            path: "document.requirement.obligation".to_string(),
            slot: Some("obligation".to_string()),
            value: Some("shall".to_string()),
            message: "The value \"shall\" is not an obligation of iso-standard.requirement."
                .to_string(),
            span: None,
        };
        let value = diagnostic_value(&diagnostic);
        assert_eq!(
            value["constraint"],
            "iso-standard.requirement.obligation: enum(normative, informative)"
        );
        assert_eq!(value["suggestion"], "Use \"normative\".");
        let bare = Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Lex-002".to_string(),
            path: "document".to_string(),
            slot: None,
            value: None,
            message: "an unclosed block".to_string(),
            span: None,
        };
        let value = diagnostic_value(&bare);
        assert!(value.get("constraint").is_none());
        assert!(value.get("suggestion").is_none());
    }

    #[test]
    fn a_check_reports_a_false_assertion() {
        let source = CString::new(
            "~~ Scope\ntype: iso-standard.section.scope\n\nassert count(sections) == 0\n",
        )
        .unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let raw = unsafe { selagraph_check(source.as_ptr()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { selagraph_string_free(raw) };
        assert!(
            text.starts_with("{\"ok\":false,\"diagnostics\":[{\"code\":\"SG-Eval-002\""),
            "got {text}"
        );
    }

    #[test]
    fn an_evaluate_returns_the_evaluated_graph() {
        let source = CString::new(
            "~~ Scope\ntype: iso-standard.section.scope\n\nThere are { count(sections) } sections.\n",
        )
        .unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let raw = unsafe { selagraph_evaluate(source.as_ptr(), std::ptr::null()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { selagraph_string_free(raw) };
        assert!(text.starts_with("{\"ok\":true,\"graph\":"), "got {text}");
        assert!(text.contains("There are 1 sections."), "got {text}");
    }

    #[test]
    fn a_project_returns_the_json_output() {
        let source = CString::new("~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
        let target = CString::new("json").unwrap();
        // SAFETY: both are valid null-terminated strings; the result is freed.
        let raw = unsafe { selagraph_project(source.as_ptr(), target.as_ptr()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { selagraph_string_free(raw) };
        assert!(text.starts_with("{\"ok\":true,\"output\":"), "got {text}");
        assert!(text.contains("iso-standard.section.scope"), "got {text}");
    }

    #[test]
    fn an_invalid_document_reports_its_diagnostic_as_json() {
        let source = CString::new("{\ntype: note\n").unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let raw = unsafe { selagraph_parse(source.as_ptr()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { selagraph_string_free(raw) };
        assert!(
            text.starts_with("{\"ok\":false,\"diagnostics\":[{\"code\":\"SG-Lex-002\""),
            "got {text}"
        );
    }

    #[test]
    fn a_null_source_is_null() {
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_parse(std::ptr::null()) }.is_null());
    }

    #[test]
    fn a_string_can_be_written_into_engine_memory() {
        // SAFETY: the block is allocated with its length and freed with it.
        let block = selagraph_alloc(6);
        assert!(!block.is_null());
        unsafe {
            std::ptr::copy_nonoverlapping(c"hello".as_ptr() as *const u8, block, 6);
            let raw = selagraph_parse(block as *const c_char);
            assert!(!raw.is_null());
            selagraph_string_free(raw);
            selagraph_free(block, 6);
        }
    }

    #[test]
    fn a_fmt_returns_the_canonical_text() {
        let source = CString::new("~~   Scope\ntype:iso-standard.section.scope\n").unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let raw = unsafe { selagraph_fmt(source.as_ptr()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { selagraph_string_free(raw) };
        assert_eq!(
            text,
            "{\"ok\":true,\"text\":\"~~ Scope\\ntype: iso-standard.section.scope\\n\"}"
        );
    }

    #[test]
    fn a_fmt_round_trips_the_model_graph() {
        let source = "~~   Scope\ntype:iso-standard.section.scope\n\n{\ntype: iso-standard.section.scope\nid:   clause-1\ntags:[a,b]\n}\n";
        let formatted = selagraph::fmt::format(source).expect("the document parses");
        assert_eq!(
            selagraph::parser::parse(source).unwrap(),
            selagraph::parser::parse(&formatted).unwrap()
        );
    }

    #[test]
    fn an_invalid_document_reports_its_diagnostic_when_formatted() {
        let source = CString::new("{\ntype: note\n").unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let raw = unsafe { selagraph_fmt(source.as_ptr()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { selagraph_string_free(raw) };
        assert!(
            text.starts_with("{\"ok\":false,\"diagnostics\":[{\"code\":\"SG-Lex-002\""),
            "got {text}"
        );
    }

    #[test]
    fn a_null_format_source_is_null() {
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_fmt(std::ptr::null()) }.is_null());
    }

    #[test]
    fn a_test_runs_the_conformance_suite() {
        let suite = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../testsuite");
        let source = CString::new(suite.to_str().unwrap()).unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let raw = unsafe { selagraph_test(source.as_ptr()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { selagraph_string_free(raw) };
        assert!(text.starts_with("{\"ok\":true,\"passed\":"), "got {text}");
        assert!(text.contains("\"failed\":0"), "got {text}");
        assert!(text.contains("\"failures\":[]"), "got {text}");
    }

    #[test]
    fn a_test_reports_a_directory_that_is_not_a_suite() {
        let directory =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../testsuite/samples");
        let source = CString::new(directory.to_str().unwrap()).unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let raw = unsafe { selagraph_test(source.as_ptr()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { selagraph_string_free(raw) };
        assert!(text.starts_with("{\"ok\":false,\"error\":"), "got {text}");
    }

    #[test]
    fn a_null_suite_directory_is_null() {
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_test(std::ptr::null()) }.is_null());
    }

    #[test]
    fn test_files_runs_a_suite_given_in_memory() {
        let _guard = VFS_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut files = std::collections::BTreeMap::new();
        files.insert(
            "cases/core-1/probe.yaml".to_string(),
            "cases:\n  - id: core-1/probe/001\n    clause: core-1#heading\n    kind: read\n    input: |\n      ~~ Scope\n      type: iso-standard.section.scope\n    expect:\n      node: iso-standard.section.scope\n      title: Scope\n".to_string(),
        );
        let source = CString::new(serde_json::to_string(&files).unwrap()).unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let raw = unsafe { selagraph_test_files(source.as_ptr()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { selagraph_string_free(raw) };
        assert!(text.starts_with("{\"ok\":true,\"passed\":1"), "got {text}");
        assert!(text.contains("\"failed\":0"), "got {text}");
    }

    #[test]
    fn test_files_rejects_text_that_is_not_a_json_object() {
        let source = CString::new("not json").unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let raw = unsafe { selagraph_test_files(source.as_ptr()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { selagraph_string_free(raw) };
        assert!(text.starts_with("{\"ok\":false,\"error\":"), "got {text}");
    }

    #[test]
    fn a_null_test_files_is_null() {
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_test_files(std::ptr::null()) }.is_null());
    }

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(json_string("a \"b\"\n"), "\"a \\\"b\\\"\\n\"");
    }

    const MODEL: &str = "lml \"1.0\"\n\nprofile m {\n  projection card { target: \"html\" }\n  projection data { target: \"json\" }\n}\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n    attribute note, String { default: \"none\" }\n  }\n}\n";
    const MODEL_SOURCE: &str =
        "use m from \"models/m.selm\"\n\n~~ Scope\n\ntype: m.sample\nmass: 2.5 µg\n";

    #[test]
    fn the_installed_files_resolve_model_imports_matrix_describe_and_materialize() {
        let _guard = VFS_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let files_json =
            CString::new(serde_json::json!({ "models/m.selm": MODEL }).to_string()).unwrap();
        // SAFETY: both are valid null-terminated strings; the results are freed.
        let installed = take(unsafe { selagraph_install_files(files_json.as_ptr()) });
        assert_eq!(installed, "{\"ok\":true,\"files\":1}");

        let source = CString::new(MODEL_SOURCE).unwrap();
        let matrix: serde_json::Value =
            serde_json::from_str(&take(unsafe { selagraph_matrix(source.as_ptr()) })).unwrap();
        assert_eq!(
            matrix,
            serde_json::json!({
                "ok": true,
                "matrix": [
                    {"type": "m.sample", "model": "m", "projection": "card", "target": "html", "served": true},
                    {"type": "m.sample", "model": "m", "projection": "data", "target": "json", "served": true}
                ]
            })
        );

        let type_value = CString::new("m.sample").unwrap();
        let description: serde_json::Value = serde_json::from_str(&take(unsafe {
            selagraph_describe(type_value.as_ptr(), source.as_ptr())
        }))
        .unwrap();
        assert_eq!(description["ok"], true);
        assert_eq!(description["description"]["class"], "Sample");
        assert_eq!(
            description["description"]["slots"],
            serde_json::json!(["mass", "note"])
        );
        assert_eq!(
            description["description"]["slot-details"]["mass"]["required"],
            true
        );

        let format = CString::new("json").unwrap();
        let materialized: serde_json::Value = serde_json::from_str(&take(unsafe {
            selagraph_materialize(source.as_ptr(), format.as_ptr())
        }))
        .unwrap();
        assert_eq!(materialized["ok"], true);
        let text = materialized["instances"][0]["text"].as_str().unwrap();
        assert!(text.contains("\"note\":\"none\""), "{text}");

        let empty = CString::new("{}").unwrap();
        let cleared = take(unsafe { selagraph_install_files(empty.as_ptr()) });
        assert_eq!(cleared, "{\"ok\":true,\"files\":0}");
        // With the map cleared the import no longer resolves.
        let missing: serde_json::Value =
            serde_json::from_str(&take(unsafe { selagraph_matrix(source.as_ptr()) })).unwrap();
        assert_eq!(missing["ok"], false);
        assert_eq!(missing["diagnostics"][0]["code"], "SG-IO-001");
    }

    #[test]
    fn install_files_rejects_text_that_is_not_a_json_object() {
        let source = CString::new("not json").unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let text = take(unsafe { selagraph_install_files(source.as_ptr()) });
        assert!(text.starts_with("{\"ok\":false,\"error\":"), "got {text}");
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_install_files(std::ptr::null()) }.is_null());
    }

    #[test]
    fn describe_and_types_answer_from_the_builtin_vocabulary() {
        let type_value = CString::new("rice.sample").unwrap();
        // SAFETY: the type is null-terminated; null selects the built-in vocabulary.
        let description: serde_json::Value = serde_json::from_str(&take(unsafe {
            selagraph_describe(type_value.as_ptr(), std::ptr::null())
        }))
        .unwrap();
        assert_eq!(description["ok"], true);
        assert_eq!(description["description"]["class"], "Sample");
        assert_eq!(
            description["description"]["slots"],
            serde_json::json!(["mass", "moisture", "origin", "tags"])
        );

        // SAFETY: null selects the built-in vocabulary.
        let types: serde_json::Value =
            serde_json::from_str(&take(unsafe { selagraph_types(std::ptr::null()) })).unwrap();
        assert_eq!(
            types,
            serde_json::json!({
                "ok": true,
                "types": ["annotation.annotation-section", "annotation.entry", "annotation.hierarchy", "annotation.marker", "annotation.reference", "annotation.registry", "annotation.section", "annotation.text", "annotation.text-block", "cham.annotation", "cham.annotation-section", "cham.book", "cham.frontmatter", "cham.marker", "cham.part", "cham.piece", "cham.reference", "cham.registry", "cham.subordinate", "cham.text-block", "diagram.diagram", "diagram.edge", "diagram.node", "gml.feature", "gml.geometry", "matrix.symbol", "primmel.conformance-test", "primmel.evidence", "primmel.form", "primmel.limit", "primmel.passport", "primmel.process", "primmel.profile", "primmel.requirement", "primmel.state-machine", "primmel.subject", "primmel.verdict", "raster.image", "rice.definition", "rice.note", "rice.sample", "selm.annotation", "selm.assertion", "selm.class", "selm.config", "selm.config-option", "selm.content-model", "selm.data", "selm.evaluation", "selm.function", "selm.meta", "selm.meta-slot", "selm.node", "selm.param", "selm.profile", "selm.profile-block", "selm.projection", "selm.region", "selm.rule", "selm.security", "selm.shorthand", "selm.slot", "selm.surface", "selm.surface-member", "selm.template", "selm.view", "vector.graphic", "vector.path", "vector.shape", "visual.value"]
            })
        );

        let document = CString::new("~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
        // SAFETY: the document is null-terminated.
        let document_types: serde_json::Value =
            serde_json::from_str(&take(unsafe { selagraph_types(document.as_ptr()) })).unwrap();
        assert_eq!(
            document_types,
            serde_json::json!({
                "ok": true,
                "types": ["iso-standard.section.scope"]
            })
        );
        // SAFETY: null arguments are admitted and return null.
        assert!(unsafe { selagraph_describe(std::ptr::null(), std::ptr::null()) }.is_null());
        // SAFETY: the type is null-terminated; null selects the built-in vocabulary.
        let builtin = take(unsafe { selagraph_describe(type_value.as_ptr(), std::ptr::null()) });
        assert!(
            builtin.starts_with("{\"ok\":true,\"description\":"),
            "{builtin}"
        );
    }

    #[test]
    fn a_round_trip_reports_lossless_and_the_diagnostics_of_a_broken_document() {
        let source =
            CString::new("~~   Scope\ntype:iso-standard.section.scope\n\nBody.\n").unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let lossless: serde_json::Value =
            serde_json::from_str(&take(unsafe { selagraph_round_trip(source.as_ptr()) })).unwrap();
        assert_eq!(
            lossless,
            serde_json::json!({"ok": true, "lossless": true, "differences": []})
        );

        let broken = CString::new("{\ntype: note\n").unwrap();
        // SAFETY: `broken` is a valid null-terminated string; the result is freed.
        let failed: serde_json::Value =
            serde_json::from_str(&take(unsafe { selagraph_round_trip(broken.as_ptr()) })).unwrap();
        assert_eq!(failed["ok"], false);
        assert_eq!(failed["diagnostics"][0]["code"], "SG-Lex-002");
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_round_trip(std::ptr::null()) }.is_null());
    }

    #[test]
    fn diagnostics_reports_parse_static_and_evaluation_diagnostics() {
        let clean = CString::new("~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
        // SAFETY: `clean` is a valid null-terminated string; the result is freed.
        assert_eq!(
            take(unsafe { selagraph_diagnostics(clean.as_ptr()) }),
            "{\"ok\":true,\"diagnostics\":[]}"
        );

        let broken = CString::new("{\ntype: note\n").unwrap();
        // SAFETY: `broken` is a valid null-terminated string; the result is freed.
        let value: serde_json::Value =
            serde_json::from_str(&take(unsafe { selagraph_diagnostics(broken.as_ptr()) })).unwrap();
        assert_eq!(value["ok"], false);
        assert_eq!(value["diagnostics"][0]["code"], "SG-Lex-002");

        let static_error =
            CString::new("~~ Scope\ntype: iso-standard.section.scope\n\nValue: = \"a\" + 1\n")
                .unwrap();
        // SAFETY: `static_error` is a valid null-terminated string; the result is freed.
        let value: serde_json::Value = serde_json::from_str(&take(unsafe {
            selagraph_diagnostics(static_error.as_ptr())
        }))
        .unwrap();
        assert_eq!(value["diagnostics"][0]["code"], "SG-Type-001");

        let assertion = CString::new(
            "~~ Scope\ntype: iso-standard.section.scope\n\nassert count(sections) == 0\n",
        )
        .unwrap();
        // SAFETY: `assertion` is a valid null-terminated string; the result is freed.
        let value: serde_json::Value =
            serde_json::from_str(&take(unsafe { selagraph_diagnostics(assertion.as_ptr()) }))
                .unwrap();
        assert_eq!(value["diagnostics"][0]["code"], "SG-Eval-002");
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_diagnostics(std::ptr::null()) }.is_null());
    }

    #[test]
    fn a_matrix_of_a_document_without_model_declarations_is_empty() {
        let source = CString::new("~~ Scope\n\nBody.\n").unwrap();
        // SAFETY: `source` is a valid null-terminated string; the result is freed.
        let matrix: serde_json::Value =
            serde_json::from_str(&take(unsafe { selagraph_matrix(source.as_ptr()) })).unwrap();
        assert_eq!(matrix, serde_json::json!({"ok": true, "matrix": []}));
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_matrix(std::ptr::null()) }.is_null());
    }

    fn parsed(raw: *mut c_char) -> serde_json::Value {
        serde_json::from_str(&take(raw)).expect("the engine result is JSON")
    }

    fn decode_hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&text[index..index + 2], 16).expect("hex"))
            .collect()
    }

    #[test]
    fn a_diff_reports_equal_and_changed_graphs() {
        let left =
            CString::new("{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n")
                .unwrap();
        // SAFETY: both are valid null-terminated strings; the result is freed.
        let equal = parsed(unsafe { selagraph_diff(left.as_ptr(), left.as_ptr()) });
        assert_eq!(
            equal,
            serde_json::json!({"ok": true, "equal": true, "diff": []})
        );

        let right = CString::new("{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n")
            .unwrap();
        // SAFETY: both are valid null-terminated strings; the result is freed.
        let changed = parsed(unsafe { selagraph_diff(left.as_ptr(), right.as_ptr()) });
        assert_eq!(changed["ok"], true);
        assert_eq!(changed["equal"], false);
        assert_eq!(changed["diff"][0]["kind"], "slot-changed");
        assert_eq!(changed["diff"][0]["target"], "document.#clause-7");
        assert_eq!(changed["diff"][0]["slot"], "obligation");
        assert_eq!(changed["diff"][0]["from"], "recommended");
        assert_eq!(changed["diff"][0]["to"], "normative");

        let broken = CString::new("{\ntype: note\n").unwrap();
        // SAFETY: both are valid null-terminated strings; the result is freed.
        let diagnosed = parsed(unsafe { selagraph_diff(left.as_ptr(), broken.as_ptr()) });
        assert_eq!(diagnosed["ok"], false);
        assert_eq!(diagnosed["diagnostics"][0]["code"], "SG-Lex-002");
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_diff(std::ptr::null(), left.as_ptr()) }.is_null());
    }

    #[test]
    fn a_merge_resolves_or_reports_conflicts() {
        let base =
            CString::new("{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n")
                .unwrap();
        let ours = CString::new("{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n")
            .unwrap();
        let theirs =
            CString::new("{\ntype: probe.clause\nid: clause-7\nobligation: may\n}\n").unwrap();

        // A one-sided change applies cleanly.
        // SAFETY: all are valid null-terminated strings; the result is freed.
        let clean = parsed(unsafe {
            selagraph_merge(
                base.as_ptr(),
                ours.as_ptr(),
                base.as_ptr(),
                std::ptr::null(),
            )
        });
        assert_eq!(clean["ok"], true);
        assert_eq!(clean["conflicts"], serde_json::json!([]));
        assert!(clean["text"].as_str().unwrap().contains("normative"));
        assert_eq!(
            clean["document"]["content"][0]["slots"]["obligation"],
            "normative"
        );

        // Both sides changed the same slot: a conflict with both sides.
        // SAFETY: all are valid null-terminated strings; the result is freed.
        let conflicted = parsed(unsafe {
            selagraph_merge(
                base.as_ptr(),
                ours.as_ptr(),
                theirs.as_ptr(),
                std::ptr::null(),
            )
        });
        assert_eq!(conflicted["ok"], false);
        assert_eq!(conflicted["diagnostics"][0]["code"], "SG-Diff-002");
        assert_eq!(conflicted["conflicts"][0]["id"], "conflict-1");
        assert_eq!(conflicted["conflicts"][0]["target"], "document.#clause-7");
        assert_eq!(conflicted["conflicts"][0]["slot"], "obligation");
        assert_eq!(conflicted["conflicts"][0]["ours"], "normative");
        assert_eq!(conflicted["conflicts"][0]["theirs"], "may");
        assert_eq!(
            conflicted["conflicts"][0]["resolution"],
            serde_json::Value::Null
        );

        // A policy resolves the conflict and records the resolution.
        let policy = CString::new("theirs").unwrap();
        // SAFETY: all are valid null-terminated strings; the result is freed.
        let resolved = parsed(unsafe {
            selagraph_merge(
                base.as_ptr(),
                ours.as_ptr(),
                theirs.as_ptr(),
                policy.as_ptr(),
            )
        });
        assert_eq!(resolved["ok"], true);
        assert_eq!(resolved["conflicts"][0]["resolution"], "theirs");
        assert!(resolved["text"].as_str().unwrap().contains("may"));

        let unknown = CString::new("mine").unwrap();
        // SAFETY: all are valid null-terminated strings; the result is freed.
        let error = parsed(unsafe {
            selagraph_merge(
                base.as_ptr(),
                ours.as_ptr(),
                theirs.as_ptr(),
                unknown.as_ptr(),
            )
        });
        assert_eq!(error["ok"], false);
        assert!(error["error"]
            .as_str()
            .unwrap()
            .contains("unknown merge policy"));
        // SAFETY: null is admitted and returns null.
        assert!(unsafe {
            selagraph_merge(
                std::ptr::null(),
                ours.as_ptr(),
                theirs.as_ptr(),
                std::ptr::null(),
            )
        }
        .is_null());
    }

    #[test]
    fn a_review_lists_annotations_and_validates_their_state() {
        let source = CString::new(
            "review(name: ISO, date: 20170101) {\n  target: #change-1\n  state: open\n  text: A note.\n}\n",
        )
        .unwrap();
        // SAFETY: both are valid null-terminated strings; the result is freed.
        let value = parsed(unsafe { selagraph_review(std::ptr::null(), source.as_ptr()) });
        assert_eq!(value["ok"], true);
        assert_eq!(value["reviews"][0]["reviewer"], "ISO");
        assert_eq!(value["reviews"][0]["date"], "20170101");
        assert_eq!(value["reviews"][0]["target"], "#change-1");
        assert_eq!(value["reviews"][0]["state"], "open");
        assert_eq!(value["reviews"][0]["text"], "A note.");

        let invalid = CString::new(
            "{\ntype: review\nid: review-1\ntarget: #change-1\nstate: pending\ntext: A note.\n}\n",
        )
        .unwrap();
        // SAFETY: both are valid null-terminated strings; the result is freed.
        let value = parsed(unsafe { selagraph_review(std::ptr::null(), invalid.as_ptr()) });
        assert_eq!(value["ok"], false);
        assert_eq!(value["diagnostics"][0]["code"], "SG-Diff-003");
        assert_eq!(value["diagnostics"][0]["value"], "pending");
        assert_eq!(value["reviews"][0]["state"], "pending");

        // With a baseline the result also carries the diff from base to source.
        let base = CString::new("~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
        // SAFETY: both are valid null-terminated strings; the result is freed.
        let value = parsed(unsafe { selagraph_review(base.as_ptr(), source.as_ptr()) });
        assert_eq!(value["ok"], true);
        assert_eq!(value["equal"], false);
        assert!(value["diff"].is_array());
        assert!(!value["diff"].as_array().unwrap().is_empty());

        // A single document in the base position is reviewed alone.
        // SAFETY: both are valid null-terminated strings; the result is freed.
        let value = parsed(unsafe { selagraph_review(source.as_ptr(), std::ptr::null()) });
        assert_eq!(value["ok"], true);
        assert!(value.get("diff").is_none());
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_review(std::ptr::null(), std::ptr::null()) }.is_null());
    }

    #[test]
    fn a_convert_imports_and_projects_surfaces() {
        let markdown = CString::new("# Title\n\nBody.\n").unwrap();
        let from = CString::new("markdown").unwrap();
        // SAFETY: all are valid/null strings; the result is freed.
        let imported = parsed(unsafe {
            selagraph_convert(markdown.as_ptr(), from.as_ptr(), std::ptr::null())
        });
        assert_eq!(imported["ok"], true);
        assert!(!imported["text"].as_str().unwrap().is_empty());
        assert!(imported["losses"].is_array());
        assert!(imported["diagnostics"].is_array());

        let source = CString::new("~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n").unwrap();
        let sel = CString::new("sel").unwrap();
        let to = CString::new("markdown").unwrap();
        // SAFETY: all are valid null-terminated strings; the result is freed.
        let projected =
            parsed(unsafe { selagraph_convert(source.as_ptr(), sel.as_ptr(), to.as_ptr()) });
        assert_eq!(projected["ok"], true);
        assert!(projected["text"].as_str().unwrap().contains("Body"));

        let unknown = CString::new("nope").unwrap();
        // SAFETY: all are valid null-terminated strings; the result is freed.
        let error = parsed(unsafe {
            selagraph_convert(source.as_ptr(), unknown.as_ptr(), std::ptr::null())
        });
        assert_eq!(error["ok"], false);
        assert!(error["error"].as_str().unwrap().contains("unknown surface"));

        let pandoc = CString::new("pandoc-json").unwrap();
        // SAFETY: all are valid null-terminated strings; the result is freed.
        let unsupported =
            parsed(unsafe { selagraph_convert(source.as_ptr(), sel.as_ptr(), pandoc.as_ptr()) });
        assert_eq!(unsupported["ok"], false);
        assert_eq!(unsupported["diagnostics"][0]["code"], "SG-Unresolved-006");
        // SAFETY: null is admitted and returns null.
        assert!(
            unsafe { selagraph_convert(std::ptr::null(), sel.as_ptr(), to.as_ptr()) }.is_null()
        );
    }

    #[test]
    fn a_convert_and_render_support_the_interoperability_surfaces() {
        let xliff = CString::new(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xliff xmlns=\"urn:oasis:names:tc:xliff:document:2.0\" version=\"2.2\" srcLang=\"en\"><file id=\"f1\"><unit id=\"u1\" name=\"title\"><segment><source>Rice</source><target>米</target></segment></unit></file></xliff>\n",
        )
        .unwrap();
        let from = CString::new("xliff").unwrap();
        // SAFETY: all are valid/null strings; the result is freed.
        let imported =
            parsed(unsafe { selagraph_convert(xliff.as_ptr(), from.as_ptr(), std::ptr::null()) });
        assert_eq!(imported["ok"], true, "{imported}");
        let text = imported["text"].as_str().unwrap();
        assert!(text.contains("type: xliff.document"), "{text}");
        assert!(text.contains("type: xliff.unit"), "{text}");
        assert!(imported["losses"].as_array().unwrap().is_empty());

        let sel = CString::new(text).unwrap();
        let sel_surface = CString::new("sel").unwrap();
        let to = CString::new("xliff").unwrap();
        // SAFETY: all are valid/null strings; the result is freed.
        let exported =
            parsed(unsafe { selagraph_convert(sel.as_ptr(), sel_surface.as_ptr(), to.as_ptr()) });
        assert_eq!(exported["ok"], true, "{exported}");
        assert!(exported["text"].as_str().unwrap().contains("<xliff "));
        assert!(exported["text"]
            .as_str()
            .unwrap()
            .contains("<target>米</target>"));
        assert!(exported["losses"].as_array().unwrap().is_empty());

        let jats_target = CString::new("jats").unwrap();
        let scope = CString::new("~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n").unwrap();
        // SAFETY: all are valid/null strings; the result is freed.
        let rendered = parsed(unsafe {
            selagraph_render(scope.as_ptr(), jats_target.as_ptr(), std::ptr::null())
        });
        assert_eq!(rendered["ok"], true, "{rendered}");
        let output = rendered["output"].as_str().unwrap();
        assert!(output.contains("<article "), "{output}");
        assert!(rendered["losses"].is_array());
    }

    #[test]
    fn a_render_serves_options_stream_and_source_map() {
        let source = CString::new(
            "~~ Code\ntype: iso-standard.section.scope\n\n{\ntype: code\nsurface: ruby\n\nputs \"Hello\"\n}\n",
        )
        .unwrap();
        let json_target = CString::new("json").unwrap();
        // SAFETY: all are valid/null strings; the result is freed.
        let plain = parsed(unsafe {
            selagraph_render(source.as_ptr(), json_target.as_ptr(), std::ptr::null())
        });
        assert_eq!(plain["ok"], true);
        assert!(plain["output"]
            .as_str()
            .unwrap()
            .contains("iso-standard.section.scope"));
        assert_eq!(plain["losses"], serde_json::json!([]));

        let html = CString::new("html").unwrap();
        let dark = CString::new("{\"theme\":\"dark\",\"highlight\":true}").unwrap();
        // SAFETY: all are valid null-terminated strings; the result is freed.
        let styled =
            parsed(unsafe { selagraph_render(source.as_ptr(), html.as_ptr(), dark.as_ptr()) });
        let output = styled["output"].as_str().unwrap();
        assert_eq!(styled["ok"], true, "{styled}");
        assert!(output.contains("<style"), "{output}");
        assert!(output.contains("color-scheme: dark"), "{output}");
        assert!(output.contains("tok-"), "{output}");

        let stream_options =
            CString::new("{\"stream\":true,\"theme\":\"dark\",\"highlight\":true}").unwrap();
        // SAFETY: all are valid null-terminated strings; the result is freed.
        let streamed = parsed(unsafe {
            selagraph_render(source.as_ptr(), html.as_ptr(), stream_options.as_ptr())
        });
        assert_eq!(streamed["ok"], true, "{streamed}");
        assert_eq!(streamed["output"], styled["output"]);
        let chunks = streamed["chunks"].as_array().unwrap();
        assert!(!chunks.is_empty());
        assert!(chunks.iter().all(|chunk| chunk["event"].is_string()));

        let map_options = CString::new("{\"source_map\":true}").unwrap();
        // SAFETY: all are valid null-terminated strings; the result is freed.
        let mapped = parsed(unsafe {
            selagraph_render(source.as_ptr(), html.as_ptr(), map_options.as_ptr())
        });
        assert_eq!(mapped["ok"], true, "{mapped}");
        assert_eq!(mapped["source_map"]["target"], "html");
        assert!(!mapped["source_map"]["entries"]
            .as_array()
            .unwrap()
            .is_empty());

        let both = CString::new("{\"stream\":true,\"source_map\":true}").unwrap();
        // SAFETY: all are valid null-terminated strings; the result is freed.
        let error =
            parsed(unsafe { selagraph_render(source.as_ptr(), html.as_ptr(), both.as_ptr()) });
        assert_eq!(error["ok"], false);
        assert!(error["error"]
            .as_str()
            .unwrap()
            .contains("cannot be combined"));

        let unknown_option = CString::new("{\"nope\":true}").unwrap();
        let unknown_theme = CString::new("{\"theme\":\"neon\"}").unwrap();
        let unknown_target = CString::new("htmk").unwrap();
        // SAFETY: all are valid null-terminated strings; the results are freed.
        let (option_error, theme_error, target_error) = unsafe {
            (
                parsed(selagraph_render(
                    source.as_ptr(),
                    html.as_ptr(),
                    unknown_option.as_ptr(),
                )),
                parsed(selagraph_render(
                    source.as_ptr(),
                    html.as_ptr(),
                    unknown_theme.as_ptr(),
                )),
                parsed(selagraph_render(
                    source.as_ptr(),
                    unknown_target.as_ptr(),
                    std::ptr::null(),
                )),
            )
        };
        assert!(option_error["error"]
            .as_str()
            .unwrap()
            .contains("unknown render option"));
        assert!(theme_error["error"]
            .as_str()
            .unwrap()
            .contains("unknown theme"));
        assert_eq!(target_error["ok"], false);
        assert_eq!(target_error["diagnostics"][0]["code"], "SG-Unresolved-006");

        let pdf = CString::new("pdf").unwrap();
        // SAFETY: all are valid null-terminated strings; the result is freed.
        let binary =
            parsed(unsafe { selagraph_render(source.as_ptr(), pdf.as_ptr(), std::ptr::null()) });
        assert_eq!(binary["ok"], true);
        let pdf_text = binary["output"]
            .as_str()
            .expect("the PDF bytes of the sample are valid UTF-8");
        assert!(pdf_text.starts_with("%PDF-2.0"), "{pdf_text}");

        // A locale localizes diagnostics without changing their stable fields.
        let broken = CString::new("{\ntype: note\n").unwrap();
        let french = CString::new("{\"locale\":\"fr\"}").unwrap();
        // SAFETY: all are valid null-terminated strings; the results are freed.
        let (english, localized) = unsafe {
            (
                parsed(selagraph_render(
                    broken.as_ptr(),
                    json_target.as_ptr(),
                    std::ptr::null(),
                )),
                parsed(selagraph_render(
                    broken.as_ptr(),
                    json_target.as_ptr(),
                    french.as_ptr(),
                )),
            )
        };
        assert_eq!(english["diagnostics"][0]["code"], "SG-Lex-002");
        assert_eq!(localized["diagnostics"][0]["code"], "SG-Lex-002");
        assert_ne!(
            english["diagnostics"][0]["message"],
            localized["diagnostics"][0]["message"]
        );
        // SAFETY: null is admitted and returns null.
        assert!(
            unsafe { selagraph_render(std::ptr::null(), html.as_ptr(), std::ptr::null()) }
                .is_null()
        );
    }

    #[test]
    fn an_evaluate_applies_inputs_and_limits() {
        let source =
            CString::new("~~ Scope\ntype: iso-standard.section.scope\n\nvalue: = name\n").unwrap();
        let options = CString::new("{\"inputs\":{\"name\":\"World\"}}").unwrap();
        // SAFETY: both are valid null-terminated strings; the result is freed.
        let value = parsed(unsafe { selagraph_evaluate(source.as_ptr(), options.as_ptr()) });
        assert_eq!(value["ok"], true, "{value}");
        assert!(value["graph"].to_string().contains("World"), "{value}");

        let source =
            CString::new("~~ Scope\ntype: iso-standard.section.scope\n\n{ count(sections) }\n")
                .unwrap();
        let options = CString::new("{\"limits\":{\"steps\":1}}").unwrap();
        // SAFETY: both are valid null-terminated strings; the result is freed.
        let value = parsed(unsafe { selagraph_evaluate(source.as_ptr(), options.as_ptr()) });
        assert_eq!(value["ok"], false);
        assert_eq!(value["diagnostics"][0]["code"], "SG-Eval-001");

        let bad = CString::new("{\"nope\":true}").unwrap();
        // SAFETY: both are valid null-terminated strings; the result is freed.
        let value = parsed(unsafe { selagraph_evaluate(source.as_ptr(), bad.as_ptr()) });
        assert_eq!(value["ok"], false);
        assert!(value["error"]
            .as_str()
            .unwrap()
            .contains("unknown evaluate option"));
    }

    #[test]
    fn protect_and_verify_chain_use_security_options() {
        let muted = CString::new(
            "{\ntype: draft-note\nid: note-1\nsecurity.muted: true\n\nThe note is preserved and produces no output.\n}\n",
        )
        .unwrap();
        // SAFETY: the source is valid and the result is freed.
        let value = parsed(unsafe { selagraph_protect(muted.as_ptr(), std::ptr::null()) });
        assert_eq!(value["ok"], true, "{value}");
        assert_eq!(value["classifications"]["document"], "public");
        assert_eq!(value["anchors"], serde_json::json!([]));
        let muted_map = value["muted"].as_object().unwrap();
        assert_eq!(muted_map.len(), 1);
        assert_eq!(
            muted_map.values().next().unwrap().as_str().unwrap().len(),
            64
        );
        assert!(!value["output"].as_str().unwrap().contains("preserved"));

        let protected = CString::new(
            "security.cert {\n  name: alice\n  sha3-256: \"…\"\n}\n\n{\ntype: clause\nid: clause-1\nclassification: confidential\nsecurity.protected {\n  recipients: [alice]\n  algorithm: aes-256-gcm\n}\n\nThe moisture content shall not exceed 15 %.\n}\n",
        )
        .unwrap();
        let options = CString::new(
            "{\"holder\":\"alice\",\"capabilities\":{\"reader\":[\"alice\"]},\"keys\":{\"alice\":\"correct horse battery staple\"},\"now\":\"2026-01-01\"}",
        )
        .unwrap();
        // SAFETY: both are valid null-terminated strings; the result is freed.
        let value = parsed(unsafe { selagraph_protect(protected.as_ptr(), options.as_ptr()) });
        assert_eq!(value["ok"], true, "{value}");
        assert!(value["protected"]
            .as_array()
            .unwrap()
            .iter()
            .any(|path| path.as_str().unwrap().ends_with("#clause-1")));
        assert!(!value["output"].as_str().unwrap().contains("moisture"));

        // Without key material the protection reports SG-Security-011.
        // SAFETY: the source is valid and the result is freed.
        let missing = parsed(unsafe { selagraph_protect(protected.as_ptr(), std::ptr::null()) });
        assert_eq!(missing["ok"], false);
        assert_eq!(missing["diagnostics"][0]["code"], "SG-Security-011");

        let bad = CString::new("{\"view\":\"full\"}").unwrap();
        // SAFETY: both are valid null-terminated strings; the result is freed.
        let error = parsed(unsafe { selagraph_protect(muted.as_ptr(), bad.as_ptr()) });
        assert_eq!(error["ok"], false);
        assert!(error["error"]
            .as_str()
            .unwrap()
            .contains("unknown protect option"));

        let plain = CString::new("~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
        // SAFETY: the source is valid and the result is freed.
        let verified = parsed(unsafe { selagraph_verify_chain(plain.as_ptr(), std::ptr::null()) });
        assert_eq!(verified, serde_json::json!({"ok": true, "anchors": []}));

        let anchored = CString::new(
            "security.cert {\n  name: alice\n  sha3-256: \"0000000000000000000000000000000000000000000000000000000000000000\"\n}\n\n{\ntype: clause\nid: clause-1\n\nAnchored clause.\n}\n\nsecurity.chain-anchor {\n  id: anchor-1\n  parents: []\n  signer: alice\n  timestamp: 2026-12-27T10:00:00Z\n  payload-hash: \"sha3-256:0000000000000000000000000000000000000000000000000000000000000000\"\n  signature: \"ml-dsa:00\"\n}\n",
        )
        .unwrap();
        // SAFETY: the source is valid and the result is freed.
        let failed = parsed(unsafe { selagraph_verify_chain(anchored.as_ptr(), std::ptr::null()) });
        assert_eq!(failed["ok"], false);
        assert_eq!(failed["diagnostics"][0]["code"], "SG-Security-007");
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_protect(std::ptr::null(), std::ptr::null()) }.is_null());
    }

    #[test]
    fn a_lock_resolves_imports_in_memory() {
        let _guard = VFS_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let files_json =
            CString::new(serde_json::json!({ "models/m.selm": MODEL }).to_string()).unwrap();
        // SAFETY: the source is valid and the result is freed.
        let installed = take(unsafe { selagraph_install_files(files_json.as_ptr()) });
        assert_eq!(installed, "{\"ok\":true,\"files\":1}");

        let source = CString::new(MODEL_SOURCE).unwrap();
        // SAFETY: the source is valid and the result is freed.
        let value = parsed(unsafe { selagraph_lock(source.as_ptr()) });
        assert_eq!(value["ok"], true, "{value}");
        assert_eq!(value["entries"]["m"]["version"], "0.0.0");
        assert_eq!(value["entries"]["m"]["location"], "models/m.selm");
        assert_eq!(
            value["entries"]["m"]["checksum"],
            selagraph::registry::checksum_of(MODEL.as_bytes())
        );
        let lock = value["lock"].as_str().unwrap();
        assert!(lock.contains("m:"), "{lock}");
        assert!(lock.contains("location: models/m.selm"), "{lock}");
        assert!(lock.contains("sha3-256:"), "{lock}");

        let empty = CString::new("~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
        // SAFETY: the source is valid and the result is freed.
        let value = parsed(unsafe { selagraph_lock(empty.as_ptr()) });
        assert_eq!(value["ok"], true);
        assert_eq!(value["entries"], serde_json::json!({}));

        let clear = CString::new("{}").unwrap();
        // SAFETY: the map is valid and the result is freed.
        let _ = take(unsafe { selagraph_install_files(clear.as_ptr()) });
        // SAFETY: the source is valid and the result is freed.
        let missing = parsed(unsafe { selagraph_lock(source.as_ptr()) });
        assert_eq!(missing["ok"], false);
        assert!(
            missing["diagnostics"][0]["code"]
                .as_str()
                .unwrap()
                .starts_with("SG-IO-00"),
            "{missing}"
        );
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_lock(std::ptr::null()) }.is_null());
    }
    #[test]
    fn the_lml_interchange_verbs_return_canonical_reports() {
        let lml =
            CString::new("lml \"1.0\"\n\nclass Sample {\n  attribute name, String\n}\n").unwrap();
        // SAFETY: the source is valid and the result is freed.
        let value = parsed(unsafe { selagraph_import_lml(lml.as_ptr()) });
        assert_eq!(value["ok"], true, "{value}");
        assert_eq!(value["fixed_point"], true, "{value}");
        assert!(
            value["canonical"]
                .as_str()
                .unwrap()
                .contains("class Sample"),
            "{value}"
        );
        // SAFETY: the source is valid and the result is freed.
        let round_trip = parsed(unsafe { selagraph_lml_round_trip(lml.as_ptr()) });
        assert_eq!(round_trip["ok"], true, "{round_trip}");
        assert_eq!(round_trip["graph_preserved"], true, "{round_trip}");

        let document = CString::new("~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
        // SAFETY: the source is valid and the result is freed.
        let exported = parsed(unsafe { selagraph_export_lml(document.as_ptr()) });
        assert_eq!(exported["ok"], true, "{exported}");
        assert_eq!(exported["fixed_point"], true, "{exported}");
        assert!(
            exported["output"]
                .as_str()
                .unwrap()
                .contains("iso-standard.section.scope"),
            "{exported}"
        );
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_import_lml(std::ptr::null()) }.is_null());
    }

    #[test]
    fn the_profile_verbs_inspect_and_validate_the_builtin_profiles() {
        let name = CString::new("selm").unwrap();
        // SAFETY: the name is valid and the result is freed.
        let info = parsed(unsafe { selagraph_profile_info(name.as_ptr()) });
        assert_eq!(info["ok"], true, "{info}");
        assert_eq!(info["profile"]["namespace"], "selm", "{info}");
        assert!(info["model_lml"].as_str().unwrap().contains("class Region"));

        let unknown = CString::new("nope").unwrap();
        // SAFETY: the name is valid and the result is freed.
        let missing = parsed(unsafe { selagraph_profile_info(unknown.as_ptr()) });
        assert_eq!(missing["ok"], false, "{missing}");
        assert_eq!(missing["diagnostics"][0]["code"], "SG-Profile-003");

        let manifest = CString::new(
            "lml \"1.0\"\n\nselm::Profile {\n  name = \"selm\"\n  version = \"1.0\"\n  namespace = \"selm\"\n  uri = \"https://www.selagraph.org/ns/selm#\"\n  evaluator = \"selagraph\"\n  constructs = [\"region\"]\n}\n",
        )
        .unwrap();
        // SAFETY: the source is valid and the result is freed.
        let valid = parsed(unsafe { selagraph_profile_validate(manifest.as_ptr()) });
        assert_eq!(valid["ok"], true, "{valid}");
        assert_eq!(valid["manifest"]["namespace"], "selm", "{valid}");
    }

    #[test]
    fn the_evaluator_verb_reports_degraded_when_no_evaluator_is_configured() {
        let source =
            CString::new("lml \"1.0\"\n\nprimmel::Requirement \"r1\" {\n  title = \"x\"\n}\n")
                .unwrap();
        let options =
            CString::new("{\"query\":\"check\",\"provider\":\"external:unconfigured\"}").unwrap();
        // SAFETY: both are valid and the result is freed.
        let outcome =
            parsed(unsafe { selagraph_evaluator_check(source.as_ptr(), options.as_ptr()) });
        assert_eq!(outcome["ok"], false, "{outcome}");
        assert_eq!(outcome["status"], "degraded", "{outcome}");
        assert_eq!(outcome["results"], serde_json::Value::Null);
        assert_eq!(outcome["diagnostics"][0]["code"], "SG-Evaluator-001");
        // SAFETY: null options are admitted.
        let defaults =
            parsed(unsafe { selagraph_evaluator_check(source.as_ptr(), std::ptr::null()) });
        assert!(defaults["provider"].as_str().is_some(), "{defaults}");
    }
    struct RegistryTestServer {
        base: String,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl RegistryTestServer {
        fn start(routes: std::collections::BTreeMap<String, Vec<u8>>) -> Self {
            use std::io::{Read, Write};
            use std::net::TcpListener;
            use std::sync::atomic::{AtomicBool, Ordering};
            use std::sync::{Arc, Mutex};
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            listener.set_nonblocking(true).unwrap();
            let routes = Arc::new(Mutex::new(routes));
            let stop = Arc::new(AtomicBool::new(false));
            let thread_routes = Arc::clone(&routes);
            let thread_stop = Arc::clone(&stop);
            let handle = std::thread::spawn(move || loop {
                if thread_stop.load(Ordering::SeqCst) {
                    return;
                }
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                        let mut buffer = [0u8; 4096];
                        let read = stream.read(&mut buffer).unwrap_or(0);
                        let request = String::from_utf8_lossy(&buffer[..read]);
                        let path = request
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/")
                            .to_string();
                        let body = thread_routes.lock().unwrap().get(&path).cloned();
                        let response = match body {
                            Some(body) => {
                                let mut out = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                )
                                .into_bytes();
                                out.extend_from_slice(&body);
                                out
                            }
                            None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                        };
                        let _ = stream.write_all(&response);
                        let _ = stream.flush();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                    Err(_) => return,
                }
            });
            Self {
                base: format!("http://{address}"),
                stop,
                handle: Some(handle),
            }
        }

        fn stop(&mut self) {
            use std::sync::atomic::Ordering;
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    impl Drop for RegistryTestServer {
        fn drop(&mut self) {
            self.stop();
        }
    }

    #[test]
    fn the_registry_verbs_resolve_verify_and_cache_models() {
        let root = std::env::temp_dir().join(format!(
            "selagraph-ffi-registry-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = root.join("cache");
        let local = root.join("local");
        std::fs::create_dir_all(local.join("m/1.0.0")).unwrap();
        let model = "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n  }\n}\n// 1.0.0\n";
        std::fs::write(local.join("m/1.0.0/model.selm"), model).unwrap();
        let checksum = selagraph::registry::checksum_of(model.as_bytes());
        let index = format!(
            "registry: test\nmodels:\n- module: m\n  version: \"1.0.0\"\n  checksum: {checksum}\n  path: registry/m/1.0.0/model.selm\n"
        );
        std::fs::write(local.join("index.yaml"), &index).unwrap();

        let local_request = serde_json::json!({
            "module": "m",
            "constraint": "1",
            "base": root.display().to_string(),
            "registry": local.display().to_string()
        });
        let local_request = CString::new(local_request.to_string()).unwrap();
        // SAFETY: the request is valid UTF-8 and the result is freed.
        let resolved = parsed(unsafe { selagraph_registry_resolve(local_request.as_ptr()) });
        assert_eq!(resolved["ok"], true, "{resolved}");
        assert_eq!(resolved["source"], "local-registry", "{resolved}");
        assert_eq!(resolved["version"], "1.0.0", "{resolved}");
        assert_eq!(resolved["checksum"], checksum.as_str(), "{resolved}");
        assert_eq!(resolved["transparency"], "absent", "{resolved}");

        let verify_request = serde_json::json!({
            "module": "m",
            "base": root.display().to_string(),
            "registry": local.display().to_string()
        });
        let verify_request = CString::new(verify_request.to_string()).unwrap();
        // SAFETY: the request is valid UTF-8 and the result is freed.
        let verified = parsed(unsafe { selagraph_registry_verify(verify_request.as_ptr()) });
        assert_eq!(verified["ok"], true, "{verified}");
        assert_eq!(verified["verification"]["entries"], 1, "{verified}");
        assert_eq!(
            verified["verification"]["checksum"],
            checksum.as_str(),
            "{verified}"
        );

        // Remote lookup through the C ABI: fetch index and model, cache by
        // content address, then resolve offline from the cache.
        let mut routes = std::collections::BTreeMap::new();
        routes.insert("/index.yaml".to_string(), index.into_bytes());
        routes.insert("/m/1.0.0/model.selm".to_string(), model.as_bytes().to_vec());
        let mut server = RegistryTestServer::start(routes);
        let remote_request = serde_json::json!({
            "module": "m",
            "constraint": "1",
            "base": root.display().to_string(),
            "registry_url": server.base.clone(),
            "cache_dir": cache.display().to_string()
        });
        let remote_request = CString::new(remote_request.to_string()).unwrap();
        // SAFETY: the request is valid UTF-8 and the result is freed.
        let remote = parsed(unsafe { selagraph_registry_resolve(remote_request.as_ptr()) });
        assert_eq!(remote["ok"], true, "{remote}");
        assert_eq!(remote["source"], "remote", "{remote}");
        assert_eq!(remote["cached"], false, "{remote}");
        assert_eq!(remote["checksum"], checksum.as_str(), "{remote}");
        let cached_path = cache
            .join("sha3-256")
            .join(checksum.trim_start_matches("sha3-256:"));
        assert!(cached_path.is_file(), "the verified model is cached");

        server.stop();
        let offline_request = serde_json::json!({
            "module": "m",
            "constraint": "1",
            "base": root.display().to_string(),
            "registry_url": server.base.clone(),
            "cache_dir": cache.display().to_string(),
            "offline": true
        });
        let offline_request = CString::new(offline_request.to_string()).unwrap();
        // SAFETY: the request is valid UTF-8 and the result is freed.
        let offline = parsed(unsafe { selagraph_registry_resolve(offline_request.as_ptr()) });
        assert_eq!(offline["ok"], true, "{offline}");
        assert_eq!(offline["source"], "cache", "{offline}");
        assert_eq!(offline["cached"], true, "{offline}");
        assert_eq!(offline["checksum"], checksum.as_str(), "{offline}");

        let cache_request =
            CString::new(serde_json::json!({"cache_dir": cache.display().to_string()}).to_string())
                .unwrap();
        // SAFETY: the request is valid UTF-8 and the result is freed.
        let cache_report = parsed(unsafe { selagraph_registry_cache(cache_request.as_ptr()) });
        assert_eq!(cache_report["ok"], true, "{cache_report}");
        assert_eq!(
            cache_report["cache"]["entries"].as_array().unwrap().len(),
            1,
            "{cache_report}"
        );
        // SAFETY: null is admitted for the cache report (environment defaults).
        let default_cache = parsed(unsafe { selagraph_registry_cache(std::ptr::null()) });
        assert!(default_cache["cache"].is_object(), "{default_cache}");

        // `selagraph_lock_options` carries the registry options for the lock.
        let source = CString::new("use m@1\n\n~~ Scope\ntype: m.sample\nmass: 2.5 µg\n").unwrap();
        let options =
            CString::new(serde_json::json!({"registry": local.display().to_string()}).to_string())
                .unwrap();
        // SAFETY: both strings are valid and the result is freed.
        let locked = parsed(unsafe { selagraph_lock_options(source.as_ptr(), options.as_ptr()) });
        assert_eq!(locked["ok"], true, "{locked}");
        assert_eq!(locked["entries"]["m"]["version"], "1.0.0", "{locked}");
        assert_eq!(
            locked["entries"]["m"]["checksum"],
            checksum.as_str(),
            "{locked}"
        );

        let unknown = CString::new("{\"nope\": true}").unwrap();
        // SAFETY: the request is valid UTF-8 and the result is freed.
        let error = parsed(unsafe { selagraph_registry_resolve(unknown.as_ptr()) });
        assert_eq!(error["ok"], false, "{error}");
        assert!(
            error["error"].as_str().unwrap().contains("unknown"),
            "{error}"
        );
        // SAFETY: null is admitted and returns null.
        assert!(unsafe { selagraph_registry_resolve(std::ptr::null()) }.is_null());
        assert!(unsafe { selagraph_registry_verify(std::ptr::null()) }.is_null());
        let _ = std::fs::remove_dir_all(&root);
    }
}
