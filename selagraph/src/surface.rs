//! Surfaces, inclusion and identity (Selagraph Extension 2, *Inclusion and
//! embedding*; *Identity*; *Resources and attachments*).
//!
//! `include "<path>" [as <name>]` resolves the named document relative to
//! the including document's base directory (or the in-memory suite tree),
//! splices its root instance at the include position and adds its anchors
//! under the include name. A missing include is `SG-IO-002`, an include cycle
//! is `SG-Surface-004` and an included root whose type does not fit its
//! position is `SG-Surface-005`; a failing include is preserved as text.
//!
//! A `resource` declaration and an `attachment` node carry a path that must
//! resolve (`SG-IO-003`), and a model instance carrying `identity` carries an
//! identifier that must parse under its flavour (`SG-Surface-006`), which is
//! preserved and reported when it does not.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use crate::core::{child_path, Diagnostic, Document, Node, Span, Value};
use crate::lml::Vocabulary;
use crate::parser::ParseOptions;

/// Resolve the `include` statements of a document into the included graphs.
pub(crate) fn resolve_includes(
    document: &mut Document,
    options: &ParseOptions<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut stack: Vec<PathBuf> = Vec::new();
    let mut vocabulary = document.vocabulary.clone();
    let locale = document.root.locale.clone();
    resolve_node_includes(
        &mut document.root,
        options.base,
        options,
        &mut stack,
        &mut vocabulary,
        locale.as_deref(),
        diagnostics,
    );
    document.vocabulary = vocabulary;
}

/// The metadata of the node whose content (or slot) holds an include: the
/// type and structural kind for the fit check, the locale for inheritance and
/// the fields an embedded document inherits from its container.
struct ParentInfo {
    type_value: String,
    is_section: bool,
    locale: Option<String>,
    inherited: BTreeMap<String, Value>,
}

impl ParentInfo {
    fn of(node: &Node, inherited_locale: Option<&str>) -> Self {
        let locale = node
            .locale
            .clone()
            .or_else(|| inherited_locale.map(str::to_string));
        let mut inherited = BTreeMap::new();
        if let Some(Value::List(items)) = node.slots.get("inherit") {
            for item in items {
                if let Value::Text(field) = item {
                    let field = field.trim();
                    if field.is_empty() || field == "locale" {
                        continue;
                    }
                    if let Some(value) = node.slots.get(field) {
                        inherited.insert(field.to_string(), value.clone());
                    }
                }
            }
        }
        let inherit_locale = matches!(node.slots.get("inherit"), Some(Value::List(items)) if items.iter().any(|item| matches!(item, Value::Text(field) if field.trim() == "locale")));
        ParentInfo {
            type_value: node.type_value.clone(),
            is_section: node.slots.contains_key("depth"),
            locale: if inherit_locale { locale } else { None },
            inherited,
        }
    }
}

fn resolve_node_includes(
    node: &mut Node,
    base: Option<&Path>,
    options: &ParseOptions<'_>,
    stack: &mut Vec<PathBuf>,
    vocabulary: &mut Vocabulary,
    inherited_locale: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let parent = ParentInfo::of(node, inherited_locale);
    let effective_locale = node
        .locale
        .clone()
        .or_else(|| inherited_locale.map(str::to_string));
    // Recurse into nested nodes held in slots first (their own includes are
    // resolved with the slot node as parent).
    for value in node.slots.values_mut() {
        resolve_value_includes(
            value,
            base,
            options,
            stack,
            vocabulary,
            effective_locale.as_deref(),
            diagnostics,
        );
    }
    let content = std::mem::take(&mut node.content);
    let spans = std::mem::take(&mut node.content_spans);
    let mut new_content = Vec::with_capacity(content.len());
    let mut new_spans = Vec::with_capacity(content.len());
    for (index, value) in content.into_iter().enumerate() {
        let span = spans.get(index).copied().flatten();
        match value {
            Value::Node(child) if child.type_value == "include" => {
                let include_span = child
                    .content_span(0)
                    .or(child.span)
                    .or(span)
                    .unwrap_or(Span::new(0, 0, 1, 1));
                match resolve_include(
                    &child,
                    &parent,
                    include_span,
                    base,
                    options,
                    stack,
                    vocabulary,
                    diagnostics,
                ) {
                    IncludeOutcome::Values(values, value_spans) => {
                        new_content.extend(values);
                        new_spans.extend(value_spans);
                    }
                    IncludeOutcome::Preserve(child) => {
                        new_content.push(Value::Node(child));
                        new_spans.push(span);
                    }
                }
            }
            Value::Node(mut child) => {
                resolve_node_includes(
                    &mut child,
                    base,
                    options,
                    stack,
                    vocabulary,
                    effective_locale.as_deref(),
                    diagnostics,
                );
                new_content.push(Value::Node(child));
                new_spans.push(span);
            }
            other => {
                new_content.push(other);
                new_spans.push(span);
            }
        }
    }
    node.content = new_content;
    node.content_spans = new_spans;
}

