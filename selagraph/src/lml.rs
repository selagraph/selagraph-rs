//! LML model schemas imported through lutaml-rs.
//!
//! A document imports a model schema with `use <module> from "<path>.lml"`
//! (Core I, *Type values*; Extension 1, *The model file*). The schema is
//! written in the LutaML Model Language: this module loads it with
//! [`lutaml_rs::lml::LmlRuntime`] and builds the vocabulary of the document
//! from the runtime's compiled model — no LML syntax is re-read here.
//!
//! A class of an imported module becomes the type value
//! `<module>.<kebab-case-class-name>` (`IsoIdentifier` →
//! `rice.iso-identifier`), and its attributes become the slots of that type
//! value. The vocabulary is attached to the parsed [`Document`], so the
//! evaluator answers `types.available` and `model.describe(<type>)` from the
//! same table and the parser validates the typed nodes of the document
//! against it (R3: `SG-Unresolved-001`, `SG-Type-002`, `SG-Type-004`).
//!
//! Only paths with the `.lml` suffix are LML schema imports; a `use` with no
//! `from` is resolved by the model registry, and a Selagraph model file
//! (`.selm`) is imported by the model layer — both are outside this slice.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lutaml_rs::lml::{CompiledModel, CompiledTypeRef, LmlCardinality, LmlRuntime};

use crate::core::{Diagnostic, Document, Node, Value};

/// A vocabulary: the model schemas loaded for a document, by module name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Vocabulary {
    /// The loaded modules, by the name the document imports them under.
    pub modules: BTreeMap<String, ModuleSchema>,
}

/// The classes an imported module declares.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModuleSchema {
    /// The module name: the first segment of its type values.
    pub name: String,
    /// The namespaces the model declares, by namespace name (Extension 1,
    /// *Namespaces*): each carries the prefix and base IRI a JSON-LD
    /// projection generates its `@context` from.
    pub namespaces: BTreeMap<String, NamespaceSchema>,
    /// The classes by class path (kebab-case, dotted for a nested path).
    pub classes: BTreeMap<String, ClassSchema>,
}

/// A namespace a model declares: its name, its prefix and its base IRI
/// (`namespace rice prefix rice iri "https://example.org/ns/rice#"`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamespaceSchema {
    /// The name of the namespace as the model declares it.
    pub name: String,
    /// The prefix the namespace is written with, where declared.
    pub prefix: Option<String>,
    /// The base IRI of the namespace, where declared.
    pub uri: Option<String>,
}

/// A class of an imported model: a type value and its slots.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassSchema {
    /// The class name as the model declares it (`IsoIdentifier`).
    pub name: String,
    /// The type value of the class (`rice.iso-identifier`).
    pub type_value: String,
    /// The superclass, where the class declares one.
    pub parent: Option<String>,
    /// Whether the class is abstract and is not instantiated.
    pub is_abstract: bool,
    /// The slots of the class, including inherited slots, by slot name.
    pub slots: BTreeMap<String, SlotSchema>,
    /// The slots in the order the model declares them (the attribute
    /// declaration order); a flattening uses it for its column order.
    pub slot_order: Vec<String>,
    /// The key-value field mappings the model declares for the class, in
    /// declaration order: the slot and the name it takes on the wire.
    pub field_mappings: Vec<FieldMapping>,
}

/// A declared key-value field mapping: the slot and the wire name it takes
/// in a wire format (Core II, *Mappings and transforms*).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldMapping {
    /// The wire format the mapping declares (`json`, `key_value`, …), where
    /// the mapping names one.
    pub format: Option<String>,
    /// The slot the mapping names.
    pub slot: String,
    /// The name the slot takes on the wire (the column name).
    pub wire_name: String,
}

/// A slot of a class: what the model declares of one attribute.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotSchema {
    /// The slot name as the model declares it.
    pub name: String,
    /// The type of the slot as the model declares it.
    pub type_name: Option<String>,
    /// Whether the class requires a value for the slot (cardinality `1`,
    /// `1..n`, …).
    pub required: bool,
    /// Whether the slot holds a collection.
    pub collection: bool,
    /// The declared cardinality, where the model declares one.
    pub cardinality: Option<Cardinality>,
    /// The default value, where the model declares one.
    pub default: Option<Value>,
    /// The closed set of permitted values: an enum's values or the values
    /// declared by `values { … }`.
    pub values: Vec<String>,
    /// The pattern a text value must match, where the model declares one.
    pub pattern: Option<String>,
}

