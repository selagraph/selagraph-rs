//! RELAX NG schema import (Extension 1, *Schema import*): XML syntax
//! (`.rng`) and compact syntax (`.rnc`).
//!
//! A RELAX NG grammar is read into a derived model: every named definition
//! whose pattern carries element or attribute structure becomes a class, its
//! child element and attribute patterns become slots, and the derivation
//! reuses the derived model and LML rendering of the parent module. The
//! compact syntax is parsed into the same XML pattern tree, so a diagram of
//! the same grammar in either syntax derives the same model.
//!
//! Constructs with no LML equivalent — `choice`, `interleave`, `mixed`,
//! `list`, data facets, `value`, `anyName` and `externalRef` — are recorded
//! as annotations on the derived class (Extension 1, *Schema import*, SHALL 3).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::*;

// ---------------------------------------------------------------------------
// XML syntax (.rng)
// ---------------------------------------------------------------------------

/// A RELAX NG grammar loaded from one schema and its `include`d files.
#[derive(Debug, Clone, Default)]
struct RngGrammar {
    defines: BTreeMap<String, Vec<Element>>,
    define_order: Vec<String>,
    start: Vec<Element>,
    annotations: Vec<String>,
}

struct RngLoader {
    visited: BTreeSet<PathBuf>,
    dependencies: Vec<PathBuf>,
    grammar: RngGrammar,
}

impl RngLoader {
    fn load(
        &mut self,
        root: &Element,
        base: Option<&Path>,
        location: &str,
        is_root: bool,
    ) -> Result<(), Vec<Diagnostic>> {
        match root.local_name() {
            "grammar" => self.load_grammar(root, base, location),
            "div" => self.load_grammar_body(root, base, location),
            "include" => {
                if is_root {
                    return Err(vec![schema_diagnostic(
                        location,
                        "the RELAX NG schema root is an `include`, not a grammar".to_string(),
                    )]);
                }
                self.load_include(root, base, location)
            }
            name if is_pattern_name(name) => {
                if self.grammar.start.is_empty() {
                    self.grammar.start = vec![root.clone()];
                } else {
                    self.grammar
                        .annotations
                        .push("the schema declares more than one top-level pattern; only the first is the start".to_string());
                }
                Ok(())
            }
            other => Err(vec![schema_diagnostic(
                location,
                format!("the RELAX NG schema root is not a RELAX NG pattern (`{other}`)"),
            )]),
        }
    }

    fn load_grammar(
        &mut self,
        root: &Element,
        base: Option<&Path>,
        location: &str,
    ) -> Result<(), Vec<Diagnostic>> {
        self.load_grammar_body(root, base, location)
    }

    fn load_grammar_body(
        &mut self,
        root: &Element,
        base: Option<&Path>,
        location: &str,
    ) -> Result<(), Vec<Diagnostic>> {
        for child in &root.children {
            match child.local_name() {
                "start" => {
                    let pattern = pattern_children(child);
                    if self.grammar.start.is_empty() {
                        self.grammar.start = pattern;
                    } else {
                        self.grammar.annotations.push(
                            "the grammar declares more than one `start`; only the first is derived"
                                .to_string(),
                        );
                    }
                }
                "define" => {
                    let Some(name) = child.attribute("name") else {
                        return Err(vec![schema_diagnostic(
                            location,
                            "a `define` declares no `name`".to_string(),
                        )]);
                    };
                    let name = name.to_string();
                    if self.grammar.defines.contains_key(&name) {
                        self.grammar.annotations.push(format!(
                            "the define `{name}` is declared more than once; the first declaration is derived"
                        ));
                    } else {
                        self.grammar.define_order.push(name.clone());
                        self.grammar.defines.insert(name, pattern_children(child));
                    }
                }
                "include" => self.load_include(child, base, location)?,
                "div" => self.load_grammar_body(child, base, location)?,
                "annotation" => {}
                "externalRef" => self
                    .grammar
                    .annotations
                    .push(external_ref_annotation(child)),
                other => self.grammar.annotations.push(format!(
                    "the grammar-level construct `{other}` has no LML equivalent"
                )),
            }
        }
        Ok(())
    }

    fn load_include(
        &mut self,
        element: &Element,
        base: Option<&Path>,
        location: &str,
    ) -> Result<(), Vec<Diagnostic>> {
        let Some(href) = element.attribute("href") else {
            return Err(vec![schema_diagnostic(
                location,
                "an `include` declares no `href`".to_string(),
            )]);
        };
        let resolved = crate::vfs::resolve_path(base, href);
        let key = std::fs::canonicalize(&resolved).unwrap_or_else(|_| resolved.clone());
        if !self.visited.insert(key) {
            return Ok(());
        }
        let Some(text) = crate::vfs::read_text(&resolved) else {
            return Err(vec![schema_diagnostic(
                location,
                format!("the included RELAX NG schema `{href}` cannot be read"),
            )]);
        };
        if !self.dependencies.contains(&resolved) {
            self.dependencies.push(resolved.clone());
        }
        let included = crate::data::xml::parse(&text).map_err(|error| {
            vec![schema_diagnostic(
                location,
                format!("the included RELAX NG schema `{href}` does not load: {error}"),
            )]
        })?;
        let child_base = resolved.parent().map(Path::to_path_buf);
        self.load(&included, child_base.as_deref(), href, false)
    }
}

fn external_ref_annotation(element: &Element) -> String {
    let href = element.attribute("href").unwrap_or("");
    format!("the external reference `{href}` has no LML equivalent")
}

fn schema_base(location: &str, path: Option<&Path>) -> Option<PathBuf> {
    path.and_then(Path::parent)
        .map(Path::to_path_buf)
        .or_else(|| {
            Path::new(location)
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(Path::to_path_buf)
        })
}

fn is_pattern_name(name: &str) -> bool {
    matches!(
        name,
        "element"
            | "attribute"
            | "group"
            | "choice"
            | "interleave"
            | "oneOrMore"
            | "zeroOrMore"
            | "optional"
            | "mixed"
            | "list"
            | "text"
            | "empty"
            | "notAllowed"
            | "ref"
            | "parentRef"
            | "externalRef"
            | "data"
            | "value"
            | "grammar"
            | "div"
            | "include"
    )
}

/// The pattern children of an element: its children that are patterns,
/// excluding the name class (`name`, `nsName`, `anyName`, `except`) and
/// annotations.
fn pattern_children(element: &Element) -> Vec<Element> {
    element
        .children
        .iter()
        .filter(|child| {
            !matches!(
                child.local_name(),
                "name" | "nsName" | "anyName" | "except" | "annotation" | "param"
            )
        })
        .cloned()
        .collect()
}

/// The local part of a RELAX NG name (`p:sample` → `sample`).
fn rng_local(name: &str) -> String {
    name.rsplit_once(':')
        .map(|(_, local)| local.to_string())
        .unwrap_or_else(|| name.to_string())
}

/// The name an `element` or `attribute` pattern declares: its `name`
/// attribute, or the text of its `<name>` child.
fn rng_pattern_name(element: &Element) -> Option<String> {
    if let Some(name) = element.attribute("name") {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            return Some(rng_local(trimmed));
        }
    }
    element
        .child("name")
        .map(|name| rng_local(name.text()))
        .filter(|name| !name.is_empty())
}

/// The scalar LML type of a RELAX NG datatype name.
fn rng_scalar_type(type_name: &str) -> String {
    let local = rng_local(type_name).to_ascii_lowercase();
    match local.as_str() {
        "integer" | "int" | "long" | "short" | "byte" | "nonnegativeinteger"
        | "positiveinteger" | "negativeinteger" | "nonpositiveinteger" | "unsignedint"
        | "unsignedlong" | "unsignedshort" | "unsignedbyte" => "Integer".to_string(),
        "decimal" | "double" | "float" | "number" => "Number".to_string(),
        "boolean" | "bool" => "Boolean".to_string(),
        _ => "String".to_string(),
    }
}