fn resolve_value_includes(
    value: &mut Value,
    base: Option<&Path>,
    options: &ParseOptions<'_>,
    stack: &mut Vec<PathBuf>,
    vocabulary: &mut Vocabulary,
    inherited_locale: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match value {
        Value::Node(child) => resolve_node_includes(
            child,
            base,
            options,
            stack,
            vocabulary,
            inherited_locale,
            diagnostics,
        ),
        Value::List(items) => {
            for item in items {
                resolve_value_includes(
                    item,
                    base,
                    options,
                    stack,
                    vocabulary,
                    inherited_locale,
                    diagnostics,
                );
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                resolve_value_includes(
                    item,
                    base,
                    options,
                    stack,
                    vocabulary,
                    inherited_locale,
                    diagnostics,
                );
            }
        }
        _ => {}
    }
}

enum IncludeOutcome {
    Values(Vec<Value>, Vec<Option<Span>>),
    Preserve(Box<Node>),
}

pub(crate) struct IncludeSpec {
    pub(crate) path: String,
    pub(crate) alias: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn resolve_include(
    include_node: &Node,
    parent: &ParentInfo,
    include_span: Span,
    base: Option<&Path>,
    options: &ParseOptions<'_>,
    stack: &mut Vec<PathBuf>,
    vocabulary: &mut Vocabulary,
    diagnostics: &mut Vec<Diagnostic>,
) -> IncludeOutcome {
    let text = match include_node.content.first() {
        Some(Value::Text(text)) => text.clone(),
        _ => {
            diagnostics.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-IO-002".to_string(),
                path: String::new(),
                slot: None,
                value: None,
                message: "the include does not name a file".to_string(),
                span: Some(include_span),
            });
            return IncludeOutcome::Preserve(Box::new(include_node.clone()));
        }
    };
    let Some(spec) = parse_include_spec(&text) else {
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-IO-002".to_string(),
            path: String::new(),
            slot: None,
            value: Some(text.clone()),
            message: format!("the include `{text}` does not name a file"),
            span: Some(include_span),
        });
        return IncludeOutcome::Preserve(Box::new(include_node.clone()));
    };
    let resolved = normalize_path(&crate::vfs::resolve_path(base, &spec.path));
    if stack.contains(&resolved) {
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Surface-004".to_string(),
            path: String::new(),
            slot: None,
            value: Some(spec.path.clone()),
            message: format!("the include of `{}` forms a cycle", spec.path),
            span: Some(include_span),
        });
        return IncludeOutcome::Preserve(Box::new(include_node.clone()));
    }
    let Some(source) = crate::vfs::read_text(&resolved) else {
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-IO-002".to_string(),
            path: String::new(),
            slot: None,
            value: Some(spec.path.clone()),
            message: format!(
                "the include `{}` cannot be read: {}",
                spec.path,
                resolved.display()
            ),
            span: Some(include_span),
        });
        return IncludeOutcome::Preserve(Box::new(include_node.clone()));
    };
    let included_base = resolved.parent().map(Path::to_path_buf);
    // A document surface other than the native syntax is read by its surface
    // (Extension 2, *Document surfaces*): AsciiDoc, Markdown, reStructuredText
    // and CHAM convert to the native syntax before the included graph is read.
    let source = match crate::interop::Surface::from_extension(
        resolved
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or(""),
    ) {
        Some(surface) if surface != crate::interop::Surface::Sel => {
            match crate::interop::import_to_sel(&source, surface) {
                Ok(converted) => converted.text,
                Err(errors) => {
                    diagnostics.extend(errors);
                    return IncludeOutcome::Preserve(Box::new(include_node.clone()));
                }
            }
        }
        _ => source,
    };
    stack.push(resolved);
    let included_document = match crate::parser::parse_included_structure(&source, diagnostics) {
        Some(document) => document,
        None => {
            stack.pop();
            return IncludeOutcome::Preserve(Box::new(include_node.clone()));
        }
    };
    // Load the included document's own imports relative to its own directory
    // before nested includes splice their own `use` statements into it.
    let included_vocabulary = crate::lml::load_imports(
        &included_document.root,
        included_base.as_deref(),
        diagnostics,
    );
    for (name, module) in included_vocabulary.modules {
        vocabulary.modules.entry(name).or_insert(module);
    }
    let included_locale = included_document.root.locale.clone();
    let mut included_root = included_document.root;
    // The nodes of the included document keep its directory as the base
    // their relative paths resolve against (Extension 2, *Include*; R3,
    // `SG-IO-001`: a path is relative to the document that declares it).
    // Nested includes overwrite the base of the nodes they splice with their
    // own directory.
    set_base(&mut included_root, included_base.as_deref());
    resolve_node_includes(
        &mut included_root,
        included_base.as_deref(),
        options,
        stack,
        vocabulary,
        included_locale.as_deref(),
        diagnostics,
    );
    stack.pop();
    let mut values = match root_instances(included_root, include_span) {
        Some(values) => values,
        None => {
            return IncludeOutcome::Preserve(Box::new(include_node.clone()));
        }
    };
    for (value, _) in values.iter_mut() {
        if let Value::Node(node) = value {
            if let Some(alias) = &spec.alias {
                prefix_anchors(node, alias);
            }
            apply_inheritance(node, parent);
        }
    }
    for (value, _) in &values {
        if let Value::Node(node) = value {
            if !include_fits(parent, node, vocabulary) {
                diagnostics.push(Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Surface-005".to_string(),
                    path: String::new(),
                    slot: None,
                    value: Some(node.type_value.clone()),
                    message: format!(
                        "the included root `{}` of `{}` does not fit its position in `{}`",
                        node.type_value, spec.path, parent.type_value
                    ),
                    span: Some(include_span),
                });
                return IncludeOutcome::Preserve(Box::new(include_node.clone()));
            }
        }
    }
    let mut contents = Vec::with_capacity(values.len());
    let mut spans = Vec::with_capacity(values.len());
    for (value, span) in values {
        contents.push(value);
        spans.push(span.or(Some(include_span)));
    }
    IncludeOutcome::Values(contents, spans)
}

