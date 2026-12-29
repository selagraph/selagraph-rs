//! The Selagraph language server (Selagraph G5, *The language server*).
//!
//! The server speaks the Language Server Protocol over stdin and stdout on
//! the same engine as the command line: the sealed parser artifact, the same
//! formatter and the same model imports. A diagnostic in the editor is a
//! diagnostic of the engine.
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
//! * `shutdown` and `exit`.

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use selagraph::core::{Document, Node, Value};
use selagraph::lml::Vocabulary;
use selagraph::parser::ParseOptions;

/// Serve the language server over stdin and stdout until `exit` or EOF.
pub fn run() -> ExitCode {
    let mut documents: BTreeMap<String, String> = BTreeMap::new();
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
        match method {
            "initialize" => {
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
                            "completionProvider": {"triggerCharacters": [":", ".", "#"]},
                            "documentSymbolProvider": true,
                            "renameProvider": true,
                            "codeActionProvider": true
                        }
                    }),
                );
            }
            "initialized" => {}
            "textDocument/didOpen" => {
                if let (Some(uri), Some(text)) = (
                    value
                        .pointer("/params/textDocument/uri")
                        .and_then(serde_json::Value::as_str),
                    value
                        .pointer("/params/textDocument/text")
                        .and_then(serde_json::Value::as_str),
                ) {
                    documents.insert(uri.to_string(), text.to_string());
                    publish(&mut writer, uri, text);
                }
            }
            "textDocument/didChange" => {
                if let Some(uri) = value
                    .pointer("/params/textDocument/uri")
                    .and_then(serde_json::Value::as_str)
                {
                    if let Some(text) = value
                        .pointer("/params/contentChanges/0/text")
                        .and_then(serde_json::Value::as_str)
                    {
                        documents.insert(uri.to_string(), text.to_string());
                        publish(&mut writer, uri, text);
                    }
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = value
                    .pointer("/params/textDocument/uri")
                    .and_then(serde_json::Value::as_str)
                {
                    documents.remove(uri);
                    publish(&mut writer, uri, "");
                }
            }
            "textDocument/formatting" | "textDocument/rangeFormatting" => {
                let edit =
                    document_at(&documents, &value).and_then(|(uri, text)| format_edit(uri, text));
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
                let result = document_at(&documents, &value)
                    .zip(request_position(&value))
                    .map(|((uri, text), (line, character))| hover(uri, text, line, character))
                    .unwrap_or(serde_json::Value::Null);
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/definition" => {
                let result = document_at(&documents, &value)
                    .zip(request_position(&value))
                    .map(|((uri, text), (line, character))| definition(uri, text, line, character))
                    .unwrap_or(serde_json::Value::Null);
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/completion" => {
                let result = document_at(&documents, &value)
                    .zip(request_position(&value))
                    .map(|((uri, text), (line, character))| completion(uri, text, line, character))
                    .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/documentSymbol" => {
                let result = document_at(&documents, &value)
                    .map(|(_, text)| document_symbols(text))
                    .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/rename" => {
                let result = match (
                    document_at(&documents, &value),
                    request_position(&value),
                    value
                        .pointer("/params/newName")
                        .and_then(serde_json::Value::as_str),
                ) {
                    (Some((uri, text)), Some((line, character)), Some(new_name)) => {
                        rename(uri, text, line, character, new_name)
                    }
                    _ => serde_json::Value::Null,
                };
                lsp_respond(&mut writer, id, result);
            }
            "textDocument/codeAction" => {
                let result = document_at(&documents, &value)
                    .map(|(uri, text)| code_actions(uri, text, &value))
                    .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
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

/// The URI and text of the document a request names, where it is open.
fn document_at<'a>(
    documents: &'a BTreeMap<String, String>,
    value: &serde_json::Value,
) -> Option<(&'a str, &'a str)> {
    let uri = value
        .pointer("/params/textDocument/uri")
        .and_then(serde_json::Value::as_str)?;
    let (uri, text) = documents.get_key_value(uri)?;
    Some((uri.as_str(), text.as_str()))
}

/// The position of a request: the zero-based line and character.
fn request_position(value: &serde_json::Value) -> Option<(usize, usize)> {
    let line = value.pointer("/params/position/line")?.as_u64()? as usize;
    let character = value.pointer("/params/position/character")?.as_u64()? as usize;
    Some((line, character))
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

/// Publish the engine's diagnostics of a document under `uri`.
fn publish(writer: &mut impl Write, uri: &str, text: &str) {
    let message = serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": {"uri": uri, "diagnostics": diagnostics(uri, text)}
    });
    write_message(writer, &message);
}

