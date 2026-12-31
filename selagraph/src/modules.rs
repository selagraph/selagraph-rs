//! Built-in model modules.
//!
//! The engine ships with the modules the standard library defines without a
//! model file: `iso-standard` (the localized titles of its regions, resolved
//! by `title-from`; Core I, *Title delegation to a region*) and `rice` (the
//! rice sample model of the conformance suite). A document selects a built-in
//! module either with a `module` option of the parse entry point or with a
//! `use <module>` declaration; a module that declares a model contributes its
//! classes to the document's vocabulary and is validated against.

use std::collections::BTreeMap;

use crate::lml::{ClassSchema, ModuleSchema, SlotSchema, Vocabulary};

/// A region of a module: a localized title a class or heading delegates to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Region {
    /// The titles, by locale tag.
    pub titles: BTreeMap<String, String>,
}

impl Region {
    /// A region with the given `(locale tag, title)` entries.
    pub fn new(entries: &[(&str, &str)]) -> Self {
        Region {
            titles: entries
                .iter()
                .map(|(locale, title)| (locale.to_string(), title.to_string()))
                .collect(),
        }
    }

    /// The title in `locale`: the exact tag, its primary language, `en`, and
    /// then any declared title — the fallback chain of Extension 6.
    pub fn title(&self, locale: &str) -> Option<&str> {
        if let Some(title) = self.titles.get(locale) {
            return Some(title);
        }
        let language = locale.split('-').next().unwrap_or(locale);
        if let Some(title) = self.titles.get(language) {
            return Some(title);
        }
        if let Some(title) = self.titles.get("en") {
            return Some(title);
        }
        self.titles.values().next().map(String::as_str)
    }
}

/// A built-in module: its model schema, where it declares classes, and its
/// regions, where it delegates titles.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltinModule {
    /// The module name: the first segment of its type values.
    pub name: String,
    /// The classes of the module, where the module declares a model.
    pub schema: Option<ModuleSchema>,
    /// The regions by path within the module (`foreword`, `normref.title`).
    pub regions: BTreeMap<String, Region>,
}

/// The registry of the built-in modules, by module name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModuleLibrary {
    modules: BTreeMap<String, BuiltinModule>,
}

impl ModuleLibrary {
    /// The modules the engine ships with: `iso-standard` and `rice`.
    pub fn builtin() -> Self {
        let mut library = ModuleLibrary::default();
        library.insert(iso_standard_module());
        library.insert(rice_module());
        library
    }

    fn insert(&mut self, module: BuiltinModule) {
        self.modules.insert(module.name.clone(), module);
    }

    /// The module registered under `name`.
    pub fn module(&self, name: &str) -> Option<&BuiltinModule> {
        self.modules.get(name)
    }

    /// Whether a module is registered under `name`.
    pub fn has_module(&self, name: &str) -> bool {
        self.modules.contains_key(name)
    }

    /// Every registered module, in name order.
    pub fn modules(&self) -> impl Iterator<Item = &BuiltinModule> {
        self.modules.values()
    }

    /// The vocabulary the built-in modules declare: one module schema per
    /// module that declares classes (a module that only declares title
    /// regions contributes none), with its inheritance resolved.
    pub fn vocabulary(&self) -> Vocabulary {
        let mut vocabulary = Vocabulary::default();
        for (name, module) in &self.modules {
            if let Some(schema) = &module.schema {
                vocabulary.modules.insert(name.clone(), schema.clone());
            }
        }
        vocabulary.resolve_inheritance();
        vocabulary
    }

    /// The title of the region `name` (`iso-standard.foreword`,
    /// `iso-standard.normref.title`) in `locale`.
    pub fn region_title(&self, name: &str, locale: &str) -> Option<String> {
        let (module_name, path) = name.split_once('.')?;
        let region = self.module(module_name)?.regions.get(path)?;
        region.title(locale).map(str::to_string)
    }

    /// The sub-library holding the modules named in `names`.
    pub fn select(&self, names: &[String]) -> Self {
        let mut selected = ModuleLibrary::default();
        for name in names {
            if let Some(module) = self.modules.get(name) {
                selected.insert(module.clone());
            }
        }
        selected
    }

    /// Add every module of `other`, replacing a module of the same name.
    pub fn extend(&mut self, other: &ModuleLibrary) {
        for module in other.modules.values() {
            self.insert(module.clone());
        }
    }
}

fn slot(name: &str, type_name: &str, required: bool) -> SlotSchema {
    SlotSchema {
        name: name.to_string(),
        type_name: Some(type_name.to_string()),
        required,
        collection: false,
        cardinality: None,
        default: None,
        values: Vec::new(),
        pattern: None,
        description: None,
        deprecation: None,
        derive: None,
    }
}

fn class(name: &str, type_value: &str, slots: &[SlotSchema]) -> ClassSchema {
    ClassSchema {
        name: name.to_string(),
        type_value: type_value.to_string(),
        parent: None,
        is_abstract: false,
        slots: slots
            .iter()
            .map(|slot| (slot.name.clone(), slot.clone()))
            .collect(),
        slot_order: slots.iter().map(|slot| slot.name.clone()).collect(),
        field_mappings: Vec::new(),
        description: None,
        deprecation: None,
        instances: BTreeMap::new(),
        annotations: Vec::new(),
    }
}

