//! The Selagraph language server (Selagraph G5, *The language server*).
//!
//! The server speaks the Language Server Protocol over stdin and stdout on
//! the same engine as the command line: the sealed parser artifact, the same
//! formatter and the same model imports. A diagnostic in the editor is a
//! diagnostic of the engine.
//!
//! The messages of published diagnostics are localized: `initialize` reads a
//! `locale` setting (`params.locale`, `params.initializationOptions.locale`
//! or `params.settings.locale`) and `workspace/didChangeConfiguration`
//! updates it; where the session sets no locale a document's own `locale`
//! selects the catalogue (Extension 3, *Localization*). The diagnostic's
//! code, range and source stay locale-neutral.
//!
//! The capabilities it serves:
//!
//! * `textDocument/didOpen` and `textDocument/didChange` publish the engine's
//!   diagnostics; `textDocument/didClose` clears them;
//! * `textDocument/hover` reports the type, the slot and the model that
//!   declare the node under the cursor (a `type:` value, a slot name, or a
//!   `#identifier` reference);
//! * `textDocument/definition` follows a type value to its class declaration
//!   in the model file, an `id:`, `#id` or `[[id]]` identifier to its
//!   declaration, and a template name to its `template` declaration;
//! * `textDocument/completion` offers the type values of the loaded
//!   vocabulary after `type:`, and the slots of the type at the cursor and
//!   the structural keys at a declaration position;
//! * `textDocument/documentSymbol` reports the sections of the document,
//!   nested by heading depth;
//! * `textDocument/formatting` and `textDocument/rangeFormatting` return the
//!   canonical form of the engine;
//! * `textDocument/rename` renames an identifier and every reference to it
//!   (`id:`, `#id`, `[[id]]`);
//! * `textDocument/codeAction` returns the suggestions of the diagnostics of
//!   the context and a `source.fixAll` formatting action;
//! * `textDocument/references` reports every occurrence of the identifier,
//!   type value or template under the cursor, in the document and in the
//!   workspace documents (open buffers and the `.sel` files under the roots
//!   `initialize` names);
//! * `textDocument/semanticTokens/full` returns the semantic tokens of the
//!   document (type values with their module namespace, slots, identifiers,
//!   references, anchors, headings, template names, keywords, strings,
//!   numbers and comments) under a fixed legend;
//! * `textDocument/inlayHint` reports the class of a `type:` declaration and
//!   the declared type of each typed slot at the end of its line;
//! * `textDocument/documentLink` links the model import paths of `use … from
//!   "<path>"` and the paths of `include "<path>"` to the files they name;
//! * `workspace/symbol` searches the sections, typed blocks, identifiers and
//!   templates of the open documents and the workspace roots by name;
//! * `shutdown` and `exit`.
//!
//! Every document text is parsed once per edit: the session holds a bounded
//! least-recently-used cache keyed by the content hash of the text and its
//! base directory, holding the parsed document, its vocabulary, its
//! diagnostics and its canonical form. `didOpen` and `didChange` store the
//! text and the version and invalidate only the changed document; hover,
//! definition, completion, document symbols, code actions, references,
//! semantic tokens, inlay hints, document links, workspace symbols and
//! formatting read the cached parse instead of parsing again.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use selagraph::confine::PathConfinement;
use selagraph::core::{Diagnostic, Document, Node, Span, Value};
use selagraph::lml::Vocabulary;
use selagraph::parser::{ParseOptions, ParseOutput};

use crate::confinement::AuditLog;

/// The number of parsed documents the cache keeps before evicting the least
/// recently used.
const CACHE_CAPACITY: usize = 32;

/// The document text an incoming `didOpen` or `didChange` notification
/// carries, for the confinement source-reference scan.
fn pending_text(value: &serde_json::Value, method: &str) -> Option<String> {
    match method {
        "textDocument/didOpen" => value
            .pointer("/params/textDocument/text")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
        "textDocument/didChange" => value
            .pointer("/params/contentChanges/0/text")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
        _ => None,
    }
}

/// The semantic token types of the server's legend, in index order.
const SEMANTIC_TOKEN_TYPES: &[&str] = &[
    "namespace",
    "type",
    "class",
    "property",
    "variable",
    "keyword",
    "string",
    "number",
    "comment",
    "function",
    "operator",
];

/// The semantic token modifiers of the server's legend, in bit order.
const SEMANTIC_TOKEN_MODIFIERS: &[&str] = &[
    "declaration",
    "definition",
    "readonly",
    "deprecated",
    "defaultLibrary",
];

const TOKEN_NAMESPACE: usize = 0;
const TOKEN_TYPE: usize = 1;
const TOKEN_CLASS: usize = 2;
const TOKEN_PROPERTY: usize = 3;
const TOKEN_VARIABLE: usize = 4;
const TOKEN_KEYWORD: usize = 5;
const TOKEN_STRING: usize = 6;
const TOKEN_NUMBER: usize = 7;
const TOKEN_COMMENT: usize = 8;
const TOKEN_FUNCTION: usize = 9;
const TOKEN_OPERATOR: usize = 10;

const MOD_DECLARATION: u32 = 1 << 0;
const MOD_DEFINITION: u32 = 1 << 1;
const MOD_READONLY: u32 = 1 << 2;

/// The most workspace files one workspace-symbol or references request reads.
const MAX_WORKSPACE_FILES: usize = 2000;

/// The largest workspace file one request reads (bytes).
const MAX_WORKSPACE_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Serve the language server over stdin and stdout until `exit` or EOF.
///
/// `--root <dir>` (repeatable) confines the document paths and the declared
/// imports and includes to the named roots; `--audit-log <file>` appends a
/// JSON-lines audit record for every message and path-policy decision.
pub fn run(args: &[String]) -> ExitCode {
    let (confinement, audit) = match crate::confinement::parse_server_options(
        args,
        "selagraph lsp [--root <dir>]... [--audit-log <file>]",
    ) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("selagraph lsp: {message}");
            return ExitCode::from(2);
        }
    };
    let mut workspace = Workspace::with_options(confinement, audit);
    let stdin = std::io::stdin();
    let mut reader = std::io::BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut writer = stdout.lock();
    while let Some(message) = read_message(&mut reader) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&message) else {
            continue;
        };
        let method = value
            .get("method")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let id = value.get("id").cloned();
        // Path confinement: a document URI outside the roots, or a document
        // whose declared imports or includes escape them, is refused before
        // the engine parses it.
        let uri = request_uri(&value).map(str::to_string);
        let incoming = pending_text(&value, method);
        let mut decision = "allowed";
        let mut denied: Option<String> = None;
        if let Some(uri) = &uri {
            if let Err(message) = crate::confinement::confine_lsp_uri(&workspace.confinement, uri) {
                decision = "denied";
                denied = Some(message);
            }
        }
        if denied.is_none() {
            if let Some(text) = &incoming {
                let base = uri.as_deref().and_then(document_base);
                if let Err(message) = workspace
                    .confinement
                    .check_source_references(text, base.as_deref())
                {
                    decision = "denied";
                    denied = Some(message);
                }
            }
        }
        workspace
            .audit
            .request("lsp", method, uri.as_deref(), decision);
        if let Some(reason) = denied {
            if let Some(uri) = &uri {
                let path = uri.strip_prefix("file://").unwrap_or(uri);
                workspace
                    .audit
                    .policy("lsp", "denied", Path::new(path), "document", &reason);
            }
            if matches!(method, "textDocument/didOpen" | "textDocument/didChange") {
                if let Some(uri) = &uri {
                    let version = text_document_version(&value);
                    let diagnostic = Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Confine-001".to_string(),
                        path: uri.clone(),
                        slot: Some("document".to_string()),
                        value: Some(uri.clone()),
                        message: reason.clone(),
                        span: None,
                    };
                    let diagnostics = vec![diagnostic_json(
                        incoming.as_deref().unwrap_or(""),
                        &diagnostic,
                    )];
                    publish(&mut writer, uri, version, &diagnostics);
                }
            }
            if let Some(id) = id.clone() {
                lsp_respond(&mut writer, Some(id), serde_json::Value::Null);
            }
            continue;
        }
        match method {
            "initialize" => {
                workspace.set_locale(request_locale(&value));
                workspace.set_roots(request_roots(&value));
                lsp_respond(
                    &mut writer,
                    id,
                    serde_json::json!({
                        "capabilities": {
                            "textDocumentSync": 1,
                            "documentFormattingProvider": true,
                            "documentRangeFormattingProvider": true,
                            "hoverProvider": true,
                            "definitionProvider": true,
                            "referencesProvider": true,
                            "completionProvider": {"triggerCharacters": [":", ".", "#"]},
                            "documentSymbolProvider": true,
                            "workspaceSymbolProvider": true,
                            "semanticTokensProvider": {
                                "legend": {
                                    "tokenTypes": SEMANTIC_TOKEN_TYPES,
                                    "tokenModifiers": SEMANTIC_TOKEN_MODIFIERS
                                },
                                "full": true
                            },
                            "inlayHintProvider": true,
                            "documentLinkProvider": {"resolveProvider": false},
                            "renameProvider": true,
                            "codeActionProvider": true
                        }
                    }),
                );
            }
            "initialized" => {}
            "workspace/didChangeConfiguration" => {
                workspace.set_locale(request_setting_locale(&value));
                let uris: Vec<String> = workspace.open.keys().cloned().collect();
                for uri in uris {
                    let Some((text, version)) = workspace
                        .open
                        .get(&uri)
                        .map(|document| (document.text.clone(), document.version))
                    else {
                        continue;
                    };
                    workspace.update(&uri, text, version);
                    publish_current(&mut writer, &mut workspace, &uri);
                }
            }
            "textDocument/didOpen" => {
                if let (Some(uri), Some(text)) = (
                    request_uri(&value),
                    value
                        .pointer("/params/textDocument/text")
                        .and_then(serde_json::Value::as_str),
                ) {
                    let version = text_document_version(&value);
                    workspace.update(uri, text.to_string(), version);
                    publish_current(&mut writer, &mut workspace, uri);
                }
            }
            "textDocument/didChange" => {
                if let Some(uri) = request_uri(&value) {
                    if let Some(text) = value
                        .pointer("/params/contentChanges/0/text")
                        .and_then(serde_json::Value::as_str)
                    {
                        let version = text_document_version(&value);
                        workspace.update(uri, text.to_string(), version);
                        publish_current(&mut writer, &mut workspace, uri);
                    }
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = request_uri(&value) {
                    workspace.close(uri);
                    // Clear the diagnostics with the engine's diagnostics of
                    // the empty document.
                    let cleared = CachedDocument::build(
                        DocumentKey::of_locale("", document_base(uri), workspace.locale.as_deref()),
                        "",
                    );
                    publish(&mut writer, uri, None, &cleared.diagnostics);
                }
            }
            "textDocument/formatting" | "textDocument/rangeFormatting" => {
                let edit = request_uri(&value).and_then(|uri| {
                    let (text, entry) = workspace.cached(uri)?;
                    format_edit(text, entry)
                });
                lsp_respond(
                    &mut writer,
                    id,
                    match edit {
                        Some(edit) => serde_json::json!([edit]),
                        None => serde_json::Value::Null,
                    },
                );
            }
            "textDocument/hover" => {
                let result = match (request_uri(&value), request_position(&value)) {
                    (Some(uri), Some((line, character))) => workspace
                        .cached(uri)
                        .map(|(text, entry)| hover(text, entry, line, character))
                        .unwrap_or(serde_json::Value::Null),
                    _ => serde_json::Value::Null,
                };
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/definition" => {
                let result = match (request_uri(&value), request_position(&value)) {
                    (Some(uri), Some((line, character))) => workspace
                        .cached(uri)
                        .map(|(text, entry)| definition(uri, text, entry, line, character))
                        .unwrap_or(serde_json::Value::Null),
                    _ => serde_json::Value::Null,
                };
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/completion" => {
                let result = match (request_uri(&value), request_position(&value)) {
                    (Some(uri), Some((line, character))) => workspace
                        .cached(uri)
                        .map(|(text, entry)| completion(text, entry, line, character))
                        .unwrap_or_else(|| serde_json::Value::Array(Vec::new())),
                    _ => serde_json::Value::Array(Vec::new()),
                };
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/documentSymbol" => {
                let result = request_uri(&value)
                    .and_then(|uri| {
                        workspace
                            .cached(uri)
                            .map(|(text, entry)| document_symbols(text, &entry.outline))
                    })
                    .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/rename" => {
                let result = match (
                    request_uri(&value),
                    request_position(&value),
                    value
                        .pointer("/params/newName")
                        .and_then(serde_json::Value::as_str),
                ) {
                    (Some(uri), Some((line, character)), Some(new_name)) => workspace
                        .open
                        .get(uri)
                        .map(|document| rename(uri, &document.text, line, character, new_name))
                        .unwrap_or(serde_json::Value::Null),
                    _ => serde_json::Value::Null,
                };
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/codeAction" => {
                let result = request_uri(&value)
                    .map(|uri| {
                        let Some((text, entry)) = workspace.cached(uri) else {
                            return serde_json::Value::Array(Vec::new());
                        };
                        code_actions(uri, text, entry, &value)
                    })
                    .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/references" => {
                let include_declaration = value
                    .pointer("/params/context/includeDeclaration")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(true);
                let result = match (request_uri(&value), request_position(&value)) {
                    (Some(uri), Some((line, character))) => {
                        workspace.references(uri, line, character, include_declaration)
                    }
                    _ => serde_json::Value::Null,
                };
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/semanticTokens/full" => {
                let result = request_uri(&value)
                    .and_then(|uri| {
                        workspace
                            .open
                            .get(uri)
                            .map(|document| document.text.clone())
                    })
                    .map(|text| semantic_tokens(&text))
                    .unwrap_or_else(|| serde_json::json!({"data": []}));
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/inlayHint" => {
                let range = request_range(&value);
                let result = request_uri(&value)
                    .and_then(|uri| {
                        workspace
                            .cached(uri)
                            .map(|(text, entry)| inlay_hints(text, entry, range))
                    })
                    .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/documentLink" => {
                let result = request_uri(&value)
                    .and_then(|uri| {
                        workspace
                            .open
                            .get(uri)
                            .map(|document| (uri.to_string(), document.text.clone()))
                    })
                    .map(|(uri, text)| document_links(&uri, &text))
                    .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
                lsp_respond(&mut writer, id, result);
            }
            "workspace/symbol" => {
                let query = value
                    .pointer("/params/query")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let result = workspace.workspace_symbols(&query);
                lsp_respond(&mut writer, id, result);
            }
            "shutdown" => {
                lsp_respond(&mut writer, id, serde_json::Value::Null);
            }
            "exit" => return ExitCode::from(0),
            _ => {
                if let Some(id) = id {
                    let message = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32601, "message": "method not found"}
                    });
                    write_message(&mut writer, &message);
                }
            }
        }
    }
    ExitCode::from(0)
}

/// The URI of the document a request names.
fn request_uri(value: &serde_json::Value) -> Option<&str> {
    value
        .pointer("/params/textDocument/uri")
        .and_then(serde_json::Value::as_str)
}