/// A declared cardinality: the minimum and the maximum tokens as the model
/// writes them (`0`, `1`, `n`). A `max` of `None` with a `min` means the
/// cardinality is exactly `min`.
#[derive(Debug, Clone, PartialEq)]
pub struct Cardinality {
    /// The lower bound, as written.
    pub min: Option<String>,
    /// The upper bound, as written.
    pub max: Option<String>,
}

impl Vocabulary {
    /// Whether the vocabulary holds no module.
    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }

    /// The module loaded under `name`.
    pub fn module(&self, name: &str) -> Option<&ModuleSchema> {
        self.modules.get(name)
    }

    /// The class a type value resolves to: the first segment names a loaded
    /// module and the remaining segments are the class path in it (Core I,
    /// *Type values*).
    pub fn class(&self, type_value: &str) -> Option<&ClassSchema> {
        let (module, class_path) = type_value.split_once('.')?;
        self.modules.get(module)?.classes.get(class_path)
    }

    /// Whether a module is loaded under `name`.
    pub fn has_module(&self, name: &str) -> bool {
        self.modules.contains_key(name)
    }

    /// Every type value the vocabulary declares, in module and class order.
    pub fn type_values(&self) -> Vec<String> {
        let mut out = Vec::new();
        for module in self.modules.values() {
            for class in module.classes.values() {
                out.push(class.type_value.clone());
            }
        }
        out
    }
}

impl ModuleSchema {
    /// The class at `class_path` (kebab-case, dotted for a nested path).
    pub fn class(&self, class_path: &str) -> Option<&ClassSchema> {
        self.classes.get(class_path)
    }
}

/// Build the vocabulary of one imported module from a loaded LML runtime.
pub fn module_from_runtime(module: &str, runtime: &LmlRuntime) -> ModuleSchema {
    let model = runtime.model();
    let mut classes = BTreeMap::new();
    for (name, class) in &model.classes {
        let class_path = kebab_case(name);
        let type_value = format!("{module}.{class_path}");
        let mut slots = BTreeMap::new();
        for attribute in &class.attributes {
            let values = if attribute.values.is_empty() {
                enum_values(model, &attribute.resolved_type)
            } else {
                attribute.values.clone()
            };
            let type_name = attribute.type_name.clone().or_else(|| {
                let resolved = attribute.resolved_type.type_name();
                (!resolved.is_empty()).then_some(resolved)
            });
            slots.insert(
                attribute.name.clone(),
                SlotSchema {
                    name: attribute.name.clone(),
                    type_name,
                    required: attribute.required,
                    collection: attribute.collection,
                    cardinality: attribute.cardinality.as_ref().map(Cardinality::from_lml),
                    default: attribute
                        .default
                        .as_ref()
                        .map(|literal| value_from_json(&literal.0)),
                    values,
                    pattern: attribute.pattern.clone(),
                },
            );
        }
        let slot_order: Vec<String> = class
            .attributes
            .iter()
            .map(|attribute| attribute.name.clone())
            .collect();
        let field_mappings: Vec<FieldMapping> = class
            .key_value_mappings
            .iter()
            .filter_map(|mapping| {
                let slot = mapping.to.clone()?;
                let wire_name = mapping
                    .wire
                    .clone()
                    .filter(|wire| !wire.is_empty())
                    .unwrap_or_else(|| slot.clone());
                Some(FieldMapping {
                    format: mapping.format.clone(),
                    slot,
                    wire_name,
                })
            })
            .collect();
        classes.insert(
            class_path,
            ClassSchema {
                name: name.clone(),
                type_value,
                parent: class.parent.clone(),
                is_abstract: class.is_abstract,
                slots,
                slot_order,
                field_mappings,
            },
        );
    }
    let namespaces = model
        .namespaces
        .iter()
        .map(|(name, namespace)| {
            (
                name.clone(),
                NamespaceSchema {
                    name: name.clone(),
                    prefix: namespace.prefix.clone(),
                    uri: namespace.uri.clone(),
                },
            )
        })
        .collect();
    ModuleSchema {
        name: module.to_string(),
        namespaces,
        classes,
    }
}

impl Cardinality {
    fn from_lml(cardinality: &LmlCardinality) -> Self {
        Cardinality {
            min: cardinality.min.clone(),
            max: cardinality.max.clone(),
        }
    }
}

