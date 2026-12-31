//! Canonical LML 1.0 interchange (selagraph/selagraph-rs#161).
//!
//! Selagraph uses LutaML LML (RS 3001/3010) as its interchange interface with
//! Primmel and other LML tools. The LML *core* grammar is owned by `lutaml-rs`:
//! this module does not hand-roll an LML parser. It delegates lexing, parsing,
//! compilation and canonical formatting to [`lutaml_rs::lml`] (`parse_lml`,
//! `LmlRuntime` and `format_canonical`) and adds the Selagraph-side contract:
//!
//! * [`CanonicalLml`] — a parsed canonical LML document together with its
//!   canonical text, coverage summary, fixed-point check and structured
//!   diagnostics with source spans ([`lml_error_diagnostic`]).
//! * [`coverage`] — a construct-by-construct audit of an LML document (models,
//!   classes, attributes including defaults/nil/isa, enums including
//!   `member_fields`/`from_table`, data types, primitives, associations,
//!   operations, constraints, instances, collections, templates, namespaces,
//!   wire XML/key-value mappings, views, grammar lenses, include/require and
//!   `string_format`).
//! * [`validate_document`] — structured checks that need no separate pass in
//!   `lutaml-rs`: class parents, association endpoints, mapping targets,
//!   grammar bindings and `require "<profile>/<version>"` profile references
//!   ([`crate::profile`]).
//! * [`canonicalize`] / [`round_trip`] — canonical form and lossless fixed
//!   point (`parse → format → parse → format`).
//! * [`document_to_lml_document`] and [`to_canonical_lml`] — the canonical
//!   LML serializer for a Selagraph model graph (the `lml` projection).
//!
//! Upstream gaps (for example a hyphenated instance type in `instance_header`,
//! reported on lutaml/lutaml-rs#205) are handled at this boundary without
//! duplicating the parser: a type value that is not an LML word is carried in
//! the quoted instance name exactly as the LML text reader accepts it. The
//! same boundary renders a key-value mapping (`mapping <format> { map <wire>
//! to: <field> }`), which `lutaml-rs` parses into `wire_mappings` but its
//! canonical formatter does not emit, through the equivalent serialization
//! mapping rule before formatting ([`format_document`]).

use std::collections::{BTreeMap, BTreeSet};

use lutaml_rs::lml::{
    format_canonical, parse_lml, LmlAttribute, LmlDocument, LmlError, LmlErrorKind, LmlInstance,
    LmlLiteral, LmlMappingRule, LmlPackage, LmlSerializationMapping, LmlUmlClass,
};
use serde_json::{json, Map as JsonMap, Value as Json};

use crate::core::{Diagnostic, Document, Node, Span, Value};

/// The canonical LML version the engine emits.
pub const LML_VERSION: &str = "1.0";

/// A parsed canonical LML document, its original source and its canonical
/// rendering.
#[derive(Debug, Clone, PartialEq)]
pub struct CanonicalLml {
    /// The native LML document graph produced by `lutaml-rs`.
    pub document: LmlDocument,
    /// The source as read.
    pub source: String,
    /// The deterministic canonical LML text (`format_canonical`).
    pub canonical: String,
}

impl CanonicalLml {
    /// Parse canonical LML text through the `lutaml-rs` LML parser.
    ///
    /// A parse or validation error is reported as a structured diagnostic
    /// (`SG-Lml-001`) with the source span `lutaml-rs` attached.
    pub fn parse(source: &str) -> Result<Self, Vec<Diagnostic>> {
        let document = parse_lml(source).map_err(|error| vec![lml_error_diagnostic(&error)])?;
        let canonical = format_document(&document);
        Ok(CanonicalLml {
            document,
            source: source.to_string(),
            canonical,
        })
    }

    /// Build from an already parsed LML document.
    pub fn from_document(document: LmlDocument) -> Self {
        let canonical = format_document(&document);
        CanonicalLml {
            document,
            source: canonical.clone(),
            canonical,
        }
    }

    /// Whether the source was already in canonical form.
    pub fn is_canonical(&self) -> bool {
        self.source == self.canonical
    }

    /// Whether canonical text re-parses to the same document graph and formats
    /// to the same bytes (load → dump → load is a fixed point).
    pub fn is_fixed_point(&self) -> bool {
        fixed_point_of(&self.canonical)
    }