fn rng_datatype_known(name: &str) -> bool {
    let local = rng_local(name).to_ascii_lowercase();
    matches!(
        local.as_str(),
        "string"
            | "token"
            | "normalizedstring"
            | "integer"
            | "int"
            | "long"
            | "short"
            | "byte"
            | "decimal"
            | "double"
            | "float"
            | "boolean"
            | "date"
            | "datetime"
            | "time"
            | "anyuri"
            | "base64binary"
            | "hexbinary"
            | "qname"
            | "ncname"
            | "uri"
            | "nonnegativeinteger"
            | "positiveinteger"
            | "negativeinteger"
            | "nonpositiveinteger"
            | "unsignedint"
            | "unsignedlong"
            | "unsignedshort"
            | "unsignedbyte"
            | "number"
            | "bool"
    )
}

#[derive(Debug, Clone, Default)]
struct ScalarInfo {
    type_name: String,
    pattern: Option<String>,
    const_value: Option<Value>,
    annotations: Vec<String>,
}

fn scalar_analysis(
    elements: &[Element],
    defines: &BTreeMap<String, Vec<Element>>,
    visiting: &mut BTreeSet<String>,
) -> ScalarInfo {
    let mut info = ScalarInfo {
        type_name: "String".to_string(),
        ..Default::default()
    };
    let mut saw_type = false;
    for element in elements {
        match element.local_name() {
            "data" => {
                if let Some(type_name) = element.attribute("type") {
                    info.type_name = rng_scalar_type(type_name);
                    saw_type = true;
                    if !rng_datatype_known(type_name) {
                        push_unique(
                            &mut info.annotations,
                            format!(
                                "the datatype `{type_name}` has no LML equivalent; the slot is `{}`",
                                info.type_name
                            ),
                        );
                    }
                }
                for param in &element.children {
                    if param.local_name() != "param" {
                        continue;
                    }
                    let name = param.attribute("name").unwrap_or("");
                    if name == "pattern" {
                        let value = param.text().trim();
                        if !value.is_empty() {
                            info.pattern = Some(value.to_string());
                        }
                    } else if !name.is_empty() {
                        push_unique(
                            &mut info.annotations,
                            format!("the data facet `{name}` has no LML equivalent"),
                        );
                    }
                }
            }
            "value" => {
                let text = element.text();
                if !text.is_empty() {
                    info.const_value = Some(Value::Text(text.to_string()));
                }
            }
            "text" | "empty" => {}
            "list" => {
                push_unique(
                    &mut info.annotations,
                    "the `list` pattern has no LML equivalent; the slot is `String`".to_string(),
                );
            }
            "mixed" => {
                push_unique(
                    &mut info.annotations,
                    "the `mixed` content has no LML equivalent; the slot is `String`".to_string(),
                );
                let inner = scalar_analysis(&pattern_children(element), defines, visiting);
                merge_scalar(&mut info, inner, &mut saw_type);
            }
            "element" => {
                let inner = scalar_analysis(&pattern_children(element), defines, visiting);
                merge_scalar(&mut info, inner, &mut saw_type);
            }
            "ref" => {
                let Some(name) = element.attribute("name") else {
                    continue;
                };
                if !visiting.insert(name.to_string()) {
                    continue;
                }
                if let Some(body) = defines.get(name) {
                    let inner = if body.len() == 1 && body[0].local_name() == "element" {
                        scalar_analysis(&pattern_children(&body[0]), defines, visiting)
                    } else {
                        scalar_analysis(body, defines, visiting)
                    };
                    merge_scalar(&mut info, inner, &mut saw_type);
                }
                visiting.remove(name);
            }
            "group" | "choice" | "interleave" | "optional" | "zeroOrMore" | "oneOrMore" | "div"
            | "grammar" => {
                let inner = scalar_analysis(&pattern_children(element), defines, visiting);
                merge_scalar(&mut info, inner, &mut saw_type);
            }
            "attribute" | "notAllowed" | "parentRef" | "externalRef" | "name" | "nsName"
            | "anyName" | "except" | "annotation" | "include" => {}
            other => push_unique(
                &mut info.annotations,
                format!("the construct `{other}` has no LML equivalent"),
            ),
        }
    }
    if info.type_name.is_empty() || !saw_type {
        info.type_name = "String".to_string();
    }
    info
}

fn merge_scalar(target: &mut ScalarInfo, source: ScalarInfo, saw_type: &mut bool) {
    if source.type_name != "String" {
        if *saw_type && target.type_name != source.type_name {
            push_unique(
                &mut target.annotations,
                "the pattern admits values of more than one type, which has no LML equivalent; the slot is `String`".to_string(),
            );
            target.type_name = "String".to_string();
        } else {
            target.type_name = source.type_name;
            *saw_type = true;
        }
    } else if !*saw_type && target.type_name.is_empty() {
        target.type_name = "String".to_string();
    }
    if target.pattern.is_none() {
        target.pattern = source.pattern;
    }
    if target.const_value.is_none() {
        target.const_value = source.const_value;
    }
    for annotation in source.annotations {
        push_unique(&mut target.annotations, annotation);
    }
}

/// Whether a sequence of patterns declares elements or attributes.
fn has_structure(
    elements: &[Element],
    defines: &BTreeMap<String, Vec<Element>>,
    visiting: &mut BTreeSet<String>,
) -> bool {
    elements.iter().any(|element| match element.local_name() {
        "element" | "attribute" => true,
        "ref" => {
            let Some(name) = element.attribute("name") else {
                return false;
            };
            if !visiting.insert(name.to_string()) {
                return false;
            }
            let structural = defines.get(name).is_some_and(|body| {
                if body.len() == 1 && body[0].local_name() == "element" {
                    has_structure(&pattern_children(&body[0]), defines, visiting)
                } else {
                    has_structure(body, defines, visiting)
                }
            });
            visiting.remove(name);
            structural
        }
        "data" | "value" | "text" | "empty" | "notAllowed" | "list" | "parentRef"
        | "externalRef" | "name" | "nsName" | "anyName" | "except" | "annotation" | "param" => {
            false
        }
        _ => has_structure(&pattern_children(element), defines, visiting),
    })
}

fn define_is_class(name: &str, defines: &BTreeMap<String, Vec<Element>>) -> bool {
    let Some(body) = defines.get(name) else {
        return false;
    };
    let mut visiting = BTreeSet::new();
    visiting.insert(name.to_string());
    if body.len() == 1 && body[0].local_name() == "element" {
        has_structure(&pattern_children(&body[0]), defines, &mut visiting)
    } else {
        has_structure(body, defines, &mut visiting)
    }
}

struct RngBuilder {
    defines: BTreeMap<String, Vec<Element>>,
    define_order: Vec<String>,
    classes: Vec<DerivedClass>,
    class_names: BTreeMap<String, String>,
    used_names: BTreeSet<String>,
    annotations: Vec<String>,
}

impl RngBuilder {
    fn unique_class_name(&mut self, base: &str) -> String {
        let base = sanitize_name(base, "Model");
        if !self.used_names.contains(&base) {
            self.used_names.insert(base.clone());
            return base;
        }
        for index in 2.. {
            let candidate = format!("{base}_{index}");
            if !self.used_names.contains(&candidate) {
                self.used_names.insert(candidate.clone());
                return candidate;
            }
        }
        unreachable!("the loop returns a unique name")
    }

    fn ensure_define_class(&mut self, name: &str) -> Option<String> {
        let body = self.defines.get(name)?.clone();
        if !define_is_class(name, &self.defines) {
            return None;
        }
        let key = format!("def:{name}");
        if let Some(existing) = self.class_names.get(&key) {
            return Some(existing.clone());
        }
        let class_name = self.unique_class_name(name);
        self.class_names.insert(key, class_name.clone());
        let (source, description) = if body.len() == 1 && body[0].local_name() == "element" {
            (pattern_children(&body[0]), rng_documentation(&body[0]))
        } else {
            (body, None)
        };
        let mut annotations = Vec::new();
        let slots = self.collect_slots(
            &class_name,
            &source,
            false,
            false,
            &mut annotations,
            &mut BTreeSet::new(),
        );
        self.classes.push(DerivedClass {
            name: class_name.clone(),
            parent: None,
            description,
            annotations,
            slots,
            is_abstract: false,
            closed: false,
        });
        Some(class_name)
    }