/// The root instances of an included document: its typed root node, or the
/// single typed node of a plain document wrapper, or the content of a plain
/// document wrapper.
fn root_instances(root: Node, include_span: Span) -> Option<Vec<(Value, Option<Span>)>> {
    if root.type_value != "document" {
        let span = root.span.or(Some(include_span));
        return Some(vec![(Value::Node(Box::new(root)), span)]);
    }
    if root.content.len() == 1 && matches!(root.content.first(), Some(Value::Node(_))) {
        let mut node = match root.content.into_iter().next()? {
            Value::Node(node) => *node,
            _ => unreachable!("the content is a node"),
        };
        if !node.slots.contains_key("title") {
            if let Some(title) = root.slots.get("title") {
                node.slots.insert("title".to_string(), title.clone());
            }
        }
        if node.locale.is_none() {
            node.locale = root.locale.clone();
        }
        let span = node.span.or(Some(include_span));
        return Some(vec![(Value::Node(Box::new(node)), span)]);
    }
    let spans = root.content_spans;
    let values = root
        .content
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            let span = spans.get(index).copied().flatten();
            (value, span)
        })
        .collect();
    Some(values)
}

fn include_fits(parent: &ParentInfo, child: &Node, vocabulary: &Vocabulary) -> bool {
    if parent.type_value == "document" {
        return true;
    }
    if let Some(content) = vocabulary.class_content_model(&parent.type_value) {
        let module = parent
            .type_value
            .split_once('.')
            .map(|(module, _)| module)
            .unwrap_or("");
        let entries: Vec<&str> = content
            .requires
            .iter()
            .chain(content.allows.iter())
            .map(|entry| entry.name.as_str())
            .filter(|entry| *entry != "title")
            .collect();
        if !entries.is_empty() {
            return entries
                .iter()
                .any(|entry| crate::lml::entry_matches_child(entry, child, module, vocabulary));
        }
    }
    let parent_class = vocabulary.class(&parent.type_value);
    let child_class = vocabulary.class(&child.type_value);
    if parent_class.is_some() && child_class.is_some() {
        if vocabulary.is_subtype(&child.type_value, &parent.type_value) {
            return true;
        }
        let parent_role = vocabulary.class_role(&parent.type_value);
        let child_role = vocabulary.class_role(&child.type_value);
        if parent_role.is_some() && parent_role == child_role {
            return true;
        }
        let child_section = child.slots.contains_key("depth");
        return parent.is_section == child_section;
    }
    if parent_class.is_some() {
        return true;
    }
    if parent.type_value.contains('.') {
        return true;
    }
    child.type_value == parent.type_value
}

fn apply_inheritance(node: &mut Node, parent: &ParentInfo) {
    if let Some(locale) = &parent.locale {
        if node.locale.is_none() {
            node.locale = Some(locale.clone());
        }
    }
    for (field, value) in &parent.inherited {
        if field == "locale" {
            if node.locale.is_none() {
                if let Value::Text(locale) = value {
                    node.locale = Some(locale.clone());
                }
            }
        } else if !node.slots.contains_key(field) {
            node.slots.insert(field.clone(), value.clone());
        }
    }
    for value in node.slots.values_mut() {
        apply_inheritance_to_value(value, parent);
    }
    for value in node.content.iter_mut() {
        apply_inheritance_to_value(value, parent);
    }
}