    /// The semantic graph as JSON (source positions excluded by the transfer).
    pub fn graph_json(&self) -> Json {
        serde_json::to_value(&self.document).unwrap_or(Json::Null)
    }

    /// The source map of the document: every positioned declaration with its
    /// byte offsets, line and column (`{kind, name, span}`).
    pub fn source_map(&self) -> Json {
        let document = &self.document;
        let mut entries = Vec::new();
        let mut push =
            |kind: &str, name: Option<&str>, position: Option<&lutaml_rs::lml::SourcePosition>| {
                if let Some(position) = position {
                    let (start, end) = position.byte_range().unwrap_or((0, 0));
                    entries.push(json!({
                        "kind": kind,
                        "name": name,
                        "span": {
                            "start": start,
                            "end": end,
                            "line": position.line.unwrap_or(1),
                            "column": position.column.unwrap_or(1),
                        }
                    }));
                }
            };
        for namespace in &document.namespaces {
            push(
                "namespace",
                namespace.name.as_deref(),
                namespace.position.as_ref(),
            );
        }
        for class in &document.classes {
            push("class", Some(class.name_str()), class.position.as_ref());
            for attribute in &class.attributes {
                push(
                    "attribute",
                    Some(attribute.name_str()),
                    attribute.position.as_ref(),
                );
            }
        }
        for enumeration in &document.enums {
            push(
                "enum",
                enumeration.name.as_deref(),
                enumeration.position.as_ref(),
            );
        }
        for data_type in &document.data_types {
            push(
                "data_type",
                data_type.name.as_deref(),
                data_type.position.as_ref(),
            );
        }
        for instance in std::iter::once(document.instance.as_deref())
            .flatten()
            .chain(
                document
                    .instances
                    .iter()
                    .flat_map(|collection| collection.instances.iter()),
            )
        {
            push(
                "instance",
                instance.name.as_deref().or(instance.r#type.as_deref()),
                instance.position.as_ref(),
            );
        }
        for grammar in &document.grammars {
            push(
                "grammar",
                grammar.name.as_deref(),
                grammar.position.as_ref(),
            );
        }
        Json::Array(entries)
    }

    /// The construct coverage of the document.
    pub fn coverage(&self) -> Json {
        coverage(&self.document)
    }

    /// A structured interchange report: canonical text, whether it is a fixed
    /// point, coverage and diagnostics.
    pub fn report(&self) -> Json {
        let diagnostics = validate_document(&self.document);
        json!({
            "lml_version": self.document.lml_version,
            "canonical": self.canonical,
            "is_canonical": self.is_canonical(),
            "fixed_point": self.is_fixed_point(),
            "coverage": self.coverage(),
            "source_map": self.source_map(),
            "requires": self.document.requires,
            "namespaces": self.document.namespaces,
            "diagnostics": diagnostics.iter().map(diagnostic_json).collect::<Vec<_>>(),
            "ok": diagnostics.is_empty(),
        })
    }
}

/// Format a canonical LML document through `lutaml-rs`'s canonical formatter.
///
/// `lutaml-rs` 0.1.8 parses a key-value class mapping (`mapping json { map
/// weight to: mass }`) into `wire_mappings`, which its canonical formatter
/// does not render; the equivalent serialization mapping rule is added to a
/// copy of the graph before formatting so the mapping is emitted in canonical
/// form (`mapping json { map "weight" mass }`) instead of being dropped
/// (upstream gap, lutaml/lutaml-rs#205).
fn format_document(document: &LmlDocument) -> String {
    if !has_wire_mappings(document) {
        return format_canonical(document);
    }
    let mut shaped = document.clone();
    move_wire_mappings(&mut shaped.classes);
    move_package_wire_mappings(&mut shaped.packages);
    format_canonical(&shaped)
}

fn has_wire_mappings(document: &LmlDocument) -> bool {
    document
        .classes
        .iter()
        .any(|class| !class.wire_mappings.is_empty())
        || document.packages.iter().any(package_has_wire_mappings)
}

fn package_has_wire_mappings(package: &LmlPackage) -> bool {
    package
        .classes
        .iter()
        .any(|class| !class.wire_mappings.is_empty())
        || package.packages.iter().any(package_has_wire_mappings)
}

fn move_wire_mappings(classes: &mut [LmlUmlClass]) {
    for class in classes {
        for mapping in std::mem::take(&mut class.wire_mappings) {
            class.serialization_mappings.push(LmlSerializationMapping {
                format: mapping.format,
                rules: vec![LmlMappingRule {
                    kind: Some("map".to_string()),
                    wire: mapping.wire,
                    field: mapping.to,
                    ..Default::default()
                }],
                ..Default::default()
            });
        }
    }
}

fn move_package_wire_mappings(packages: &mut [LmlPackage]) {
    for package in packages {
        move_wire_mappings(&mut package.classes);
        move_package_wire_mappings(&mut package.packages);
    }
}

/// Convert a `lutaml-rs` LML error into a structured Selagraph diagnostic
/// (`SG-Lml-001`) carrying the LML source span where the parser reports one.
pub fn lml_error_diagnostic(error: &LmlError) -> Diagnostic {
    let span = error.span.map(|span| {
        Span::new(
            span.start_offset,
            span.end_offset,
            span.start_line,
            span.start_column,
        )
    });
    let code = match error.kind {
        LmlErrorKind::Io => "SG-IO-002",
        LmlErrorKind::Security | LmlErrorKind::Validation => "SG-Lml-002",
        _ => "SG-Lml-001",
    };
    let message = match (error.line, error.column) {
        (Some(line), Some(column)) => {
            format!("line {line}, column {column}: {}", error.message)
        }
        _ => error.message.clone(),
    };
    let constraint = error.code.clone().map(|inner| format!("LML {inner}"));
    Diagnostic {
        constraint,
        suggestion: None,
        code: code.to_string(),
        path: "lml".to_string(),
        slot: None,
        value: None,
        message,
        span,
    }
}

/// The JSON object of a Selagraph diagnostic, used by the interchange report.
pub fn diagnostic_json(diagnostic: &Diagnostic) -> Json {
    let mut object = JsonMap::new();
    object.insert("code".to_string(), json!(diagnostic.code));
    object.insert("path".to_string(), json!(diagnostic.path));
    object.insert("message".to_string(), json!(diagnostic.message));
    if let Some(slot) = &diagnostic.slot {
        object.insert("slot".to_string(), json!(slot));
    }
    if let Some(value) = &diagnostic.value {
        object.insert("value".to_string(), json!(value));
    }
    if let Some(constraint) = &diagnostic.constraint {
        object.insert("constraint".to_string(), json!(constraint));
    }
    if let Some(suggestion) = &diagnostic.suggestion {
        object.insert("suggestion".to_string(), json!(suggestion));
    }
    if let Some(span) = &diagnostic.span {
        object.insert(
            "span".to_string(),
            json!({
                "start": span.start,
                "end": span.end,
                "line": span.line,
                "column": span.column,
            }),
        );
    }
    Json::Object(object)
}

/// Whether `text` is a canonical LML fixed point: parse it, format it, parse
/// the formatted text and format again; the formatted bytes are equal and the
/// two document graphs serialize to the same JSON.
pub fn fixed_point_of(text: &str) -> bool {
    let Ok(first) = parse_lml(text) else {
        return false;
    };
    let canonical = format_canonical(&first);
    let Ok(second) = parse_lml(&canonical) else {
        return false;
    };
    let again = format_canonical(&second);
    if canonical != again {
        return false;
    }
    serde_json::to_value(&first).ok() == serde_json::to_value(&second).ok()
}

/// Canonicalize canonical LML text: parse, format, and verify the fixed point.
pub fn canonicalize(source: &str) -> Result<String, Vec<Diagnostic>> {
    let parsed = CanonicalLml::parse(source)?;
    if !parsed.is_fixed_point() {
        return Err(vec![Diagnostic {
            constraint: Some("canonical LML fixed point".to_string()),
            suggestion: Some("Report this document to lutaml/lutaml-rs#205.".to_string()),
            code: "SG-Lml-002".to_string(),
            path: "lml".to_string(),
            slot: None,
            value: None,
            message: "the canonical LML form does not re-parse to the same model graph".to_string(),
            span: None,
        }]);
    }
    Ok(parsed.canonical)
}

/// The report of a canonical LML round-trip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundTrip {
    /// The canonical LML text.
    pub canonical: String,
    /// Whether re-parsing and re-formatting produces the same bytes.
    pub fixed_point: bool,
    /// Whether the document graph before and after formatting is identical.
    pub graph_preserved: bool,
}