    fn element_class(
        &mut self,
        element: &Element,
        name: &str,
        annotations: &mut Vec<String>,
    ) -> String {
        if self.defines.contains_key(name) && define_is_class(name, &self.defines) {
            if let Some(existing) = self.ensure_define_class(name) {
                return existing;
            }
        }
        let key = format!("elem:{name}");
        if let Some(existing) = self.class_names.get(&key) {
            return existing.clone();
        }
        let class_name = self.unique_class_name(name);
        self.class_names.insert(key, class_name.clone());
        let mut class_annotations = Vec::new();
        let slots = self.collect_slots(
            &class_name,
            &pattern_children(element),
            false,
            false,
            &mut class_annotations,
            &mut BTreeSet::new(),
        );
        let description = rng_documentation(element);
        if slots.is_empty() {
            push_unique(
                annotations,
                format!(
                    "the element `{name}` declares no element or attribute content to derive a slot from"
                ),
            );
        }
        self.classes.push(DerivedClass {
            name: class_name.clone(),
            parent: None,
            description,
            annotations: class_annotations,
            slots,
            is_abstract: false,
            closed: false,
        });
        class_name
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_slots(
        &mut self,
        parent: &str,
        elements: &[Element],
        optional: bool,
        collection: bool,
        annotations: &mut Vec<String>,
        active_refs: &mut BTreeSet<String>,
    ) -> Vec<DerivedSlot> {
        let mut slots = Vec::new();
        for element in elements {
            self.collect_pattern_slots(
                parent,
                element,
                optional,
                collection,
                annotations,
                &mut slots,
                active_refs,
            );
        }
        slots
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_pattern_slots(
        &mut self,
        parent: &str,
        element: &Element,
        optional: bool,
        collection: bool,
        annotations: &mut Vec<String>,
        slots: &mut Vec<DerivedSlot>,
        active_refs: &mut BTreeSet<String>,
    ) {
        match element.local_name() {
            "element" => {
                let slot = self.element_slot(element, optional, collection, annotations);
                push_or_merge_slot(slots, slot);
            }
            "attribute" => {
                let slot = self.attribute_slot(element, optional, annotations);
                push_or_merge_slot(slots, slot);
            }
            "group" => self
                .collect_slots(
                    parent,
                    &pattern_children(element),
                    optional,
                    collection,
                    annotations,
                    active_refs,
                )
                .into_iter()
                .for_each(|slot| push_or_merge_slot(slots, slot)),
            "interleave" => {
                push_unique(
                    annotations,
                    "the `interleave` pattern has no LML equivalent; its children are derived as slots"
                        .to_string(),
                );
                for slot in self.collect_slots(
                    parent,
                    &pattern_children(element),
                    optional,
                    collection,
                    annotations,
                    active_refs,
                ) {
                    push_or_merge_slot(slots, slot);
                }
            }
            "choice" => {
                push_unique(
                    annotations,
                    "the `choice` pattern has no LML equivalent; its alternatives are derived as optional slots"
                        .to_string(),
                );
                for slot in self.collect_slots(
                    parent,
                    &pattern_children(element),
                    true,
                    collection,
                    annotations,
                    active_refs,
                ) {
                    push_or_merge_slot(slots, slot);
                }
            }
            "optional" => {
                for slot in self.collect_slots(
                    parent,
                    &pattern_children(element),
                    true,
                    collection,
                    annotations,
                    active_refs,
                ) {
                    push_or_merge_slot(slots, slot);
                }
            }
            "zeroOrMore" => {
                for slot in self.collect_slots(
                    parent,
                    &pattern_children(element),
                    true,
                    true,
                    annotations,
                    active_refs,
                ) {
                    push_or_merge_slot(slots, slot);
                }
            }
            "oneOrMore" => {
                for slot in self.collect_slots(
                    parent,
                    &pattern_children(element),
                    optional,
                    true,
                    annotations,
                    active_refs,
                ) {
                    push_or_merge_slot(slots, slot);
                }
            }
            "mixed" => {
                push_unique(
                    annotations,
                    "the `mixed` content has no LML equivalent; its child elements are derived as slots"
                        .to_string(),
                );
                for slot in self.collect_slots(
                    parent,
                    &pattern_children(element),
                    optional,
                    collection,
                    annotations,
                    active_refs,
                ) {
                    push_or_merge_slot(slots, slot);
                }
            }
            "ref" => {
                let Some(name) = element.attribute("name").map(str::to_string) else {
                    push_unique(
                        annotations,
                        "a `ref` pattern names no definition".to_string(),
                    );
                    return;
                };
                if !active_refs.insert(name.clone()) {
                    push_unique(
                        annotations,
                        format!("the reference `{name}` is recursive and is derived once"),
                    );
                    return;
                }
                if let Some(body) = self.defines.get(&name).cloned() {
                    if define_is_class(&name, &self.defines) {
                        if body.len() == 1 && body[0].local_name() == "element" {
                            let slot =
                                self.element_slot(&body[0], optional, collection, annotations);
                            push_or_merge_slot(slots, slot);
                        } else if let Some(class_name) = self.ensure_define_class(&name) {
                            let _ = class_name;
                            for slot in self.collect_slots(
                                parent,
                                &body,
                                optional,
                                collection,
                                annotations,
                                active_refs,
                            ) {
                                push_or_merge_slot(slots, slot);
                            }
                        }
                    } else if body.len() == 1 && body[0].local_name() == "attribute" {
                        let slot = self.attribute_slot(&body[0], optional, annotations);
                        push_or_merge_slot(slots, slot);
                    } else {
                        push_unique(
                            annotations,
                            format!("the reference `{name}` to a scalar pattern has no LML equivalent here"),
                        );
                    }
                }
                active_refs.remove(&name);
            }
            "list" => push_unique(
                annotations,
                "the `list` pattern has no LML equivalent".to_string(),
            ),
            "notAllowed" => push_unique(
                annotations,
                "the `notAllowed` pattern has no LML equivalent".to_string(),
            ),
            "externalRef" => push_unique(annotations, external_ref_annotation(element)),
            "parentRef" => push_unique(
                annotations,
                "the `parentRef` pattern has no LML equivalent".to_string(),
            ),
            "data" => {
                let type_name = element
                    .attribute("type")
                    .map(rng_scalar_type)
                    .unwrap_or_else(|| "String".to_string());
                push_unique(
                    annotations,
                    format!(
                        "the data pattern at the content level has no LML equivalent; its values are `{type_name}`"
                    ),
                );
            }
            "value" => push_unique(
                annotations,
                "the `value` pattern at the content level has no LML equivalent".to_string(),
            ),
            "text" => push_unique(
                annotations,
                "the `text` pattern at the content level has no LML equivalent".to_string(),
            ),
            "empty" => {}
            "div" | "grammar" => {
                for slot in self.collect_slots(
                    parent,
                    &pattern_children(element),
                    optional,
                    collection,
                    annotations,
                    active_refs,
                ) {
                    push_or_merge_slot(slots, slot);
                }
            }
            "name" | "nsName" | "anyName" | "except" | "annotation" | "param" | "include" => {}
            other => push_unique(
                annotations,
                format!("the construct `{other}` has no LML equivalent"),
            ),
        }
    }

    fn element_slot(
        &mut self,
        element: &Element,
        optional: bool,
        collection: bool,
        annotations: &mut Vec<String>,
    ) -> DerivedSlot {
        let Some(name) = rng_pattern_name(element) else {
            push_unique(
                annotations,
                "an element pattern declares no name".to_string(),
            );
            return DerivedSlot {
                name: "value".to_string(),
                type_name: "String".to_string(),
                required: !optional,
                collection,
                ..Default::default()
            };
        };
        if element.children.iter().any(|child| {
            matches!(
                child.local_name(),
                "anyName" | "nsName" | "except" | "choice"
            ) && element.child("name").is_none()
        }) {
            push_unique(
                annotations,
                format!(
                    "the name class of the element `{name}` (wildcard/choice/except) has no LML equivalent; the first local name is derived"
                ),
            );
        }
        let slot_name = sanitize_slot_name(&name);
        if slot_name != name {
            push_unique(
                annotations,
                format!("the element `{name}` was renamed to `{slot_name}` for LML"),
            );
        }
        let body = pattern_children(element);
        let mut info = ScalarInfo {
            type_name: "String".to_string(),
            ..Default::default()
        };
        let type_name = if !body.is_empty() && self.content_has_structure(&body) {
            self.element_class(element, &name, annotations)
        } else {
            info = scalar_analysis(&body, &self.defines, &mut BTreeSet::new());
            for annotation in &info.annotations {
                push_unique(annotations, annotation.clone());
            }
            info.type_name.clone()
        };
        DerivedSlot {
            name: slot_name,
            type_name,
            required: !optional,
            collection,
            pattern: info.pattern,
            const_value: info.const_value,
            ..Default::default()
        }
    }

    fn attribute_slot(
        &mut self,
        element: &Element,
        optional: bool,
        annotations: &mut Vec<String>,
    ) -> DerivedSlot {
        let Some(name) = rng_pattern_name(element) else {
            push_unique(
                annotations,
                "an attribute pattern declares no name".to_string(),
            );
            return DerivedSlot {
                name: "value".to_string(),
                type_name: "String".to_string(),
                required: !optional,
                ..Default::default()
            };
        };
        let slot_name = sanitize_slot_name(&name);
        if slot_name != name {
            push_unique(
                annotations,
                format!("the attribute `{name}` was renamed to `{slot_name}` for LML"),
            );
        }
        let body = pattern_children(element);
        let info = scalar_analysis(&body, &self.defines, &mut BTreeSet::new());
        for annotation in &info.annotations {
            push_unique(annotations, annotation.clone());
        }
        DerivedSlot {
            name: slot_name,
            type_name: info.type_name,
            required: !optional,
            collection: false,
            pattern: info.pattern,
            const_value: info.const_value,
            ..Default::default()
        }
    }

    fn content_has_structure(&self, body: &[Element]) -> bool {
        has_structure(body, &self.defines, &mut BTreeSet::new())
    }
}

/// The documentation of an element's `<annotation><documentation>` child.
fn rng_documentation(element: &Element) -> Option<String> {
    let annotation = element.child("annotation")?;
    let documentation = annotation.child("documentation")?;
    let text = documentation.text().trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn validate_rng_refs(
    location: &str,
    elements: &[Element],
    defines: &BTreeMap<String, Vec<Element>>,
) -> Result<(), Vec<Diagnostic>> {
    for element in elements {
        match element.local_name() {
            "ref" => {
                let Some(name) = element.attribute("name") else {
                    return Err(vec![schema_diagnostic(
                        location,
                        "a `ref` pattern declares no `name`".to_string(),
                    )]);
                };
                if name.starts_with("parent") {
                    continue;
                }
                if !defines.contains_key(name) {
                    return Err(vec![schema_diagnostic(
                        location,
                        format!("the reference `{name}` resolves to no definition"),
                    )]);
                }
            }
            "element" | "attribute" => {
                validate_rng_refs(location, &pattern_children(element), defines)?;
            }
            _ => {
                validate_rng_refs(location, &pattern_children(element), defines)?;
            }
        }
    }
    Ok(())
}

fn derive_rng_grammar(
    location: &str,
    grammar: &RngGrammar,
) -> Result<DerivedModel, Vec<Diagnostic>> {
    validate_rng_refs(location, &grammar.start, &grammar.defines)?;
    for name in &grammar.define_order {
        if let Some(body) = grammar.defines.get(name) {
            validate_rng_refs(location, body, &grammar.defines)?;
        }
    }
    if grammar.start.is_empty() {
        return Err(vec![schema_diagnostic(
            location,
            "the RELAX NG schema declares no start pattern".to_string(),
        )]);
    }
    let mut builder = RngBuilder {
        defines: grammar.defines.clone(),
        define_order: grammar.define_order.clone(),
        classes: Vec::new(),
        class_names: BTreeMap::new(),
        used_names: BTreeSet::new(),
        annotations: grammar.annotations.clone(),
    };
    let mut root_annotations = Vec::new();
    if grammar.start.len() == 1 && grammar.start[0].local_name() == "ref" {
        if let Some(name) = grammar.start[0].attribute("name").map(str::to_string) {
            if define_is_class(&name, &grammar.defines) {
                builder.ensure_define_class(&name);
            } else {
                return Err(vec![schema_diagnostic(
                    location,
                    format!(
                        "the start pattern references `{name}`, which declares no element or attribute to derive a slot from"
                    ),
                )]);
            }
        }
    } else if grammar.start.len() == 1 && grammar.start[0].local_name() == "element" {
        if let Some(name) = rng_pattern_name(&grammar.start[0]) {
            builder.element_class(&grammar.start[0], &name, &mut root_annotations);
        } else {
            return Err(vec![schema_diagnostic(
                location,
                "the start element declares no name".to_string(),
            )]);
        }
    } else {
        let class_name = builder.unique_class_name("Root");
        let slots = builder.collect_slots(
            &class_name,
            &grammar.start,
            false,
            false,
            &mut root_annotations,
            &mut BTreeSet::new(),
        );
        builder.classes.push(DerivedClass {
            name: class_name,
            parent: None,
            description: None,
            annotations: root_annotations.clone(),
            slots,
            is_abstract: false,
            closed: false,
        });
    }
    let names = builder.define_order.clone();
    for name in names {
        builder.ensure_define_class(&name);
    }
    let schema_annotations = builder.annotations.clone();
    if let Some(first) = builder.classes.first_mut() {
        for annotation in schema_annotations {
            push_unique(&mut first.annotations, annotation);
        }
        for annotation in root_annotations {
            push_unique(&mut first.annotations, annotation);
        }
    }
    if builder.classes.is_empty() || builder.classes.iter().all(|class| class.slots.is_empty()) {
        return Err(vec![schema_diagnostic(
            location,
            "the RELAX NG schema declares no element or attribute to derive a slot from"
                .to_string(),
        )]);
    }
    Ok(DerivedModel {
        uri: None,
        classes: builder.classes,
        enums: Vec::new(),
    })
}

pub(super) fn derive_rng(
    _module: &str,
    location: &str,
    text: &str,
    path: Option<&Path>,
    dependencies: &mut Vec<PathBuf>,
) -> Result<DerivedModel, Vec<Diagnostic>> {
    let root = crate::data::xml::parse(text).map_err(|error| {
        vec![schema_diagnostic(
            location,
            format!("the RELAX NG schema does not load: {error}"),
        )]
    })?;
    let base = schema_base(location, path);
    let mut loader = RngLoader {
        visited: BTreeSet::new(),
        dependencies: Vec::new(),
        grammar: RngGrammar::default(),
    };
    if let Some(path) = path {
        loader
            .visited
            .insert(std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
    }
    loader.load(&root, base.as_deref(), location, true)?;
    dependencies.extend(loader.dependencies.clone());
    derive_rng_grammar(location, &loader.grammar)
}

// ---------------------------------------------------------------------------
// Compact syntax (.rnc)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum RncToken {
    Ident(String),
    StringLit(String),
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Pipe,
    Comma,
    Amp,
    Question,
    Star,
    Plus,
    Equals,
    Newline,
    Eof,
}

#[derive(Debug, Clone)]
struct RncTokenized {
    token: RncToken,
    line: usize,
    column: usize,
}

fn tokenize_rnc(text: &str, location: &str) -> Result<Vec<RncTokenized>, Vec<Diagnostic>> {
    let characters: Vec<char> = text.chars().collect();
    let mut tokens: Vec<RncTokenized> = Vec::new();
    let mut index = 0usize;
    let mut line = 1usize;
    let mut column = 1usize;
    macro_rules! push {
        ($token:expr, $line:expr, $column:expr) => {
            tokens.push(RncTokenized {
                token: $token,
                line: $line,
                column: $column,
            })
        };
    }
    while index < characters.len() {
        let character = characters[index];
        match character {
            '\n' => {
                if !matches!(tokens.last().map(|t| &t.token), Some(RncToken::Newline))
                    && !tokens.is_empty()
                {
                    push!(RncToken::Newline, line, column);
                }
                index += 1;
                line += 1;
                column = 1;
            }
            '\r' => {
                index += 1;
                column += 1;
            }
            ' ' | '\t' => {
                index += 1;
                column += 1;
            }
            '#' => {
                while index < characters.len() && characters[index] != '\n' {
                    index += 1;
                    column += 1;
                }
            }
            '"' | '\'' => {
                let quote = character;
                let start_line = line;
                let start_column = column;
                index += 1;
                column += 1;
                let mut value = String::new();
                let mut closed = false;
                while index < characters.len() {
                    let current = characters[index];
                    if current == quote {
                        index += 1;
                        column += 1;
                        closed = true;
                        break;
                    }
                    if current == '\\' && index + 1 < characters.len() {
                        let escaped = characters[index + 1];
                        value.push(match escaped {
                            'n' => '\n',
                            'r' => '\r',
                            't' => '\t',
                            other => other,
                        });
                        index += 2;
                        column += 2;
                        continue;
                    }
                    if current == '\n' {
                        line += 1;
                        column = 1;
                    } else {
                        column += 1;
                    }
                    value.push(current);
                    index += 1;
                }
                if !closed {
                    return Err(vec![schema_diagnostic(
                        location,
                        format!(
                            "the RELAX NG compact schema has an unterminated string at line {start_line}, column {start_column}"
                        ),
                    )]);
                }
                push!(RncToken::StringLit(value), start_line, start_column);
            }
            '{' => {
                push!(RncToken::LBrace, line, column);
                index += 1;
                column += 1;
            }
            '}' => {
                push!(RncToken::RBrace, line, column);
                index += 1;
                column += 1;
            }
            '(' => {
                push!(RncToken::LParen, line, column);
                index += 1;
                column += 1;
            }
            ')' => {
                push!(RncToken::RParen, line, column);
                index += 1;
                column += 1;
            }
            '[' => {
                push!(RncToken::LBracket, line, column);
                index += 1;
                column += 1;
            }
            ']' => {
                push!(RncToken::RBracket, line, column);
                index += 1;
                column += 1;
            }
            '|' => {
                push!(RncToken::Pipe, line, column);
                index += 1;
                column += 1;
            }
            ',' => {
                push!(RncToken::Comma, line, column);
                index += 1;
                column += 1;
            }
            '&' => {
                push!(RncToken::Amp, line, column);
                index += 1;
                column += 1;
            }
            '?' => {
                push!(RncToken::Question, line, column);
                index += 1;
                column += 1;
            }
            '*' => {
                push!(RncToken::Star, line, column);
                index += 1;
                column += 1;
            }
            '+' => {
                push!(RncToken::Plus, line, column);
                index += 1;
                column += 1;
            }
            '=' => {
                push!(RncToken::Equals, line, column);
                index += 1;
                column += 1;
            }
            '\\' => {
                // Escaped identifier: the backslash quotes the next
                // character in a name.
                let start_line = line;
                let start_column = column;
                index += 1;
                column += 1;
                let mut name = String::new();
                while index < characters.len()
                    && !characters[index].is_whitespace()
                    && !matches!(
                        characters[index],
                        '{' | '}'
                            | '('
                            | ')'
                            | '['
                            | ']'
                            | '|'
                            | ','
                            | '&'
                            | '?'
                            | '*'
                            | '+'
                            | '='
                            | '#'
                            | '"'
                            | '\''
                    )
                {
                    if characters[index] == '\\' && index + 1 < characters.len() {
                        name.push(characters[index + 1]);
                        index += 2;
                        column += 2;
                    } else {
                        name.push(characters[index]);
                        index += 1;
                        column += 1;
                    }
                }
                push!(RncToken::Ident(name), start_line, start_column);
            }
            _ => {
                let start_line = line;
                let start_column = column;
                let mut name = String::new();
                while index < characters.len()
                    && !characters[index].is_whitespace()
                    && !matches!(
                        characters[index],
                        '{' | '}'
                            | '('
                            | ')'
                            | '['
                            | ']'
                            | '|'
                            | ','
                            | '&'
                            | '?'
                            | '*'
                            | '+'
                            | '='
                            | '#'
                            | '"'
                            | '\''
                            | '\\'
                    )
                {
                    name.push(characters[index]);
                    index += 1;
                    column += 1;
                }
                push!(RncToken::Ident(name), start_line, start_column);
            }
        }
    }
    push!(RncToken::Eof, line, column);
    Ok(tokens)
}

#[derive(Debug, Clone)]
enum RncPattern {
    Element {
        name: String,
        body: Box<RncPattern>,
        wildcard: bool,
    },
    Attribute {
        name: String,
        body: Option<Box<RncPattern>>,
        wildcard: bool,
    },
    Text,
    Empty,
    NotAllowed,
    Group(Vec<RncPattern>),
    Choice(Vec<RncPattern>),
    Interleave(Vec<RncPattern>),
    Optional(Box<RncPattern>),
    ZeroOrMore(Box<RncPattern>),
    OneOrMore(Box<RncPattern>),
    Ref(String),
    Data {
        type_name: String,
        params: Vec<(String, String)>,
    },
    Value(String),
    List(Box<RncPattern>),
    Mixed(Box<RncPattern>),
    External(String),
    Parent(String),
}

impl RncPattern {
    /// The XML pattern element this compact pattern equals: the compact
    /// syntax lowers to the RELAX NG XML pattern tree, so both syntaxes
    /// derive the same model.
    fn to_element(&self) -> Element {
        let mut attributes = BTreeMap::new();
        let children = match self {
            RncPattern::Element {
                name,
                body,
                wildcard,
            } => {
                if !wildcard {
                    attributes.insert("name".to_string(), name.clone());
                }
                vec![body.to_element()]
            }
            RncPattern::Attribute {
                name,
                body,
                wildcard,
            } => {
                if !wildcard {
                    attributes.insert("name".to_string(), name.clone());
                }
                body.iter().map(|body| body.to_element()).collect()
            }
            RncPattern::Text => Vec::new(),
            RncPattern::Empty => Vec::new(),
            RncPattern::NotAllowed => Vec::new(),
            RncPattern::Group(patterns) => patterns.iter().map(RncPattern::to_element).collect(),
            RncPattern::Choice(patterns) => patterns.iter().map(RncPattern::to_element).collect(),
            RncPattern::Interleave(patterns) => {
                patterns.iter().map(RncPattern::to_element).collect()
            }
            RncPattern::Optional(inner) => vec![inner.to_element()],
            RncPattern::ZeroOrMore(inner) => vec![inner.to_element()],
            RncPattern::OneOrMore(inner) => vec![inner.to_element()],
            RncPattern::Ref(name) => {
                attributes.insert("name".to_string(), name.clone());
                Vec::new()
            }
            RncPattern::Data { type_name, params } => {
                attributes.insert("type".to_string(), type_name.clone());
                params
                    .iter()
                    .map(|(name, value)| Element {
                        name: "param".to_string(),
                        attributes: BTreeMap::from([("name".to_string(), name.clone())]),
                        text: value.clone(),
                        children: Vec::new(),
                        nodes: Vec::new(),
                    })
                    .collect()
            }
            RncPattern::Value(_) => Vec::new(),
            RncPattern::List(inner) => vec![inner.to_element()],
            RncPattern::Mixed(inner) => vec![inner.to_element()],
            RncPattern::External(href) => {
                attributes.insert("href".to_string(), href.clone());
                Vec::new()
            }
            RncPattern::Parent(name) => {
                attributes.insert("name".to_string(), name.clone());
                Vec::new()
            }
        };
        let name = match self {
            RncPattern::Element { .. } => "element",
            RncPattern::Attribute { .. } => "attribute",
            RncPattern::Text => "text",
            RncPattern::Empty => "empty",
            RncPattern::NotAllowed => "notAllowed",
            RncPattern::Group(_) => "group",
            RncPattern::Choice(_) => "choice",
            RncPattern::Interleave(_) => "interleave",
            RncPattern::Optional(_) => "optional",
            RncPattern::ZeroOrMore(_) => "zeroOrMore",
            RncPattern::OneOrMore(_) => "oneOrMore",
            RncPattern::Ref(_) => "ref",
            RncPattern::Data { .. } => "data",
            RncPattern::Value(_) => "value",
            RncPattern::List(_) => "list",
            RncPattern::Mixed(_) => "mixed",
            RncPattern::External(_) => "externalRef",
            RncPattern::Parent(_) => "parentRef",
        };
        Element {
            name: name.to_string(),
            attributes,
            text: match self {
                RncPattern::Value(value) => value.clone(),
                _ => String::new(),
            },
            children,
            nodes: Vec::new(),
        }
    }
}

struct RncParser {
    tokens: Vec<RncTokenized>,
    position: usize,
    location: String,
    annotations: Vec<String>,
}

#[derive(Debug, Default)]
struct RncSchema {
    definitions: Vec<(String, RncPattern)>,
    start: Option<RncPattern>,
    includes: Vec<String>,
    root_patterns: Vec<RncPattern>,
    annotations: Vec<String>,
}

fn rnc_error(location: &str, token: &RncTokenized, message: &str) -> Vec<Diagnostic> {
    vec![schema_diagnostic(
        location,
        format!(
            "the RELAX NG compact schema does not load at line {}, column {}: {message}",
            token.line, token.column
        ),
    )]
}

impl RncParser {
    fn peek(&self) -> &RncTokenized {
        &self.tokens[self.position.min(self.tokens.len() - 1)]
    }

    fn peek_token(&self) -> &RncToken {
        &self.peek().token
    }

    fn peek_at(&self, offset: usize) -> &RncTokenized {
        &self.tokens[(self.position + offset).min(self.tokens.len() - 1)]
    }

    fn advance(&mut self) -> RncTokenized {
        let token = self.peek().clone();
        if self.position + 1 < self.tokens.len() {
            self.position += 1;
        }
        token
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek_token(), RncToken::Newline) {
            self.advance();
        }
    }

    fn expect(&mut self, expected: RncToken, what: &str) -> Result<(), Vec<Diagnostic>> {
        self.skip_newlines();
        if self.peek_token() == &expected {
            self.advance();
            Ok(())
        } else {
            Err(rnc_error(
                &self.location,
                self.peek(),
                &format!("expected {what}"),
            ))
        }
    }

    fn peek_ident(&self, name: &str) -> bool {
        matches!(self.peek_token(), RncToken::Ident(identifier) if identifier == name)
    }

    fn parse_schema(&mut self) -> Result<RncSchema, Vec<Diagnostic>> {
        let mut schema = RncSchema::default();
        loop {
            self.skip_newlines();
            if matches!(self.peek_token(), RncToken::Eof) {
                break;
            }
            if self.peek_ident("grammar") && matches!(&self.peek_at(1).token, RncToken::LBrace) {
                self.advance();
                self.advance();
                self.parse_definitions_into(&mut schema, true)?;
                self.expect(RncToken::RBrace, "`}` after the grammar body")?;
                continue;
            }
            if self.peek_ident("include")
                && matches!(&self.peek_at(1).token, RncToken::StringLit(_))
            {
                self.advance();
                let token = self.advance();
                if let RncToken::StringLit(href) = token.token {
                    schema.includes.push(href);
                }
                continue;
            }
            if self.peek_ident("default")
                || self.peek_ident("namespace")
                || self.peek_ident("datatypes")
            {
                // Namespace declarations: skip to the end of the line and
                // record them as constructs with no LML equivalent.
                if let RncToken::Ident(keyword) = self.peek_token().clone() {
                    self.annotations.push(format!(
                        "the compact syntax `{keyword}` declaration has no LML equivalent"
                    ));
                }
                while !matches!(self.peek_token(), RncToken::Newline | RncToken::Eof) {
                    self.advance();
                }
                continue;
            }
            if let (RncToken::Ident(name), RncToken::Equals) =
                (self.peek_token().clone(), self.peek_at(1).token.clone())
            {
                self.advance();
                self.advance();
                let pattern = self.parse_pattern()?;
                if name == "start" {
                    if schema.start.is_some() {
                        schema.annotations.push(
                            "the grammar declares more than one `start`; only the first is derived"
                                .to_string(),
                        );
                    } else {
                        schema.start = Some(pattern);
                    }
                } else {
                    schema.definitions.push((name, pattern));
                }
                continue;
            }
            let pattern = self.parse_pattern()?;
            schema.root_patterns.push(pattern);
        }
        Ok(schema)
    }

    fn parse_definitions_into(
        &mut self,
        schema: &mut RncSchema,
        stop_at_brace: bool,
    ) -> Result<(), Vec<Diagnostic>> {
        loop {
            self.skip_newlines();
            if stop_at_brace && matches!(self.peek_token(), RncToken::RBrace) {
                return Ok(());
            }
            if matches!(self.peek_token(), RncToken::Eof) {
                return Err(rnc_error(
                    &self.location,
                    self.peek(),
                    "unterminated `grammar` block",
                ));
            }
            if self.peek_ident("include")
                && matches!(&self.peek_at(1).token, RncToken::StringLit(_))
            {
                self.advance();
                let token = self.advance();
                if let RncToken::StringLit(href) = token.token {
                    schema.includes.push(href);
                }
                continue;
            }
            if self.peek_ident("default")
                || self.peek_ident("namespace")
                || self.peek_ident("datatypes")
            {
                if let RncToken::Ident(keyword) = self.peek_token().clone() {
                    self.annotations.push(format!(
                        "the compact syntax `{keyword}` declaration has no LML equivalent"
                    ));
                }
                while !matches!(self.peek_token(), RncToken::Newline | RncToken::Eof)
                    && !(stop_at_brace && matches!(self.peek_token(), RncToken::RBrace))
                {
                    self.advance();
                }
                continue;
            }
            let RncToken::Ident(name) = self.peek_token().clone() else {
                return Err(rnc_error(
                    &self.location,
                    self.peek(),
                    "expected a definition name or `}`",
                ));
            };
            if !matches!(&self.peek_at(1).token, RncToken::Equals) {
                return Err(rnc_error(
                    &self.location,
                    self.peek_at(1),
                    &format!("expected `=` after the definition name `{name}`"),
                ));
            }
            self.advance();
            self.advance();
            let pattern = self.parse_pattern()?;
            if name == "start" {
                if schema.start.is_some() {
                    schema.annotations.push(
                        "the grammar declares more than one `start`; only the first is derived"
                            .to_string(),
                    );
                } else {
                    schema.start = Some(pattern);
                }
            } else {
                schema.definitions.push((name, pattern));
            }
        }
    }

    fn parse_pattern(&mut self) -> Result<RncPattern, Vec<Diagnostic>> {
        self.parse_choice()
    }

    fn parse_choice(&mut self) -> Result<RncPattern, Vec<Diagnostic>> {
        let mut patterns = vec![self.parse_interleave()?];
        loop {
            self.skip_newlines();
            if matches!(self.peek_token(), RncToken::Pipe) {
                self.advance();
                patterns.push(self.parse_interleave()?);
            } else {
                break;
            }
        }
        Ok(if patterns.len() == 1 {
            patterns.pop().expect("one pattern")
        } else {
            RncPattern::Choice(patterns)
        })
    }

    fn parse_interleave(&mut self) -> Result<RncPattern, Vec<Diagnostic>> {
        let mut patterns = vec![self.parse_group()?];
        loop {
            self.skip_newlines();
            if matches!(self.peek_token(), RncToken::Amp) {
                self.advance();
                patterns.push(self.parse_group()?);
            } else {
                break;
            }
        }
        Ok(if patterns.len() == 1 {
            patterns.pop().expect("one pattern")
        } else {
            RncPattern::Interleave(patterns)
        })
    }

    fn parse_group(&mut self) -> Result<RncPattern, Vec<Diagnostic>> {
        let mut patterns = vec![self.parse_postfix()?];
        loop {
            self.skip_newlines();
            if matches!(self.peek_token(), RncToken::Comma) {
                self.advance();
                patterns.push(self.parse_postfix()?);
            } else if self.starts_primary() {
                patterns.push(self.parse_postfix()?);
            } else {
                break;
            }
        }
        Ok(if patterns.len() == 1 {
            patterns.pop().expect("one pattern")
        } else {
            RncPattern::Group(patterns)
        })
    }

    fn parse_postfix(&mut self) -> Result<RncPattern, Vec<Diagnostic>> {
        let mut pattern = self.parse_primary()?;
        loop {
            match self.peek_token() {
                RncToken::Question => {
                    self.advance();
                    pattern = RncPattern::Optional(Box::new(pattern));
                }
                RncToken::Star => {
                    self.advance();
                    pattern = RncPattern::ZeroOrMore(Box::new(pattern));
                }
                RncToken::Plus => {
                    self.advance();
                    pattern = RncPattern::OneOrMore(Box::new(pattern));
                }
                _ => break,
            }
        }
        Ok(pattern)
    }

    fn starts_primary(&self) -> bool {
        match self.peek_token() {
            RncToken::LParen | RncToken::StringLit(_) | RncToken::Star => true,
            RncToken::Ident(name) => {
                // `name =` begins the next definition, not another group
                // member.
                if matches!(&self.peek_at(1).token, RncToken::Equals) {
                    return false;
                }
                matches!(
                    name.as_str(),
                    "element"
                        | "attribute"
                        | "text"
                        | "empty"
                        | "notAllowed"
                        | "list"
                        | "mixed"
                        | "parent"
                        | "external"
                        | "grammar"
                        | "div"
                ) || (!matches!(
                    name.as_str(),
                    "include" | "start" | "default" | "namespace" | "datatypes"
                ) && !matches!(
                    self.peek_token(),
                    RncToken::RBrace | RncToken::RParen | RncToken::Eof
                ))
            }
            _ => false,
        }
    }

    fn parse_primary(&mut self) -> Result<RncPattern, Vec<Diagnostic>> {
        self.skip_newlines();
        let token = self.peek().clone();
        match token.token.clone() {
            RncToken::LParen => {
                self.advance();
                let pattern = self.parse_pattern()?;
                self.expect(RncToken::RParen, "`)`")?;
                Ok(pattern)
            }
            RncToken::StringLit(value) => {
                self.advance();
                Ok(RncPattern::Value(value))
            }
            RncToken::Star => {
                // A wildcard name class where a pattern is expected.
                self.advance();
                match self.parse_primary()? {
                    RncPattern::Ref(name) => Ok(RncPattern::Ref(name)),
                    pattern => Ok(pattern),
                }
            }
            RncToken::Ident(name) => {
                self.advance();
                self.parse_named_pattern(&name, token)
            }
            other => Err(rnc_error(
                &self.location,
                &token,
                &format!("unexpected token {other:?}"),
            )),
        }
    }

    fn parse_named_pattern(
        &mut self,
        name: &str,
        _token: RncTokenized,
    ) -> Result<RncPattern, Vec<Diagnostic>> {
        match name {
            "element" => {
                let (target, wildcard) = self.parse_name_class()?;
                let body = if matches!(self.peek_token(), RncToken::LBrace) {
                    self.advance();
                    let body = self.parse_pattern()?;
                    self.expect(RncToken::RBrace, "`}` after the element pattern")?;
                    body
                } else {
                    RncPattern::Empty
                };
                Ok(RncPattern::Element {
                    name: target,
                    body: Box::new(body),
                    wildcard,
                })
            }
            "attribute" => {
                let (target, wildcard) = self.parse_name_class()?;
                let body = if matches!(self.peek_token(), RncToken::LBrace) {
                    self.advance();
                    let body = self.parse_pattern()?;
                    self.expect(RncToken::RBrace, "`}` after the attribute pattern")?;
                    Some(Box::new(body))
                } else {
                    None
                };
                Ok(RncPattern::Attribute {
                    name: target,
                    body,
                    wildcard,
                })
            }
            "text" => Ok(RncPattern::Text),
            "empty" => Ok(RncPattern::Empty),
            "notAllowed" => Ok(RncPattern::NotAllowed),
            "list" => {
                self.expect(RncToken::LBrace, "`{` after `list`")?;
                let inner = self.parse_pattern()?;
                self.expect(RncToken::RBrace, "`}` after the list pattern")?;
                Ok(RncPattern::List(Box::new(inner)))
            }
            "mixed" => {
                self.expect(RncToken::LBrace, "`{` after `mixed`")?;
                let inner = self.parse_pattern()?;
                self.expect(RncToken::RBrace, "`}` after the mixed pattern")?;
                Ok(RncPattern::Mixed(Box::new(inner)))
            }
            "parent" => {
                let token = self.peek().clone();
                let target = match token.token.clone() {
                    RncToken::Ident(target) => {
                        self.advance();
                        target
                    }
                    _ => {
                        return Err(rnc_error(
                            &self.location,
                            &token,
                            "expected a name after `parent`",
                        ))
                    }
                };
                Ok(RncPattern::Parent(target))
            }
            "external" => {
                let token = self.peek().clone();
                let target = match token.token.clone() {
                    RncToken::StringLit(href) => {
                        self.advance();
                        href
                    }
                    _ => {
                        return Err(rnc_error(
                            &self.location,
                            &token,
                            "expected a string after `external`",
                        ))
                    }
                };
                Ok(RncPattern::External(target))
            }
            "grammar" if matches!(self.peek_token(), RncToken::LBrace) => {
                // A nested grammar pattern is preserved as a scalar
                // annotation; the loader handles the top-level grammar.
                self.annotations
                    .push("a nested `grammar` pattern has no LML equivalent".to_string());
                self.skip_braced_block()?;
                Ok(RncPattern::Text)
            }
            "div" if matches!(self.peek_token(), RncToken::LBrace) => {
                self.advance();
                let panel = self.parse_pattern()?;
                self.expect(RncToken::RBrace, "`}` after `div`")?;
                Ok(panel)
            }
            "include" if matches!(self.peek_token(), RncToken::StringLit(_)) => {
                let token = self.advance();
                if let RncToken::StringLit(href) = token.token {
                    Ok(RncPattern::External(href))
                } else {
                    Ok(RncPattern::Text)
                }
            }
            other => {
                // A data pattern with parameters: `xsd:string { pattern =
                // "..." }`. The parameters are preserved as `<param>`
                // children so the shared scalar analysis maps `pattern` to
                // the slot pattern and annotates the remaining facets.
                if matches!(self.peek_token(), RncToken::LBrace) {
                    let params = self.parse_data_facets()?;
                    return Ok(RncPattern::Data {
                        type_name: other.to_string(),
                        params,
                    });
                }
                Ok(RncPattern::Ref(other.to_string()))
            }
        }
    }

    fn parse_data_facets(&mut self) -> Result<Vec<(String, String)>, Vec<Diagnostic>> {
        self.expect(RncToken::LBrace, "`{`")?;
        let mut params = Vec::new();
        loop {
            self.skip_newlines();
            if matches!(self.peek_token(), RncToken::RBrace) {
                self.advance();
                break;
            }
            if matches!(self.peek_token(), RncToken::Eof) {
                return Err(rnc_error(
                    &self.location,
                    self.peek(),
                    "unterminated data pattern `{ … }` block",
                ));
            }
            let RncToken::Ident(name) = self.peek_token().clone() else {
                return Err(rnc_error(
                    &self.location,
                    self.peek(),
                    "expected a data facet name",
                ));
            };
            self.advance();
            self.expect(RncToken::Equals, "`=` in a data facet")?;
            let value = match self.peek_token().clone() {
                RncToken::StringLit(value) => {
                    self.advance();
                    value
                }
                RncToken::Ident(value) => {
                    self.advance();
                    value
                }
                _ => {
                    return Err(rnc_error(
                        &self.location,
                        self.peek(),
                        "expected a data facet value",
                    ))
                }
            };
            params.push((name, value));
            self.skip_newlines();
            if matches!(self.peek_token(), RncToken::Comma) {
                self.advance();
            }
        }
        Ok(params)
    }

    fn skip_braced_block(&mut self) -> Result<(), Vec<Diagnostic>> {
        self.expect(RncToken::LBrace, "`{`")?;
        let mut depth = 1usize;
        while depth > 0 {
            let token = self.advance();
            match token.token {
                RncToken::LBrace => depth += 1,
                RncToken::RBrace => depth -= 1,
                RncToken::Eof => {
                    return Err(rnc_error(
                        &self.location,
                        &token,
                        "unterminated `{ … }` block",
                    ))
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn parse_name_class(&mut self) -> Result<(String, bool), Vec<Diagnostic>> {
        self.skip_newlines();
        let token = self.peek().clone();
        match token.token.clone() {
            RncToken::Ident(name) => {
                self.advance();
                Ok((name, false))
            }
            RncToken::Star => {
                self.advance();
                Ok(("*".to_string(), true))
            }
            RncToken::LParen => {
                self.advance();
                let token = self.peek().clone();
                let name = match token.token.clone() {
                    RncToken::Ident(name) => {
                        self.advance();
                        name
                    }
                    RncToken::Star => {
                        self.advance();
                        "*".to_string()
                    }
                    _ => {
                        return Err(rnc_error(
                            &self.location,
                            &token,
                            "expected a name in the name class",
                        ))
                    }
                };
                // Consume the rest of the name class choice, recording that
                // only the first name is derived.
                let mut depth = 1usize;
                let mut extra_names = 0usize;
                while depth > 0 {
                    let token = self.advance();
                    match token.token {
                        RncToken::LParen => depth += 1,
                        RncToken::RParen => depth -= 1,
                        RncToken::Ident(_) | RncToken::Star if depth == 1 => extra_names += 1,
                        RncToken::Eof => {
                            return Err(rnc_error(
                                &self.location,
                                &token,
                                "unterminated name class",
                            ))
                        }
                        _ => {}
                    }
                }
                if extra_names > 0 {
                    self.annotations.push(format!(
                        "a name-class choice (`{name} | …`) has no LML equivalent; only the first name is derived"
                    ));
                }
                Ok((name.clone(), name == "*"))
            }
            _ => Err(rnc_error(
                &self.location,
                &token,
                "expected a name after `element` or `attribute`",
            )),
        }
    }
}

fn parse_rnc_schema(text: &str, location: &str) -> Result<RncSchema, Vec<Diagnostic>> {
    let tokens = tokenize_rnc(text, location)?;
    let mut parser = RncParser {
        tokens,
        position: 0,
        location: location.to_string(),
        annotations: Vec::new(),
    };
    let mut schema = parser.parse_schema()?;
    for annotation in parser.annotations {
        if !schema.annotations.contains(&annotation) {
            schema.annotations.push(annotation);
        }
    }
    Ok(schema)
}

struct RncLoader {
    visited: BTreeSet<PathBuf>,
    dependencies: Vec<PathBuf>,
    definitions: BTreeMap<String, Vec<Element>>,
    define_order: Vec<String>,
    start: Option<Vec<Element>>,
    annotations: Vec<String>,
}

impl RncLoader {
    fn load(
        &mut self,
        text: &str,
        base: Option<&Path>,
        location: &str,
        is_root: bool,
    ) -> Result<(), Vec<Diagnostic>> {
        let schema = parse_rnc_schema(text, location)?;
        for annotation in schema.annotations {
            push_unique(&mut self.annotations, annotation);
        }
        for include in &schema.includes {
            let resolved = crate::vfs::resolve_path(base, include);
            let key = std::fs::canonicalize(&resolved).unwrap_or_else(|_| resolved.clone());
            if !self.visited.insert(key) {
                continue;
            }
            let Some(included_text) = crate::vfs::read_text(&resolved) else {
                return Err(vec![schema_diagnostic(
                    location,
                    format!("the included RELAX NG compact schema `{include}` cannot be read"),
                )]);
            };
            if !self.dependencies.contains(&resolved) {
                self.dependencies.push(resolved.clone());
            }
            let child_base = resolved.parent().map(Path::to_path_buf);
            self.load(&included_text, child_base.as_deref(), include, false)?;
        }
        for (name, pattern) in schema.definitions {
            let element = pattern.to_element();
            if self.definitions.contains_key(&name) {
                self.annotations.push(format!(
                    "the definition `{name}` is declared more than once; the first declaration is derived"
                ));
            } else {
                self.define_order.push(name.clone());
                self.definitions.insert(name, vec![element]);
            }
        }
        let mut root_patterns: Vec<Element> = schema
            .root_patterns
            .iter()
            .map(RncPattern::to_element)
            .collect();
        let start = if let Some(start) = schema.start {
            Some(vec![start.to_element()])
        } else if !root_patterns.is_empty() {
            Some(std::mem::take(&mut root_patterns))
        } else {
            None
        };
        if is_root && self.start.is_none() {
            if let Some(start) = start {
                self.start = Some(start);
            } else if let Some(first) = self.define_order.first().cloned() {
                self.start = Some(vec![Element {
                    name: "ref".to_string(),
                    attributes: BTreeMap::from([("name".to_string(), first)]),
                    text: String::new(),
                    children: Vec::new(),
                    nodes: Vec::new(),
                }]);
            }
        }
        Ok(())
    }
}

pub(super) fn derive_rnc(
    _module: &str,
    location: &str,
    text: &str,
    path: Option<&Path>,
    dependencies: &mut Vec<PathBuf>,
) -> Result<DerivedModel, Vec<Diagnostic>> {
    let base = schema_base(location, path);
    let mut loader = RncLoader {
        visited: BTreeSet::new(),
        dependencies: Vec::new(),
        definitions: BTreeMap::new(),
        define_order: Vec::new(),
        start: None,
        annotations: Vec::new(),
    };
    if let Some(path) = path {
        loader
            .visited
            .insert(std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
    }
    loader.load(text, base.as_deref(), location, true)?;
    // Map any bare reference that names a RELAX NG built-in datatype to its
    // data pattern so the scalar analysis reads it as a type.
    let mut grammar = RngGrammar {
        defines: loader.definitions,
        define_order: loader.define_order,
        start: loader.start.unwrap_or_default(),
        annotations: loader.annotations,
    };
    let defined: BTreeSet<String> = grammar.defines.keys().cloned().collect();
    rewrite_datatypes_with_defined(&mut grammar.start, &defined);
    for body in grammar.defines.values_mut() {
        rewrite_datatypes_with_defined(body, &defined);
    }
    // Reject references to names that are neither definitions nor RELAX NG
    // datatypes.
    for name in &grammar.define_order {
        if let Some(body) = grammar.defines.get(name) {
            validate_rnc_refs(location, body, &grammar.defines)?;
        }
    }
    validate_rnc_refs(location, &grammar.start, &grammar.defines)?;
    dependencies.extend(loader.dependencies);
    derive_rng_grammar(location, &grammar)
}

fn rewrite_datatypes_with_defined(elements: &mut [Element], defined: &BTreeSet<String>) {
    for element in elements {
        if element.local_name() == "ref" {
            if let Some(name) = element.attribute("name").map(str::to_string) {
                if !defined.contains(&name) && rng_datatype_known(&name) {
                    element.name = "data".to_string();
                    element.attributes.insert("type".to_string(), name);
                }
            }
        }
        rewrite_datatypes_with_defined(&mut element.children, defined);
    }
}

fn validate_rnc_refs(
    location: &str,
    elements: &[Element],
    defines: &BTreeMap<String, Vec<Element>>,
) -> Result<(), Vec<Diagnostic>> {
    for element in elements {
        if element.local_name() == "ref" {
            if let Some(name) = element.attribute("name") {
                if !defines.contains_key(name) && !rng_datatype_known(name) {
                    return Err(vec![schema_diagnostic(
                        location,
                        format!("the reference `{name}` resolves to no definition"),
                    )]);
                }
            }
            continue;
        }
        validate_rnc_refs(location, &element.children, defines)?;
    }
    Ok(())
}
