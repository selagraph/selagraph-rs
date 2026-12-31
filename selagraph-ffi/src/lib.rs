//! The C ABI of the Selagraph engine.
//!
//! Every runtime binds to the engine through this cdylib: Ruby, Python and the
//! other bindings load `libselagraph` and call the functions of
//! `include/selagraph.h`. The ABI is register-once with batch results: a caller
//! passes a document, receives a JSON result and frees it. No runtime
//! re-implements a rule of the language — Rust-first.
//!
//! The ABI is tracked in selagraph/selagraph#15. Today it exposes the engine
//! version, the parse, check, evaluate, project and format entry points, and
//! the conformance runner (the verbs of Selagraph G5, *The toolchain*).

use std::collections::BTreeMap;
use std::ffi::{c_char, CStr, CString};
use std::path::{Path, PathBuf};

use selagraph::core::Diagnostic;

/// The base directory the C ABI resolves relative model imports against: the
/// working directory. On targets without a filesystem (the wasm build) the
/// files installed with [`selagraph_install_files`] are what the working
/// directory holds.
const WORKING_BASE: &str = "";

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
/// `options_json` reserves the evaluation options; pass null. Returns
/// `{"ok":true,"graph":{…}}` or `{"ok":false,"diagnostics":[…]}`, or null
/// when `source` is null or not valid UTF-8.
///
/// # Safety
///
/// `source` must be a valid, null-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn selagraph_evaluate(
    source: *const c_char,
    _options_json: *const c_char,
) -> *mut c_char {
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
            Ok(evaluated) => format!(
                "{{\"ok\":true,\"graph\":{}}}",
                selagraph::projections::to_json(&evaluated)
            ),
            Err(diagnostics) => diagnostics_result(&diagnostics),
        },
    };
    match CString::new(result) {
        Ok(text) => text.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Project a Selagraph document to a target (`json` today).
///
/// Returns `{"ok":true,"output":"…"}` — the projected text — or
/// `{"ok":false,"diagnostics":[…]}`, or null when `source` or `target` is
/// null or not valid UTF-8.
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
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(output) => format!("{{\"ok\":true,\"output\":{}}}", json_string(&output)),
                    Err(_) => return std::ptr::null_mut(),
                },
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
/// Returns `{"ok":true,"matrix":[{"type","model","projection","target"},…]}`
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
                    });
                    if let Some(description) = row.description {
                        entry["description"] = serde_json::Value::String(description);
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
    format!(
        "{{\"code\":{},\"path\":{}{slot}{value},\"message\":{}}}",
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
                    {"type": "m.sample", "model": "m", "projection": "card", "target": "html"},
                    {"type": "m.sample", "model": "m", "projection": "data", "target": "json"}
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
                "types": ["annotation.annotation-section", "annotation.entry", "annotation.hierarchy", "annotation.marker", "annotation.reference", "annotation.registry", "annotation.section", "annotation.text", "annotation.text-block", "cham.annotation", "cham.annotation-section", "cham.book", "cham.frontmatter", "cham.marker", "cham.part", "cham.piece", "cham.reference", "cham.registry", "cham.text-block", "rice.definition", "rice.note", "rice.sample"]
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
}