/// Load → dump → load a canonical LML document and report the fixed point.
pub fn round_trip(source: &str) -> Result<RoundTrip, Vec<Diagnostic>> {
    let parsed = CanonicalLml::parse(source)?;
    let canonical = parsed.canonical.clone();
    let second = CanonicalLml::parse(&canonical)?;
    let graph_preserved = parsed.graph_json() == second.graph_json();
    let fixed_point = second.canonical == canonical;
    if !graph_preserved || !fixed_point {
        return Err(vec![Diagnostic {
            constraint: Some("canonical LML round-trip".to_string()),
            suggestion: Some("Report this document to lutaml/lutaml-rs#205.".to_string()),
            code: "SG-Lml-002".to_string(),
            path: "lml".to_string(),
            slot: None,
            value: None,
            message: "canonical LML does not round-trip losslessly".to_string(),
            span: None,
        }]);
    }
    Ok(RoundTrip {
        canonical,
        fixed_point,
        graph_preserved,
    })
}

/// Read a `.lml` / canonical LML source as a `lutaml-rs` document, reporting
/// the structured diagnostic on failure.
pub fn parse_canonical(source: &str) -> Result<LmlDocument, Vec<Diagnostic>> {
    parse_lml(source).map_err(|error| vec![lml_error_diagnostic(&error)])
}

