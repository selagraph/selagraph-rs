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

use std::ffi::{c_char, CStr, CString};

use selagraph::core::Diagnostic;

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
    let result = match selagraph::parser::parse(text) {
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
    let result = match selagraph::parser::parse(text) {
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
    let result = match selagraph::parser::parse(text) {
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
    let result = match selagraph::parser::parse(text) {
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
    let result = match selagraph::parser::parse(text) {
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
    let result = match selagraph::fmt::format(text) {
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
}