fn class_map(classes: &[ClassSchema]) -> BTreeMap<String, ClassSchema> {
    classes
        .iter()
        .map(|class| {
            let path = class
                .type_value
                .split_once('.')
                .map(|(_, path)| path)
                .unwrap_or(&class.type_value);
            (path.to_string(), class.clone())
        })
        .collect()
}

/// The `iso-standard` module: the localized titles of the standard regions.
fn iso_standard_module() -> BuiltinModule {
    let regions = [
        (
            "foreword",
            &[("en", "Foreword"), ("fr", "Avant-propos")] as &[(&str, &str)],
        ),
        (
            "introduction",
            &[("en", "Introduction"), ("fr", "Introduction")],
        ),
        ("scope", &[("en", "Scope"), ("fr", "Domaine d'application")]),
        (
            "normref",
            &[
                ("en", "Normative references"),
                ("fr", "Références normatives"),
            ],
        ),
        (
            "normref.title",
            &[
                ("en", "Normative references"),
                ("fr", "Références normatives"),
            ],
        ),
        (
            "terms",
            &[
                ("en", "Terms and definitions"),
                ("fr", "Termes et définitions"),
            ],
        ),
        (
            "terms.title",
            &[
                ("en", "Terms and definitions"),
                ("fr", "Termes et définitions"),
            ],
        ),
        (
            "definitions",
            &[
                ("en", "Terms and definitions"),
                ("fr", "Termes et définitions"),
            ],
        ),
        (
            "bibliography",
            &[("en", "Bibliography"), ("fr", "Bibliographie")],
        ),
        (
            "bibliography.title",
            &[("en", "Bibliography"), ("fr", "Bibliographie")],
        ),
        ("annex", &[("en", "Annex"), ("fr", "Annexe")]),
    ]
    .into_iter()
    .map(|(path, entries)| (path.to_string(), Region::new(entries)))
    .collect();
    BuiltinModule {
        name: "iso-standard".to_string(),
        schema: None,
        regions,
    }
}

/// The `rice` module: the classes of the rice sample model.
fn rice_module() -> BuiltinModule {
    let sample = class(
        "Sample",
        "rice.sample",
        &[
            slot("mass", "Quantity", true),
            slot("moisture", "Quantity", false),
            slot("tags", "String", false),
            slot("origin", "Map", false),
        ],
    );
    let definition = class(
        "Definition",
        "rice.definition",
        &[
            slot("term", "String", false),
            slot("definition", "String", false),
            slot("source", "String", false),
        ],
    );
    let note = class("Note", "rice.note", &[slot("abstract", "String", false)]);
    let classes = class_map(&[sample, definition, note]);
    BuiltinModule {
        name: "rice".to_string(),
        schema: Some(ModuleSchema {
            name: "rice".to_string(),
            namespaces: BTreeMap::new(),
            classes,
            enums: BTreeMap::new(),
            source: None,
            original_source: None,
            profiles: Vec::new(),
            regions: BTreeMap::new(),
            class_title_regions: BTreeMap::new(),
            transforms: BTreeMap::new(),
        }),
        regions: BTreeMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_iso_standard_region_resolves_in_the_locale() {
        let library = ModuleLibrary::builtin();
        assert_eq!(
            library.region_title("iso-standard.foreword", "en"),
            Some("Foreword".to_string())
        );
        assert_eq!(
            library.region_title("iso-standard.foreword", "fr"),
            Some("Avant-propos".to_string())
        );
        assert_eq!(
            library.region_title("iso-standard.foreword", "ja-Hira"),
            Some("Foreword".to_string()),
            "an untranslated locale falls back to en"
        );
        assert_eq!(library.region_title("iso-standard.nosuch", "en"), None);
    }

    #[test]
    fn the_rice_module_requires_the_mass_slot() {
        let library = ModuleLibrary::builtin();
        let rice = library.module("rice").expect("rice is a built-in module");
        let sample = rice
            .schema
            .as_ref()
            .and_then(|schema| schema.class("sample"))
            .expect("rice.sample is a class of the rice model");
        assert!(sample.slots["mass"].required);
        assert!(!sample.slots["moisture"].required);
        let required: Vec<&str> = sample
            .slots
            .values()
            .filter(|slot| slot.required)
            .map(|slot| slot.name.as_str())
            .collect();
        assert_eq!(required, vec!["mass"]);
    }

    #[test]
    fn selecting_modules_keeps_only_the_named_ones() {
        let library = ModuleLibrary::builtin();
        let selected = library.select(&["ric".to_string(), "rice".to_string()]);
        assert!(selected.has_module("rice"));
        assert!(!selected.has_module("iso-standard"));
    }

    #[test]
    fn the_builtin_vocabulary_holds_the_modules_with_classes() {
        let vocabulary = ModuleLibrary::builtin().vocabulary();
        assert!(vocabulary.class("rice.sample").is_some());
        assert!(vocabulary.class("iso-standard.foreword").is_none());
        assert_eq!(
            vocabulary.type_values(),
            vec!["rice.definition", "rice.note", "rice.sample"]
        );
    }
}