// --- coverage -----------------------------------------------------------------

fn count_packages(packages: &[lutaml_rs::lml::LmlPackage], coverage: &mut JsonMap<String, Json>) {
    for package in packages {
        bump(coverage, "packages");
        bump_by(coverage, "diagrams", package.diagrams.len());
        for class in &package.classes {
            count_class(class, coverage);
        }
        for enumeration in &package.enums {
            count_enum(enumeration, coverage);
        }
        for data_type in &package.data_types {
            count_data_type(data_type, coverage);
        }
        count_packages(&package.packages, coverage);
    }
}

fn bump(map: &mut JsonMap<String, Json>, key: &str) {
    bump_by(map, key, 1);
}

fn bump_by(map: &mut JsonMap<String, Json>, key: &str, amount: usize) {
    let current = map.get(key).and_then(Json::as_u64).unwrap_or(0);
    map.insert(key.to_string(), json!(current + amount as u64));
}

fn count_attributes(
    attributes: &[LmlAttribute],
    coverage: &mut JsonMap<String, Json>,
    instances: &mut bool,
) {
    bump_by(coverage, "attributes", attributes.len());
    for attribute in attributes {
        let has_default = attribute.default.is_some()
            || attribute
                .properties
                .iter()
                .any(|property| property.name_str() == "default");
        if has_default {
            bump(coverage, "attributes_with_default");
        }
        if attribute.cardinality.is_some() {
            bump(coverage, "attributes_with_cardinality");
        }
        if !attribute.value_set.is_empty() {
            bump(coverage, "attributes_with_values");
        }
        if attribute.pattern.is_some() {
            bump(coverage, "attributes_with_pattern");
        }
        if attribute.is_derived {
            bump(coverage, "derived_attributes");
        }
        if attribute.is_read_only {
            bump(coverage, "read_only_attributes");
        }
        if attribute.is_static {
            bump(coverage, "static_attributes");
        }
        if !attribute.attributes.is_empty() {
            bump(coverage, "attribute_groups");
            count_attributes(&attribute.attributes, coverage, instances);
        }
        if !attribute.properties.is_empty() {
            bump_by(coverage, "attribute_properties", attribute.properties.len());
        }
        if !attribute.instances.is_empty() {
            *instances = true;
            bump_by(coverage, "instance_values", attribute.instances.len());
        }
    }
}

fn count_class(class: &lutaml_rs::lml::LmlUmlClass, coverage: &mut JsonMap<String, Json>) {
    let mut instances = false;
    bump(coverage, "classes");
    count_attributes(&class.attributes, coverage, &mut instances);
    bump_by(coverage, "operations", class.operations.len());
    bump_by(coverage, "constraints", class.constraints.len());
    bump_by(coverage, "associations", class.associations.len());
    bump_by(coverage, "derived_fields", class.derived_fields.len());
    bump_by(coverage, "string_formats", class.string_formats.len());
    bump_by(coverage, "wire_mappings", class.wire_mappings.len());
    bump_by(
        coverage,
        "serialization_mappings",
        class.serialization_mappings.len(),
    );
    bump_by(coverage, "data_types", class.data_types.len());
    if class.parent().is_some() {
        bump(coverage, "classes_with_parent");
    }
    if class.xml_namespace.is_some() {
        bump(coverage, "classes_with_xml_namespace");
    }
    if instances {
        coverage.insert("instance_values_present".to_string(), json!(true));
    }
}

