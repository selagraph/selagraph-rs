//! Model transforms (Extension 1, *Instances, mappings and transforms*; Core
//! II, *Mappings and transforms*).
//!
//! A model declares a transform between two models:
//!
//! ```text
//! transform rice-to-relaton {
//!   from: rice.sample
//!   to: relaton.bibliographic-item
//!   title: title
//!   id: id
//! }
//! ```
//!
//! The declaration `transform rice-to-relaton` names the transform alone: its
//! source module (`rice`) and target module (`relaton`) come from the name,
//! the source type is any class of the source module, and the target type is
//! the source class's namesake in the target module, or the module's only
//! class. A body names `from:` and `to:` explicitly and maps each target slot
//! to an expression evaluated in the pure context of the source instance
//! (bare slot names read the instance's slots, derived slots included). A
//! transform with no slot mappings carries every slot whose name the target
//! class declares.
//!
//! A transform is applied to one instance inline — `transform(#sample-1,
//! rice-to-relaton)`, or the `transform: <name>` declaration of a node, which
//! transforms the node when it is a source instance and its descendant
//! source instances otherwise — and to a whole graph with
//! [`apply_transform`].

use crate::core::{child_path, nearest_candidate, Diagnostic, Document, Node, Value};
use crate::eval::expr;
use crate::lml::{TransformSchema, Vocabulary};

/// How a transform selects the instances it carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceSelector {
    /// Any instance of a class of the named module.
    Module(String),
    /// An instance of the named type value (or a subtype of it).
    Type(String),
    /// Any instance.
    Any,
}

/// The resolved source and target types of a transform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTransform<'a> {
    /// The declaration.
    pub schema: &'a TransformSchema,
    /// The instances the transform carries.
    pub source: SourceSelector,
    /// The target type value.
    pub target: String,
}

/// Resolve the transform named `name` and its source and target types.
pub fn resolve<'a>(
    vocabulary: &'a Vocabulary,
    name: &str,
) -> Result<ResolvedTransform<'a>, Diagnostic> {
    let schema = vocabulary.transform(name).ok_or_else(|| {
        let declared: Vec<String> = vocabulary
            .transforms()
            .iter()
            .map(|transform| transform.name.clone())
            .collect();
        let suggestion = nearest_candidate(name, declared.iter().map(String::as_str))
            .map(|nearest| format!("Use \"{nearest}\"."));
        Diagnostic {
            constraint: Some(format!("transform: enum({})", declared.join(", "))),
            suggestion,
            code: "SG-Unresolved-013".to_string(),
            path: String::new(),
            slot: None,
            value: Some(name.to_string()),
            message: format!("the transform `{name}` resolves to no declared transform"),
            span: None,
        }
    })?;
    let (inferred_from, inferred_to) = infer_modules(&schema.name);
    let source = match &schema.from {
        Some(from) => SourceSelector::Type(resolve_type(
            vocabulary,
            from,
            &schema.module,
            inferred_to.as_deref(),
        )?),
        None => match inferred_from.as_deref() {
            Some(module) if vocabulary.has_module(module) => {
                SourceSelector::Module(module.to_string())
            }
            _ => SourceSelector::Any,
        },
    };
    let target = match &schema.to {
        Some(to) => resolve_type(vocabulary, to, &schema.module, inferred_to.as_deref())?,
        None => {
            let Some(module) = inferred_to.as_deref() else {
                return Err(Diagnostic {
                    constraint: Some(
                        "transform: a `to:` target type or a `<source>-to-<target>` name".to_string(),
                    ),
                    suggestion: Some("Declare the target type with `to:`.".to_string()),
                    code: "SG-Unresolved-008".to_string(),
                    path: String::new(),
                    slot: None,
                    value: Some(schema.name.clone()),
                    message: format!(
                        "the transform `{}` declares no target type and its name names no target module",
                        schema.name
                    ),
                    span: None,
                });
            };
            let Some(target_module) = vocabulary.module(module) else {
                let loaded: Vec<&str> = vocabulary.modules.keys().map(String::as_str).collect();
                let suggestion = nearest_candidate(module, loaded.iter().copied())
                    .map(|nearest| format!("Import the module \"{nearest}\"."));
                return Err(Diagnostic {
                    constraint: Some(format!("module: enum({})", loaded.join(", "))),
                    suggestion,
                    code: "SG-Unresolved-001".to_string(),
                    path: String::new(),
                    slot: None,
                    value: Some(module.to_string()),
                    message: format!(
                        "the transform `{}` names the target module `{module}`, which is not loaded",
                        schema.name
                    ),
                    span: None,
                });
            };
            // A namesake of the source class first; else the module's only
            // class.
            let namesake = match &source {
                SourceSelector::Type(type_value) => type_value
                    .split_once('.')
                    .map(|(_, path)| path)
                    .and_then(|path| target_module.class(path))
                    .map(|class| class.type_value.clone()),
                _ => None,
            };
            match namesake {
                Some(found) => found,
                None if target_module.classes.len() == 1 => target_module
                    .classes
                    .values()
                    .next()
                    .expect("the module has one class")
                    .type_value
                    .clone(),
                None => {
                    let classes: Vec<&str> =
                        target_module.classes.keys().map(String::as_str).collect();
                    return Err(Diagnostic {
                        constraint: Some(format!(
                            "{}.target: enum({})",
                            schema.name,
                            classes.join(", ")
                        )),
                        suggestion: Some(format!(
                            "Declare the target type with `to: {module}.<class>`."
                        )),
                        code: "SG-Unresolved-008".to_string(),
                        path: String::new(),
                        slot: None,
                        value: Some(schema.name.clone()),
                        message: format!(
                            "the transform `{}` declares no target type and the module `{module}` declares {} classes",
                            schema.name,
                            target_module.classes.len()
                        ),
                        span: None,
                    });
                }
            }
        }
    };
    Ok(ResolvedTransform {
        schema,
        source,
        target,
    })
}

