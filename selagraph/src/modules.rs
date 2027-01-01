//! Built-in model modules.
//!
//! The engine ships with the modules the standard library defines without a
//! model file: `iso-standard` (the localized titles of its regions, resolved
//! by `title-from`; Core I, *Title delegation to a region*), `rice` (the rice
//! sample model of the conformance suite), `annotation` (the base annotation
//! model; Extension 8) and `cham` (the CHAM profile of the annotation model;
//! Extension 8). A document selects a built-in module either with a `module`
//! option of the parse entry point or with a `use <module>` declaration; a
//! module that declares a model contributes its classes to the document's
//! vocabulary and is validated against.

use std::collections::{BTreeMap, BTreeSet};

use crate::core::Span;
use crate::lml::{
    ClassSchema, EnumSchema, EnumValueSchema, ModuleSchema, NamespaceSchema, SlotSchema, Vocabulary,
};
use crate::model::{Documentation, ProfileDecl, ProjectionDecl, SurfaceDecl, SurfaceMember};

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
    /// The modules the engine ships with: `iso-standard`, `rice`,
    /// `annotation`, `cham` and the embedded `primmel` and `selm` profile
    /// models.
    pub fn builtin() -> Self {
        let mut library = ModuleLibrary::default();
        library.insert(iso_standard_module());
        library.insert(rice_module());
        library.insert(annotation_module());
        library.insert(cham_module());
        library.insert(crate::primmel::builtin_module());
        library.insert(crate::selm_profile::builtin_module());
        library.insert(diagram_module());
        library.insert(vector_module());
        library.insert(raster_module());
        library.insert(matrix_module());
        library.insert(visual_entry_module());
        library.insert(gml_module());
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
        bounds: crate::lml::SlotBounds::default(),
        const_value: None,
    }
}

fn slot_with_values(name: &str, type_name: &str, required: bool, values: &[&str]) -> SlotSchema {
    let mut slot = slot(name, type_name, required);
    slot.values = values.iter().map(|value| value.to_string()).collect();
    slot
}

fn enum_schema(name: &str, type_value: &str, values: &[&str]) -> EnumSchema {
    EnumSchema {
        name: name.to_string(),
        type_value: type_value.to_string(),
        description: None,
        deprecation: None,
        values: values
            .iter()
            .map(|value| EnumValueSchema {
                name: value.to_string(),
                description: None,
                deprecation: None,
            })
            .collect(),
    }
}

fn namespace(name: &str, prefix: &str, uri: &str) -> NamespaceSchema {
    NamespaceSchema {
        name: name.to_string(),
        prefix: Some(prefix.to_string()),
        uri: Some(uri.to_string()),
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
        closed: false,
        acyclic: BTreeSet::new(),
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
            version: None,
        }),
        regions: BTreeMap::new(),
    }
}

/// The `annotation` module: the base annotation model (Extension 8).
fn annotation_module() -> BuiltinModule {
    let text = class("AnnotationText", "annotation.text", &[]);
    let text_block = class(
        "AnnotationTextBlock",
        "annotation.text-block",
        &[
            slot("text", "String", false),
            slot("markers", "String", false),
            slot("entries", "String", false),
        ],
    );
    let marker = class(
        "AnnotationMarker",
        "annotation.marker",
        &[
            slot("target", "String", false),
            slot("text", "String", false),
        ],
    );
    let entry = class(
        "AnnotationEntry",
        "annotation.entry",
        &[
            slot("target", "String", false),
            slot("kind", "String", false),
            slot("parameters", "String", false),
            slot("layer", "String", false),
            slot("overrides", "String", false),
            slot("witnesses", "String", false),
            slot("text", "String", false),
        ],
    );
    let section = class(
        "AnnotationSection",
        "annotation.annotation-section",
        &[
            slot("nature", "String", false),
            slot("title", "String", false),
        ],
    );
    let base_section = class(
        "Section",
        "annotation.section",
        &[
            slot("nature", "String", false),
            slot("title", "String", false),
        ],
    );
    let hierarchy = class(
        "Hierarchy",
        "annotation.hierarchy",
        &[slot("levels", "String", false)],
    );
    let registry = class(
        "Registry",
        "annotation.registry",
        &[
            slot("kinds", "String", false),
            slot("names", "String", false),
            slot("natures", "String", false),
        ],
    );
    let reference = class(
        "Reference",
        "annotation.reference",
        &[
            slot("target", "String", false),
            slot("kind", "String", false),
        ],
    );
    let classes = class_map(&[
        text,
        text_block,
        marker,
        entry,
        section,
        base_section,
        hierarchy,
        registry,
        reference,
    ]);
    let mut namespaces = BTreeMap::new();
    namespaces.insert(
        "annotation".to_string(),
        namespace(
            "annotation",
            "annotation",
            "https://www.selagraph.org/ns/annotation#",
        ),
    );
    BuiltinModule {
        name: "annotation".to_string(),
        schema: Some(ModuleSchema {
            name: "annotation".to_string(),
            namespaces,
            classes,
            enums: BTreeMap::new(),
            source: None,
            original_source: None,
            profiles: Vec::new(),
            regions: BTreeMap::new(),
            class_title_regions: BTreeMap::new(),
            transforms: BTreeMap::new(),
            version: None,
        }),
        regions: BTreeMap::new(),
    }
}