/// The diagnostic locale an `initialize` request selects: `params.locale`,
/// `params.initializationOptions.locale` or `params.settings.locale`.
fn request_locale(value: &serde_json::Value) -> Option<String> {
    [
        "/params/locale",
        "/params/initializationOptions/locale",
        "/params/settings/locale",
    ]
    .iter()
    .find_map(|pointer| value.pointer(pointer).and_then(serde_json::Value::as_str))
    .map(str::trim)
    .filter(|locale| !locale.is_empty())
    .map(str::to_string)
}

/// The diagnostic locale a `workspace/didChangeConfiguration` notification
/// selects: `params.settings.locale`.
fn request_setting_locale(value: &serde_json::Value) -> Option<String> {
    value
        .pointer("/params/settings/locale")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|locale| !locale.is_empty())
        .map(str::to_string)
}

/// The version of the document a notification names.
fn text_document_version(value: &serde_json::Value) -> Option<i64> {
    value
        .pointer("/params/textDocument/version")
        .and_then(serde_json::Value::as_i64)
}

/// The position of a request: the zero-based line and character.
fn request_position(value: &serde_json::Value) -> Option<(usize, usize)> {
    let line = value.pointer("/params/position/line")?.as_u64()? as usize;
    let character = value.pointer("/params/position/character")?.as_u64()? as usize;
    Some((line, character))
}

/// The line range of a request (`params.range`): its first and last line.
fn request_range(value: &serde_json::Value) -> Option<(usize, usize)> {
    let start = value
        .pointer("/params/range/start/line")
        .and_then(serde_json::Value::as_u64)? as usize;
    let end = value
        .pointer("/params/range/end/line")
        .and_then(serde_json::Value::as_u64)? as usize;
    Some((start, end))
}

/// The workspace roots an `initialize` request names: `params.rootUri`,
/// `params.rootPath` and the `params.workspaceFolders[].uri` entries.
fn request_roots(value: &serde_json::Value) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(uri) = value
        .pointer("/params/rootUri")
        .and_then(serde_json::Value::as_str)
    {
        if let Some(path) = path_of(uri) {
            roots.push(path);
        }
    }
    if let Some(path) = value
        .pointer("/params/rootPath")
        .and_then(serde_json::Value::as_str)
    {
        if !path.is_empty() {
            roots.push(PathBuf::from(path));
        }
    }
    if let Some(folders) = value
        .pointer("/params/workspaceFolders")
        .and_then(serde_json::Value::as_array)
    {
        for folder in folders {
            if let Some(uri) = folder.get("uri").and_then(serde_json::Value::as_str) {
                if let Some(path) = path_of(uri) {
                    roots.push(path);
                }
            }
        }
    }
    roots.sort();
    roots.dedup();
    roots
}

/// The UTF-16 code unit column of a character index in a line, as LSP
/// positions count columns.
fn utf16_column(line: &str, char_index: usize) -> usize {
    line.chars().take(char_index).map(char::len_utf16).sum()
}

/// The character index of a UTF-16 column in a line: the inverse of
/// [`utf16_column`], for incoming request positions.
fn char_index_at(line: &str, utf16_character: usize) -> usize {
    let mut units = 0usize;
    for (index, character) in line.chars().enumerate() {
        if units >= utf16_character {
            return index;
        }
        units += character.len_utf16();
    }
    line.chars().count()
}

/// A single-line LSP range between two character columns of a line, in UTF-16
/// code units.
fn char_range(line: usize, line_text: &str, start: usize, end: usize) -> serde_json::Value {
    serde_json::json!({
        "start": {"line": line, "character": utf16_column(line_text, start)},
        "end": {"line": line, "character": utf16_column(line_text, end)}
    })
}

/// Read one LSP message: the `Content-Length` header, the blank line and the
/// body.
fn read_message(reader: &mut impl BufRead) -> Option<String> {
    let mut length: Option<usize> = None;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).ok()?;
        if read == 0 {
            return None;
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = value.trim().parse().ok();
        }
    }
    let length = length?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    String::from_utf8(body).ok()
}

fn write_message(writer: &mut impl Write, value: &serde_json::Value) {
    let text = value.to_string();
    let _ = write!(writer, "Content-Length: {}\r\n\r\n{text}", text.len());
    let _ = writer.flush();
}

fn lsp_respond(writer: &mut impl Write, id: Option<serde_json::Value>, result: serde_json::Value) {
    let Some(id) = id else {
        return;
    };
    let message = serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result});
    write_message(writer, &message);
}

/// Publish the diagnostics of a document under `uri`, with the document
/// version they describe where the client sent one.
fn publish(
    writer: &mut impl Write,
    uri: &str,
    version: Option<i64>,
    diagnostics: &[serde_json::Value],
) {
    let mut params = serde_json::json!({"uri": uri, "diagnostics": diagnostics});
    if let Some(version) = version {
        params["version"] = serde_json::json!(version);
    }
    let message = serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": params
    });
    write_message(writer, &message);
}

/// Publish the cached diagnostics of an open document.
fn publish_current(writer: &mut impl Write, workspace: &mut Workspace, uri: &str) {
    if let Some((version, diagnostics)) = workspace.diagnostics(uri) {
        publish(writer, uri, version, diagnostics);
    }
}

// --- the document cache -----------------------------------------------------

/// The cache key of a document: a hash of its text, the base directory of
/// its model imports and the diagnostic locale setting of the session.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DocumentKey {
    hash: u64,
    length: usize,
    base: Option<PathBuf>,
    locale: Option<String>,
}

impl DocumentKey {
    fn of_locale(text: &str, base: Option<PathBuf>, locale: Option<&str>) -> Self {
        Self {
            hash: content_hash(text),
            length: text.len(),
            base,
            locale: locale.map(str::to_string),
        }
    }
}

/// The content hash of a document: FNV-1a over its bytes.
fn content_hash(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The base directory of the document a URI names: the directory of its
/// model imports.
fn document_base(uri: &str) -> Option<PathBuf> {
    let path = path_of(uri)?;
    path.parent().map(Path::to_path_buf)
}

/// The canonical text of a cached document, computed on first request.
enum FormatCache {
    Pending,
    Failed,
    Text(String),
}

/// One cache entry: the parse of a document text at a base directory, its
/// diagnostics, its outline and its canonical text.
struct CachedDocument {
    key: DocumentKey,
    parse: Result<ParseOutput, Vec<Diagnostic>>,
    diagnostics: Vec<serde_json::Value>,
    outline: Vec<Scope>,
    formatted: FormatCache,
}

impl CachedDocument {
    /// Parse a document once, computing its diagnostics and outline. The
    /// diagnostics are localized in the session's `locale` setting, or in the
    /// document's own locale where the session sets none.
    fn build(key: DocumentKey, text: &str) -> Self {
        let options = ParseOptions {
            base: key.base.as_deref(),
            ..ParseOptions::default()
        };
        let parse = selagraph::parser::parse_recovering(text, &options);
        let diagnostics: Vec<Diagnostic> = match &parse {
            Ok(output) => {
                let mut diagnostics = output.diagnostics.clone();
                diagnostics.extend(selagraph::check::check(&output.document));
                diagnostics
            }
            Err(diagnostics) => diagnostics.clone(),
        };
        let locale = match &key.locale {
            Some(locale) => locale.clone(),
            None => match &parse {
                Ok(output) => selagraph::parser::document_locale(&output.document.root),
                Err(_) => "en".to_string(),
            },
        };
        let diagnostics = diagnostics
            .iter()
            .map(|diagnostic| {
                diagnostic_json(text, &selagraph::locales::localize(&locale, diagnostic))
            })
            .collect();
        Self {
            key,
            parse,
            diagnostics,
            outline: outline(text),
            formatted: FormatCache::Pending,
        }
    }

    /// The parsed document where the parse reported no diagnostics — the
    /// document `parse_with_base` returns; `None` otherwise.
    fn parsed(&self) -> Option<&Document> {
        self.parse
            .as_ref()
            .ok()
            .filter(|output| output.diagnostics.is_empty())
            .map(|output| &output.document)
    }

    /// The vocabulary of the parsed document, where it parsed.
    fn vocabulary(&self) -> Option<&Vocabulary> {
        self.parsed().map(|document| &document.vocabulary)
    }

    /// The canonical text of the document, formatted once and reused; `None`
    /// where the document does not parse.
    fn formatted(&mut self, text: &str) -> Option<&str> {
        if matches!(self.formatted, FormatCache::Pending) {
            self.formatted = if self.parsed().is_some() {
                FormatCache::Text(selagraph::fmt::format_text(text))
            } else {
                FormatCache::Failed
            };
        }
        match &self.formatted {
            FormatCache::Text(formatted) => Some(formatted.as_str()),
            FormatCache::Pending | FormatCache::Failed => None,
        }
    }
}

/// The LSP diagnostics entry of one engine diagnostic: its exact source
/// span, or the whole document where the diagnostic carries no span.
fn diagnostic_json(text: &str, diagnostic: &Diagnostic) -> serde_json::Value {
    let range = match diagnostic.span {
        Some(span) => span_to_range(text, span),
        None => document_range(text),
    };
    serde_json::json!({
        "range": range,
        "severity": 1,
        "code": diagnostic.code,
        "source": "selagraph",
        "message": diagnostic.message
    })
}

/// The LSP range of a source span: byte offsets converted to zero-based
/// lines and UTF-16 code unit columns.
fn span_to_range(text: &str, span: Span) -> serde_json::Value {
    let (start_line, start_character) = offset_position(text, span.start);
    let (end_line, end_character) = offset_position(text, span.end);
    serde_json::json!({
        "start": {"line": start_line, "character": start_character},
        "end": {"line": end_line, "character": end_character}
    })
}

/// The zero-based line and UTF-16 code unit character of a byte offset.
fn offset_position(text: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset.min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let line_start = before.rfind('\n').map(|index| index + 1).unwrap_or(0);
    let character = text[line_start..offset].encode_utf16().count();
    (line, character)
}

/// The counters of the document cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct CacheStats {
    hits: u64,
    misses: u64,
    evictions: u64,
    invalidations: u64,
}

/// A least-recently-used cache of parsed documents keyed by content hash and
/// base directory.
struct DocumentCache {
    capacity: usize,
    /// The entries, least recently used first.
    entries: Vec<CachedDocument>,
    stats: CacheStats,
}

impl DocumentCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: Vec::new(),
            stats: CacheStats::default(),
        }
    }

    /// The entry of a document text, building it on a miss and touching it on
    /// a hit.
    fn get_or_insert(&mut self, key: DocumentKey, text: &str) -> &mut CachedDocument {
        if let Some(index) = self.entries.iter().position(|entry| entry.key == key) {
            self.stats.hits += 1;
            let entry = self.entries.remove(index);
            self.entries.push(entry);
            return self.entries.last_mut().expect("the entry was just pushed");
        }
        self.stats.misses += 1;
        if self.entries.len() >= self.capacity {
            self.entries.remove(0);
            self.stats.evictions += 1;
        }
        self.entries.push(CachedDocument::build(key, text));
        self.entries.last_mut().expect("the entry was just pushed")
    }

    /// Drop the entry of `key`, where it is cached.
    fn remove(&mut self, key: &DocumentKey) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.key != *key);
        self.entries.len() != before
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// An open document: its text, its client version and the cache key of its
/// text.
struct OpenDocument {
    text: String,
    version: Option<i64>,
    key: DocumentKey,
}

/// The open documents of a session, its diagnostic locale setting, its
/// workspace roots and the cache of their parses.
struct Workspace {
    open: BTreeMap<String, OpenDocument>,
    cache: DocumentCache,
    locale: Option<String>,
    confinement: PathConfinement,
    audit: AuditLog,
    roots: Vec<PathBuf>,
}

impl Workspace {
    #[cfg(test)]
    fn new() -> Self {
        Self::with_options(PathConfinement::unrestricted(), AuditLog::default())
    }

    /// A workspace confined to the given roots with the given audit log.
    fn with_options(confinement: PathConfinement, audit: AuditLog) -> Self {
        Self {
            open: BTreeMap::new(),
            cache: DocumentCache::new(CACHE_CAPACITY),
            locale: None,
            confinement,
            audit,
            roots: Vec::new(),
        }
    }

    /// Set the diagnostic locale of the session (`None` follows each
    /// document's own locale).
    fn set_locale(&mut self, locale: Option<String>) {
        self.locale = locale;
    }

    /// Set the workspace roots of the session: the directories whose `.sel`
    /// documents workspace symbols, references and the workspace search read.
    fn set_roots(&mut self, roots: Vec<PathBuf>) {
        self.roots = roots
            .into_iter()
            .filter(|root| self.confinement.check_path(root, "workspace root").is_ok())
            .collect();
    }