/// Split a transform name `rice-to-relaton` into its source and target module
/// names.
fn infer_modules(name: &str) -> (Option<String>, Option<String>) {
    match name.split_once("-to-") {
        Some((from, to)) if !from.is_empty() && !to.is_empty() => {
            (Some(from.to_string()), Some(to.to_string()))
        }
        _ => (None, None),
    }
}

fn resolve_type(
    vocabulary: &Vocabulary,
    name: &str,
    module: &str,
    target_module: Option<&str>,
) -> Result<String, Diagnostic> {
    let trimmed = name.trim();
    if vocabulary.class(trimmed).is_some() {
        return Ok(trimmed.to_string());
    }
    let candidates = [
        Some(module),
        target_module,
        trimmed.split_once('.').map(|(module, _)| module),
    ];
    for candidate in candidates.into_iter().flatten() {
        let qualified = vocabulary.qualify_type_name(candidate, trimmed);
        if vocabulary.class(&qualified).is_some() {
            return Ok(qualified);
        }
        if vocabulary
            .class(&format!("{candidate}.{}", crate::lml::class_path(trimmed)))
            .is_some()
        {
            return Ok(format!("{candidate}.{}", crate::lml::class_path(trimmed)));
        }
    }
    let candidates = vocabulary.type_values();
    let suggestion = nearest_candidate(trimmed, candidates.iter().map(String::as_str))
        .map(|nearest| format!("Use \"{nearest}\"."));
    Err(Diagnostic {
        constraint: Some("type: a class of a loaded model".to_string()),
        suggestion,
        code: "SG-Unresolved-001".to_string(),
        path: String::new(),
        slot: None,
        value: Some(trimmed.to_string()),
        message: format!("the transform type `{trimmed}` resolves to no class of a loaded model"),
        span: None,
    })
}

fn node_matches_source(vocabulary: &Vocabulary, node: &Node, source: &SourceSelector) -> bool {
    match source {
        SourceSelector::Any => true,
        SourceSelector::Module(module) => node
            .type_value
            .split_once('.')
            .is_some_and(|(found, _)| found == module),
        SourceSelector::Type(type_value) => {
            node.type_value == *type_value || vocabulary.is_subtype(&node.type_value, type_value)
        }
    }
}

/// Apply the transform named `name` to one instance inline, returning the
/// carried instance.
pub fn transform_value(document: &Document, node: &Node, name: &str) -> Result<Node, Diagnostic> {
    let vocabulary = &document.vocabulary;
    let resolved = resolve(vocabulary, name)?;
    transform_node_with(document, node, &resolved)
}