/// The `cham` module: the CHAM profile of the annotation model (Extension 8,
/// *CHAM*; the classes of `models/cham/1.0.0/model.selm`).
fn cham_module() -> BuiltinModule {
    let book = class(
        "Book",
        "cham.book",
        &[
            slot("title", "String", false),
            slot("contributor", "String", false),
            slot("date", "String", false),
            slot("genre", "String", false),
        ],
    );
    let piece = class(
        "Piece",
        "cham.piece",
        &[
            slot("title", "String", false),
            slot("book", "String", false),
            slot("number", "String", false),
        ],
    );
    let part = class(
        "Part",
        "cham.part",
        &[
            slot("title", "String", false),
            slot("piece", "String", false),
            slot("number", "String", false),
        ],
    );
    let frontmatter = class(
        "Frontmatter",
        "cham.frontmatter",
        &[
            slot("title", "String", false),
            slot("contributors", "String", false),
            slot("date", "String", false),
            slot("genre", "String", false),
            slot("source", "String", false),
            slot("hierarchy", "String", false),
        ],
    );
    let section = class(
        "AnnotationSection",
        "cham.annotation-section",
        &[
            slot_with_values("nature", "Nature", false, crate::annotation::CHAM_NATURES),
            slot("title", "String", false),
        ],
    );
    let kinds: Vec<&str> = crate::annotation::CHAM_KINDS
        .iter()
        .map(|(kind, _)| *kind)
        .collect();
    let annotation = class(
        "Annotation",
        "cham.annotation",
        &[
            slot("target", "String", false),
            slot_with_values("kind", "AnnotationKind", false, &kinds),
            slot_with_values("layer", "Layer", false, crate::annotation::CHAM_LAYERS),
            slot("overrides", "String", false),
            slot("witnesses", "String", false),
            slot("text", "String", false),
        ],
    );
    let reference = class(
        "Reference",
        "cham.reference",
        &[
            slot("target", "String", false),
            slot_with_values(
                "kind",
                "ReferenceKind",
                false,
                crate::annotation::CHAM_REFERENCE_KINDS,
            ),
        ],
    );
    let registry = class(
        "Registry",
        "cham.registry",
        &[
            slot("kinds", "String", false),
            slot("names", "String", false),
            slot("natures", "String", false),
        ],
    );
    let marker = class(
        "Marker",
        "cham.marker",
        &[
            slot("text", "String", false),
            slot("target", "String", false),
        ],
    );
    let subordinate = class(
        "Subordinate",
        "cham.subordinate",
        &[
            slot("title", "String", false),
            slot("part", "String", false),
            slot("number", "String", false),
        ],
    );
    let text_block = class(
        "TextBlock",
        "cham.text-block",
        &[
            slot("text", "String", false),
            slot("markers", "String", false),
            slot("entries", "String", false),
        ],
    );
    let classes = class_map(&[
        book,
        piece,
        part,
        frontmatter,
        section,
        annotation,
        reference,
        registry,
        marker,
        subordinate,
        text_block,
    ]);
    let mut enums = BTreeMap::new();
    enums.insert(
        "nature".to_string(),
        enum_schema("Nature", "cham.nature", crate::annotation::CHAM_NATURES),
    );
    enums.insert(
        "annotation-kind".to_string(),
        enum_schema("AnnotationKind", "cham.annotation-kind", &kinds),
    );
    enums.insert(
        "layer".to_string(),
        enum_schema("Layer", "cham.layer", crate::annotation::CHAM_LAYERS),
    );
    enums.insert(
        "reference-kind".to_string(),
        enum_schema(
            "ReferenceKind",
            "cham.reference-kind",
            crate::annotation::CHAM_REFERENCE_KINDS,
        ),
    );
    let mut namespaces = BTreeMap::new();
    namespaces.insert(
        "cham".to_string(),
        namespace("cham", "cham", "https://www.selagraph.org/ns/cham#"),
    );
    BuiltinModule {
        name: "cham".to_string(),
        schema: Some(ModuleSchema {
            name: "cham".to_string(),
            namespaces,
            classes,
            enums,
            source: None,
            original_source: None,
            profiles: Vec::new(),
            regions: BTreeMap::new(),
            class_title_regions: BTreeMap::new(),
            transforms: BTreeMap::new(),
            version: None,
        }),
        regions: BTreeMap::new(),
    }
}