fn apply_inheritance_to_value(value: &mut Value, parent: &ParentInfo) {
    match value {
        Value::Node(child) => apply_inheritance(child, parent),
        Value::List(items) => {
            for item in items {
                apply_inheritance_to_value(item, parent);
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                apply_inheritance_to_value(item, parent);
            }
        }
        _ => {}
    }
}

fn prefix_anchors(node: &mut Node, alias: &str) {
    if let Some(id) = node.id.clone() {
        let prefix = format!("{alias}#");
        if !id.starts_with(&prefix) {
            node.id = Some(format!("{prefix}{id}"));
        }
    }
    for value in node.slots.values_mut() {
        prefix_anchors_in_value(value, alias);
    }
    for value in node.content.iter_mut() {
        prefix_anchors_in_value(value, alias);
    }
}

/// Set the declaring-document directory of every node of an included
/// document, so a relative path the node names resolves against the document
/// that declares it.
fn set_base(node: &mut Node, base: Option<&Path>) {
    node.base = base.map(Path::to_path_buf);
    for value in node.slots.values_mut() {
        set_base_in_value(value, base);
    }
    for value in node.content.iter_mut() {
        set_base_in_value(value, base);
    }
}

fn set_base_in_value(value: &mut Value, base: Option<&Path>) {
    match value {
        Value::Node(child) => set_base(child, base),
        Value::List(items) => {
            for item in items {
                set_base_in_value(item, base);
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                set_base_in_value(item, base);
            }
        }
        _ => {}
    }
}

fn prefix_anchors_in_value(value: &mut Value, alias: &str) {
    match value {
        Value::Node(child) => prefix_anchors(child, alias),
        Value::List(items) => {
            for item in items {
                prefix_anchors_in_value(item, alias);
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                prefix_anchors_in_value(item, alias);
            }
        }
        _ => {}
    }
}

pub(crate) fn parse_include_spec(text: &str) -> Option<IncludeSpec> {
    let chars: Vec<char> = text.trim().chars().collect();
    let mut index = 0usize;
    while index < chars.len() && chars[index].is_whitespace() {
        index += 1;
    }
    if index >= chars.len() {
        return None;
    }
    let mut path = String::new();
    if chars[index] == '"' || chars[index] == '\'' {
        let quote = chars[index];
        index += 1;
        while index < chars.len() {
            if chars[index] == '\\' && index + 1 < chars.len() {
                path.push(chars[index + 1]);
                index += 2;
                continue;
            }
            if chars[index] == quote {
                index += 1;
                break;
            }
            path.push(chars[index]);
            index += 1;
        }
    } else {
        while index < chars.len() && !chars[index].is_whitespace() {
            path.push(chars[index]);
            index += 1;
        }
    }
    if path.is_empty() {
        return None;
    }
    let rest: String = chars[index..].iter().collect();
    let rest = rest.trim();
    let alias = if rest.is_empty() {
        None
    } else if let Some(after) = rest.strip_prefix("as") {
        if after.starts_with(char::is_whitespace) {
            let name = after.split_whitespace().next().unwrap_or("");
            (!name.is_empty()).then(|| name.to_string())
        } else {
            None
        }
    } else {
        None
    };
    Some(IncludeSpec { path, alias })
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Validate the resources, attachments and identities of a document.
pub(crate) fn validate_surfaces(
    document: &mut Document,
    base: Option<&Path>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut resource_ids: BTreeSet<String> = BTreeSet::new();
    validate_node_surfaces(
        &mut document.root,
        "document",
        base,
        &mut resource_ids,
        diagnostics,
    );
}

fn validate_node_surfaces(
    node: &mut Node,
    path: &str,
    base: Option<&Path>,
    resource_ids: &mut BTreeSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    // A path is relative to the document that declares the node: an included
    // node keeps its own document's directory in its base.
    let node_base = node.base.clone().or_else(|| base.map(Path::to_path_buf));
    let base = node_base.as_deref();
    let head_resource = node
        .slots
        .get("head")
        .and_then(|value| match value {
            Value::Text(text) => text.strip_prefix("resource ").map(str::trim),
            _ => None,
        })
        .map(str::to_string);
    if node.type_value == "resource" || head_resource.is_some() {
        if node.id.is_none() {
            if let Some(name) = &head_resource {
                let name = name.split_whitespace().next().unwrap_or("").trim();
                if !name.is_empty() {
                    node.id = Some(name.to_string());
                }
            }
        }
        if let Some(id) = &node.id {
            if !resource_ids.insert(id.clone()) {
                diagnostics.push(Diagnostic {
                    constraint: Some("resource id: unique in a document".to_string()),
                    suggestion: Some("Rename one of the resource identifiers.".to_string()),
                    code: "SG-Ref-004".to_string(),
                    path: path.to_string(),
                    slot: Some("id".to_string()),
                    value: Some(id.clone()),
                    message: format!("two resources carry the identifier `{id}`"),
                    span: node.slot_span("id"),
                });
            }
        }
        validate_path_slot(node, path, base, diagnostics);
    }
    let leaf = node
        .type_value
        .rsplit('.')
        .next()
        .unwrap_or(&node.type_value);
    if leaf == "attachment" {
        validate_path_slot(node, path, base, diagnostics);
    }
    if let Some(Value::Text(identity)) = node.slots.get("identity") {
        if !identity_resolves(identity, &node.type_value) {
            diagnostics.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Surface-006".to_string(),
                path: format!("{path}.identity"),
                slot: Some("identity".to_string()),
                value: Some(identity.clone()),
                message: format!("the identity `{identity}` does not parse under its flavour"),
                span: node.slot_span("identity"),
            });
        }
    }
    if is_pubid_type(&node.type_value) {
        if let Some(Value::Text(identifier)) = node.slots.get("identifier") {
            if !is_pubid(identifier) {
                diagnostics.push(Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Surface-006".to_string(),
                    path: format!("{path}.identifier"),
                    slot: Some("identifier".to_string()),
                    value: Some(identifier.clone()),
                    message: format!("the identifier `{identifier}` does not parse as a pubid"),
                    span: node.slot_span("identifier"),
                });
            }
        }
    }
    for (slot, value) in node.slots.iter_mut() {
        validate_value_surfaces(
            value,
            &format!("{path}.{slot}"),
            base,
            resource_ids,
            diagnostics,
        );
    }
    for value in node.content.iter_mut() {
        match value {
            Value::Node(child) => {
                let child_path = child_path(path, child);
                validate_node_surfaces(child, &child_path, base, resource_ids, diagnostics);
            }
            other => validate_value_surfaces(other, path, base, resource_ids, diagnostics),
        }
    }
}