fn transform_node_with(
    document: &Document,
    node: &Node,
    resolved: &ResolvedTransform<'_>,
) -> Result<Node, Diagnostic> {
    let vocabulary = &document.vocabulary;
    let path = crate::core::node_path(&document.root, node)
        .unwrap_or_else(|| format!("document.{}", node.type_value));
    if !node_matches_source(vocabulary, node, &resolved.source) {
        let expected = match &resolved.source {
            SourceSelector::Any => "any".to_string(),
            SourceSelector::Module(module) => format!("{module}.*"),
            SourceSelector::Type(type_value) => type_value.clone(),
        };
        return Err(Diagnostic {
            constraint: Some(format!("{}.from: {expected}", resolved.schema.name)),
            suggestion: None,
            code: "SG-Type-001".to_string(),
            path,
            slot: None,
            value: Some(node.type_value.clone()),
            message: format!(
                "the node `{}` is not an instance the transform `{}` carries",
                node.type_value, resolved.schema.name
            ),
            span: node.type_span_or_span(),
        });
    }
    let Some(target_class) = vocabulary.class(&resolved.target) else {
        let candidates = vocabulary.type_values();
        let suggestion = nearest_candidate(&resolved.target, candidates.iter().map(String::as_str))
            .map(|nearest| format!("Use \"{nearest}\"."));
        return Err(Diagnostic {
            constraint: Some("type: a class of a loaded model".to_string()),
            suggestion,
            code: "SG-Unresolved-001".to_string(),
            path,
            slot: None,
            value: Some(resolved.target.clone()),
            message: format!(
                "the transform `{}` carries to `{}`, which resolves to no class",
                resolved.schema.name, resolved.target
            ),
            span: None,
        });
    };
    let mut context = expr::Context::new(document);
    context.this = Some(Value::Node(Box::new(node.clone())));
    context.parent = None;
    context.path = path.clone();
    context.pure = true;
    let mut slots = std::collections::BTreeMap::new();
    if resolved.schema.mappings.is_empty() {
        for slot_name in &target_class.slot_order {
            if let Some(slot) = target_class.slots.get(slot_name) {
                if slot.derive.is_some() {
                    continue;
                }
            }
            let value = if let Some(value) = node.slots.get(slot_name) {
                Some(value.clone())
            } else {
                expr::derived_slot_value(&context, node, slot_name).map_err(|mut diagnostic| {
                    if diagnostic.path.is_empty() {
                        diagnostic.path = path.clone();
                    }
                    diagnostic
                })?
            };
            if let Some(value) = value {
                slots.insert(slot_name.clone(), value);
            }
        }
    } else {
        for mapping in &resolved.schema.mappings {
            let Some(slot) = target_class.slots.get(&mapping.slot) else {
                let declared: Vec<&str> = target_class.slots.keys().map(String::as_str).collect();
                let suggestion = nearest_candidate(&mapping.slot, declared.iter().copied())
                    .map(|nearest| format!("Use \"{nearest}\"."));
                return Err(Diagnostic {
                    constraint: Some(format!(
                        "{}.slots: enum({})",
                        resolved.target,
                        declared.join(", ")
                    )),
                    suggestion,
                    code: "SG-Unresolved-002".to_string(),
                    path,
                    slot: Some(mapping.slot.clone()),
                    value: Some(resolved.target.clone()),
                    message: format!(
                        "the transform `{}` maps `{}`, which is no slot of `{}`",
                        resolved.schema.name, mapping.slot, resolved.target
                    ),
                    span: None,
                });
            };
            let parsed = expr::parse(&mapping.expression).map_err(|mut diagnostic| {
                if diagnostic.path.is_empty() {
                    diagnostic.path = path.clone();
                }
                diagnostic.slot = Some(mapping.slot.clone());
                diagnostic
            })?;
            let value = parsed.evaluate(&context).map_err(|mut diagnostic| {
                if diagnostic.path.is_empty() {
                    diagnostic.path = path.clone();
                }
                if diagnostic.slot.is_none() {
                    diagnostic.slot = Some(mapping.slot.clone());
                }
                diagnostic
            })?;
            if let Some(type_name) = &slot.type_name {
                let module = resolved
                    .target
                    .split_once('.')
                    .map(|(module, _)| module)
                    .unwrap_or("");
                if !expr::value_matches_type_name(vocabulary, module, type_name, &value) {
                    return Err(Diagnostic {
                        constraint: Some(format!(
                            "{}.{}: {}",
                            resolved.target, mapping.slot, type_name
                        )),
                        suggestion: Some(format!("Map a value of type `{type_name}`.")),
                        code: "SG-Type-001".to_string(),
                        path,
                        slot: Some(mapping.slot.clone()),
                        value: Some(type_name.clone()),
                        message: format!(
                            "the transform `{}` maps `{}` to {}, which is not the declared type `{type_name}`",
                            resolved.schema.name,
                            mapping.slot,
                            expr::describe_value(&value)
                        ),
                        span: None,
                    });
                }
            }
            slots.insert(mapping.slot.clone(), value);
        }
    }
    // A required target slot without a value is a diagnostic; a derived slot
    // is computed when read and is not required to be mapped.
    for slot in target_class.slots.values() {
        if !slot.required || slot.derive.is_some() {
            continue;
        }
        if !slots.contains_key(&slot.name) {
            return Err(Diagnostic {
                constraint: Some(format!("{}.{}: required", resolved.target, slot.name)),
                suggestion: Some(format!("Map a value to the required slot `{}`.", slot.name)),
                code: "SG-Type-002".to_string(),
                path,
                slot: Some(slot.name.clone()),
                value: Some(resolved.target.clone()),
                message: format!(
                    "the transform `{}` fills no value for the required slot `{}` of `{}`",
                    resolved.schema.name, slot.name, resolved.target
                ),
                span: None,
            });
        }
    }
    let mut result = Node::new(resolved.target.clone());
    result.id = node.id.clone();
    result.locale = node.locale.clone();
    result.slots = slots;
    result.content = node.content.clone();
    result.content_spans = node.content_spans.clone();
    result.span = node.span;
    result.type_span = node.type_span;
    Ok(result)
}