fn count_enum(enumeration: &lutaml_rs::lml::LmlEnum, coverage: &mut JsonMap<String, Json>) {
    bump(coverage, "enums");
    bump_by(
        coverage,
        "enum_values",
        enumeration.values.len() + enumeration.attributes.len(),
    );
    bump_by(coverage, "enum_attributes", enumeration.attributes.len());
    bump_by(
        coverage,
        "enum_member_fields",
        enumeration.member_fields.len(),
    );
    bump_by(coverage, "enum_operations", enumeration.operations.len());
    if enumeration.from_table_name.is_some() {
        bump(coverage, "enum_from_table");
    }
    if !enumeration.stereotype.is_empty() {
        bump(coverage, "enum_stereotypes");
    }
}

fn count_data_type(data_type: &lutaml_rs::lml::LmlDataType, coverage: &mut JsonMap<String, Json>) {
    let mut instances = false;
    bump(coverage, "data_types");
    bump_by(coverage, "data_type_attributes", data_type.attributes.len());
    count_attributes(&data_type.attributes, coverage, &mut instances);
    bump_by(coverage, "data_type_operations", data_type.operations.len());
    bump_by(
        coverage,
        "data_type_constraints",
        data_type.constraints.len(),
    );
    bump_by(
        coverage,
        "data_type_wire_mappings",
        data_type.wire_mappings.len(),
    );
    bump_by(
        coverage,
        "data_type_serialization_mappings",
        data_type.serialization_mappings.len(),
    );
    if instances {
        coverage.insert("instance_values_present".to_string(), json!(true));
    }
}

/// The construct coverage of an LML document: counts for every LML 1.0
/// construct family, including the facets the acceptance criteria of #161
/// name explicitly. Package members are counted recursively.
pub fn coverage(document: &LmlDocument) -> Json {
    let mut map = JsonMap::new();
    map.insert("namespaces".to_string(), json!(document.namespaces.len()));
    bump_by(&mut map, "primitives", document.primitives.len());
    bump_by(&mut map, "associations", document.associations.len());
    bump_by(&mut map, "diagrams", document.diagrams.len());
    bump_by(&mut map, "groups", document.groups.len());
    bump_by(&mut map, "requires", document.requires.len());
    map.insert("includes".to_string(), json!(document.include_paths.len()));
    map.insert(
        "serialization_mappings".to_string(),
        json!(document.serialization_mappings.len()),
    );
    map.insert(
        "view_imports".to_string(),
        json!(document.view_imports.len()),
    );
    map.insert(
        "show_filter".to_string(),
        json!(document.show_filter.is_some()),
    );
    map.insert(
        "hide_filter".to_string(),
        json!(document.hide_filter.is_some()),
    );
    map.insert("grammars".to_string(), json!(document.grammars.len()));
    map.insert(
        "grammar_rules".to_string(),
        json!(document
            .grammars
            .iter()
            .map(|g| g.rule.len())
            .sum::<usize>()),
    );
    map.insert(
        "grammar_puts".to_string(),
        json!(document.grammars.iter().map(|g| g.put.len()).sum::<usize>()),
    );
    map.insert(
        "has_instance".to_string(),
        json!(document.instance.is_some()),
    );
    if let Some(collection) = &document.instances {
        map.insert("instances_collections".to_string(), json!(true));
        map.insert("instances".to_string(), json!(collection.instances.len()));
        map.insert(
            "instance_imports".to_string(),
            json!(collection.imports.len()),
        );
        map.insert(
            "instance_exports".to_string(),
            json!(collection.exports.len()),
        );
        map.insert(
            "instance_collections".to_string(),
            json!(collection.collections.len()),
        );
    }
    for class in &document.classes {
        count_class(class, &mut map);
    }
    for enumeration in &document.enums {
        count_enum(enumeration, &mut map);
    }
    for data_type in &document.data_types {
        count_data_type(data_type, &mut map);
    }
    for association in &document.associations {
        if association.owner_end_cardinality.is_some()
            || association.member_end_cardinality.is_some()
        {
            bump(&mut map, "association_cardinalities");
        }
        if association.static_.is_some() {
            bump(&mut map, "association_static");
        }
        if association.action.is_some() {
            bump(&mut map, "association_action");
        }
    }
    count_packages(&document.packages, &mut map);
    map.entry("instance_values_present".to_string())
        .or_insert_with(|| json!(false));
    Json::Object(map)
}