fn enum_values(model: &CompiledModel, resolved: &CompiledTypeRef) -> Vec<String> {
    match resolved {
        CompiledTypeRef::Model(name) => model
            .enums
            .get(name)
            .map(|enumeration| enumeration.values.clone())
            .unwrap_or_default(),
        CompiledTypeRef::Collection(inner) => enum_values(model, inner),
        CompiledTypeRef::Builtin(_) | CompiledTypeRef::Unknown(_) => Vec::new(),
    }
}

fn value_from_json(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Nil,
        serde_json::Value::Bool(flag) => Value::Boolean(*flag),
        serde_json::Value::Number(number) => Value::Number(number.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(text) => Value::Text(text.clone()),
        serde_json::Value::Array(items) => Value::List(items.iter().map(value_from_json).collect()),
        serde_json::Value::Object(map) => Value::Map(
            map.iter()
                .map(|(key, value)| (key.clone(), value_from_json(value)))
                .collect(),
        ),
    }
}

/// The type-value spelling of a class name (Core I, *Type values*): case
/// boundaries become hyphens and the name is lowercase — `IsoIdentifier` →
/// `iso-identifier`, `XMLParser` → `xml-parser`.
pub fn kebab_case(name: &str) -> String {
    let characters: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (index, character) in characters.iter().enumerate() {
        if matches!(character, '_' | '-' | ' ' | '.') {
            if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
            continue;
        }
        if character.is_uppercase() {
            let previous = index.checked_sub(1).map(|position| characters[position]);
            let next = characters.get(index + 1).copied();
            let boundary = match previous {
                None => false,
                Some(previous) if previous.is_lowercase() || previous.is_ascii_digit() => true,
                Some(previous) if previous.is_uppercase() => {
                    next.is_some_and(|next| next.is_lowercase())
                }
                _ => false,
            };
            if boundary && !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
            out.extend(character.to_lowercase());
        } else {
            out.extend(character.to_lowercase());
        }
    }
    out.trim_matches('-').to_string()
}

/// One `use` line: the module name, the path given with `from`, where one is
/// given, and the version constraint given with `version:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseStatement {
    /// The module name: the first token of the line.
    pub module: String,
    /// The path after `from "…"`, where the import names one.
    pub from: Option<String>,
    /// The version constraint after `version: "…"`, where one is stated.
    pub version: Option<String>,
}

/// Parse the rest-of-line text of a `use` statement: `rice from
/// "models/rice.lml"`, `rice from "models/rice.lml" version: "1.0"`, or
/// `iso-standard`.
pub fn parse_use_statement(text: &str) -> Option<UseStatement> {
    let trimmed = text.trim();
    let (module, mut rest) = match trimmed.split_once(char::is_whitespace) {
        Some((module, rest)) => (module, rest.trim()),
        None => (trimmed, ""),
    };
    if module.is_empty() {
        return None;
    }
    let mut from = None;
    let mut version = None;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("from") {
            if after.starts_with(char::is_whitespace) {
                if let Some((path, remaining)) = take_quoted(after.trim_start()) {
                    from = Some(path);
                    rest = remaining.trim();
                    continue;
                }
            }
        }
        if let Some(after) = rest.strip_prefix("version:") {
            if let Some((value, remaining)) = take_quoted(after.trim_start()) {
                version = Some(value);
                rest = remaining.trim();
                continue;
            }
        }
        break;
    }
    Some(UseStatement {
        module: module.to_string(),
        from,
        version,
    })
}

/// A double-quoted string at the start of `text`: its value and the text
/// after the closing quote.
fn take_quoted(text: &str) -> Option<(String, &str)> {
    let mut characters = text.char_indices();
    let (_, quote) = characters.next()?;
    if quote != '"' {
        return None;
    }
    let mut out = String::new();
    let mut escaped = false;
    for (index, character) in characters {
        if escaped {
            out.push(character);
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => return Some((out, &text[index + 1..])),
            other => out.push(other),
        }
    }
    None
}