fn validate_value_surfaces(
    value: &mut Value,
    path: &str,
    base: Option<&Path>,
    resource_ids: &mut BTreeSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match value {
        Value::Node(child) => validate_node_surfaces(child, path, base, resource_ids, diagnostics),
        Value::List(items) => {
            for item in items {
                validate_value_surfaces(item, path, base, resource_ids, diagnostics);
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                validate_value_surfaces(item, path, base, resource_ids, diagnostics);
            }
        }
        _ => {}
    }
}

fn validate_path_slot(
    node: &Node,
    path: &str,
    base: Option<&Path>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let raw = match node.slots.get("path") {
        Some(Value::Text(text)) => text.trim().to_string(),
        _ => String::new(),
    };
    if raw.is_empty() {
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-IO-003".to_string(),
            path: path.to_string(),
            slot: Some("path".to_string()),
            value: None,
            message: format!("the resource `{}` declares no path", node.type_value),
            span: node.slot_span("path"),
        });
        return;
    }
    let resolved = crate::vfs::resolve_path(base, &raw);
    if !crate::vfs::path_exists(&resolved) {
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-IO-003".to_string(),
            path: path.to_string(),
            slot: Some("path".to_string()),
            value: Some(raw.clone()),
            message: format!(
                "the resource path `{raw}` cannot be read: {}",
                resolved.display()
            ),
            span: node.slot_span("path"),
        });
    }
}

fn is_pubid_type(type_value: &str) -> bool {
    type_value.starts_with("pubid.") || type_value == "pubid"
}

fn identity_resolves(identity: &str, type_value: &str) -> bool {
    let identity = identity.trim();
    if identity.is_empty() {
        return false;
    }
    let lower_type = type_value.to_ascii_lowercase();
    if is_pubid_type(&lower_type) {
        return is_pubid(identity);
    }
    if lower_type.contains("substance") || lower_type.starts_with("chem.") {
        return is_inchi(identity);
    }
    if lower_type.contains("bibliographic") || lower_type.contains("relaton") {
        return is_doi(identity) || is_urn(identity) || is_iri(identity);
    }
    is_inchi(identity)
        || is_doi(identity)
        || is_urn(identity)
        || is_pubid(identity)
        || is_iri(identity)
}

fn is_inchi(identity: &str) -> bool {
    identity.starts_with("InChI=1")
        && identity.contains('/')
        && identity
            .chars()
            .all(|character| !character.is_whitespace() && character.is_ascii_graphic())
}