// --- validation ---------------------------------------------------------------

/// Validate the cross references of a canonical LML document and its profile
/// requirements, returning structured diagnostics (`SG-Lml-002`,
/// `SG-Profile-*`).
pub fn validate_document(document: &LmlDocument) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut classes: BTreeSet<String> = document
        .classes
        .iter()
        .map(|class| class.name_str().to_string())
        .collect();
    let mut enums: BTreeSet<String> = document
        .enums
        .iter()
        .map(|enumeration| enumeration.name.clone().unwrap_or_default())
        .collect();
    let mut data_types: BTreeSet<String> = document
        .data_types
        .iter()
        .map(|data_type| data_type.name.clone().unwrap_or_default())
        .collect();
    collect_package_names(
        &document.packages,
        &mut classes,
        &mut enums,
        &mut data_types,
    );

    for class in &document.classes {
        if let Some(parent) = class.parent() {
            let parent = parent.trim();
            if !parent.is_empty() && !classes.contains(parent) {
                diagnostics.push(unresolved(
                    format!(
                        "the class `{}` extends `{parent}`, which the model does not declare",
                        class.name_str()
                    ),
                    "class",
                    parent,
                ));
            }
        }
    }
    for association in &document.associations {
        for (end, kind) in [
            (association.owner_end_type.as_deref(), "owner"),
            (association.member_end_type.as_deref(), "member"),
        ] {
            if let Some(end) = end {
                let end = end.trim();
                let keyword = matches!(
                    end,
                    "class" | "dataType" | "data_type" | "enum" | "primitive" | "interface"
                );
                if !keyword
                    && !end.is_empty()
                    && !classes.contains(end)
                    && !data_types.contains(end)
                {
                    diagnostics.push(unresolved(
                        format!(
                            "the {kind} end of association `{}` names the type `{end}`, which the model does not declare",
                            association.name.clone().unwrap_or_default()
                        ),
                        "association",
                        end,
                    ));
                }
            }
        }
    }
    for class in &document.classes {
        for mapping in &class.serialization_mappings {
            if let Some(target) = mapping.target.as_deref() {
                let target = target.trim();
                if !target.is_empty()
                    && !classes.contains(target)
                    && !enums.contains(target)
                    && !data_types.contains(target)
                {
                    diagnostics.push(unresolved(
                        format!(
                            "the mapping of class `{}` targets `{target}`, which the model does not declare",
                            class.name_str()
                        ),
                        "mapping",
                        target,
                    ));
                }
            }
        }
    }
    for grammar in &document.grammars {
        for (rule, class) in grammar.rule_bindings() {
            if !class.trim().is_empty() && !classes.contains(class.trim()) {
                diagnostics.push(unresolved(
                    format!(
                        "the grammar `{}` binds rule `{rule}` to `{class}`, which the model does not declare",
                        grammar.name.clone().unwrap_or_default()
                    ),
                    "grammar",
                    class.trim(),
                ));
            }
        }
    }
    diagnostics.extend(crate::profile::validate_requires(&document.requires));
    diagnostics
}

fn unresolved(message: String, slot: &str, value: &str) -> Diagnostic {
    Diagnostic {
        constraint: Some("canonical LML reference".to_string()),
        suggestion: None,
        code: "SG-Lml-002".to_string(),
        path: "lml".to_string(),
        slot: Some(slot.to_string()),
        value: Some(value.to_string()),
        message,
        span: None,
    }
}