    /// Every document a workspace-wide request searches: the open documents,
    /// then the `.sel` files under the workspace roots that are not open.
    fn workspace_documents(&self, current_uri: &str) -> Vec<(String, String)> {
        let mut documents: Vec<(String, String)> = Vec::new();
        let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
        for (uri, document) in &self.open {
            documents.push((uri.clone(), document.text.clone()));
            if let Some(path) = path_of(uri) {
                seen.insert(path);
            }
        }
        if let Some(path) = path_of(current_uri) {
            seen.insert(path);
        }
        let mut files: Vec<PathBuf> = Vec::new();
        for root in &self.roots {
            collect_workspace_files(root, &mut files);
        }
        files.sort();
        files.dedup();
        for path in files {
            if documents.len() >= MAX_WORKSPACE_FILES {
                break;
            }
            if seen.contains(&path) {
                continue;
            }
            let Ok(metadata) = std::fs::metadata(&path) else {
                continue;
            };
            if metadata.len() > MAX_WORKSPACE_FILE_BYTES {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            seen.insert(path.clone());
            documents.push((file_uri(&path), text));
        }
        documents
    }

    /// Every reference to the identifier, type value or template at the
    /// position, across the document and the workspace documents.
    fn references(
        &mut self,
        uri: &str,
        line: usize,
        character: usize,
        include_declaration: bool,
    ) -> serde_json::Value {
        let Some((text, entry)) = self.cached(uri) else {
            return serde_json::Value::Array(Vec::new());
        };
        let line_string = line_at(text, line);
        let character = char_index_at(line_string, character);
        let Some(target) = reference_target(text, entry, line, character) else {
            return serde_json::Value::Array(Vec::new());
        };
        let documents = self.workspace_documents(uri);
        let mut locations: Vec<serde_json::Value> = Vec::new();
        let mut seen: BTreeSet<(String, usize, usize, usize)> = BTreeSet::new();
        for (document_uri, document_text) in &documents {
            let found =
                reference_locations(document_uri, document_text, &target, include_declaration);
            if let Some(items) = found.as_array() {
                for item in items {
                    let key = (
                        item["uri"].as_str().unwrap_or("").to_string(),
                        item["range"]["start"]["line"].as_u64().unwrap_or(0) as usize,
                        item["range"]["start"]["character"].as_u64().unwrap_or(0) as usize,
                        item["range"]["end"]["character"].as_u64().unwrap_or(0) as usize,
                    );
                    if seen.insert(key) {
                        locations.push(item.clone());
                    }
                }
            }
        }
        locations.sort_by_key(|location| {
            (
                location["uri"].as_str().unwrap_or("").to_string(),
                location["range"]["start"]["line"].as_u64().unwrap_or(0),
                location["range"]["start"]["character"]
                    .as_u64()
                    .unwrap_or(0),
            )
        });
        serde_json::Value::Array(locations)
    }

    /// The workspace symbols whose name contains `query` (case-insensitive),
    /// over the open documents and the workspace roots.
    fn workspace_symbols(&self, query: &str) -> serde_json::Value {
        let needle = query.trim().to_lowercase();
        let mut symbols: Vec<serde_json::Value> = Vec::new();
        let mut seen: BTreeSet<(String, u64, String)> = BTreeSet::new();
        for (uri, text) in self.workspace_documents("") {
            for symbol in symbols_in(&uri, &text) {
                if !needle.is_empty() {
                    let name = symbol["name"].as_str().unwrap_or("").to_lowercase();
                    if !name.contains(&needle) {
                        continue;
                    }
                }
                let key = (
                    symbol["location"]["uri"].as_str().unwrap_or("").to_string(),
                    symbol["location"]["range"]["start"]["line"]
                        .as_u64()
                        .unwrap_or(0),
                    symbol["name"].as_str().unwrap_or("").to_string(),
                );
                if seen.insert(key) {
                    symbols.push(symbol);
                }
                if symbols.len() >= MAX_WORKSPACE_FILES {
                    break;
                }
            }
            if symbols.len() >= MAX_WORKSPACE_FILES {
                break;
            }
        }
        symbols.sort_by(|left, right| {
            let left_name = left["name"].as_str().unwrap_or("").to_lowercase();
            let right_name = right["name"].as_str().unwrap_or("").to_lowercase();
            left_name
                .cmp(&right_name)
                .then_with(|| {
                    left["location"]["uri"]
                        .as_str()
                        .unwrap_or("")
                        .cmp(right["location"]["uri"].as_str().unwrap_or(""))
                })
                .then_with(|| {
                    left["location"]["range"]["start"]["line"]
                        .as_u64()
                        .unwrap_or(0)
                        .cmp(
                            &right["location"]["range"]["start"]["line"]
                                .as_u64()
                                .unwrap_or(0),
                        )
                })
        });
        serde_json::Value::Array(symbols)
    }

    /// Store the text and version of a document, invalidating only this
    /// document's previous cache entry and building its new entry.
    fn update(&mut self, uri: &str, text: String, version: Option<i64>) {
        let key = DocumentKey::of_locale(&text, document_base(uri), self.locale.as_deref());
        if let Some(previous) = self.open.get(uri) {
            let old_key = previous.key.clone();
            let shared = self
                .open
                .iter()
                .any(|(other, document)| other != uri && document.key == old_key);
            if old_key != key && !shared && self.cache.remove(&old_key) {
                self.cache.stats.invalidations += 1;
            }
        }
        self.open
            .insert(uri.to_string(), OpenDocument { text, version, key });
        let _ = self.cached(uri);
    }

    /// Close a document, dropping its cache entry where no other open
    /// document shares its text.
    fn close(&mut self, uri: &str) {
        if let Some(document) = self.open.remove(uri) {
            let shared = self.open.values().any(|other| other.key == document.key);
            if !shared {
                self.cache.remove(&document.key);
            }
        }
    }

    /// The text and cache entry of an open document, touching its entry.
    fn cached(&mut self, uri: &str) -> Option<(&str, &mut CachedDocument)> {
        let document = self.open.get(uri)?;
        let key = document.key.clone();
        let text = document.text.as_str();
        let entry = self.cache.get_or_insert(key, text);
        Some((text, entry))
    }

    /// The diagnostics of an open document and the version they describe.
    fn diagnostics(&mut self, uri: &str) -> Option<(Option<i64>, &[serde_json::Value])> {
        let version = self.open.get(uri)?.version;
        let (_, entry) = self.cached(uri)?;
        Some((version, entry.diagnostics.as_slice()))
    }
}

/// The formatting edit of a document: the canonical form of the engine
/// replaces the whole document, formatted from the cached parse.
fn format_edit(text: &str, entry: &mut CachedDocument) -> Option<serde_json::Value> {
    let formatted = entry.formatted(text)?;
    Some(serde_json::json!({
        "range": document_range(text),
        "newText": formatted
    }))
}

/// The range of the whole document in LSP coordinates.
fn document_range(text: &str) -> serde_json::Value {
    let lines = text.lines().count();
    let last_line = lines.saturating_sub(1);
    let last_character = text
        .lines()
        .last()
        .map(|line| line.chars().count())
        .unwrap_or(0);
    serde_json::json!({
        "start": {"line": 0, "character": 0},
        "end": {"line": last_line, "character": last_character}
    })
}

fn line_range(text: &str, line: usize) -> serde_json::Value {
    serde_json::json!({
        "start": {"line": line, "character": 0},
        "end": {"line": line, "character": line_length(text, line)}
    })
}

fn span_range(text: &str, start_line: usize, end_line: usize) -> serde_json::Value {
    serde_json::json!({
        "start": {"line": start_line, "character": 0},
        "end": {"line": end_line, "character": line_length(text, end_line)}
    })
}

fn line_length(text: &str, line: usize) -> usize {
    text.lines()
        .nth(line)
        .map(|line| line.chars().count())
        .unwrap_or(0)
}

fn line_at(text: &str, line: usize) -> &str {
    text.lines().nth(line).unwrap_or("")
}

/// The filesystem path of a `file://` document URI, where it names one.
fn path_of(uri: &str) -> Option<PathBuf> {
    let path = uri.strip_prefix("file://").unwrap_or(uri);
    (!path.is_empty() && !path.starts_with("untitled:")).then(|| PathBuf::from(path))
}

fn file_uri(path: &Path) -> String {
    format!("file://{}", path.display())
}

// --- the source outline -----------------------------------------------------

/// A declaration line inside a node scope: `key: value`.
struct Declaration {
    key: String,
    value: String,
    line: usize,
    key_start: usize,
    value_start: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
    Section,
    Block,
}

/// A section (heading) or a brace block found by scanning the source lines.
struct Scope {
    kind: ScopeKind,
    depth: Option<usize>,
    title: Option<String>,
    type_value: Option<String>,
    id: Option<String>,
    start_line: usize,
    end_line: usize,
    declarations: Vec<Declaration>,
}

/// The heading of a line: the tilde depth and the title text.
fn heading(trimmed: &str) -> Option<(usize, String)> {
    let tildes = trimmed
        .chars()
        .take_while(|character| *character == '~')
        .count();
    if tildes < 2 {
        return None;
    }
    let rest = &trimmed[tildes..];
    if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
        Some((tildes, rest.trim().to_string()))
    } else {
        None
    }
}

/// A declaration line: the key, the key's first character column, the value
/// (trimmed) and the column where the value starts.
fn declaration(line: &str) -> Option<(String, usize, String, usize)> {
    let characters: Vec<char> = line.chars().collect();
    let key_start = characters
        .iter()
        .take_while(|character| character.is_whitespace())
        .count();
    let mut index = key_start;
    while index < characters.len()
        && (characters[index].is_ascii_alphanumeric()
            || characters[index] == '_'
            || characters[index] == '-')
    {
        index += 1;
    }
    if index == key_start || characters.get(index) != Some(&':') {
        return None;
    }
    let key: String = characters[key_start..index].iter().collect();
    let value_start = index + 1;
    let value: String = characters[value_start..].iter().collect();
    Some((key, key_start, value.trim().to_string(), value_start))
}

fn unquote(value: &str) -> String {
    value
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .to_string()
}

/// Scan the lines of a source into its sections and brace blocks, with the
/// declarations and the type value of each. Code fences are skipped.
fn outline(text: &str) -> Vec<Scope> {
    let lines: Vec<&str> = text.lines().collect();
    let last = lines.len().saturating_sub(1);
    let mut scopes: Vec<Scope> = Vec::new();
    let mut section_stack: Vec<usize> = Vec::new();
    let mut block_stack: Vec<usize> = Vec::new();
    let mut in_fence = false;
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if trimmed == "}" {
            if let Some(open) = block_stack.pop() {
                scopes[open].end_line = index;
            }
            continue;
        }
        let is_block_open = trimmed == "{" || (trimmed.ends_with('{') && !trimmed.contains('}'));
        if let Some((depth, title)) = heading(trimmed) {
            while let Some(&top) = section_stack.last() {
                if scopes[top].depth.unwrap_or(0) >= depth {
                    scopes[top].end_line = index.saturating_sub(1);
                    section_stack.pop();
                } else {
                    break;
                }
            }
            while let Some(open) = block_stack.pop() {
                scopes[open].end_line = index.saturating_sub(1);
            }
            scopes.push(Scope {
                kind: ScopeKind::Section,
                depth: Some(depth),
                title: (!title.is_empty()).then_some(title),
                type_value: None,
                id: None,
                start_line: index,
                end_line: last,
                declarations: Vec::new(),
            });
            section_stack.push(scopes.len() - 1);
            continue;
        }
        if is_block_open {
            scopes.push(Scope {
                kind: ScopeKind::Block,
                depth: None,
                title: None,
                type_value: None,
                id: None,
                start_line: index,
                end_line: last,
                declarations: Vec::new(),
            });
            block_stack.push(scopes.len() - 1);
            continue;
        }
        let active = block_stack.last().or(section_stack.last()).copied();
        if let Some(scope_index) = active {
            if let Some((key, key_start, value, value_start)) = declaration(line) {
                let scope = &mut scopes[scope_index];
                match key.as_str() {
                    "type" => {
                        if !value.is_empty() {
                            scope.type_value = Some(unquote(&value));
                        }
                    }
                    "id" => {
                        let id = unquote(&value);
                        if !id.is_empty() {
                            scope.id = Some(id);
                        }
                    }
                    "title" if scope.title.is_none() && !value.is_empty() => {
                        scope.title = Some(unquote(&value));
                    }
                    _ => {}
                }
                scope.declarations.push(Declaration {
                    key,
                    value,
                    line: index,
                    key_start,
                    value_start,
                });
            }
        }
    }
    for scope_index in section_stack.into_iter().chain(block_stack) {
        scopes[scope_index].end_line = last;
    }
    scopes
}

fn active_scope(scopes: &[Scope], line: usize) -> Option<&Scope> {
    scopes
        .iter()
        .filter(|scope| scope.start_line <= line && line <= scope.end_line)
        .max_by_key(|scope| {
            (
                scope.start_line,
                if scope.kind == ScopeKind::Block { 1 } else { 0 },
            )
        })
}

fn declaration_at(scope: &Scope, line: usize) -> Option<&Declaration> {
    scope
        .declarations
        .iter()
        .find(|declaration| declaration.line == line)
}

/// The word-sized token under a character column: letters, digits, `_`, `-`,
/// `.` and `#`.
fn token_at(line: &str, character: usize) -> Option<(String, usize, usize)> {
    let characters: Vec<char> = line.chars().collect();
    if characters.is_empty() {
        return None;
    }
    let is_word = |character: char| {
        character.is_alphanumeric()
            || character == '_'
            || character == '-'
            || character == '.'
            || character == '#'
    };
    let mut position = character.min(characters.len());
    if position == characters.len() || !is_word(characters[position]) {
        if position > 0 && is_word(characters[position - 1]) {
            position -= 1;
        } else {
            return None;
        }
    }
    let mut start = position;
    while start > 0 && is_word(characters[start - 1]) {
        start -= 1;
    }
    let mut end = position;
    while end < characters.len() && is_word(characters[end]) {
        end += 1;
    }
    Some((characters[start..end].iter().collect(), start, end))
}

/// The identifier inside an anchor shorthand `[[id]]` at a character column.
fn anchor_at(line: &str, character: usize) -> Option<String> {
    let characters: Vec<char> = line.chars().collect();
    let mut index = 0;
    while index + 1 < characters.len() {
        if characters[index] == '[' && characters[index + 1] == '[' {
            let mut end = index + 2;
            while end + 1 < characters.len()
                && !(characters[end] == ']' && characters[end + 1] == ']')
            {
                end += 1;
            }
            if end + 1 < characters.len() {
                if character >= index && character <= end + 1 {
                    let id: String = characters[index + 2..end].iter().collect();
                    if !id.is_empty() {
                        return Some(id);
                    }
                }
                index = end + 2;
                continue;
            }
        }
        index += 1;
    }
    None
}

// --- hover ------------------------------------------------------------------

fn hover_markdown(value: &str) -> serde_json::Value {
    serde_json::json!({"contents": {"kind": "markdown", "value": value}})
}

fn hover(text: &str, entry: &CachedDocument, line: usize, character: usize) -> serde_json::Value {
    let scopes = &entry.outline;
    let document = entry.parsed();
    let vocabulary = entry.vocabulary();
    if let Some(scope) = active_scope(scopes, line) {
        if let Some(declaration) = declaration_at(scope, line) {
            if declaration.key == "type" && !declaration.value.is_empty() {
                return hover_type(&declaration.value, vocabulary);
            }
            let key_end = declaration.key_start + declaration.key.chars().count();
            let on_key = character >= declaration.key_start && character < key_end;
            let on_value = character >= declaration.value_start;
            if on_value {
                if let Some(reference) = declaration.value.strip_prefix('#') {
                    let id = reference.split(['.', '#']).next().unwrap_or("");
                    if !id.is_empty() {
                        if let Some(node) =
                            document.and_then(|document| find_node(&document.root, id))
                        {
                            return hover_markdown(&format!("**`#{id}`** — `{}`", node.type_value));
                        }
                    }
                }
            }
            if on_key || on_value {
                return hover_slot(&declaration.key, scope.type_value.as_deref(), vocabulary);
            }
        }
    }
    let line_string = line_at(text, line);
    if let Some((token, _, _)) = token_at(line_string, character) {
        if let Some(reference) = token.strip_prefix('#') {
            let id = reference.split(['.', '#']).next().unwrap_or("");
            if !id.is_empty() {
                if let Some(node) = document.and_then(|document| find_node(&document.root, id)) {
                    return hover_markdown(&format!("**`#{id}`** — `{}`", node.type_value));
                }
            }
        }
    }
    serde_json::Value::Null
}

/// The markdown note of a `@deprecated` annotation: the version at which the
/// declaration is deprecated and the replacement it names, where declared.
fn deprecation_note(deprecation: &selagraph::lml::Deprecation) -> String {
    match (&deprecation.version, &deprecation.replacement) {
        (Some(version), Some(replacement)) => {
            format!("\n\nDeprecated since version {version} — use `{replacement}`.")
        }
        (Some(version), None) => format!("\n\nDeprecated since version {version}."),
        (None, Some(replacement)) => format!("\n\nDeprecated — use `{replacement}`."),
        (None, None) => "\n\nDeprecated.".to_string(),
    }
}