/// A projection declaration of a built-in visual model.
fn projection(name: &str, target: &str) -> ProjectionDecl {
    ProjectionDecl {
        name: name.to_string(),
        target: target.to_string(),
        ..Default::default()
    }
}

/// A surface declaration of a built-in visual model: the diagram surfaces
/// declare a parse and a render.
fn surface(name: &str) -> SurfaceDecl {
    let span = Span::new(0, 0, 1, 1);
    SurfaceDecl {
        name: name.to_string(),
        members: vec![
            SurfaceMember {
                name: "parse".to_string(),
                value: "diagram".to_string(),
                span,
            },
            SurfaceMember {
                name: "render".to_string(),
                value: "diagram".to_string(),
                span,
            },
        ],
        span,
        documentation: Documentation::default(),
    }
}

/// A document profile of a built-in visual model with its projection
/// declarations and surfaces (R4, *Diagrams and visual*).
fn visual_profile(name: &str, projections: &[(&str, &str)], surfaces: &[&str]) -> ProfileDecl {
    ProfileDecl {
        name: name.to_string(),
        projections: projections
            .iter()
            .map(|(projection_name, target)| projection(projection_name, target))
            .collect(),
        surfaces: surfaces
            .iter()
            .map(|surface_name| surface(surface_name))
            .collect(),
        ..Default::default()
    }
}

fn collection_slot(name: &str, type_name: &str, required: bool) -> SlotSchema {
    let mut field = slot(name, type_name, required);
    field.collection = true;
    field
}

fn visual_module(
    name: &str,
    uri: &str,
    classes: &[ClassSchema],
    profile: ProfileDecl,
) -> BuiltinModule {
    let mut namespaces = BTreeMap::new();
    namespaces.insert(name.to_string(), namespace(name, name, uri));
    BuiltinModule {
        name: name.to_string(),
        schema: Some(ModuleSchema {
            name: name.to_string(),
            namespaces,
            classes: class_map(classes),
            enums: BTreeMap::new(),
            source: None,
            original_source: None,
            profiles: vec![profile],
            regions: BTreeMap::new(),
            class_title_regions: BTreeMap::new(),
            transforms: BTreeMap::new(),
            version: None,
        }),
        regions: BTreeMap::new(),
    }
}

/// The `diagram` module: the etassia diagram model (Extension 9, *Diagrams*)
/// with the Mermaid and PlantUML surfaces and the `svg`, `mermaid` and
/// `plantuml` projections (R4, *Diagrams and visual*).
fn diagram_module() -> BuiltinModule {
    let diagram = class(
        "Diagram",
        "diagram.diagram",
        &[
            slot("kind", "String", false),
            slot("surface", "String", false),
            slot("title", "String", false),
        ],
    );
    let node = class(
        "Node",
        "diagram.node",
        &[
            slot("id", "String", false),
            slot("label", "String", false),
            slot("kind", "String", false),
            collection_slot("members", "String", false),
        ],
    );
    let edge = class(
        "Edge",
        "diagram.edge",
        &[
            slot("from", "String", false),
            slot("to", "String", false),
            slot("label", "String", false),
            slot("relation", "String", false),
            slot("dashed", "Boolean", false),
        ],
    );
    visual_module(
        "diagram",
        "https://www.selagraph.org/ns/diagram#",
        &[diagram, node, edge],
        visual_profile(
            "diagram",
            &[
                ("svg", "svg"),
                ("png", "png"),
                ("postscript", "ps"),
                ("mermaid-source", "mermaid"),
                ("plantuml-source", "plantuml"),
            ],
            &["mermaid", "plantuml"],
        ),
    )
}

/// The `vector` module: the eikogram vector graphic model (R5, *Visual
/// models*) and its R4 projection rows. The R4 visual-target amendment
/// (`docs/projections.md`) documents the served subset: `svg`, `pdf`, `ps`
/// and `png` are served targets of the processor (the `ps` and `png` targets
/// currently render diagram nodes, and vector.graphic payloads are reported
/// in the loss report), while the CGM, EMF and WMF targets remain
/// recognised unsupported targets with the stable `SG-Unresolved-006`
/// diagnostic.
fn vector_module() -> BuiltinModule {
    let graphic = class(
        "Graphic",
        "vector.graphic",
        &[
            slot("title", "String", false),
            slot("width", "Number", false),
            slot("height", "Number", false),
        ],
    );
    let shape = class("Shape", "vector.shape", &[slot("kind", "String", false)]);
    let path = class("Path", "vector.path", &[slot("data", "String", false)]);
    visual_module(
        "vector",
        "https://www.selagraph.org/ns/vector#",
        &[graphic, shape, path],
        visual_profile(
            "vector",
            &[
                ("svg", "svg"),
                ("pdf", "pdf"),
                ("cgm", "cgm"),
                ("emf", "emf"),
                ("wmf", "wmf"),
                ("postscript", "ps"),
            ],
            &[],
        ),
    )
}