fn collect_package_names(
    packages: &[lutaml_rs::lml::LmlPackage],
    classes: &mut BTreeSet<String>,
    enums: &mut BTreeSet<String>,
    data_types: &mut BTreeSet<String>,
) {
    for package in packages {
        classes.extend(
            package
                .classes
                .iter()
                .map(|class| class.name_str().to_string()),
        );
        enums.extend(
            package
                .enums
                .iter()
                .map(|enumeration| enumeration.name.clone().unwrap_or_default()),
        );
        data_types.extend(
            package
                .data_types
                .iter()
                .map(|data_type| data_type.name.clone().unwrap_or_default()),
        );
        collect_package_names(&package.packages, classes, enums, data_types);
    }
}

// --- canonical serializer of a Selagraph document graph -----------------------

/// Convert a Selagraph model graph into a native LML document whose root is
/// the graph's root instance.
///
/// The mapping is the one the `lml` projection always documented: the root node
/// is an instance of its type, slots are assignments (a slot holding a node is
/// a nested instance, a slot holding only nodes is a list of instances, every
/// other value is an LML literal), and node content is emitted as `content`
/// assignments in graph order. A type value that is not an LML word (it carries
/// a hyphen) is carried as the quoted instance name with the node's identifier
/// as an `id` attribute — the same convention the LML reader accepts.
pub fn document_to_lml_document(document: &Document) -> LmlDocument {
    LmlDocument {
        lml_version: Some(LML_VERSION.to_string()),
        instance: Some(Box::new(node_to_instance(
            &document.root,
            &document.vocabulary,
        ))),
        ..Default::default()
    }
}

/// Serialize a Selagraph model graph to canonical LML text: deterministic,
/// load → dump → load fixed point.
pub fn to_canonical_lml(document: &Document) -> String {
    format_canonical(&document_to_lml_document(document))
}

fn node_to_instance(node: &Node, vocabulary: &crate::lml::Vocabulary) -> LmlInstance {
    let mut instance = LmlInstance::default();
    let bare_type = is_lml_word(&node.type_value);
    if bare_type {
        instance.r#type = Some(node.type_value.clone());
    } else {
        // A type value that is not an LML word (it carries a hyphen) is
        // carried as the quoted instance name; the LML reader accepts that
        // form at the root and in nested assignments.
        instance.name = Some(node.type_value.clone());
    }
    let mut attributes = Vec::new();
    if let Some(id) = &node.id {
        // The identifier is an `id` attribute rather than the instance name:
        // the canonical formatter writes a named typed instance without the
        // `instance` keyword, which the nested-assignment reader does not
        // accept (lutaml/lutaml-rs#205).
        attributes.push(assignment("id", LmlLiteral::string(id)));
    }
    for slot in lml_slot_order(node, vocabulary) {
        let Some(value) = node.slots.get(&slot) else {
            continue;
        };
        match value {
            Value::Node(child) => {
                let child_instance = node_to_instance(child, vocabulary);
                attributes.push(LmlAttribute {
                    name: Some(slot),
                    instances: vec![child_instance],
                    ..Default::default()
                });
            }
            Value::List(items)
                if !items.is_empty() && items.iter().all(|item| matches!(item, Value::Node(_))) =>
            {
                let instances = items
                    .iter()
                    .filter_map(|item| match item {
                        Value::Node(child) => Some(node_to_instance(child, vocabulary)),
                        _ => None,
                    })
                    .collect();
                attributes.push(LmlAttribute {
                    name: Some(slot),
                    instances,
                    ..Default::default()
                });
            }
            other => attributes.push(assignment(&slot, value_to_literal(other))),
        }
    }
    for value in &node.content {
        match value {
            Value::Node(child) => attributes.push(LmlAttribute {
                name: Some("content".to_string()),
                instances: vec![node_to_instance(child, vocabulary)],
                ..Default::default()
            }),
            Value::List(items)
                if !items.is_empty() && items.iter().all(|item| matches!(item, Value::Node(_))) =>
            {
                let instances = items
                    .iter()
                    .filter_map(|item| match item {
                        Value::Node(child) => Some(node_to_instance(child, vocabulary)),
                        _ => None,
                    })
                    .collect();
                attributes.push(LmlAttribute {
                    name: Some("content".to_string()),
                    instances,
                    ..Default::default()
                });
            }
            other => attributes.push(assignment("content", value_to_literal(other))),
        }
    }
    instance.attributes = attributes;
    instance
}

fn assignment(name: &str, value: LmlLiteral) -> LmlAttribute {
    LmlAttribute {
        name: Some(name.to_string()),
        value: Some(value),
        ..Default::default()
    }
}