fn hover_type(type_value: &str, vocabulary: Option<&Vocabulary>) -> serde_json::Value {
    let type_value = type_value.trim();
    match vocabulary.and_then(|vocabulary| vocabulary.class(type_value)) {
        Some(class) => {
            let module = type_value.split('.').next().unwrap_or("");
            let mut text = format!(
                "**`{type_value}`** — class `{}` of model `{module}`",
                class.name
            );
            if let Some(description) = &class.description {
                text.push_str(&format!("\n\n{description}"));
            }
            if let Some(deprecation) = &class.deprecation {
                text.push_str(&deprecation_note(deprecation));
            }
            if !class.slots.is_empty() {
                text.push_str("\n\nSlots:");
                let mut ordered: Vec<&str> = class.slot_order.iter().map(String::as_str).collect();
                for name in class.slots.keys() {
                    if !ordered.contains(&name.as_str()) {
                        ordered.push(name.as_str());
                    }
                }
                for name in ordered {
                    if let Some(slot) = class.slots.get(name) {
                        let slot_type = slot.type_name.as_deref().unwrap_or("…");
                        let required = if slot.required { " (required)" } else { "" };
                        let deprecated = if slot.deprecation.is_some() {
                            " (deprecated)"
                        } else {
                            ""
                        };
                        text.push_str(&format!(
                            "\n- `{}`: `{slot_type}`{required}{deprecated}",
                            slot.name
                        ));
                    }
                }
            }
            hover_markdown(&text)
        }
        None => {
            if let Some(enumeration) =
                vocabulary.and_then(|vocabulary| vocabulary.enumeration(type_value))
            {
                let module = type_value.split('.').next().unwrap_or("");
                let mut text = format!(
                    "**`{type_value}`** — enum `{}` of model `{module}`",
                    enumeration.name
                );
                if let Some(description) = &enumeration.description {
                    text.push_str(&format!("\n\n{description}"));
                }
                if let Some(deprecation) = &enumeration.deprecation {
                    text.push_str(&deprecation_note(deprecation));
                }
                if !enumeration.values.is_empty() {
                    text.push_str("\n\nValues:");
                    for value in &enumeration.values {
                        text.push_str(&format!("\n- `{}`", value.name));
                        if let Some(description) = &value.description {
                            text.push_str(&format!(" — {description}"));
                        }
                        if value.deprecation.is_some() {
                            text.push_str(" (deprecated)");
                        }
                    }
                }
                return hover_markdown(&text);
            }
            let module = type_value
                .split_once('.')
                .map(|(module, _)| module)
                .unwrap_or_default();
            if module.is_empty() {
                hover_markdown(&format!("**`{type_value}`** — a type value"))
            } else {
                hover_markdown(&format!(
                    "**`{type_value}`** — no loaded model declares this type\n\nModel: `{module}`"
                ))
            }
        }
    }
}

fn hover_slot(
    key: &str,
    type_value: Option<&str>,
    vocabulary: Option<&Vocabulary>,
) -> serde_json::Value {
    match (
        type_value,
        vocabulary.and_then(|v| v.class(type_value.unwrap_or(""))),
    ) {
        (Some(type_value), Some(class)) => match class.slots.get(key) {
            Some(slot) => {
                let slot_type = slot.type_name.as_deref().unwrap_or("…");
                let mut text = format!("**`{key}`** — slot of `{type_value}`");
                if let Some(description) = &slot.description {
                    text.push_str(&format!("\n\n{description}"));
                }
                if let Some(deprecation) = &slot.deprecation {
                    text.push_str(&deprecation_note(deprecation));
                }
                text.push_str(&format!("\n\nType: `{slot_type}`"));
                if slot.required {
                    text.push_str(" · required");
                }
                if slot.collection {
                    text.push_str(" · collection");
                }
                if !slot.values.is_empty() {
                    text.push_str(&format!("\n\nValues: {}", slot.values.join(", ")));
                }
                hover_markdown(&text)
            }
            None => hover_markdown(&format!(
                "**`{key}`** — no slot `{key}` is declared by `{type_value}`"
            )),
        },
        (Some(type_value), None) => {
            hover_markdown(&format!("**`{key}`** — slot of `{type_value}`"))
        }
        _ => hover_markdown(&format!("**`{key}`** — a slot")),
    }
}

fn find_node<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
    if node.id.as_deref() == Some(id) {
        return Some(node);
    }
    for value in node.slots.values().chain(node.content.iter()) {
        if let Some(found) = find_node_in_value(value, id) {
            return Some(found);
        }
    }
    None
}

fn find_node_in_value<'a>(value: &'a Value, id: &str) -> Option<&'a Node> {
    match value {
        Value::Node(child) => find_node(child, id),
        Value::List(items) => items.iter().find_map(|item| find_node_in_value(item, id)),
        Value::Map(map) => map.values().find_map(|item| find_node_in_value(item, id)),
        _ => None,
    }
}

// --- go to definition -------------------------------------------------------

fn location(uri: &str, text: &str, line: usize) -> serde_json::Value {
    serde_json::json!({"uri": uri, "range": line_range(text, line)})
}

fn definition(
    uri: &str,
    text: &str,
    entry: &CachedDocument,
    line: usize,
    character: usize,
) -> serde_json::Value {
    let line_string = line_at(text, line);
    let scopes = &entry.outline;
    if let Some(scope) = active_scope(scopes, line) {
        if let Some(declaration) = declaration_at(scope, line) {
            if declaration.key == "type" && !declaration.value.is_empty() {
                return type_definition(uri, text, entry, &declaration.value)
                    .unwrap_or(serde_json::Value::Null);
            }
        }
    }
    if let Some(id) = anchor_at(line_string, character) {
        if let Some(found) = id_definition(uri, text, &id) {
            return found;
        }
    }
    if let Some((token, _, _)) = token_at(line_string, character) {
        if let Some(reference) = token.strip_prefix('#') {
            let id = reference.split(['.', '#']).next().unwrap_or("");
            if !id.is_empty() {
                if let Some(found) = id_definition(uri, text, id) {
                    return found;
                }
            }
        }
        if let Some(found) = template_definition(uri, text, &token) {
            return found;
        }
    }
    serde_json::Value::Null
}

/// Follow a type value to the class declaration in the model file its module
/// is imported from (`use <module> from "<path>.lml"`).
fn type_definition(
    uri: &str,
    text: &str,
    entry: &CachedDocument,
    type_value: &str,
) -> Option<serde_json::Value> {
    let (module, _) = type_value.split_once('.')?;
    let document = entry.parsed()?;
    let class = document.vocabulary.class(type_value)?;
    let relative = use_from_path(text, module)?;
    let file = match document_base(uri) {
        Some(base) => base.join(&relative),
        None => PathBuf::from(&relative),
    };
    let model = std::fs::read_to_string(&file).ok()?;
    let class_name = class.name.clone();
    let line = model
        .lines()
        .position(|line| declares_class(line, &class_name))?;
    Some(location(&file_uri(&file), &model, line))
}

/// The `from` path of the `use <module> from "<path>"` statement of a document.
fn use_from_path(text: &str, module: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("use ") else {
            continue;
        };
        let rest = rest.trim();
        let mut parts = rest.splitn(2, |character: char| character.is_whitespace());
        let name = parts.next()?;
        if name != module {
            continue;
        }
        let rest = parts.next()?.trim();
        let rest = rest.strip_prefix("from")?.trim();
        let quote = rest.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let rest = &rest[1..];
        let end = rest.find(quote)?;
        return Some(rest[..end].to_string());
    }
    None
}

fn declares_class(line: &str, class_name: &str) -> bool {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix("class ") else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(after) = rest.strip_prefix(class_name) else {
        return false;
    };
    after
        .chars()
        .next()
        .is_none_or(|character| !(character.is_alphanumeric() || character == '_'))
}

/// The declaration of an identifier: its `id:` declaration or its `[[id]]`
/// anchor.
fn id_definition(uri: &str, text: &str, id: &str) -> Option<serde_json::Value> {
    let anchor = format!("[[{id}]]");
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("id:") {
            if unquote(rest) == id {
                return Some(location(uri, text, index));
            }
        }
        if trimmed.contains(&anchor) {
            return Some(location(uri, text, index));
        }
    }
    None
}

/// The declaration of a template: `template <name>(…)`.
fn template_definition(uri: &str, text: &str, name: &str) -> Option<serde_json::Value> {
    for (index, line) in text.lines().enumerate() {
        let Some(rest) = line.trim().strip_prefix("template ") else {
            continue;
        };
        let declared: String = rest
            .chars()
            .take_while(|character| {
                character.is_alphanumeric() || *character == '_' || *character == '-'
            })
            .collect();
        if declared == name {
            return Some(location(uri, text, index));
        }
    }
    None
}

// --- completion -------------------------------------------------------------

fn completion(
    text: &str,
    entry: &CachedDocument,
    line: usize,
    character: usize,
) -> serde_json::Value {
    let line_string = line_at(text, line);
    let prefix: String = line_string.chars().take(character).collect();
    let trimmed = prefix.trim_start();
    let vocabulary = entry.vocabulary();
    let mut items: Vec<serde_json::Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    if let Some(rest) = trimmed.strip_prefix("type:") {
        let filter = rest.trim();
        if let Some(vocabulary) = vocabulary {
            for type_value in vocabulary.type_values() {
                if type_value.starts_with(filter) {
                    items.push(
                        serde_json::json!({"label": type_value, "kind": 7, "detail": "type"}),
                    );
                }
            }
        }
        return serde_json::Value::Array(items);
    }
    let is_key_position = !trimmed.contains(':')
        && trimmed
            .chars()
            .all(|character| character.is_alphanumeric() || character == '_' || character == '-');
    if is_key_position {
        if let Some(scope) = active_scope(&entry.outline, line) {
            if let (Some(type_value), Some(vocabulary)) = (scope.type_value.as_deref(), vocabulary)
            {
                if let Some(class) = vocabulary.class(type_value) {
                    let mut names: Vec<&str> =
                        class.slot_order.iter().map(String::as_str).collect();
                    for name in class.slots.keys() {
                        if !names.contains(&name.as_str()) {
                            names.push(name.as_str());
                        }
                    }
                    for name in names {
                        if let Some(slot) = class.slots.get(name) {
                            if name.starts_with(trimmed) {
                                let detail = slot.type_name.clone().unwrap_or_default();
                                seen.push(name.to_string());
                                items.push(
                                    serde_json::json!({"label": name, "kind": 5, "detail": detail}),
                                );
                            }
                        }
                    }
                }
            }
        }
        for key in ["type", "id", "locale", "nesting", "title-from", "title"] {
            if key.starts_with(trimmed) && !seen.iter().any(|label| label == key) {
                seen.push(key.to_string());
                items.push(
                    serde_json::json!({"label": key, "kind": 14, "detail": "structural key"}),
                );
            }
        }
    }
    serde_json::Value::Array(items)
}

// --- document symbols -------------------------------------------------------

struct SymbolNode {
    name: String,
    detail: Option<String>,
    depth: usize,
    start_line: usize,
    end_line: usize,
    children: Vec<usize>,
}

fn document_symbols(text: &str, scopes: &[Scope]) -> serde_json::Value {
    let mut nodes: Vec<SymbolNode> = Vec::new();
    let mut roots: Vec<usize> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for scope in scopes
        .iter()
        .filter(|scope| scope.kind == ScopeKind::Section)
    {
        let depth = scope.depth.unwrap_or(2);
        while let Some(&top) = stack.last() {
            if nodes[top].depth >= depth {
                stack.pop();
            } else {
                break;
            }
        }
        let name = scope
            .title
            .clone()
            .or_else(|| scope.type_value.clone())
            .unwrap_or_else(|| "section".to_string());
        let index = nodes.len();
        nodes.push(SymbolNode {
            name,
            detail: scope.type_value.clone(),
            depth,
            start_line: scope.start_line,
            end_line: scope.end_line,
            children: Vec::new(),
        });
        match stack.last() {
            Some(&parent) => nodes[parent].children.push(index),
            None => roots.push(index),
        }
        stack.push(index);
    }
    serde_json::Value::Array(
        roots
            .iter()
            .map(|index| symbol_json(&nodes, *index, text))
            .collect(),
    )
}

fn symbol_json(nodes: &[SymbolNode], index: usize, text: &str) -> serde_json::Value {
    let node = &nodes[index];
    let mut value = serde_json::json!({
        "name": node.name,
        "kind": 15,
        "range": span_range(text, node.start_line, node.end_line),
        "selectionRange": line_range(text, node.start_line),
    });
    if let Some(detail) = &node.detail {
        value["detail"] = serde_json::json!(detail);
    }
    if !node.children.is_empty() {
        value["children"] = serde_json::Value::Array(
            node.children
                .iter()
                .map(|child| symbol_json(nodes, *child, text))
                .collect(),
        );
    }
    value
}

// --- rename -----------------------------------------------------------------

/// The identifier to rename at a position: the value of an `id:`
/// declaration, the identifier of an anchor `[[id]]`, or the identifier of a
/// `#id` reference.
fn rename_target(line: &str, character: usize) -> Option<String> {
    if let Some(id) = anchor_at(line, character) {
        return Some(id);
    }
    let trimmed_start = line
        .chars()
        .take_while(|character| character.is_whitespace())
        .count();
    let trimmed = line.trim_start();
    if let Some(rest) = trimmed.strip_prefix("id:") {
        let value = unquote(rest);
        if !value.is_empty() && !value.contains(char::is_whitespace) {
            let _ = trimmed_start;
            return Some(value);
        }
    }
    let (token, _, _) = token_at(line, character)?;
    let reference = token.strip_prefix('#')?;
    let id = reference.split(['.', '#']).next().unwrap_or("");
    (!id.is_empty()).then(|| id.to_string())
}

fn slice_starts_with(characters: &[char], start: usize, needle: &str) -> bool {
    let needle: Vec<char> = needle.chars().collect();
    characters.len() >= start + needle.len()
        && characters[start..start + needle.len()] == needle[..]
}

fn is_identifier_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '-'
}

fn rename(
    uri: &str,
    text: &str,
    line: usize,
    character: usize,
    new_name: &str,
) -> serde_json::Value {
    if new_name.is_empty() || !new_name.chars().all(is_identifier_char) {
        return serde_json::Value::Null;
    }
    let Some(old_name) = rename_target(line_at(text, line), character) else {
        return serde_json::Value::Null;
    };
    let old_length = old_name.chars().count();
    let mut edits: Vec<serde_json::Value> = Vec::new();
    let mut in_fence = false;
    for (index, line) in text.lines().enumerate() {
        if line.trim().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let characters: Vec<char> = line.chars().collect();
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("id:") {
            if unquote(rest) == old_name {
                let id_start = line.find("id:").unwrap_or(0) + 3;
                let after: Vec<char> = characters[id_start..].to_vec();
                let leading = after
                    .iter()
                    .take_while(|character| character.is_whitespace())
                    .count();
                let start = id_start + leading;
                let quoted = matches!(characters.get(start), Some('"') | Some('\''));
                let name_start = if quoted { start + 1 } else { start };
                let end = name_start + old_length;
                if characters.len() >= end
                    && characters[name_start..end].iter().collect::<String>() == old_name
                {
                    edits.push(edit(index, name_start, end, new_name));
                }
            }
        }
        let mut position = 0;
        while position < characters.len() {
            if characters[position] == '#'
                && slice_starts_with(&characters, position + 1, &old_name)
            {
                let after = position + 1 + old_length;
                let boundary = characters
                    .get(after)
                    .is_none_or(|character| !is_identifier_char(*character));
                if boundary {
                    edits.push(edit(index, position + 1, after, new_name));
                }
                position = after;
                continue;
            }
            if characters[position] == '['
                && characters.get(position + 1) == Some(&'[')
                && slice_starts_with(&characters, position + 2, &old_name)
                && characters.get(position + 2 + old_length) == Some(&']')
                && characters.get(position + 3 + old_length) == Some(&']')
            {
                let start = position + 2;
                let end = start + old_length;
                edits.push(edit(index, start, end, new_name));
                position = end + 2;
                continue;
            }
            position += 1;
        }
    }
    if edits.is_empty() {
        return serde_json::Value::Null;
    }
    workspace_edit(uri, edits)
}