/// Load the LML model schemas the document imports (`use <module> from
/// "<path>.lml"`), resolving paths relative to `base` — the directory of the
/// document.
///
/// Every path that cannot be resolved or loaded is a diagnostic: a relative
/// path with no base is `SG-Unresolved-003`, a path that does not exist is
/// `SG-IO-001`, a file that cannot be read is `SG-IO-002`, and a file that
/// does not load as LML is `SG-Lex-001`. The path of a `use` without `from`,
/// or with a suffix other than `.lml`, is left to the model layer.
pub fn load_imports(
    root: &Node,
    base: Option<&Path>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vocabulary {
    let mut vocabulary = Vocabulary::default();
    let mut uses = Vec::new();
    collect_uses(root, &mut uses);
    for node in uses {
        let Some(Value::Text(text)) = node.content.first() else {
            continue;
        };
        let Some(statement) = parse_use_statement(text) else {
            continue;
        };
        let Some(from) = statement.from.as_deref() else {
            continue;
        };
        if !is_lml_schema_path(from) {
            continue;
        }
        let path = match resolve_import_path(&statement.module, from, base) {
            Ok(path) => path,
            Err(diagnostic) => {
                diagnostics.push(diagnostic);
                continue;
            }
        };
        match load_module(&statement.module, from, &path) {
            Ok(module) => {
                vocabulary.modules.insert(statement.module.clone(), module);
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    vocabulary
}

fn collect_uses<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    for value in &node.content {
        if let Value::Node(child) = value {
            if child.type_value == "use" {
                out.push(child);
            }
            collect_uses(child, out);
        }
    }
}

fn is_lml_schema_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lml"))
}

fn resolve_import_path(
    module: &str,
    from: &str,
    base: Option<&Path>,
) -> Result<PathBuf, Diagnostic> {
    let path = Path::new(from);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match base {
            Some(base) => base.join(path),
            None => {
                return Err(import_diagnostic(
                    "SG-Unresolved-003",
                    from,
                    format!(
                        "`use {module} from \"{from}\"` cannot be resolved: \
                         the path is relative and no base directory is given"
                    ),
                ))
            }
        }
    };
    match std::fs::metadata(&resolved) {
        Ok(metadata) if metadata.is_file() => Ok(resolved),
        Ok(_) => Err(import_diagnostic(
            "SG-IO-001",
            from,
            format!(
                "`use {module} from \"{from}\"`: {} is not a file",
                resolved.display()
            ),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(import_diagnostic(
            "SG-IO-001",
            from,
            format!(
                "`use {module} from \"{from}\"`: the file {} does not exist",
                resolved.display()
            ),
        )),
        Err(error) => Err(import_diagnostic(
            "SG-IO-002",
            from,
            format!(
                "`use {module} from \"{from}\"`: {} cannot be read: {error}",
                resolved.display()
            ),
        )),
    }
}

fn load_module(module: &str, from: &str, path: &Path) -> Result<ModuleSchema, Diagnostic> {
    let runtime = LmlRuntime::from_file(path).map_err(|error| {
        let code = if error.kind == lutaml_rs::lml::LmlErrorKind::Io {
            "SG-IO-002"
        } else {
            "SG-Lex-001"
        };
        import_diagnostic(
            code,
            from,
            format!("`use {module} from \"{from}\"`: the model file does not load: {error}"),
        )
    })?;
    Ok(module_from_runtime(module, &runtime))
}

fn import_diagnostic(code: &str, from: &str, message: String) -> Diagnostic {
    Diagnostic {
        code: code.to_string(),
        path: String::new(),
        slot: None,
        value: Some(from.to_string()),
        message,
    }
}

/// Validate the document's typed nodes against the loaded vocabulary
/// (Extension 5; R3): `SG-Unresolved-001` for a type value whose first
/// segment names a loaded model but whose class resolves to no class of that
/// model, `SG-Type-002` for a required slot that is not filled, and
/// `SG-Type-004` for a value outside the permitted values of its slot.
///
/// Only what the loaded LML declares is checked: a type value naming no
/// loaded model, an unknown slot name, cardinality and patterns are left to
/// the full validator.
pub fn validate(document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    validate_node(
        &document.root,
        "document",
        &document.vocabulary,
        diagnostics,
    );
}

fn validate_node(
    node: &Node,
    path: &str,
    vocabulary: &Vocabulary,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let Some((module_name, class_path)) = node.type_value.split_once('.') {
        if let Some(module) = vocabulary.module(module_name) {
            match module.class(class_path) {
                None => diagnostics.push(Diagnostic {
                    code: "SG-Unresolved-001".to_string(),
                    path: path.to_string(),
                    slot: None,
                    value: Some(node.type_value.clone()),
                    message: format!(
                        "the type value `{}` resolves to no class of the model `{module_name}`",
                        node.type_value
                    ),
                }),
                Some(class) => validate_slots(node, path, class, diagnostics),
            }
        }
    }
    for (slot, value) in &node.slots {
        validate_value(value, &format!("{path}.{slot}"), vocabulary, diagnostics);
    }
    for value in &node.content {
        match value {
            Value::Node(child) => {
                let child_path = child_path(path, child);
                validate_node(child, &child_path, vocabulary, diagnostics);
            }
            other => validate_value(other, path, vocabulary, diagnostics),
        }
    }
}

fn validate_value(
    value: &Value,
    path: &str,
    vocabulary: &Vocabulary,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match value {
        Value::Node(child) => {
            let child_path = child_path(path, child);
            validate_node(child, &child_path, vocabulary, diagnostics);
        }
        Value::List(items) => {
            for item in items {
                validate_value(item, path, vocabulary, diagnostics);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                validate_value(item, path, vocabulary, diagnostics);
            }
        }
        Value::Text(_)
        | Value::Number(_)
        | Value::Quantity(_)
        | Value::Boolean(_)
        | Value::Nil
        | Value::Localized(_)
        | Value::Reference(_)
        | Value::Expression(_) => {}
    }
}

fn child_path(path: &str, child: &Node) -> String {
    match &child.id {
        Some(id) => format!("{path}.#{id}"),
        None => format!("{path}.{}", child.type_value),
    }
}

fn validate_slots(node: &Node, path: &str, class: &ClassSchema, diagnostics: &mut Vec<Diagnostic>) {
    for slot in class.slots.values() {
        let filled = node
            .slots
            .get(&slot.name)
            .is_some_and(|value| !matches!(value, Value::Nil));
        if slot.required && !filled {
            diagnostics.push(Diagnostic {
                code: "SG-Type-002".to_string(),
                path: path.to_string(),
                slot: Some(slot.name.clone()),
                value: None,
                message: format!(
                    "`{}` is a required slot of `{}` and is not filled",
                    slot.name, class.type_value
                ),
            });
            continue;
        }
        if slot.values.is_empty() {
            continue;
        }
        let Some(value) = node.slots.get(&slot.name) else {
            continue;
        };
        for candidate in value_texts(value) {
            if !slot.values.iter().any(|allowed| allowed == &candidate) {
                diagnostics.push(Diagnostic {
                    code: "SG-Type-004".to_string(),
                    path: format!("{path}.{}", slot.name),
                    slot: Some(slot.name.clone()),
                    value: Some(candidate.clone()),
                    message: format!(
                        "`{candidate}` is not a permitted value of `{}` of `{}`: {}",
                        slot.name,
                        class.type_value,
                        slot.values.join(", ")
                    ),
                });
            }
        }
    }
}

fn value_texts(value: &Value) -> Vec<String> {
    match value {
        Value::Text(text) => vec![text.clone()],
        Value::Number(number) => vec![number.to_string()],
        Value::Quantity(quantity) => vec![quantity.render()],
        Value::Boolean(flag) => vec![flag.to_string()],
        Value::List(items) => items.iter().flat_map(value_texts).collect(),
        Value::Node(_)
        | Value::Nil
        | Value::Localized(_)
        | Value::Map(_)
        | Value::Reference(_)
        | Value::Expression(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    /// A fresh temporary directory with `models/m.lml` written under it.
    fn temp_model(lml: &str) -> (PathBuf, PathBuf) {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("selagraph-lml-{}-{unique}", std::process::id()));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(models.join("m.lml"), lml).expect("the model file is written");
        (dir, models.join("m.lml"))
    }

    const MODEL: &str = r#"lml "1.0"

models M {
  class IsoIdentifier {
    attribute docnumber, String { cardinality 1 }
    attribute edition, Integer
  }

  class Requirement {
    attribute obligation, Obligation { cardinality 1 }
    attribute statement, String { cardinality 1 }
    attribute kind, String { values { general, special } }

    attribute note {
      type String
      default = "none"
    }
  }

  enum Obligation {
    value normative
    value informative
  }
}
"#;

    #[test]
    fn class_names_become_kebab_case_type_values() {
        assert_eq!(kebab_case("IsoIdentifier"), "iso-identifier");
        assert_eq!(kebab_case("Sample"), "sample");
        assert_eq!(kebab_case("XMLParser"), "xml-parser");
        assert_eq!(kebab_case("GlazeTechnique"), "glaze-technique");
        assert_eq!(kebab_case("ISOStandardDocument"), "iso-standard-document");
    }

    #[test]
    fn a_use_statement_parses_its_module_path_and_version() {
        let statement = parse_use_statement("rice from \"models/rice.lml\"").unwrap();
        assert_eq!(statement.module, "rice");
        assert_eq!(statement.from.as_deref(), Some("models/rice.lml"));
        assert_eq!(statement.version, None);

        let statement =
            parse_use_statement("rice from \"models/rice.lml\" version: \"1.0\"").unwrap();
        assert_eq!(statement.module, "rice");
        assert_eq!(statement.from.as_deref(), Some("models/rice.lml"));
        assert_eq!(statement.version.as_deref(), Some("1.0"));

        let statement = parse_use_statement("iso-standard").unwrap();
        assert_eq!(statement.module, "iso-standard");
        assert_eq!(statement.from, None);
    }

    #[test]
    fn an_lml_schema_import_builds_the_vocabulary() {
        let (dir, _) = temp_model(MODEL);
        let source =
            "use m from \"models/m.lml\"\n\n{\ntype: m.iso-identifier\ndocnumber: 712\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let class = document
            .vocabulary
            .class("m.iso-identifier")
            .expect("the class is in the vocabulary");
        assert_eq!(class.name, "IsoIdentifier");
        assert!(class.slots["docnumber"].required);
        assert!(!class.slots["edition"].required);
        assert_eq!(
            class.slots["docnumber"].type_name.as_deref(),
            Some("String")
        );
        assert_eq!(
            document.vocabulary.class("m.requirement").unwrap().slots["obligation"].values,
            vec!["normative".to_string(), "informative".to_string()]
        );
        assert_eq!(
            document.vocabulary.class("m.requirement").unwrap().slots["kind"].values,
            vec!["general".to_string(), "special".to_string()]
        );
        assert_eq!(
            document.vocabulary.class("m.requirement").unwrap().slots["note"].default,
            Some(Value::Text("none".to_string()))
        );
        // The evaluator reads the same vocabulary: the document's node types
        // (`use`, `m.iso-identifier`) and the vocabulary's classes.
        let value = crate::eval::evaluate_expression(&document, "types.available |> count")
            .expect("types.available evaluates");
        assert_eq!(value, Value::Number(3.0));
        let value = crate::eval::evaluate_expression(
            &document,
            "model.describe(\"m.iso-identifier\").slots |> count",
        )
        .expect("model.describe evaluates");
        assert_eq!(value, Value::Number(2.0));
        let value = crate::eval::evaluate_expression(
            &document,
            "model.describe(\"m.requirement\").slots |> count",
        )
        .expect("model.describe evaluates");
        assert_eq!(value, Value::Number(4.0));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_type_value_that_resolves_to_no_class_is_sg_unresolved_001() {
        let (dir, _) = temp_model(MODEL);
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.nope\n}\n";
        let error = crate::parser::parse_with_base(source, Some(&dir)).unwrap_err();
        let diagnostic = error
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Unresolved-001")
            .unwrap_or_else(|| panic!("expected SG-Unresolved-001, got {error:?}"));
        assert_eq!(diagnostic.value.as_deref(), Some("m.nope"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_missing_required_slot_is_sg_type_002() {
        let (dir, _) = temp_model(MODEL);
        let source =
            "use m from \"models/m.lml\"\n\n{\ntype: m.requirement\nobligation: normative\n}\n";
        let error = crate::parser::parse_with_base(source, Some(&dir)).unwrap_err();
        let diagnostic = error
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Type-002")
            .unwrap_or_else(|| panic!("expected SG-Type-002, got {error:?}"));
        assert_eq!(diagnostic.slot.as_deref(), Some("statement"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_value_outside_a_permitted_set_is_sg_type_004() {
        let (dir, _) = temp_model(MODEL);
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.requirement\nobligation: shall\nstatement: Rice.\n}\n";
        let error = crate::parser::parse_with_base(source, Some(&dir)).unwrap_err();
        let diagnostic = error
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Type-004")
            .unwrap_or_else(|| panic!("expected SG-Type-004, got {error:?}"));
        assert_eq!(diagnostic.slot.as_deref(), Some("obligation"));
        assert_eq!(diagnostic.value.as_deref(), Some("shall"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_relative_import_with_no_base_is_reported() {
        let error = crate::parser::parse("use m from \"models/m.lml\"\n").unwrap_err();
        assert!(
            error
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Unresolved-003"),
            "got {error:?}"
        );
    }

    #[test]
    fn a_missing_model_file_is_sg_io_001() {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-lml-missing-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("the temp directory is created");
        let source = "use m from \"models/m.lml\"\n";
        let error = crate::parser::parse_with_base(source, Some(&dir)).unwrap_err();
        assert!(
            error
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-IO-001"),
            "got {error:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