/// The `raster` module: the eikopixel raster image model (R5, *Visual
/// models*). Under the R4 visual-target amendment the `png` target is served
/// (it renders diagram nodes; raster.image payloads are reported in the loss
/// report), while the APNG, MNG and JNG targets remain recognised unsupported
/// targets with the stable `SG-Unresolved-006` diagnostic.
fn raster_module() -> BuiltinModule {
    let image = class(
        "Image",
        "raster.image",
        &[
            slot("width", "Integer", false),
            slot("height", "Integer", false),
            slot("format", "String", false),
        ],
    );
    visual_module(
        "raster",
        "https://www.selagraph.org/ns/raster#",
        &[image],
        visual_profile(
            "raster",
            &[
                ("png", "png"),
                ("apng", "apng"),
                ("mng", "mng"),
                ("jng", "jng"),
            ],
            &[],
        ),
    )
}

/// The `matrix` module: the eikomatrix matrix symbol model (R5, *Visual
/// models*) with the `svg` projection.
fn matrix_module() -> BuiltinModule {
    let symbol = class(
        "Symbol",
        "matrix.symbol",
        &[
            slot("kind", "String", false),
            slot("value", "String", false),
        ],
    );
    visual_module(
        "matrix",
        "https://www.selagraph.org/ns/matrix#",
        &[symbol],
        visual_profile("matrix", &[("svg", "svg")], &[]),
    )
}

/// The `visual` module: the claricle visual hub (R5, *Visual models*). Its
/// projection target is the target of the lens of the instance.
fn visual_entry_module() -> BuiltinModule {
    let value = class(
        "Value",
        "visual.value",
        &[slot("kind", "String", false), slot("lens", "String", false)],
    );
    visual_module(
        "visual",
        "https://www.selagraph.org/ns/visual#",
        &[value],
        visual_profile("visual", &[("lens", "lens")], &[]),
    )
}

/// The `gml` module: the ogc-gml geospatial model (R5, *Visual models*) with
/// the `gml` projection.
fn gml_module() -> BuiltinModule {
    let feature = class(
        "Feature",
        "gml.feature",
        &[
            slot("name", "String", false),
            slot("description", "String", false),
            slot("geometry", "Geometry", false),
        ],
    );
    let geometry = class(
        "Geometry",
        "gml.geometry",
        &[
            slot("kind", "String", false),
            slot("coordinates", "String", false),
        ],
    );
    visual_module(
        "gml",
        "https://www.selagraph.org/ns/gml#",
        &[feature, geometry],
        visual_profile("gml", &[("gml", "gml")], &[]),
    )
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
        assert!(vocabulary.class("annotation.entry").is_some());
        assert!(vocabulary.class("cham.annotation").is_some());
        assert_eq!(
            vocabulary.type_values(),
            vec![
                "annotation.annotation-section",
                "annotation.entry",
                "annotation.hierarchy",
                "annotation.marker",
                "annotation.reference",
                "annotation.registry",
                "annotation.section",
                "annotation.text",
                "annotation.text-block",
                "cham.annotation",
                "cham.annotation-section",
                "cham.book",
                "cham.frontmatter",
                "cham.marker",
                "cham.part",
                "cham.piece",
                "cham.reference",
                "cham.registry",
                "cham.subordinate",
                "cham.text-block",
                "diagram.diagram",
                "diagram.edge",
                "diagram.node",
                "gml.feature",
                "gml.geometry",
                "matrix.symbol",
                "primmel.conformance-test",
                "primmel.evidence",
                "primmel.form",
                "primmel.limit",
                "primmel.passport",
                "primmel.process",
                "primmel.profile",
                "primmel.requirement",
                "primmel.state-machine",
                "primmel.subject",
                "primmel.verdict",
                "raster.image",
                "rice.definition",
                "rice.note",
                "rice.sample",
                "selm.annotation",
                "selm.assertion",
                "selm.class",
                "selm.config",
                "selm.config-option",
                "selm.content-model",
                "selm.data",
                "selm.evaluation",
                "selm.function",
                "selm.meta",
                "selm.meta-slot",
                "selm.node",
                "selm.param",
                "selm.profile",
                "selm.profile-block",
                "selm.projection",
                "selm.region",
                "selm.rule",
                "selm.security",
                "selm.shorthand",
                "selm.slot",
                "selm.surface",
                "selm.surface-member",
                "selm.template",
                "selm.view",
                "vector.graphic",
                "vector.path",
                "vector.shape",
                "visual.value",
            ]
        );
    }
}