/// Apply the transform named `name` to a whole document: every instance of
/// the transform's source in the graph is carried to the target type.
pub fn apply_transform(document: &Document, name: &str) -> Result<Document, Vec<Diagnostic>> {
    let resolved = resolve(&document.vocabulary, name).map_err(|diagnostic| vec![diagnostic])?;
    let mut transformed = document.clone();
    let mut diagnostics = Vec::new();
    let original = document;
    transform_tree(
        &mut transformed.root,
        original,
        &resolved,
        &mut diagnostics,
        0,
    );
    if diagnostics.is_empty() {
        Ok(transformed)
    } else {
        Err(diagnostics)
    }
}

/// Apply every `transform: <name>` declaration a node carries to the node
/// itself (when it is a source instance) or to its descendant source
/// instances. A declaration naming no declared transform is left as an
/// ordinary slot.
pub fn apply_inline_declarations(
    document: &Document,
    node: &mut Node,
    errors: &mut Vec<Diagnostic>,
) {
    let Some(Value::Text(name)) = node.slots.get("transform") else {
        return;
    };
    let name = name.clone();
    let Ok(resolved) = resolve(&document.vocabulary, &name) else {
        return;
    };
    if node_matches_source(&document.vocabulary, node, &resolved.source) {
        match transform_node_with(document, node, &resolved) {
            Ok(transformed) => *node = transformed,
            Err(diagnostic) => errors.push(diagnostic),
        }
        return;
    }
    let mut diagnostics = Vec::new();
    for value in node.content.iter_mut() {
        transform_value_tree(value, document, &resolved, &mut diagnostics, 0);
    }
    for value in node.slots.values_mut() {
        transform_value_tree(value, document, &resolved, &mut diagnostics, 0);
    }
    errors.extend(diagnostics);
}

fn transform_tree(
    node: &mut Node,
    document: &Document,
    resolved: &ResolvedTransform<'_>,
    diagnostics: &mut Vec<Diagnostic>,
    depth: usize,
) {
    let limits = expr::Limits::for_document(document);
    if depth > limits.depth {
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Eval-003".to_string(),
            path: String::new(),
            slot: None,
            value: Some(resolved.schema.name.clone()),
            message: format!(
                "the transform `{}` recurses past the depth bound ({})",
                resolved.schema.name, limits.depth
            ),
            span: None,
        });
        return;
    }
    for value in node.content.iter_mut() {
        transform_value_tree(value, document, resolved, diagnostics, depth + 1);
    }
    for value in node.slots.values_mut() {
        transform_value_tree(value, document, resolved, diagnostics, depth + 1);
    }
    if node_matches_source(&document.vocabulary, node, &resolved.source) {
        match transform_node_with(document, node, resolved) {
            Ok(transformed) => *node = transformed,
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
}

fn transform_value_tree(
    value: &mut Value,
    document: &Document,
    resolved: &ResolvedTransform<'_>,
    diagnostics: &mut Vec<Diagnostic>,
    depth: usize,
) {
    match value {
        Value::Node(node) => transform_tree(node, document, resolved, diagnostics, depth),
        Value::List(items) => {
            for item in items {
                transform_value_tree(item, document, resolved, diagnostics, depth);
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                transform_value_tree(item, document, resolved, diagnostics, depth);
            }
        }
        _ => {}
    }
}

/// The path of a node in a graph, the form diagnostics use (a helper for
/// callers reporting a transform diagnostic).
pub fn node_diagnostic_path(root: &Node, node: &Node) -> String {
    crate::core::node_path(root, node).unwrap_or_else(|| child_path("document", node))
}