fn is_doi(identity: &str) -> bool {
    let Some(rest) = identity.strip_prefix("10.") else {
        return false;
    };
    let Some((registrant, suffix)) = rest.split_once('/') else {
        return false;
    };
    (4..=9).contains(&registrant.len())
        && registrant
            .chars()
            .all(|character| character.is_ascii_digit())
        && !suffix.is_empty()
        && !suffix.chars().any(char::is_whitespace)
}

fn is_urn(identity: &str) -> bool {
    let lower = identity.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("urn:") else {
        return false;
    };
    match rest.split_once(':') {
        Some((nid, nss)) => !nid.is_empty() && !nss.is_empty(),
        None => false,
    }
}

fn is_iri(identity: &str) -> bool {
    (identity.starts_with("http://") || identity.starts_with("https://"))
        && identity.len() > "https://".len()
        && !identity.chars().any(char::is_whitespace)
}

fn is_pubid(identity: &str) -> bool {
    let mut parts = identity.split_whitespace();
    let Some(prefix) = parts.next() else {
        return false;
    };
    if prefix.is_empty()
        || !prefix
            .chars()
            .all(|character| character.is_ascii_uppercase() || character == '/' || character == '-')
    {
        return false;
    }
    let Some(number) = parts.next() else {
        return false;
    };
    number
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_digit())
        && number.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | ':' | '.')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "selagraph-surface-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("the temp directory creates");
        dir
    }

    fn parse_at(source: &str, dir: &Path) -> crate::parser::ParseOutput {
        let options = ParseOptions {
            base: Some(dir),
            ..ParseOptions::default()
        };
        crate::parser::parse_recovering(source, &options).expect("the document recovers")
    }

    fn codes(diagnostics: &[Diagnostic]) -> Vec<&str> {
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect()
    }

    fn find_type<'a>(node: &'a Node, type_value: &str) -> Option<&'a Node> {
        if node.type_value == type_value {
            return Some(node);
        }
        node.content.iter().find_map(|value| match value {
            Value::Node(child) => find_type(child, type_value),
            _ => None,
        })
    }

    #[test]
    fn an_include_splices_the_root_instance_at_the_include_position() {
        let dir = temp_dir("include");
        std::fs::write(
            dir.join("clause.sel"),
            "type: iso-standard.section.clause\nid: clause-6\ntitle: Clause 6\n\nBody.\n",
        )
        .expect("the included document writes");
        let source = "~~ Scope\ntype: iso-standard.section.scope\n\ninclude \"clause.sel\"\n";
        let output = parse_at(source, &dir);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let clause = find_type(&output.document.root, "iso-standard.section.clause")
            .expect("the included root is in the graph");
        assert_eq!(clause.id.as_deref(), Some("clause-6"));
        assert_eq!(
            find_type(&output.document.root, "include"),
            None,
            "the include node is replaced"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_missing_include_is_sg_io_002_and_keeps_its_text() {
        let dir = temp_dir("include-missing");
        let source = "~~ Scope\ntype: iso-standard.section.scope\n\ninclude \"nope.sel\"\n";
        let output = parse_at(source, &dir);
        assert_eq!(codes(&output.diagnostics), vec!["SG-IO-002"]);
        let include = find_type(&output.document.root, "include").expect("the include is kept");
        assert!(include
            .content
            .iter()
            .any(|value| matches!(value, Value::Text(text) if text.contains("nope.sel"))));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_include_cycle_is_sg_surface_004() {
        let dir = temp_dir("include-cycle");
        std::fs::write(dir.join("a.sel"), "include \"b.sel\"\n").expect("a writes");
        std::fs::write(dir.join("b.sel"), "include \"a.sel\"\n").expect("b writes");
        let output = parse_at("include \"a.sel\"\n", &dir);
        assert_eq!(codes(&output.diagnostics), vec!["SG-Surface-004"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_mismatched_include_root_is_sg_surface_005_and_preserved() {
        let dir = temp_dir("include-mismatch");
        std::fs::write(dir.join("note.sel"), "{\ntype: note\nbody: A note.\n}\n")
            .expect("note writes");
        let source = "{\ntype: requirement\nobligation: normative\n\ninclude \"note.sel\"\n}\n";
        let output = parse_at(source, &dir);
        assert_eq!(codes(&output.diagnostics), vec!["SG-Surface-005"]);
        let include = find_type(&output.document.root, "include").expect("the include is kept");
        assert!(include
            .content
            .iter()
            .any(|value| matches!(value, Value::Text(text) if text.contains("note.sel"))));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_included_document_loads_its_own_model_relative_to_its_directory() {
        let dir = temp_dir("include-model");
        std::fs::create_dir_all(dir.join("sub/models")).expect("the models directory creates");
        std::fs::write(
            dir.join("sub/models/m.selm"),
            "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n  }\n}\n",
        )
        .expect("the model writes");
        std::fs::write(
            dir.join("sub/clause.sel"),
            "use m from \"models/m.selm\"\n\ntype: m.sample\nmass: 2.5 µg\n",
        )
        .expect("the included document writes");
        let source = "~~ Scope\ntype: iso-standard.section.scope\n\ninclude \"sub/clause.sel\"\n";
        let output = parse_at(source, &dir);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        assert!(output.document.vocabulary.module("m").is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_include_name_prefixes_the_included_anchors() {
        let dir = temp_dir("include-alias");
        std::fs::write(
            dir.join("annex.sel"),
            "type: iso-standard.section.clause\nid: clause-7\ntitle: Annex\n",
        )
        .expect("annex writes");
        let source = "include \"annex.sel\" as annex-a\n\nSee { xref(#annex-a#clause-7) }.\n";
        let output = parse_at(source, &dir);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let clause = find_type(&output.document.root, "iso-standard.section.clause")
            .expect("the included clause is in the graph");
        assert_eq!(clause.id.as_deref(), Some("annex-a#clause-7"));
        let value = crate::eval::evaluate_expression(&output.document, "#annex-a#clause-7")
            .expect("the reference resolves");
        assert!(matches!(value, Value::Node(_)));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_embedded_document_inherits_the_locale_of_its_container() {
        let dir = temp_dir("include-inherit");
        std::fs::write(
            dir.join("report.sel"),
            "type: iso-standard.section.clause\ntitle: Report\n",
        )
        .expect("report writes");
        let source = "locale: \"ja\"\n\n{\ntype: iso-standard.embedded-document\ninclude \"report.sel\"\ninherit: [locale]\n}\n";
        let output = parse_at(source, &dir);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let clause = find_type(&output.document.root, "iso-standard.section.clause")
            .expect("the embedded document is in the graph");
        assert_eq!(clause.locale.as_deref(), Some("ja"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn includes_and_data_files_resolve_in_the_virtual_file_map() {
        let _guard = crate::vfs::INSTALL_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut files = BTreeMap::new();
        files.insert(
            PathBuf::from("suite/clause.sel"),
            "type: iso-standard.section.clause\nid: clause-6\n".to_string(),
        );
        files.insert(
            PathBuf::from("suite/limits.yaml"),
            "limits:\n  - defect: organic\n".to_string(),
        );
        crate::vfs::install(files);
        let options = ParseOptions {
            base: Some(Path::new("suite")),
            ..ParseOptions::default()
        };
        let source = "include \"clause.sel\"\n\ndata limits from \"limits.yaml\" as limit-set\n";
        let output =
            crate::parser::parse_recovering(source, &options).expect("the document recovers");
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        assert!(find_type(&output.document.root, "iso-standard.section.clause").is_some());
        let value =
            crate::eval::evaluate_expression(&output.document, "limit-set.limits[0].defect")
                .expect("the data binding is in scope");
        assert_eq!(value, Value::Text("organic".to_string()));
        crate::vfs::install(BTreeMap::new());
    }

    #[test]
    fn a_missing_resource_path_is_sg_io_003() {
        let dir = temp_dir("resource");
        let source =
            "resource grain-png {\n  path: \"img/grain.png\"\n  media-type: \"image/png\"\n}\n";
        let output = parse_at(source, &dir);
        assert_eq!(codes(&output.diagnostics), vec!["SG-IO-003"]);
        let resource = find_type(&output.document.root, "resource").expect("the resource node");
        assert_eq!(resource.id.as_deref(), Some("grain-png"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_resolved_resource_path_is_silent() {
        let dir = temp_dir("resource-ok");
        std::fs::create_dir_all(dir.join("img")).expect("the image directory creates");
        std::fs::write(dir.join("img/grain.png"), "png").expect("the resource writes");
        let source =
            "resource grain-png {\n  path: \"img/grain.png\"\n  media-type: \"image/png\"\n}\n";
        let output = parse_at(source, &dir);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_missing_attachment_path_is_sg_io_003() {
        let dir = temp_dir("attachment");
        let source = "{\ntype: attachment\nid: att-1\npath: \"data/samples.csv\"\ndescription: \"Measured moisture samples\"\nrelationship: source\n}\n";
        let output = parse_at(source, &dir);
        assert_eq!(codes(&output.diagnostics), vec!["SG-IO-003"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn identities_parse_under_their_flavour() {
        let source = "{\ntype: chem.substance\nidentity: \"InChI=1S/H2O/h1H2\"\n}\n\n{\ntype: pubid.iso\nidentity: \"ISO 17301-1:2016\"\n}\n\n{\ntype: relaton.bibliographic-item\nidentity: \"10.1000/xyz123\"\n}\n";
        let dir = temp_dir("identity-ok");
        let output = parse_at(source, &dir);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_unparsable_identity_is_sg_surface_006_and_preserved() {
        let dir = temp_dir("identity-bad");
        let source = "{\ntype: pubid.iso\nidentity: \"not an identifier\"\n}\n";
        let output = parse_at(source, &dir);
        assert_eq!(codes(&output.diagnostics), vec!["SG-Surface-006"]);
        let node = find_type(&output.document.root, "pubid.iso").expect("the node is kept");
        assert_eq!(
            node.slots.get("identity"),
            Some(&Value::Text("not an identifier".to_string()))
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_data_file_declared_in_an_included_document_resolves_relative_to_it() {
        let dir = temp_dir("include-data");
        std::fs::create_dir_all(dir.join("sub")).expect("the subdirectory creates");
        std::fs::write(
            dir.join("sub/limits.yaml"),
            "limits:\n  - defect: organic\n    milled-rice: 0.5\n",
        )
        .expect("the data file writes");
        std::fs::write(
            dir.join("sub/clause.sel"),
            "type: iso-standard.section.clause\nid: clause-6\ntitle: Clause 6\n\ndata limits from \"limits.yaml\" as limit-set\n",
        )
        .expect("the included document writes");
        let source = "~~ Scope\ntype: iso-standard.section.scope\n\ninclude \"sub/clause.sel\"\n";
        let output = parse_at(source, &dir);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let value =
            crate::eval::evaluate_expression(&output.document, "limit-set.limits[0].defect")
                .expect("the data binding of the included document is in scope");
        assert_eq!(value, Value::Text("organic".to_string()));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_included_restructuredtext_document_is_read_through_its_surface() {
        let dir = temp_dir("include-rst");
        std::fs::create_dir_all(dir.join("sub")).expect("the subdirectory creates");
        std::fs::write(
            dir.join("sub/guide.rst"),
            "Sample\n======\n\nScope\n-----\n\nBody from reStructuredText.\n",
        )
        .expect("the RST document writes");
        let output = parse_at("include \"sub/guide.rst\"\n", &dir);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let scope = find_type(&output.document.root, "iso-standard.section.scope")
            .expect("the included RST section is in the graph");
        assert!(
            scope
                .content
                .iter()
                .any(|value| matches!(value, Value::Text(text) if text.contains("Body from reStructuredText."))),
            "{:?}",
            scope.content
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_nested_restructuredtext_include_resolves_relative_to_its_document() {
        let dir = temp_dir("include-rst-nested");
        std::fs::create_dir_all(dir.join("sub")).expect("the subdirectory creates");
        std::fs::write(
            dir.join("sub/guide.rst"),
            "Sample\n======\n\n.. include:: chapter.rst\n",
        )
        .expect("the RST guide writes");
        std::fs::write(
            dir.join("sub/chapter.rst"),
            "Chapter\n=======\n\nScope\n-----\n\nBody from the chapter.\n",
        )
        .expect("the RST chapter writes");
        let output = parse_at("include \"sub/guide.rst\"\n", &dir);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let scope = find_type(&output.document.root, "iso-standard.section.scope")
            .expect("the nested RST include is in the graph");
        assert!(
            scope
                .content
                .iter()
                .any(|value| matches!(value, Value::Text(text) if text.contains("Body from the chapter."))),
            "{:?}",
            scope.content
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_malformed_included_restructuredtext_document_is_sg_surface_001() {
        let dir = temp_dir("include-rst-bad");
        std::fs::create_dir_all(dir.join("sub")).expect("the subdirectory creates");
        std::fs::write(dir.join("sub/bad.rst"), "A heading\n---\n\nBody.\n")
            .expect("the RST document writes");
        let output = parse_at("include \"sub/bad.rst\"\n", &dir);
        assert_eq!(codes(&output.diagnostics), vec!["SG-Surface-001"]);
        assert!(
            find_type(&output.document.root, "include").is_some(),
            "the failing include is preserved as text"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_included_cham_document_is_read_through_its_surface() {
        let dir = temp_dir("include-cham");
        std::fs::create_dir_all(dir.join("sub")).expect("the subdirectory creates");
        std::fs::write(
            dir.join("sub/analects.cham"),
            "~~ 論語\ntype: cham.piece\nid: xue-er\n\n子曰{1}學{/1}而時習之。\n",
        )
        .expect("the CHAM document writes");
        let output = parse_at("include \"sub/analects.cham\"\n", &dir);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let piece = find_type(&output.document.root, "cham.piece")
            .expect("the included CHAM piece is in the graph");
        assert_eq!(piece.id.as_deref(), Some("xue-er"));
        let markers = crate::annotation::markers(&output.document);
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0].text, "學");
        std::fs::remove_dir_all(&dir).ok();
    }
}