fn edit(line: usize, start: usize, end: usize, new_text: &str) -> serde_json::Value {
    serde_json::json!({
        "range": {
            "start": {"line": line, "character": start},
            "end": {"line": line, "character": end}
        },
        "newText": new_text
    })
}

fn workspace_edit(uri: &str, edits: Vec<serde_json::Value>) -> serde_json::Value {
    let mut changes = serde_json::Map::new();
    changes.insert(uri.to_string(), serde_json::Value::Array(edits));
    serde_json::json!({"changes": changes})
}

// --- code actions -----------------------------------------------------------

fn code_actions(
    uri: &str,
    text: &str,
    entry: &mut CachedDocument,
    value: &serde_json::Value,
) -> serde_json::Value {
    let mut actions: Vec<serde_json::Value> = Vec::new();
    let incoming: Vec<&serde_json::Value> = value
        .pointer("/params/context/diagnostics")
        .and_then(serde_json::Value::as_array)
        .map(|items| items.iter().collect())
        .unwrap_or_default();
    for diagnostic in incoming {
        let code = diagnostic
            .get("code")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if code == "SG-Lex-008" {
            if let Some(action) = heading_depth_action(uri, text, diagnostic) {
                actions.push(action);
            }
        }
    }
    if let Some(edit) = format_edit(text, entry) {
        actions.push(serde_json::json!({
            "title": "Format document",
            "kind": "source.fixAll",
            "edit": workspace_edit(uri, vec![edit])
        }));
    }
    serde_json::Value::Array(actions)
}

/// The quick fix of a heading whose tilde depth is outside two to six: the
/// run of tildes becomes `~~~~~~` when it is longer, `~~` otherwise.
///
/// The diagnostic of a heading depth names no line, so the heading is looked
/// up at the line of the diagnostic's range where that line carries one, and
/// otherwise the first heading of the document outside two to six tildes.
fn heading_depth_action(
    uri: &str,
    text: &str,
    diagnostic: &serde_json::Value,
) -> Option<serde_json::Value> {
    // Use the diagnostic's own span for the edit where it names a single-line
    // run of tildes in the source.
    let start_line = diagnostic
        .pointer("/range/start/line")
        .and_then(serde_json::Value::as_u64)
        .map(|line| line as usize);
    let end_line = diagnostic
        .pointer("/range/end/line")
        .and_then(serde_json::Value::as_u64)
        .map(|line| line as usize);
    let start_character = diagnostic
        .pointer("/range/start/character")
        .and_then(serde_json::Value::as_u64)
        .map(|character| character as usize);
    let end_character = diagnostic
        .pointer("/range/end/character")
        .and_then(serde_json::Value::as_u64)
        .map(|character| character as usize);
    if let (Some(line), Some(end_line), Some(start), Some(end)) =
        (start_line, end_line, start_character, end_character)
    {
        if line == end_line && end > start {
            let line_string = line_at(text, line);
            let characters: Vec<char> = line_string.chars().collect();
            if end <= characters.len()
                && characters[start..end]
                    .iter()
                    .all(|character| *character == '~')
            {
                let replacement = if end - start > 6 { "~~~~~~" } else { "~~" };
                return Some(serde_json::json!({
                    "title": "Use a heading depth of two to six tildes",
                    "kind": "quickfix",
                    "diagnostics": [diagnostic],
                    "edit": workspace_edit(uri, vec![edit(line, start, end, replacement)])
                }));
            }
        }
    }
    let hint = start_line.unwrap_or(0);
    let (line, start, tildes) = bad_heading(text, hint)?;
    let replacement = if tildes > 6 { "~~~~~~" } else { "~~" };
    Some(serde_json::json!({
        "title": "Use a heading depth of two to six tildes",
        "kind": "quickfix",
        "diagnostics": [diagnostic],
        "edit": workspace_edit(uri, vec![edit(line, start, start + tildes, replacement)])
    }))
}

/// A heading line whose tilde depth is outside two to six: its line, the
/// column of its first tilde and the tilde count.
fn bad_heading(text: &str, hint: usize) -> Option<(usize, usize, usize)> {
    let check = |line_index: usize| -> Option<(usize, usize, usize)> {
        let line_string = line_at(text, line_index);
        let characters: Vec<char> = line_string.chars().collect();
        let start = characters
            .iter()
            .take_while(|character| character.is_whitespace())
            .count();
        let tildes = characters[start..]
            .iter()
            .take_while(|character| **character == '~')
            .count();
        if tildes == 0 || (2..=6).contains(&tildes) {
            return None;
        }
        let rest: String = characters[start + tildes..].iter().collect();
        if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
            Some((line_index, start, tildes))
        } else {
            None
        }
    };
    if let Some(found) = check(hint) {
        return Some(found);
    }
    (0..text.lines().count()).find_map(check)
}

// --- semantic tokens --------------------------------------------------------

/// One semantic token of a line: its character columns, token type index and
/// modifier bitmask.
struct SemanticToken {
    start: usize,
    end: usize,
    token_type: usize,
    modifiers: u32,
}

fn push_token(
    tokens: &mut Vec<SemanticToken>,
    start: usize,
    end: usize,
    token_type: usize,
    modifiers: u32,
) {
    if end > start {
        tokens.push(SemanticToken {
            start,
            end,
            token_type,
            modifiers,
        });
    }
}

/// The semantic tokens of a document (`textDocument/semanticTokens/full`), in
/// the encoding of LSP: groups of five delta-encoded integers (delta line,
/// delta start column, length, token type, token modifiers). Code fences
/// carry no tokens; a `//` line is one `comment` token.
fn semantic_tokens(text: &str) -> serde_json::Value {
    let mut data: Vec<u64> = Vec::new();
    let mut previous_line = 0usize;
    let mut previous_start = 0usize;
    let mut in_fence = false;
    for (line_index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let mut tokens = semantic_line_tokens(line);
        tokens.sort_by_key(|token| (token.start, token.end));
        let mut last_end = 0usize;
        for token in tokens {
            if token.start < last_end || token.end <= token.start {
                continue;
            }
            let start = utf16_column(line, token.start);
            let end = utf16_column(line, token.end);
            let length = end.saturating_sub(start);
            if length == 0 {
                continue;
            }
            let delta_line = line_index - previous_line;
            let delta_start = if delta_line == 0 {
                start.saturating_sub(previous_start)
            } else {
                start
            };
            data.extend_from_slice(&[
                delta_line as u64,
                delta_start as u64,
                length as u64,
                token.token_type as u64,
                u64::from(token.modifiers),
            ]);
            previous_line = line_index;
            previous_start = start;
            last_end = token.end;
        }
    }
    serde_json::json!({"data": data})
}

/// The semantic tokens of one line of source.
fn semantic_line_tokens(line: &str) -> Vec<SemanticToken> {
    let mut tokens: Vec<SemanticToken> = Vec::new();
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return tokens;
    }
    let indent = line
        .chars()
        .take_while(|character| character.is_whitespace())
        .count();
    if trimmed.starts_with("//") {
        push_token(&mut tokens, indent, line.chars().count(), TOKEN_COMMENT, 0);
        return tokens;
    }
    if trimmed == "{" || trimmed == "}" {
        push_token(&mut tokens, indent, indent + 1, TOKEN_OPERATOR, 0);
        return tokens;
    }
    if trimmed.starts_with("use ") {
        push_use_tokens(line, indent, &mut tokens);
        return tokens;
    }
    if trimmed.starts_with("include ") {
        push_include_tokens(line, indent, &mut tokens);
        return tokens;
    }
    if trimmed.starts_with("template ") {
        push_template_tokens(line, indent, &mut tokens);
        return tokens;
    }
    if let Some((depth, title)) = heading(trimmed) {
        push_token(
            &mut tokens,
            indent,
            indent + depth,
            TOKEN_KEYWORD,
            MOD_DECLARATION,
        );
        let after_tildes: Vec<char> = line.chars().skip(indent + depth).collect();
        let whitespace = after_tildes
            .iter()
            .take_while(|character| character.is_whitespace())
            .count();
        let title_start = indent + depth + whitespace;
        let title_length = title.trim_end().chars().count();
        if title_length > 0 {
            push_token(
                &mut tokens,
                title_start,
                title_start + title_length,
                TOKEN_CLASS,
                MOD_DECLARATION,
            );
        }
        push_anchors_and_references(line, title_start + title_length, &mut tokens);
        return tokens;
    }
    if let Some((key, key_start, value, value_start)) = declaration(line) {
        let key_type = if matches!(
            key.as_str(),
            "type"
                | "id"
                | "nesting"
                | "title-from"
                | "title"
                | "locale"
                | "version"
                | "alias"
                | "insert"
        ) {
            TOKEN_KEYWORD
        } else {
            TOKEN_PROPERTY
        };
        push_token(
            &mut tokens,
            key_start,
            key_start + key.chars().count(),
            key_type,
            MOD_DECLARATION,
        );
        let chars: Vec<char> = line.chars().collect();
        let mut value_col = value_start.min(chars.len());
        while value_col < chars.len() && chars[value_col].is_whitespace() {
            value_col += 1;
        }
        match key.as_str() {
            "type" => {
                let value_length = value.chars().count();
                if let Some(dot) = value.find('.') {
                    let module_length = value[..dot].chars().count();
                    push_token(
                        &mut tokens,
                        value_col,
                        value_col + module_length,
                        TOKEN_NAMESPACE,
                        MOD_DECLARATION,
                    );
                    push_token(
                        &mut tokens,
                        value_col + module_length + 1,
                        value_col + value_length,
                        TOKEN_TYPE,
                        MOD_DECLARATION,
                    );
                } else {
                    push_token(
                        &mut tokens,
                        value_col,
                        value_col + value_length,
                        TOKEN_TYPE,
                        MOD_DECLARATION,
                    );
                }
            }
            "id" => {
                let identifier = unquote(&value);
                if !identifier.is_empty() {
                    let quoted = matches!(chars.get(value_col), Some('"') | Some('\''));
                    let start = if quoted { value_col + 1 } else { value_col };
                    push_token(
                        &mut tokens,
                        start,
                        start + identifier.chars().count(),
                        TOKEN_VARIABLE,
                        MOD_DECLARATION | MOD_DEFINITION,
                    );
                }
            }
            _ => {
                if !value.is_empty() {
                    push_value_tokens(&chars, value_col, &value, &mut tokens);
                }
            }
        }
        return tokens;
    }
    push_anchors_and_references(line, indent, &mut tokens);
    tokens
}

/// The semantic tokens of a `use <module>[@<version>] from "<path>"` line.
fn push_use_tokens(line: &str, indent: usize, tokens: &mut Vec<SemanticToken>) {
    let chars: Vec<char> = line.chars().collect();
    push_token(tokens, indent, indent + 3, TOKEN_KEYWORD, 0);
    let mut i = indent + 3;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    let module_start = i;
    while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '@' {
        i += 1;
    }
    if i > module_start {
        push_token(tokens, module_start, i, TOKEN_NAMESPACE, MOD_DECLARATION);
    }
    if i < chars.len() && chars[i] == '@' {
        let version_start = i + 1;
        i = version_start;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        push_token(tokens, version_start, i, TOKEN_STRING, 0);
    }
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        if chars[i] == '"' || chars[i] == '\'' {
            let quote = chars[i];
            let start = i + 1;
            let mut end = start;
            while end < chars.len() && chars[end] != quote {
                end += 1;
            }
            push_token(tokens, start, end, TOKEN_STRING, 0);
            i = if end < chars.len() { end + 1 } else { end };
            continue;
        }
        if chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '-' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '-')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if matches!(word.as_str(), "from" | "version") {
                push_token(tokens, start, i, TOKEN_KEYWORD, 0);
            }
            continue;
        }
        i += 1;
    }
}

/// The semantic tokens of an `include "<path>" [as name]` line.
fn push_include_tokens(line: &str, indent: usize, tokens: &mut Vec<SemanticToken>) {
    let chars: Vec<char> = line.chars().collect();
    push_token(tokens, indent, indent + 7, TOKEN_KEYWORD, 0);
    let mut i = indent + 7;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        if chars[i] == '"' || chars[i] == '\'' {
            let quote = chars[i];
            let start = i + 1;
            let mut end = start;
            while end < chars.len() && chars[end] != quote {
                end += 1;
            }
            push_token(tokens, start, end, TOKEN_STRING, 0);
            i = if end < chars.len() { end + 1 } else { end };
            continue;
        }
        if chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '-' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '-')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if word == "as" {
                push_token(tokens, start, i, TOKEN_KEYWORD, 0);
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
                let name_start = i;
                while i < chars.len()
                    && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '-')
                {
                    i += 1;
                }
                push_token(tokens, name_start, i, TOKEN_VARIABLE, MOD_DECLARATION);
            }
            continue;
        }
        i += 1;
    }
}

/// The semantic tokens of a `template <name>(…)` line.
fn push_template_tokens(line: &str, indent: usize, tokens: &mut Vec<SemanticToken>) {
    let chars: Vec<char> = line.chars().collect();
    push_token(tokens, indent, indent + 8, TOKEN_KEYWORD, 0);
    let mut i = indent + 8;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    let start = i;
    while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '-') {
        i += 1;
    }
    if i > start {
        push_token(
            tokens,
            start,
            i,
            TOKEN_FUNCTION,
            MOD_DECLARATION | MOD_DEFINITION,
        );
    }
    push_anchors_and_references(line, i, tokens);
}

/// The semantic tokens of a declaration value: quoted strings, `#id`
/// references, `[[id]]` anchors, numbers and the boolean keywords.
fn push_value_tokens(chars: &[char], start: usize, value: &str, tokens: &mut Vec<SemanticToken>) {
    let end = (start + value.chars().count()).min(chars.len());
    let mut i = start.min(chars.len());
    while i < end {
        let character = chars[i];
        if character == '"' || character == '\'' {
            let quote = character;
            let inner_start = i + 1;
            let mut j = inner_start;
            while j < end && chars[j] != quote {
                j += 1;
            }
            push_token(tokens, inner_start, j, TOKEN_STRING, 0);
            i = if j < end { j + 1 } else { j };
            continue;
        }
        if character == '[' && i + 1 < end && chars[i + 1] == '[' && i + 2 < end {
            let id_start = i + 2;
            let mut j = id_start;
            while j + 1 < end && !(chars[j] == ']' && chars[j + 1] == ']') {
                j += 1;
            }
            if j + 1 < end && chars[j] == ']' && chars[j + 1] == ']' {
                push_token(tokens, id_start, j, TOKEN_VARIABLE, MOD_DECLARATION);
                i = j + 2;
                continue;
            }
        }
        if character == '#' && i + 1 < end && is_identifier_char(chars[i + 1]) {
            let reference_start = i;
            let mut j = i + 1;
            while j < end && is_identifier_char(chars[j]) {
                j += 1;
            }
            push_token(tokens, reference_start, j, TOKEN_VARIABLE, MOD_READONLY);
            if j < end && chars[j] == '.' {
                let slot_start = j + 1;
                let mut k = slot_start;
                while k < end && is_identifier_char(chars[k]) {
                    k += 1;
                }
                push_token(tokens, slot_start, k, TOKEN_PROPERTY, 0);
                j = k;
            }
            i = j;
            continue;
        }
        if character.is_ascii_digit()
            || (character == '-' && i + 1 < end && chars[i + 1].is_ascii_digit())
        {
            let number_start = i;
            let mut j = i;
            if chars[j] == '-' {
                j += 1;
            }
            while j < end && chars[j].is_ascii_digit() {
                j += 1;
            }
            if j + 1 < end && chars[j] == '.' && chars[j + 1].is_ascii_digit() {
                j += 1;
                while j < end && chars[j].is_ascii_digit() {
                    j += 1;
                }
            }
            push_token(tokens, number_start, j, TOKEN_NUMBER, 0);
            i = j;
            continue;
        }
        if character.is_alphabetic() || character == '_' {
            let word_start = i;
            let mut j = i;
            while j < end && (chars[j].is_alphanumeric() || chars[j] == '_' || chars[j] == '-') {
                j += 1;
            }
            let word: String = chars[word_start..j].iter().collect();
            if matches!(word.as_str(), "true" | "false" | "null") {
                push_token(tokens, word_start, j, TOKEN_KEYWORD, 0);
            }
            i = j;
            continue;
        }
        i += 1;
    }
}