fn diagnostics(uri: &str, text: &str) -> Vec<serde_json::Value> {
    let base = path_of(uri);
    let base = base.as_deref().and_then(Path::parent);
    let options = ParseOptions {
        base,
        ..ParseOptions::default()
    };
    let diagnostics = match selagraph::parser::parse_recovering(text, &options) {
        Ok(output) => {
            let mut diagnostics = output.diagnostics;
            diagnostics.extend(selagraph::check::check(&output.document));
            diagnostics
        }
        Err(diagnostics) => diagnostics,
    };
    diagnostics
        .iter()
        .map(|diagnostic| {
            serde_json::json!({
                "range": diagnostic_range(text, &diagnostic.message),
                "severity": 1,
                "code": diagnostic.code,
                "source": "selagraph",
                "message": diagnostic.message
            })
        })
        .collect()
}

/// The range of a diagnostic: its line where the message names one
/// (`line 3: …`, `line 3, column 4: …`), the whole document otherwise.
fn diagnostic_range(text: &str, message: &str) -> serde_json::Value {
    if let Some(line) = message_line(message) {
        let line = line.saturating_sub(1);
        if line < text.lines().count() {
            return line_range(text, line);
        }
    }
    document_range(text)
}

/// The one-based line a diagnostic message starts with, where it names one.
fn message_line(message: &str) -> Option<usize> {
    let rest = message.strip_prefix("line ")?;
    let digits: String = rest
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse().ok()
}

/// The formatting edit of a document: the canonical form of the engine
/// replaces the whole document (with the document's directory as the base of
/// its model imports).
fn format_edit(uri: &str, text: &str) -> Option<serde_json::Value> {
    let base = path_of(uri);
    let base = base.as_deref().and_then(Path::parent);
    let formatted = selagraph::fmt::format_with_base(text, base).ok()?;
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

fn parse_document(uri: &str, text: &str) -> Option<Document> {
    let base = path_of(uri);
    let base = base.as_deref().and_then(Path::parent);
    selagraph::parser::parse_with_base(text, base).ok()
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

fn hover(uri: &str, text: &str, line: usize, character: usize) -> serde_json::Value {
    let scopes = outline(text);
    let document = parse_document(uri, text);
    let vocabulary = document.as_ref().map(|document| &document.vocabulary);
    if let Some(scope) = active_scope(&scopes, line) {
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
                        if let Some(node) = document
                            .as_ref()
                            .and_then(|document| find_node(&document.root, id))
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
                if let Some(node) = document
                    .as_ref()
                    .and_then(|document| find_node(&document.root, id))
                {
                    return hover_markdown(&format!("**`#{id}`** — `{}`", node.type_value));
                }
            }
        }
    }
    serde_json::Value::Null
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
                        text.push_str(&format!("\n- `{}`: `{slot_type}`{required}", slot.name));
                    }
                }
            }
            hover_markdown(&text)
        }
        None => {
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
                let mut text =
                    format!("**`{key}`** — slot of `{type_value}`\n\nType: `{slot_type}`");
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

fn definition(uri: &str, text: &str, line: usize, character: usize) -> serde_json::Value {
    let line_string = line_at(text, line);
    let scopes = outline(text);
    if let Some(scope) = active_scope(&scopes, line) {
        if let Some(declaration) = declaration_at(scope, line) {
            if declaration.key == "type" && !declaration.value.is_empty() {
                return type_definition(uri, text, &declaration.value)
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
fn type_definition(uri: &str, text: &str, type_value: &str) -> Option<serde_json::Value> {
    let (module, _) = type_value.split_once('.')?;
    let document = parse_document(uri, text)?;
    let class = document.vocabulary.class(type_value)?;
    let relative = use_from_path(text, module)?;
    let base = path_of(uri).and_then(|path| path.parent().map(Path::to_path_buf));
    let file = match base {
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

fn completion(uri: &str, text: &str, line: usize, character: usize) -> serde_json::Value {
    let line_string = line_at(text, line);
    let prefix: String = line_string.chars().take(character).collect();
    let trimmed = prefix.trim_start();
    let document = parse_document(uri, text);
    let vocabulary = document.as_ref().map(|document| &document.vocabulary);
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
        let scopes = outline(text);
        if let Some(scope) = active_scope(&scopes, line) {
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

fn document_symbols(text: &str) -> serde_json::Value {
    let scopes = outline(text);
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

fn code_actions(uri: &str, text: &str, value: &serde_json::Value) -> serde_json::Value {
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
            let line = diagnostic
                .pointer("/range/start/line")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0) as usize;
            if let Some(action) = heading_depth_action(uri, text, line, diagnostic) {
                actions.push(action);
            }
        }
    }
    if let Some(edit) = format_edit(uri, text) {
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
    hint: usize,
    diagnostic: &serde_json::Value,
) -> Option<serde_json::Value> {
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
    fn a_heading_depth_diagnostic_gets_a_quick_fix() {
        let value = serde_json::json!({
            "params": {"context": {"diagnostics": [{
                "code": "SG-Lex-008",
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 2, "character": 5}}
            }]}}
        });
        let actions = code_actions("file:///tmp/x.sel", "~~~~~~~ Bad\n\nBody.\n", &value);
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
}