pub(crate) fn value_to_literal(value: &Value) -> LmlLiteral {
    match value {
        Value::Text(text) => LmlLiteral::string(text.clone()),
        Value::Number(number) => {
            if number.is_finite()
                && number.fract() == 0.0
                && number.abs() <= 9_007_199_254_740_992.0
            {
                LmlLiteral::integer(*number as i64)
            } else {
                serde_json::Number::from_f64(*number)
                    .map(LmlLiteral::number)
                    .unwrap_or_else(LmlLiteral::null)
            }
        }
        Value::Quantity(quantity) => LmlLiteral::string(quantity.render()),
        Value::Boolean(flag) => LmlLiteral::bool(*flag),
        Value::Nil => LmlLiteral::null(),
        Value::Localized(map) => LmlLiteral::object(
            map.iter()
                .map(|(locale, text)| (locale.clone(), LmlLiteral::string(text.clone())))
                .collect(),
        ),
        Value::List(items) => LmlLiteral::array(items.iter().map(value_to_literal).collect()),
        Value::Map(map) => LmlLiteral::object(
            map.iter()
                .map(|(key, value)| (key.clone(), value_to_literal(value)))
                .collect(),
        ),
        Value::Reference(id) => LmlLiteral::string(format!("#{id}")),
        Value::Expression(text) => LmlLiteral::string(format!("= {text}")),
        Value::Temporal(temporal) => LmlLiteral::string(temporal.render()),
        Value::Interval(interval) => LmlLiteral::string(interval.render()),
        Value::Version(version) => LmlLiteral::string(version.render()),
        Value::Formula(formula) => LmlLiteral::string(formula.render()),
        Value::Node(node) => {
            LmlLiteral::string(serde_json::to_string(&node_json(node)).unwrap_or_default())
        }
    }
}

fn node_json(node: &Node) -> Json {
    let mut object = JsonMap::new();
    object.insert("type".to_string(), json!(node.type_value));
    if let Some(id) = &node.id {
        object.insert("id".to_string(), json!(id));
    }
    if let Some(locale) = &node.locale {
        object.insert("locale".to_string(), json!(locale));
    }
    let slots: JsonMap<String, Json> = node
        .slots
        .iter()
        .map(|(key, value)| (key.clone(), crate::change::value_json(value)))
        .collect();
    object.insert("slots".to_string(), Json::Object(slots));
    object.insert(
        "content".to_string(),
        Json::Array(node.content.iter().map(crate::change::value_json).collect()),
    );
    Json::Object(object)
}

fn lml_slot_order(node: &Node, vocabulary: &crate::lml::Vocabulary) -> Vec<String> {
    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    if let Some(class) = vocabulary.class(&node.type_value) {
        for slot in &class.slot_order {
            if node.slots.contains_key(slot) && seen.insert(slot.clone()) {
                order.push(slot.clone());
            }
        }
    }
    for slot in node.slots.keys() {
        if seen.insert(slot.clone()) {
            order.push(slot.clone());
        }
    }
    order
}

/// Whether a name can be written as a bare LML instance type word: non-empty
/// and made of the characters the LML word rule accepts (a dot is allowed in a
/// dotted name, a hyphen is not).
pub fn is_lml_word(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '.'))
}

/// A convenience map of a canonical LML document to its JSON graph (used by
/// the interchange API and tests).
pub fn document_graph_json(document: &LmlDocument) -> Json {
    serde_json::to_value(document).unwrap_or(Json::Null)
}

/// Count the instances of a document (root instance plus instances in the
/// `instances` collection).
pub fn instance_count(document: &LmlDocument) -> usize {
    let mut count = usize::from(document.instance.is_some());
    if let Some(collection) = &document.instances {
        count += collection.instances.len();
    }
    count
}

/// The classes of a canonical LML document by name (package members included).
pub fn class_names(document: &LmlDocument) -> Vec<String> {
    let mut names = document.all_class_names();
    names.sort();
    names.dedup();
    names
}

/// A BTreeMap view of coverage counters, useful to assertions and reports.
pub fn coverage_counts(document: &LmlDocument) -> BTreeMap<String, u64> {
    coverage(document)
        .as_object()
        .map(|object| {
            object
                .iter()
                .filter_map(|(key, value)| value.as_u64().map(|count| (key.clone(), count)))
                .collect()
        })
        .unwrap_or_default()
}