/// The `[[id]]` anchors and `#id` references of a prose line from `from`.
fn push_anchors_and_references(line: &str, from: usize, tokens: &mut Vec<SemanticToken>) {
    let chars: Vec<char> = line.chars().collect();
    let mut i = from.min(chars.len());
    while i < chars.len() {
        if chars[i] == '[' && i + 1 < chars.len() && chars[i + 1] == '[' {
            let id_start = i + 2;
            let mut j = id_start;
            while j + 1 < chars.len() && !(chars[j] == ']' && chars[j + 1] == ']') {
                j += 1;
            }
            if j + 1 < chars.len() && chars[j] == ']' && chars[j + 1] == ']' {
                push_token(tokens, id_start, j, TOKEN_VARIABLE, MOD_DECLARATION);
                i = j + 2;
                continue;
            }
        }
        if chars[i] == '#' && i + 1 < chars.len() && is_identifier_char(chars[i + 1]) {
            let reference_start = i;
            let mut j = i + 1;
            while j < chars.len() && is_identifier_char(chars[j]) {
                j += 1;
            }
            push_token(tokens, reference_start, j, TOKEN_VARIABLE, MOD_READONLY);
            while j < chars.len() && (chars[j] == '.' || chars[j] == '#') {
                let separator = chars[j];
                let start = j + 1;
                let mut k = start;
                while k < chars.len() && is_identifier_char(chars[k]) {
                    k += 1;
                }
                if k > start {
                    push_token(
                        tokens,
                        start,
                        k,
                        if separator == '.' {
                            TOKEN_PROPERTY
                        } else {
                            TOKEN_VARIABLE
                        },
                        if separator == '#' { MOD_READONLY } else { 0 },
                    );
                }
                j = k;
            }
            i = j;
            continue;
        }
        i += 1;
    }
}

// --- inlay hints ------------------------------------------------------------

/// The inlay hints of a document: the class of a `type:` declaration and the
/// declared type of each typed slot at the end of its line.
fn inlay_hints(
    text: &str,
    entry: &CachedDocument,
    range: Option<(usize, usize)>,
) -> serde_json::Value {
    let vocabulary = entry.vocabulary();
    let lines: Vec<&str> = text.lines().collect();
    let mut found: Vec<(usize, usize, String)> = Vec::new();
    for scope in &entry.outline {
        for declaration in &scope.declarations {
            let line = declaration.line;
            if let Some((start, end)) = range {
                if line < start || line > end {
                    continue;
                }
            }
            let line_text = lines.get(line).copied().unwrap_or("");
            let character = utf16_column(line_text, line_text.trim_end().chars().count());
            if declaration.key == "type" {
                let type_value = unquote(&declaration.value);
                let Some(class) = vocabulary.and_then(|vocabulary| vocabulary.class(&type_value))
                else {
                    continue;
                };
                found.push((line, character, format!("class {}", class.name)));
                continue;
            }
            let Some(type_value) = scope.type_value.as_deref() else {
                continue;
            };
            let Some(class) = vocabulary.and_then(|vocabulary| vocabulary.class(type_value)) else {
                continue;
            };
            let Some(slot) = class.slots.get(&declaration.key) else {
                continue;
            };
            let Some(slot_type) = slot.type_name.as_deref() else {
                continue;
            };
            let label = if slot.collection {
                format!(": {slot_type}[]")
            } else {
                format!(": {slot_type}")
            };
            found.push((line, character, label));
        }
    }
    found.sort_by_key(|(line, character, _)| (*line, *character));
    serde_json::Value::Array(
        found
            .into_iter()
            .map(|(line, character, label)| {
                serde_json::json!({
                    "position": {"line": line, "character": character},
                    "label": label,
                    "kind": 1,
                    "paddingLeft": true
                })
            })
            .collect(),
    )
}

// --- document links ---------------------------------------------------------

/// The import path of a `use <module> from "<path>"` line: the module, the
/// path and the character columns of the path inside the quotes.
fn use_import(line: &str) -> Option<(String, String, usize, usize)> {
    let chars: Vec<char> = line.chars().collect();
    let indent = chars
        .iter()
        .take_while(|character| character.is_whitespace())
        .count();
    if !slice_starts_with(&chars, indent, "use") {
        return None;
    }
    let after_use = indent + 3;
    if after_use < chars.len() && !chars[after_use].is_whitespace() {
        return None;
    }
    let mut i = after_use;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    let module_start = i;
    while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '@' {
        i += 1;
    }
    let module: String = chars[module_start..i].iter().collect();
    if i < chars.len() && chars[i] == '@' {
        i += 1;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
    }
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let word_start = i;
        while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '-')
        {
            i += 1;
        }
        if i == word_start {
            i += 1;
            continue;
        }
        let word: String = chars[word_start..i].iter().collect();
        if word == "from" {
            let (path, start, end) = quoted_path_at(&chars, i)?;
            return Some((module, path, start, end));
        }
    }
    None
}

/// The path of an `include "<path>"` line and the character columns of the
/// path inside the quotes.
fn include_import(line: &str) -> Option<(String, usize, usize)> {
    let chars: Vec<char> = line.chars().collect();
    let indent = chars
        .iter()
        .take_while(|character| character.is_whitespace())
        .count();
    if !slice_starts_with(&chars, indent, "include") {
        return None;
    }
    let after = indent + 7;
    if after < chars.len() && !chars[after].is_whitespace() {
        return None;
    }
    quoted_path_at(&chars, after)
}

/// The quoted string at or after a character index: its contents and the
/// character columns of the contents between the quotes.
fn quoted_path_at(chars: &[char], from: usize) -> Option<(String, usize, usize)> {
    let mut i = from;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    let quote = *chars.get(i)?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let start = i + 1;
    let mut end = start;
    while end < chars.len() && chars[end] != quote {
        end += 1;
    }
    if end >= chars.len() {
        return None;
    }
    Some((chars[start..end].iter().collect(), start, end))
}

/// Resolve a path the document names against its base directory, removing
/// `.` and `..` components without touching the filesystem.
fn resolve_import_path(uri: &str, relative: &str) -> PathBuf {
    let path = PathBuf::from(relative);
    if path.is_absolute() {
        return normalize_path(&path);
    }
    match document_base(uri) {
        Some(base) => normalize_path(&base.join(path)),
        None => normalize_path(&path),
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// The document links of a document: the model import paths of `use … from
/// "<path>"` and the paths of `include "<path>"`.
fn document_links(uri: &str, text: &str) -> serde_json::Value {
    let mut links: Vec<serde_json::Value> = Vec::new();
    let mut in_fence = false;
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some((module, path, start, end)) = use_import(line) {
            let target = resolve_import_path(uri, &path);
            links.push(serde_json::json!({
                "range": char_range(index, line, start, end),
                "target": file_uri(&target),
                "tooltip": format!("Model import `{module}`")
            }));
            continue;
        }
        if let Some((path, start, end)) = include_import(line) {
            let target = resolve_import_path(uri, &path);
            links.push(serde_json::json!({
                "range": char_range(index, line, start, end),
                "target": file_uri(&target),
                "tooltip": format!("Include `{path}`")
            }));
        }
    }
    serde_json::Value::Array(links)
}

// --- references -------------------------------------------------------------

/// What a reference request at a position names: an identifier (`id:`, `#id`
/// or `[[id]]`), a type value, or a template name.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ReferenceTarget {
    Identifier(String),
    TypeValue(String),
    Template(String),
}

/// The declaration of a `template <name>(…)` line: the name and its character
/// columns.
fn template_declaration(line: &str) -> Option<(String, usize, usize)> {
    let chars: Vec<char> = line.chars().collect();
    let indent = chars
        .iter()
        .take_while(|character| character.is_whitespace())
        .count();
    if !slice_starts_with(&chars, indent, "template") {
        return None;
    }
    let after = indent + 8;
    if after < chars.len() && !chars[after].is_whitespace() {
        return None;
    }
    let mut i = after;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    let start = i;
    while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '-') {
        i += 1;
    }
    if i == start {
        return None;
    }
    Some((chars[start..i].iter().collect(), start, i))
}

fn declares_identifier(text: &str, id: &str) -> bool {
    let anchor = format!("[[{id}]]");
    for line in text.lines() {
        if let Some((key, _, value, _)) = declaration(line) {
            if key == "id" && unquote(&value) == id {
                return true;
            }
        }
        if line.contains(&anchor) {
            return true;
        }
    }
    false
}

fn template_declared(text: &str, name: &str) -> bool {
    text.lines()
        .any(|line| template_declaration(line).is_some_and(|(declared, _, _)| declared == name))
}

/// The identifier, type value or template name at a position of a document.
fn reference_target(
    text: &str,
    entry: &CachedDocument,
    line: usize,
    character: usize,
) -> Option<ReferenceTarget> {
    let line_string = line_at(text, line);
    if let Some(scope) = active_scope(&entry.outline, line) {
        if let Some(declaration) = declaration_at(scope, line) {
            match declaration.key.as_str() {
                "id" => {
                    let identifier = unquote(&declaration.value);
                    if !identifier.is_empty() {
                        return Some(ReferenceTarget::Identifier(identifier));
                    }
                }
                "type" => {
                    let type_value = unquote(&declaration.value);
                    if !type_value.is_empty() {
                        return Some(ReferenceTarget::TypeValue(type_value));
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(identifier) = anchor_at(line_string, character) {
        return Some(ReferenceTarget::Identifier(identifier));
    }
    if let Some((name, start, end)) = template_declaration(line_string) {
        if character >= start && character <= end {
            return Some(ReferenceTarget::Template(name));
        }
    }
    let (token, _, _) = token_at(line_string, character)?;
    if let Some(reference) = token.strip_prefix('#') {
        let identifier = reference.split(['.', '#']).next().unwrap_or("");
        if !identifier.is_empty() {
            return Some(ReferenceTarget::Identifier(identifier.to_string()));
        }
    }
    if let Some(vocabulary) = entry.vocabulary() {
        if vocabulary.class(&token).is_some() || vocabulary.enumeration(&token).is_some() {
            return Some(ReferenceTarget::TypeValue(token));
        }
    }
    if declares_identifier(text, &token) {
        return Some(ReferenceTarget::Identifier(token));
    }
    if template_declared(text, &token) {
        return Some(ReferenceTarget::Template(token));
    }
    None
}

fn value_bounds(chars: &[char], value_start: usize, value: &str) -> (usize, usize) {
    let mut start = value_start.min(chars.len());
    while start < chars.len() && chars[start].is_whitespace() {
        start += 1;
    }
    let end = (start + value.chars().count()).min(chars.len());
    (start, end)
}

fn location_json(
    uri: &str,
    line: usize,
    line_text: &str,
    start: usize,
    end: usize,
) -> serde_json::Value {
    serde_json::json!({"uri": uri, "range": char_range(line, line_text, start, end)})
}

fn anchor_occurrences(chars: &[char], id: &str) -> Vec<(usize, usize)> {
    let id_chars: Vec<char> = id.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i + 1 < chars.len() {
        if chars[i] == '[' && chars[i + 1] == '[' {
            let start = i + 2;
            let mut end = start;
            while end + 1 < chars.len() && !(chars[end] == ']' && chars[end + 1] == ']') {
                end += 1;
            }
            if end + 1 < chars.len() && chars[end] == ']' && chars[end + 1] == ']' {
                if chars[start..end] == id_chars[..] {
                    found.push((start, end));
                }
                i = end + 2;
                continue;
            }
        }
        i += 1;
    }
    found
}

fn hash_reference_occurrences(chars: &[char], id: &str) -> Vec<(usize, usize)> {
    let id_chars: Vec<char> = id.chars().collect();
    let mut found = Vec::new();
    if id_chars.is_empty() {
        return found;
    }
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '#'
            && i + 1 + id_chars.len() <= chars.len()
            && chars[i + 1..i + 1 + id_chars.len()] == id_chars[..]
        {
            let start = i + 1;
            let end = start + id_chars.len();
            if end >= chars.len() || !is_identifier_char(chars[end]) {
                found.push((start, end));
            }
            i = end;
            continue;
        }
        i += 1;
    }
    found
}

fn token_occurrences(chars: &[char], needle: &str) -> Vec<(usize, usize)> {
    let needle_chars: Vec<char> = needle.chars().collect();
    let mut found = Vec::new();
    if needle_chars.is_empty() {
        return found;
    }
    let length = needle_chars.len();
    let mut i = 0;
    while i + length <= chars.len() {
        if chars[i..i + length] == needle_chars[..] {
            let before_ok = i == 0
                || (!is_identifier_char(chars[i - 1])
                    && chars[i - 1] != '#'
                    && !(chars[i - 1] == '.' && i >= 2 && is_identifier_char(chars[i - 2])));
            let after = i + length;
            let after_ok = after >= chars.len()
                || (!is_identifier_char(chars[after])
                    && !(chars[after] == '.'
                        && after + 1 < chars.len()
                        && is_identifier_char(chars[after + 1])));
            if before_ok && after_ok {
                found.push((i, after));
                i = after;
                continue;
            }
        }
        i += 1;
    }
    found
}

fn template_call_occurrences(chars: &[char], name: &str) -> Vec<(usize, usize)> {
    let name_chars: Vec<char> = name.chars().collect();
    let mut found = Vec::new();
    if name_chars.is_empty() {
        return found;
    }
    let mut i = 0;
    while i + name_chars.len() <= chars.len() {
        if chars[i..i + name_chars.len()] == name_chars[..] {
            let before_ok = i == 0 || !is_identifier_char(chars[i - 1]);
            let end = i + name_chars.len();
            let mut after = end;
            while after < chars.len() && chars[after].is_whitespace() {
                after += 1;
            }
            if before_ok && after < chars.len() && chars[after] == '(' {
                found.push((i, end));
                i = end;
                continue;
            }
        }
        i += 1;
    }
    found
}

/// The locations of every occurrence of a target in one document.
fn reference_locations(
    uri: &str,
    text: &str,
    target: &ReferenceTarget,
    include_declaration: bool,
) -> serde_json::Value {
    let mut locations: Vec<serde_json::Value> = Vec::new();
    let mut in_fence = false;
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || trimmed.starts_with("//") {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let declaration_info = declaration(line);
        match target {
            ReferenceTarget::Identifier(id) => {
                if let Some((key, _, value, value_start)) = &declaration_info {
                    if key == "id" && unquote(value) == id.as_str() && include_declaration {
                        let (mut start, _) = value_bounds(&chars, *value_start, value);
                        if chars.get(start) == Some(&'"') || chars.get(start) == Some(&'\'') {
                            start += 1;
                        }
                        let end = (start + id.chars().count()).min(chars.len());
                        if end > start {
                            locations.push(location_json(uri, index, line, start, end));
                        }
                    }
                }
                for (start, end) in anchor_occurrences(&chars, id) {
                    if include_declaration {
                        locations.push(location_json(uri, index, line, start, end));
                    }
                }
                for (start, end) in hash_reference_occurrences(&chars, id) {
                    locations.push(location_json(uri, index, line, start, end));
                }
            }
            ReferenceTarget::TypeValue(type_value) => {
                let is_declaration = declaration_info.as_ref().is_some_and(|(key, _, value, _)| {
                    key == "type" && unquote(value) == type_value.as_str()
                });
                if is_declaration && !include_declaration {
                    continue;
                }
                for (start, end) in token_occurrences(&chars, type_value) {
                    locations.push(location_json(uri, index, line, start, end));
                }
            }
            ReferenceTarget::Template(name) => {
                if let Some((declared, start, end)) = template_declaration(line) {
                    if declared == name.as_str() {
                        if include_declaration {
                            locations.push(location_json(uri, index, line, start, end));
                        }
                        continue;
                    }
                }
                for (start, end) in template_call_occurrences(&chars, name) {
                    locations.push(location_json(uri, index, line, start, end));
                }
            }
        }
    }
    serde_json::Value::Array(locations)
}

// --- workspace symbols ------------------------------------------------------

fn collect_workspace_files(root: &Path, files: &mut Vec<PathBuf>) {
    if files.len() >= MAX_WORKSPACE_FILES {
        return;
    }
    if root.is_file() {
        if root.extension().is_some_and(|extension| extension == "sel") {
            files.push(root.to_path_buf());
        }
        return;
    }
    collect_dir(root, 0, files);
}

fn collect_dir(dir: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    if files.len() >= MAX_WORKSPACE_FILES || depth > 10 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    children.sort();
    for child in children {
        if files.len() >= MAX_WORKSPACE_FILES {
            return;
        }
        let name = child
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if name.starts_with('.') || name == "target" || name == "node_modules" {
            continue;
        }
        if child.is_dir() {
            collect_dir(&child, depth + 1, files);
        } else if child
            .extension()
            .is_some_and(|extension| extension == "sel")
        {
            files.push(child);
        }
    }
}

/// The workspace symbols of one document: its sections, typed blocks carrying
/// an identifier or title, template declarations and `[[id]]` anchors.
fn symbols_in(uri: &str, text: &str) -> Vec<serde_json::Value> {
    let mut symbols: Vec<serde_json::Value> = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    for scope in outline(text) {
        let (name, kind, detail) = match scope.kind {
            ScopeKind::Section => {
                let name = scope
                    .title
                    .clone()
                    .or_else(|| scope.type_value.clone())
                    .or_else(|| scope.id.clone())
                    .unwrap_or_else(|| "section".to_string());
                (name, 3u64, scope.type_value.clone())
            }
            ScopeKind::Block => {
                let Some(name) = scope.id.clone().or_else(|| scope.title.clone()) else {
                    continue;
                };
                (name, 5u64, scope.type_value.clone())
            }
        };
        let line_text = lines.get(scope.start_line).copied().unwrap_or("");
        let mut symbol = serde_json::json!({
            "name": name,
            "kind": kind,
            "location": {
                "uri": uri,
                "range": char_range(scope.start_line, line_text, 0, line_text.chars().count())
            }
        });
        if let Some(detail) = detail {
            symbol["containerName"] = serde_json::json!(detail);
        }
        symbols.push(symbol);
    }
    for (index, line) in lines.iter().enumerate() {
        if let Some((name, _, _)) = template_declaration(line) {
            symbols.push(serde_json::json!({
                "name": name,
                "kind": 12,
                "location": {
                    "uri": uri,
                    "range": char_range(index, line, 0, line.chars().count())
                }
            }));
        }
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i + 1 < chars.len() {
            if chars[i] == '[' && chars[i + 1] == '[' {
                let start = i + 2;
                let mut end = start;
                while end + 1 < chars.len() && !(chars[end] == ']' && chars[end + 1] == ']') {
                    end += 1;
                }
                if end + 1 < chars.len()
                    && chars[end] == ']'
                    && chars[end + 1] == ']'
                    && end > start
                {
                    let name: String = chars[start..end].iter().collect();
                    symbols.push(serde_json::json!({
                        "name": name,
                        "kind": 13,
                        "location": {
                            "uri": uri,
                            "range": char_range(index, line, start, end)
                        }
                    }));
                    i = end + 2;
                    continue;
                }
            }
            i += 1;
        }
    }
    symbols
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outline_finds_sections_blocks_and_their_types() {
        let text = "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\n{\ntype: rice.sample\nmass: 2.5 µg\n}\n\n```ruby\n# not a heading\n```\n";
        let scopes = outline(text);
        let section = scopes
            .iter()
            .find(|scope| scope.kind == ScopeKind::Section)
            .expect("the section is in the outline");
        assert_eq!(section.title.as_deref(), Some("Scope"));
        assert_eq!(
            section.type_value.as_deref(),
            Some("iso-standard.section.scope")
        );
        assert_eq!(section.id.as_deref(), Some("scope"));
        let block = scopes
            .iter()
            .find(|scope| scope.kind == ScopeKind::Block)
            .expect("the typed block is in the outline");
        assert_eq!(block.type_value.as_deref(), Some("rice.sample"));
        assert_eq!(block.declarations.len(), 2);
        assert!(scopes
            .iter()
            .all(|scope| scope.title.as_deref() != Some("not a heading")));
    }

    #[test]
    fn a_declaration_splits_key_and_value_columns() {
        let (key, key_start, value, value_start) =
            declaration("  header-rows: 1").expect("the declaration parses");
        assert_eq!(key, "header-rows");
        assert_eq!(key_start, 2);
        assert_eq!(value, "1");
        assert_eq!(value_start, 14);
    }

    #[test]
    fn the_initialize_locale_setting_is_read_in_every_spelling() {
        let options = serde_json::json!({
            "params": {"initializationOptions": {"locale": "ja"}}
        });
        assert_eq!(request_locale(&options).as_deref(), Some("ja"));
        let flat = serde_json::json!({"params": {"locale": "fr"}});
        assert_eq!(request_locale(&flat).as_deref(), Some("fr"));
        let settings = serde_json::json!({"params": {"settings": {"locale": "ar"}}});
        assert_eq!(request_locale(&settings).as_deref(), Some("ar"));
        assert_eq!(request_locale(&serde_json::json!({"params": {}})), None);
        let changed = serde_json::json!({
            "params": {"settings": {"locale": "ja"}}
        });
        assert_eq!(request_setting_locale(&changed).as_deref(), Some("ja"));
    }

    #[test]
    fn a_heading_depth_diagnostic_gets_a_quick_fix() {
        let value = serde_json::json!({
            "params": {"context": {"diagnostics": [{
                "code": "SG-Lex-008",
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 2, "character": 5}}
            }]}}
        });
        let text = "~~~~~~~ Bad\n\nBody.\n";
        let mut entry = CachedDocument::build(
            DocumentKey::of_locale(text, document_base("file:///tmp/x.sel"), None),
            text,
        );
        let actions = code_actions("file:///tmp/x.sel", text, &mut entry, &value);
        assert!(
            actions
                .as_array()
                .unwrap()
                .iter()
                .any(|action| action["kind"] == "quickfix"),
            "{actions}"
        );
    }

    #[test]
    fn a_token_covers_type_values_and_references() {
        let (token, start, end) = token_at("type: iso-standard.section.scope", 10).unwrap();
        assert_eq!(token, "iso-standard.section.scope");
        assert_eq!((start, end), (6, 32));
        let (token, _, _) = token_at("see #scope.title now", 9).unwrap();
        assert_eq!(token, "#scope.title");
    }

    /// A fresh temporary directory with `models/m.lml` written under it.
    fn temp_model_dir(name: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-lsp-{name}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(dir.join("models")).expect("the temp directory is created");
        std::fs::write(
            dir.join("models/m.lml"),
            "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n    attribute moisture, String\n  }\n}\n",
        )
        .expect("the model writes");
        dir
    }

    #[test]
    fn the_document_cache_reuses_the_parse_of_an_unchanged_document() {
        let mut workspace = Workspace::new();
        let uri = "file:///tmp/selagraph-cache-hit.sel";
        let text = "~~ Scope\n\nBody.\n";
        workspace.update(uri, text.to_string(), Some(1));
        assert_eq!(workspace.cache.stats.misses, 1);
        assert_eq!(workspace.cache.stats.hits, 0);
        assert_eq!(workspace.cache.len(), 1);

        // A request looks the same text up again: the cached parse is reused.
        let (_, entry) = workspace.cached(uri).expect("the document is open");
        assert!(entry.parsed().is_some());
        assert_eq!(workspace.cache.stats.hits, 1);
        assert_eq!(workspace.cache.stats.misses, 1);

        // The published diagnostics are the cached ones, with the version.
        let (version, diagnostics) = workspace.diagnostics(uri).expect("the document is open");
        assert_eq!(version, Some(1));
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(workspace.cache.stats.hits, 2);
        assert_eq!(workspace.cache.stats.misses, 1);
    }

    #[test]
    fn a_change_invalidates_only_the_changed_document() {
        let mut workspace = Workspace::new();
        let first = "file:///tmp/selagraph-cache-a.sel";
        let second = "file:///tmp/selagraph-cache-b.sel";
        workspace.update(first, "~~ A\n\ntext\n".to_string(), Some(1));
        workspace.update(second, "~~ B\n\ntext\n".to_string(), Some(1));
        assert_eq!(workspace.cache.stats.misses, 2);
        assert_eq!(workspace.cache.len(), 2);

        // Editing the first document drops only its previous entry.
        workspace.update(first, "~~ A\n\nchanged\n".to_string(), Some(2));
        assert_eq!(workspace.cache.stats.invalidations, 1);
        assert_eq!(workspace.cache.stats.misses, 3);
        assert_eq!(workspace.cache.len(), 2);
        workspace
            .cached(second)
            .expect("the second document is open");
        assert_eq!(workspace.cache.stats.hits, 1);
        assert_eq!(workspace.cache.stats.misses, 3);

        // The previous text of the first document is no longer cached, even
        // under another document with the same base directory.
        let third = "file:///tmp/selagraph-cache-c.sel";
        workspace.update(third, "~~ A\n\ntext\n".to_string(), Some(1));
        assert_eq!(workspace.cache.stats.misses, 4);

        // Closing a document drops its entry.
        workspace.close(second);
        assert_eq!(workspace.cache.len(), 2);
    }

    #[test]
    fn the_document_cache_evicts_the_least_recently_used_entry() {
        let mut cache = DocumentCache::new(2);
        let one = "~~ One\n\nBody.\n";
        let two = "~~ Two\n\nBody.\n";
        let three = "~~ Three\n\nBody.\n";
        let key_one = DocumentKey::of_locale(one, None, None);
        let key_two = DocumentKey::of_locale(two, None, None);
        let key_three = DocumentKey::of_locale(three, None, None);
        let _ = cache.get_or_insert(key_one.clone(), one);
        let _ = cache.get_or_insert(key_two.clone(), two);
        // Touch `one` so `two` is the least recently used.
        let _ = cache.get_or_insert(key_one.clone(), one);
        assert_eq!(cache.stats.hits, 1);
        let _ = cache.get_or_insert(key_three.clone(), three);
        assert_eq!(cache.stats.evictions, 1);
        assert_eq!(cache.len(), 2);
        let _ = cache.get_or_insert(key_one, one);
        assert_eq!(cache.stats.hits, 2, "`one` was touched before `three`");
        let _ = cache.get_or_insert(key_two, two);
        assert_eq!(cache.stats.misses, 4, "`two` was evicted");
    }

    #[test]
    fn the_cache_reuses_diagnostics_and_the_formatted_text() {
        let mut workspace = Workspace::new();
        let uri = "file:///tmp/selagraph-cache-format.sel";
        let text = "~~ Scope\ntype:   iso-standard.section.scope\n";
        workspace.update(uri, text.to_string(), Some(1));
        let (version, diagnostics) = workspace.diagnostics(uri).expect("the document is open");
        assert_eq!(version, Some(1));
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let (text, entry) = workspace.cached(uri).expect("the document is open");
        let edit = format_edit(text, entry).expect("the document formats");
        assert_eq!(
            edit["newText"],
            "~~ Scope\ntype: iso-standard.section.scope\n"
        );
        // Formatting again reuses the canonical text held by the entry.
        let again = format_edit(text, entry).expect("the document formats");
        assert_eq!(again, edit);
        assert!(matches!(entry.formatted, FormatCache::Text(_)));

        // A document with a diagnostic keeps its diagnostics cached and is
        // not formatted.
        let broken_uri = "file:///tmp/selagraph-cache-broken.sel";
        let broken = "{\ntype: note\n";
        workspace.update(broken_uri, broken.to_string(), Some(1));
        let (_, diagnostics) = workspace
            .diagnostics(broken_uri)
            .expect("the document is open");
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "SG-Lex-002"));
        let (text, entry) = workspace.cached(broken_uri).expect("the document is open");
        assert!(entry.parsed().is_none());
        assert!(format_edit(text, entry).is_none());
    }

    #[test]
    fn hover_shows_model_documentation_and_deprecation() {
        let dir = temp_model_dir("documentation");
        std::fs::write(
            dir.join("models/m.selm"),
            "lml \"1.0\"\n\nmodels M {\n  /// A sample of rice.\n  class Sample {\n    /// The mass of the sample.\n    attribute mass, String { cardinality 1 }\n    /// A retired slot.\n    @deprecated: \"1.1\", replacement: mass\n    attribute moisture, String\n  }\n\n  /// The obligation.\n  enum Obligation {\n    /// Required.\n    value normative\n    /// Optional.\n    value informative\n  }\n}\n",
        )
        .expect("the model writes");
        let uri = format!("file://{}", dir.join("doc.sel").display());
        let source = "use m from \"models/m.selm\"\n\n~~ Scope\ntype: m.sample\nid: scope\n\nmass: 2.5 µg\nmoisture: 0.1\n";
        let mut workspace = Workspace::new();
        workspace.update(&uri, source.to_string(), Some(1));
        let (text, entry) = workspace.cached(&uri).expect("the document is open");
        let type_hover = hover(text, entry, 3, 8);
        assert!(
            type_hover["contents"]["value"]
                .as_str()
                .unwrap_or("")
                .contains("A sample of rice."),
            "{type_hover}"
        );
        let slot_hover = hover(text, entry, 6, 2);
        assert!(
            slot_hover["contents"]["value"]
                .as_str()
                .unwrap_or("")
                .contains("The mass of the sample."),
            "{slot_hover}"
        );
        let deprecated_hover = hover(text, entry, 7, 2);
        let value = deprecated_hover["contents"]["value"].as_str().unwrap_or("");
        assert!(value.contains("A retired slot."), "{deprecated_hover}");
        assert!(
            value.contains("Deprecated since version 1.1 — use `mass`."),
            "{deprecated_hover}"
        );
        let vocabulary = entry.vocabulary().expect("the document parses");
        let enum_hover = hover_type("m.obligation", Some(vocabulary));
        let value = enum_hover["contents"]["value"].as_str().unwrap_or("");
        assert!(value.contains("The obligation."), "{enum_hover}");
        assert!(value.contains("Required."), "{enum_hover}");
        assert!(value.contains("Optional."), "{enum_hover}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn requests_reuse_the_cached_parse_and_vocabulary() {
        let dir = temp_model_dir("requests");
        let uri = format!("file://{}", dir.join("doc.sel").display());
        let source =
            "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\nid: scope\n\nmass: 2.5 µg\n";
        let mut workspace = Workspace::new();
        workspace.update(&uri, source.to_string(), Some(1));
        assert_eq!(workspace.cache.stats.misses, 1);
        let (text, entry) = workspace.cached(&uri).expect("the document is open");
        let hovered = hover(text, entry, 3, 8);
        assert!(
            hovered["contents"]["value"]
                .as_str()
                .unwrap_or("")
                .contains("m.sample"),
            "{hovered}"
        );
        let completed = completion(text, entry, 3, 8);
        let labels: Vec<&str> = completed
            .as_array()
            .expect("completion is an array")
            .iter()
            .filter_map(|item| item["label"].as_str())
            .collect();
        assert_eq!(labels, vec!["m.sample"], "{completed}");
        let defined = definition(&uri, text, entry, 3, 8);
        assert!(
            defined["uri"]
                .as_str()
                .unwrap_or("")
                .ends_with("models/m.lml"),
            "{defined}"
        );
        assert_eq!(workspace.cache.stats.misses, 1, "requests do not reparse");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn recomputing_diagnostics_and_completion_of_a_large_document_is_fast() {
        let dir = temp_model_dir("latency");
        let uri = format!("file://{}", dir.join("large.sel").display());
        let mut text = String::from(
            "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\nid: scope\n\nmass: 2.5 µg\n\n",
        );
        let mut index = 0;
        while text.len() < 100_000 {
            text.push_str(&format!(
                "~~ Section {index}\n\nParagraph {index} of the large document: the model graph records every section and every block of the document, and the parser reads them all.\n\n"
            ));
            index += 1;
        }
        let mut workspace = Workspace::new();
        let started = std::time::Instant::now();
        workspace.update(&uri, text.clone(), Some(1));
        let (text_ref, entry) = workspace.cached(&uri).expect("the document is open");
        let completed = completion(text_ref, entry, 3, 8);
        let elapsed = started.elapsed();
        assert!(!completed
            .as_array()
            .expect("completion is an array")
            .is_empty());
        assert_eq!(
            workspace.cache.stats.misses, 1,
            "completion reuses the cached parse of the document"
        );
        eprintln!("latency: {} bytes in {elapsed:?}", text.len());
        assert!(
            elapsed < std::time::Duration::from_secs(30),
            "diagnostics and completion of a {} byte document took {elapsed:?}",
            text.len()
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Decode the semantic-token data array of LSP into
    /// `(line, start, length, token_type, modifiers)` tuples.
    fn decode_semantic_tokens(data: &[u64]) -> Vec<(usize, usize, usize, usize, usize)> {
        let mut decoded = Vec::new();
        let mut line = 0usize;
        let mut start = 0usize;
        for chunk in data.chunks(5) {
            let delta_line = chunk[0] as usize;
            let delta_start = chunk[1] as usize;
            if delta_line == 0 {
                start += delta_start;
            } else {
                line += delta_line;
                start = delta_start;
            }
            decoded.push((
                line,
                start,
                chunk[2] as usize,
                chunk[3] as usize,
                chunk[4] as usize,
            ));
        }
        decoded
    }

    #[test]
    fn semantic_tokens_cover_types_slots_references_anchors_and_comments() {
        let source = "use m from \"models/m.lml\"\n\n// a note\n~~ Scope\ntype: m.sample\nid: scope\n\nmass: 2.5 µg\n\nThe mass is #scope and [[anchor]].\n";
        let value = semantic_tokens(source);
        let data: Vec<u64> = value["data"]
            .as_array()
            .expect("the data array")
            .iter()
            .map(|number| number.as_u64().expect("integers"))
            .collect();
        assert_eq!(data.len() % 5, 0);
        let decoded = decode_semantic_tokens(&data);
        // `use m from "models/m.lml"`: the module is a namespace, the path a string.
        assert!(decoded
            .iter()
            .any(|(line, start, length, token_type, _)| *line == 0
                && *start == 4
                && *length == 1
                && SEMANTIC_TOKEN_TYPES[*token_type] == "namespace"));
        assert!(decoded.iter().any(|(line, _, _, token_type, _)| *line == 0
            && SEMANTIC_TOKEN_TYPES[*token_type] == "string"));
        // A `//` line is one comment token.
        assert!(decoded.iter().any(|(line, _, _, token_type, _)| *line == 2
            && SEMANTIC_TOKEN_TYPES[*token_type] == "comment"));
        // The heading's tildes are a keyword, its title a class.
        assert!(decoded.iter().any(|(line, start, length, token_type, _)| {
            *line == 3
                && *start == 0
                && *length == 2
                && SEMANTIC_TOKEN_TYPES[*token_type] == "keyword"
        }));
        assert!(decoded.iter().any(|(line, start, length, token_type, _)| {
            *line == 3
                && *start == 3
                && *length == 5
                && SEMANTIC_TOKEN_TYPES[*token_type] == "class"
        }));
        // `type: m.sample`: the key is a keyword, the module a namespace and
        // the class path a type.
        assert!(decoded.iter().any(|(line, start, length, token_type, _)| {
            *line == 4
                && *start == 0
                && *length == 4
                && SEMANTIC_TOKEN_TYPES[*token_type] == "keyword"
        }));
        assert!(decoded.iter().any(|(line, start, length, token_type, _)| {
            *line == 4
                && *start == 6
                && *length == 1
                && SEMANTIC_TOKEN_TYPES[*token_type] == "namespace"
        }));
        assert!(decoded.iter().any(|(line, start, length, token_type, _)| {
            *line == 4 && *start == 8 && *length == 6 && SEMANTIC_TOKEN_TYPES[*token_type] == "type"
        }));
        // `id: scope` declares a variable.
        assert!(decoded
            .iter()
            .any(|(line, start, length, token_type, modifiers)| {
                *line == 5
                    && *start == 4
                    && *length == 5
                    && SEMANTIC_TOKEN_TYPES[*token_type] == "variable"
                    && (*modifiers & MOD_DECLARATION as usize) != 0
            }));
        // `mass: 2.5 µg` is a property key and a number.
        assert!(decoded.iter().any(|(line, start, length, token_type, _)| {
            *line == 7
                && *start == 0
                && *length == 4
                && SEMANTIC_TOKEN_TYPES[*token_type] == "property"
        }));
        assert!(decoded.iter().any(|(line, start, length, token_type, _)| {
            *line == 7
                && *start == 6
                && *length == 3
                && SEMANTIC_TOKEN_TYPES[*token_type] == "number"
        }));
        // Prose references and anchors are tokens too.
        assert!(decoded
            .iter()
            .any(|(line, start, length, token_type, modifiers)| {
                *line == 9
                    && *start == 12
                    && *length == 6
                    && SEMANTIC_TOKEN_TYPES[*token_type] == "variable"
                    && (*modifiers & MOD_READONLY as usize) != 0
            }));
        assert!(decoded
            .iter()
            .any(|(line, start, length, token_type, modifiers)| {
                *line == 9
                    && *start == 25
                    && *length == 6
                    && SEMANTIC_TOKEN_TYPES[*token_type] == "variable"
                    && (*modifiers & MOD_DECLARATION as usize) != 0
            }));
    }

    #[test]
    fn inlay_hints_report_the_class_and_declared_slot_types() {
        let dir = temp_model_dir("inlay-hints");
        let uri = format!("file://{}", dir.join("doc.sel").display());
        let source = "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\nid: scope\n\nmass: 2.5 µg\nmoisture: 0.1\n";
        let mut workspace = Workspace::new();
        workspace.update(&uri, source.to_string(), Some(1));
        let (text, entry) = workspace.cached(&uri).expect("the document is open");
        let hints = inlay_hints(text, entry, None);
        let hints = hints.as_array().expect("hints are an array");
        assert_eq!(hints.len(), 3, "{hints:?}");
        assert_eq!(hints[0]["position"]["line"], 3);
        assert_eq!(hints[0]["label"], "class Sample");
        assert_eq!(hints[1]["position"]["line"], 6);
        assert_eq!(hints[1]["label"], ": String");
        assert_eq!(hints[2]["position"]["line"], 7);
        assert_eq!(hints[2]["label"], ": String");
        // A range restricts the hints to the lines it names.
        let restricted = inlay_hints(text, entry, Some((3, 3)));
        let restricted = restricted.as_array().expect("hints are an array");
        assert_eq!(restricted.len(), 1, "{restricted:?}");
        assert_eq!(restricted[0]["label"], "class Sample");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn document_links_link_model_imports_and_includes() {
        let dir = temp_model_dir("document-links");
        let uri = format!("file://{}", dir.join("doc.sel").display());
        let source = "use m from \"models/m.lml\"\ninclude \"parts/extra.sel\"\n\n~~ Scope\n";
        let links = document_links(&uri, source);
        let links = links.as_array().expect("links are an array");
        assert_eq!(links.len(), 2, "{links:?}");
        let model_target = links[0]["target"].as_str().unwrap_or("");
        let model_path = Path::new(model_target.strip_prefix("file://").unwrap_or(model_target));
        assert_eq!(
            normalize_path(model_path),
            normalize_path(&dir.join("models/m.lml")),
            "{links:?}"
        );
        assert_eq!(links[0]["tooltip"], "Model import `m`");
        assert_eq!(
            links[0]["range"]["start"],
            serde_json::json!({"line": 0, "character": 12})
        );
        assert_eq!(
            links[0]["range"]["end"],
            serde_json::json!({"line": 0, "character": 24})
        );
        let include_target = links[1]["target"].as_str().unwrap_or("");
        let include_path = Path::new(
            include_target
                .strip_prefix("file://")
                .unwrap_or(include_target),
        );
        assert_eq!(
            normalize_path(include_path),
            normalize_path(&dir.join("parts/extra.sel")),
            "{links:?}"
        );
        assert_eq!(links[1]["tooltip"], "Include `parts/extra.sel`");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn references_find_identifiers_type_values_and_templates() {
        let dir = temp_model_dir("references");
        let uri = format!("file://{}", dir.join("doc.sel").display());
        let source = "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\nid: scope\n\nmass: 2.5 µg\n\nSee #scope and [[anchor]] and m.sample.\n";
        let mut workspace = Workspace::new();
        workspace.update(&uri, source.to_string(), Some(1));

        // The identifier declared by `id: scope`: the declaration and the
        // `#scope` reference.
        let locations = workspace.references(&uri, 4, 5, true);
        let locations = locations.as_array().expect("locations are an array");
        assert_eq!(locations.len(), 2, "{locations:?}");
        let declared = workspace.references(&uri, 4, 5, false);
        let declared = declared.as_array().expect("locations are an array");
        assert_eq!(declared.len(), 1, "{declared:?}");
        assert_eq!(declared[0]["range"]["start"]["line"], 8);

        // The type value: its declaration and the prose occurrence.
        let types = workspace.references(&uri, 3, 8, true);
        let types = types.as_array().expect("locations are an array");
        assert_eq!(types.len(), 2, "{types:?}");
        let types_without_declaration = workspace.references(&uri, 3, 8, false);
        assert_eq!(
            types_without_declaration
                .as_array()
                .expect("locations are an array")
                .len(),
            1
        );

        // A second open document referencing the same identifier is searched.
        let other = format!("file://{}", dir.join("other.sel").display());
        workspace.update(&other, "~~ Other\n\nSee #scope.\n".to_string(), Some(1));
        let across = workspace.references(&uri, 4, 5, true);
        let across = across.as_array().expect("locations are an array");
        assert!(
            across.iter().any(|location| location["uri"]
                .as_str()
                .unwrap_or("")
                .ends_with("other.sel")),
            "{across:?}"
        );

        // The template name: its declaration and the call.
        let template_uri = format!("file://{}", dir.join("template.sel").display());
        let template_source = "template greeting(name: String) -> String {\n  title: name\n}\n\n{ greeting(\"x\") }\n";
        workspace.update(&template_uri, template_source.to_string(), Some(1));
        let templates = workspace.references(&template_uri, 0, 12, true);
        let templates = templates.as_array().expect("locations are an array");
        assert_eq!(templates.len(), 2, "{templates:?}");
        let templates_without_declaration = workspace.references(&template_uri, 0, 12, false);
        assert_eq!(
            templates_without_declaration
                .as_array()
                .expect("locations are an array")
                .len(),
            1
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn workspace_symbols_search_sections_templates_ids_and_anchors() {
        let dir = temp_model_dir("workspace-symbols");
        let first = dir.join("first.sel");
        let second = dir.join("nested/second.sel");
        std::fs::create_dir_all(second.parent().expect("the nested directory"))
            .expect("the nested directory creates");
        std::fs::write(
            &first,
            "~~ Scope\nid: scope\n\ntemplate greeting(name: String) -> String {\n  title: name\n}\n\n[[anchor]]\n",
        )
        .expect("the document writes");
        std::fs::write(&second, "~~ Second Scope\n\nBody.\n").expect("the document writes");
        let uri = format!("file://{}", dir.join("open.sel").display());
        let mut workspace = Workspace::new();
        workspace.set_roots(vec![dir.clone()]);
        workspace.update(&uri, "~~ Open Section\n\nBody.\n".to_string(), Some(1));
        let all = workspace.workspace_symbols("");
        let all = all.as_array().expect("symbols are an array");
        let names: Vec<&str> = all
            .iter()
            .filter_map(|symbol| symbol["name"].as_str())
            .collect();
        for expected in [
            "Open Section",
            "Scope",
            "Second Scope",
            "greeting",
            "anchor",
        ] {
            assert!(
                names.contains(&expected),
                "{expected} missing from {names:?}"
            );
        }
        let filtered = workspace.workspace_symbols("scope");
        let names: Vec<&str> = filtered
            .as_array()
            .expect("symbols are an array")
            .iter()
            .filter_map(|symbol| symbol["name"].as_str())
            .collect();
        assert!(names.contains(&"Scope"), "{names:?}");
        assert!(names.contains(&"Second Scope"), "{names:?}");
        assert!(!names.contains(&"Open Section"), "{names:?}");
        assert!(!names.contains(&"greeting"), "{names:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn utf16_positions_round_trip_over_non_ascii_columns() {
        let line = "mass: 2.5 µg";
        let column = line.chars().position(|character| character == 'µ').unwrap();
        let utf16 = utf16_column(line, column);
        assert_eq!(char_index_at(line, utf16), column);
        assert_eq!(char_index_at(line, utf16 + 1), column + 1);
    }
}
