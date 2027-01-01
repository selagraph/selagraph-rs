//! The Selagraph model file: LutaML LML plus the Selagraph model extension.
//!
//! A model file carries two layers (Core II, *The document profile*;
//! Extension 1, *The model file*):
//!
//! * the **LutaML LML layer** — namespaces, `models`, classes, enums,
//!   attributes, mappings and the rest of the LutaML Model Language — parsed
//!   by `lutaml-rs` through [`lutaml_rs::lml::LmlRuntime::from_lml`]; and
//! * the **Selagraph model extension** — the document profile (`profile`
//!   blocks with their projections, profile classes, functions, templates,
//!   views, assertions, surfaces, configuration, metadata and shorthands), the
//!   `region` blocks with their
//!   localized titles, `///` model documentation comments, and the `@since` /
//!   `@deprecated` annotations — parsed by this module.
//!
//! The extension is Selagraph's own: the document profile is the Metanorma
//! flavour document scheme consumed at the Selagraph/Ceradoc layer, not
//! LutaML LML. The suffix `.selm` names a Selagraph model file (both layers);
//! `.lml` names a plain LutaML LML schema, which is passed to `lutaml-rs`
//! unchanged. An extension declaration in a plain `.lml` file is
//! `SG-Model-004` and the diagnostic tells the author to use a `.selm` file.
//!
//! This module never parses LML declarations: it tokenizes the source only to
//! delimit the Selagraph extension declarations (top-level `profile` and
//! `region` blocks, `///` comments and annotation lines) and to know where
//! the extension attaches in the declarations `lutaml-rs` reads. It separates
//! the LML subset from the extension explicitly: the extension spans are
//! blanked in the text handed to `lutaml-rs`, preserving every newline and
//! every character column so downstream `lutaml-rs` diagnostics keep their
//! positions. A `.lml` file is handed to `lutaml-rs` verbatim.
//!
//! The extension constructs are all parsed into a typed AST with source
//! spans ([`ModelFile`], [`ModelExtension`], [`ProfileDecl`],
//! [`ProfileClassDecl`], [`ContentModelDecl`], [`FunctionDecl`],
//! [`TemplateDecl`], [`ViewDecl`], [`AssertDecl`], [`SurfaceDecl`],
//! [`ConfigDecl`], [`MetaDecl`], [`ShorthandDecl`], [`RegionDecl`],
//! [`AnnotationDecl`] and [`DocCommentDecl`]).
//!
//! The engine applies every document-profile declaration: the projection
//! declarations (`profile` → `projection <name> { target: "…" }`, the
//! projection matrix of R4), the region titles and the class title regions
//! (`content: { title: region(<name>) }`) to title delegation, the class role
//! (`SG-Type-008`), the content model `requires`/`allows` (`SG-Type-007`,
//! `SG-Type-006`), the pure model functions in the expression language
//! (`SG-Type-011`, `SG-Unresolved-010`), the templates and views in the
//! template registry and default projection, the assertions in evaluation
//! (`SG-Eval-002`), the surface declarations on typed nodes
//! (`SG-Unresolved-008`), the configuration options and defaults
//! (`SG-Unresolved-012`), the metadata vocabulary on metadata nodes
//! (`SG-Unresolved-002`, `SG-Type-001`) and the shorthands in inline
//! extraction. Unknown members of a `profile` block or profile class block
//! are `SG-Model-005`; malformed extension declarations are `SG-Model-004`.

use std::collections::BTreeMap;

use crate::core::{Diagnostic, Span};
use crate::modules::Region;

/// The kind of model file being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFileKind {
    /// A plain LutaML LML schema (`.lml`): no Selagraph model extension is
    /// permitted and the source is handed to `lutaml-rs` verbatim.
    Lml,
    /// A Selagraph model file (`.selm`): LutaML LML plus the Selagraph model
    /// extension.
    Selm,
    /// A schema in a non-LML schema language (XML Schema, JSON Schema, RELAX
    /// NG, EXPRESS or UML/XMI), imported as a model (Extension 1, *Schema
    /// import*).
    Schema,
}

impl ModelFileKind {
    /// The kind of the model file at `location`: `.selm` is a Selagraph
    /// model file, `.lml` is a plain LutaML LML schema, and every other
    /// suffix names a schema to import (Extension 1, *Schema import*).
    pub fn for_location(location: &str) -> Self {
        let extension = std::path::Path::new(location)
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.to_ascii_lowercase());
        match extension.as_deref() {
            Some("selm") => ModelFileKind::Selm,
            Some("lml") | None => ModelFileKind::Lml,
            Some(_) => ModelFileKind::Schema,
        }
    }
}

/// A `///` documentation comment (`/// The mass of the sample.`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocCommentDecl {
    /// The text after `///` with one leading space stripped and trailing
    /// whitespace trimmed.
    pub text: String,
    /// The span of the comment line.
    pub span: Span,
}

/// The kind of a model annotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnotationKind {
    /// `@since: "1.0"` — the version a declaration was introduced.
    Since(String),
    /// `@deprecated: "1.1", replacement: …` — the deprecation of a
    /// declaration.
    Deprecated(Deprecation),
}

/// A model annotation line (`@since` or `@deprecated`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationDecl {
    /// The annotation the line declares.
    pub kind: AnnotationKind,
    /// The span of the annotation line.
    pub span: Span,
}

/// Documentation attached to a model declaration: the `///` doc comment lines
/// that precede it and the Core II annotations it carries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Documentation {
    /// The doc comment text: the `///` lines joined with newlines, where the
    /// declaration carries any.
    pub description: Option<String>,
    /// The `@since` annotation, where the declaration carries one.
    pub since: Option<String>,
    /// The `@deprecated` annotation, where the declaration carries one.
    pub deprecated: Option<Deprecation>,
}

impl Documentation {
    /// Whether the declaration carries no documentation and no annotation.
    pub fn is_empty(&self) -> bool {
        self.description.is_none() && self.since.is_none() && self.deprecated.is_none()
    }
}

/// A `@deprecated` annotation (Core II, *Model versioning and deprecation*):
/// the version at which a declaration is deprecated and the replacement the
/// annotation names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Deprecation {
    /// The version at which the declaration is deprecated (`"1.1"`).
    pub version: Option<String>,
    /// The replacement the annotation names (`rice.limit`).
    pub replacement: Option<String>,
}

/// A projection declaration of a model: `projection <name> { target: "…" }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectionDecl {
    /// The name of the projection.
    pub name: String,
    /// The target the projection serves.
    pub target: String,
    /// The span of the declaration.
    pub span: Span,
    /// The documentation and annotations preceding the declaration.
    pub documentation: Documentation,
}

impl Default for ProjectionDecl {
    fn default() -> Self {
        ProjectionDecl {
            name: String::new(),
            target: String::new(),
            span: Span::new(0, 0, 1, 1),
            documentation: Documentation::default(),
        }
    }
}

/// A `role: <name>` declaration of a profile class (Extension 1, *Role*):
/// the structural position a class occupies in a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleDecl {
    /// The role name (`section`, `block`, `inline`, …).
    pub role: String,
    /// The span of the declaration.
    pub span: Span,
}

/// An entry of the `requires` or `allows` list of a content model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentEntry {
    /// The name of the child class or role.
    pub name: String,
    /// The span of the entry.
    pub span: Span,
}

/// A `title: region(<name>)` binding of a content model (Extension 1,
/// *Region*): the region the class delegates its title to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleRegionDecl {
    /// The name of the region (`rice.scope.title`).
    pub region: String,
    /// The span of the declaration.
    pub span: Span,
}

/// The content model of a profile class (Extension 1, *Content model*):
/// `requires`, `allows` and `title`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentModelDecl {
    /// The children the content requires.
    pub requires: Vec<ContentEntry>,
    /// The children the content admits.
    pub allows: Vec<ContentEntry>,
    /// The title region binding, where the class delegates its title.
    pub title: Option<TitleRegionDecl>,
    /// The span of the declaration.
    pub span: Span,
}

impl Default for ContentModelDecl {
    fn default() -> Self {
        ContentModelDecl {
            requires: Vec::new(),
            allows: Vec::new(),
            title: None,
            span: Span::new(0, 0, 1, 1),
        }
    }
}

/// A profile class block of a document profile: `class Section.Scope { … }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileClassDecl {
    /// The class name as declared (`Section.Scope`).
    pub name: String,
    /// The parent class the declaration names after `<`, where declared.
    pub parent: Option<String>,
    /// The span of the declaration.
    pub span: Span,
    /// The role of the class, where declared.
    pub role: Option<RoleDecl>,
    /// The content model of the class, where declared.
    pub content: Option<ContentModelDecl>,
    /// The kinds the class declares with `kind: enum(a, b, c)` (Extension 8,
    /// *Kinds: an open enumeration*), where declared.
    pub kind: Option<Vec<String>>,
    /// The natures the class declares with `nature: enum(a, b, c)`, where
    /// declared.
    pub nature: Option<Vec<String>>,
    /// The layers the class declares with `layer: enum(a, b, c)`, where
    /// declared.
    pub layer: Option<Vec<String>>,
    /// The reference slots the class declares acyclic with
    /// `acyclic: [slot, …]` (Extension 1, *Constraints*): a reference chain
    /// that follows one of the slots and revisits a node is `SG-Ref-002`.
    /// `None` when the class declares no acyclic constraint.
    pub acyclic: Option<Vec<String>>,
    /// The attribute declarations of an annotation profile class
    /// (`cases: [string]`), by attribute name.
    pub attributes: BTreeMap<String, String>,
    /// The documentation and annotations preceding the declaration.
    pub documentation: Documentation,
}

/// A typed parameter of a model function or template declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionParam {
    /// The parameter name.
    pub name: String,
    /// The parameter type, where declared.
    pub type_name: Option<String>,
    /// The default value text, where declared after `=`.
    pub default: Option<String>,
    /// The span of the parameter.
    pub span: Span,
}

/// A function declaration of a document profile:
/// `fn rice.fn.percent(m: quantity) -> quantity { … }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionDecl {
    /// The function name (`rice.fn.percent`).
    pub name: String,
    /// The typed parameters in declaration order.
    pub params: Vec<FunctionParam>,
    /// The result type, where declared after `->`.
    pub returns: Option<String>,
    /// The body text between the braces, trimmed.
    pub body: String,
    /// The span of the declaration.
    pub span: Span,
    /// The documentation and annotations preceding the declaration.
    pub documentation: Documentation,
}

/// A template declaration of a document profile:
/// `template <name>(<params>) -> <type> { … }` (Extension 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateDecl {
    /// The template name (`sample-entry`).
    pub name: String,
    /// The typed parameters in declaration order.
    pub params: Vec<FunctionParam>,
    /// The result type, where declared after `->`.
    pub returns: Option<String>,
    /// The body text between the braces, trimmed.
    pub body: String,
    /// The span of the declaration.
    pub span: Span,
    /// The documentation and annotations preceding the declaration.
    pub documentation: Documentation,
}

/// A view declaration of a document profile:
/// `view <type> { show: <projection> }` (Extension 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewDecl {
    /// The type value the view binds (`rice.sample`).
    pub type_value: String,
    /// The projection the view shows by default.
    pub show: String,
    /// The span of the declaration.
    pub span: Span,
    /// The documentation and annotations preceding the declaration.
    pub documentation: Documentation,
}

/// An assertion declaration of a document profile: `assert: "<expression>"`
/// (Extension 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssertDecl {
    /// The expression text, unquoted when written as a string.
    pub expression: String,
    /// The span of the declaration.
    pub span: Span,
    /// The documentation and annotations preceding the declaration.
    pub documentation: Documentation,
}

/// A member of a surface declaration (`parse: …`, `render: …`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceMember {
    /// The member name (`parse`, `render`).
    pub name: String,
    /// The value text as written.
    pub value: String,
    /// The span of the member.
    pub span: Span,
}

/// A surface declaration of a document profile: `surface asciimath { … }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceDecl {
    /// The surface name.
    pub name: String,
    /// The members in declaration order.
    pub members: Vec<SurfaceMember>,
    /// The span of the declaration.
    pub span: Span,
    /// The documentation and annotations preceding the declaration.
    pub documentation: Documentation,
}

/// A configuration option of a `config { … }` block:
/// `section.refsig: { default: "Clause" }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigOption {
    /// The option name (`section.refsig`).
    pub key: String,
    /// The declared default, where the option names one.
    pub default: Option<String>,
    /// The raw value text as written.
    pub value: String,
    /// The span of the option.
    pub span: Span,
}

/// A `config { … }` block of a document profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigDecl {
    /// The options in declaration order.
    pub options: Vec<ConfigOption>,
    /// The span of the block.
    pub span: Span,
    /// The documentation and annotations preceding the block.
    pub documentation: Documentation,
}

/// A metadata slot of a `meta { … }` block: `language: string`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaSlot {
    /// The slot name.
    pub name: String,
    /// The type of the slot as written.
    pub type_name: String,
    /// The span of the slot.
    pub span: Span,
}

/// A `meta { … }` block of a document profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaDecl {
    /// The slots in declaration order.
    pub slots: Vec<MetaSlot>,
    /// The span of the block.
    pub span: Span,
    /// The documentation and annotations preceding the block.
    pub documentation: Documentation,
}

/// A shorthand declaration: `shorthand strong: "**"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShorthandDecl {
    /// The shorthand name.
    pub name: String,
    /// The expansion the shorthand binds (the string value unquoted).
    pub value: String,
    /// The span of the declaration.
    pub span: Span,
    /// The documentation and annotations preceding the declaration.
    pub documentation: Documentation,
}

/// A profile declaration of a model: `profile <name> { … }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileDecl {
    /// The name of the profile.
    pub name: String,
    /// The span of the declaration.
    pub span: Span,
    /// The projections the profile declares.
    pub projections: Vec<ProjectionDecl>,
    /// The profile class blocks the profile declares.
    pub classes: Vec<ProfileClassDecl>,
    /// The function declarations the profile declares.
    pub functions: Vec<FunctionDecl>,
    /// The template declarations the profile declares.
    pub templates: Vec<TemplateDecl>,
    /// The view declarations the profile declares.
    pub views: Vec<ViewDecl>,
    /// The assertion declarations the profile declares.
    pub assertions: Vec<AssertDecl>,
    /// The surface declarations the profile declares.
    pub surfaces: Vec<SurfaceDecl>,
    /// The configuration options the profile declares.
    pub config: Option<ConfigDecl>,
    /// The metadata slots the profile declares.
    pub meta: Option<MetaDecl>,
    /// The shorthand declarations the profile declares.
    pub shorthands: Vec<ShorthandDecl>,
    /// The documentation and annotations preceding the declaration.
    pub documentation: Documentation,
}

impl Default for ProfileDecl {
    fn default() -> Self {
        ProfileDecl {
            name: String::new(),
            span: Span::new(0, 0, 1, 1),
            projections: Vec::new(),
            classes: Vec::new(),
            functions: Vec::new(),
            templates: Vec::new(),
            views: Vec::new(),
            assertions: Vec::new(),
            surfaces: Vec::new(),
            config: None,
            meta: None,
            shorthands: Vec::new(),
            documentation: Documentation::default(),
        }
    }
}

/// A `region <name> { title: { <locale>: "<title>" } }` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionDecl {
    /// The region name (`rice.scope.title`).
    pub name: String,
    /// The localized titles, by locale tag.
    pub titles: BTreeMap<String, String>,
    /// The span of the declaration.
    pub span: Span,
    /// The documentation and annotations preceding the declaration.
    pub documentation: Documentation,
}

/// A derived slot declaration of a model class (Extension 1, *Derived
/// slots*; Core II, *Derived slots and instances*): the attribute and the
/// expression that computes its value from the other slots of the instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedSlotDecl {
    /// The class as the model declares it (`Grain`, `Section.Scope`).
    pub class_name: String,
    /// The attribute the derivation computes.
    pub attribute: String,
    /// The expression text (`length / width`).
    pub expression: String,
    /// The span of the declaration.
    pub span: Span,
}

/// A named instance declaration of a model class (Extension 1, *Instances,
/// mappings and transforms*): `instance indica { name: "indica" }`.
#[derive(Debug, Clone, PartialEq)]
pub struct NamedInstanceDecl {
    /// The class as the model declares it (`Variety`).
    pub class_name: String,
    /// The name of the instance (`indica`).
    pub name: String,
    /// The slots the instance fills, by slot name.
    pub slots: BTreeMap<String, crate::core::Value>,
    /// The span of the declaration.
    pub span: Span,
}

/// One slot mapping of a transform declaration: the target slot and the
/// expression that computes its value from the source instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransformMappingDecl {
    /// The target slot (`title`).
    pub slot: String,
    /// The expression text (`title`, `= this.title`).
    pub expression: String,
    /// The span of the mapping.
    pub span: Span,
}

/// A transform declaration of a model (Extension 1, *Instances, mappings and
/// transforms*): `transform rice-to-relaton { from: … to: … … }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransformDecl {
    /// The name of the transform (`rice-to-relaton`).
    pub name: String,
    /// The source type value the transform carries an instance from, where
    /// declared.
    pub from: Option<String>,
    /// The target type value the transform carries an instance to, where
    /// declared.
    pub to: Option<String>,
    /// The slot mappings in declaration order.
    pub mappings: Vec<TransformMappingDecl>,
    /// The source version of a migration transform (`from-version: "1.0"`),
    /// where declared (Core II, *Model versioning and deprecation*).
    pub from_version: Option<String>,
    /// The target version of a migration transform (`to-version: "2.0"`),
    /// where declared.
    pub to_version: Option<String>,
    /// The span of the declaration.
    pub span: Span,
}

/// The body of a transform declaration as parsed: its source and target
/// types, its slot mappings and its migration versions.
struct ParsedTransformBody {
    from: Option<String>,
    to: Option<String>,
    mappings: Vec<TransformMappingDecl>,
    from_version: Option<String>,
    to_version: Option<String>,
}

/// A named instance declared at the top level of a model (Extension 1,
/// *Instances, mappings and transforms*; LutaML `instances { … }`): the
/// instance name, its class where the declaration names one, and the slots it
/// fills. Top-level instances are read from the LutaML runtime by
/// [`crate::lml`]; this type describes them for tests and tooling.
#[derive(Debug, Clone, PartialEq)]
pub struct TopLevelInstanceDecl {
    /// The class as the model declares it (`Variety`, `m.variety`), where the
    /// declaration names one.
    pub class_name: Option<String>,
    /// The name of the instance (`indica`).
    pub name: String,
    /// The slots the instance fills, by slot name.
    pub slots: BTreeMap<String, crate::core::Value>,
}

/// The LML-level constructs a model file declares beyond classes and
/// attributes: derived slots, named instances and transforms.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelConstructs {
    /// The derived slot declarations in declaration order.
    pub derived_slots: Vec<DerivedSlotDecl>,
    /// The named instance declarations in declaration order.
    pub instances: Vec<NamedInstanceDecl>,
    /// The transform declarations in declaration order.
    pub transforms: Vec<TransformDecl>,
}

/// The Selagraph model extension a model file declares.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelExtension {
    /// The `profile` blocks in declaration order.
    pub profiles: Vec<ProfileDecl>,
    /// The `region` blocks in declaration order.
    pub regions: Vec<RegionDecl>,
    /// The annotation lines in declaration order.
    pub annotations: Vec<AnnotationDecl>,
    /// The documentation comment lines in declaration order.
    pub doc_comments: Vec<DocCommentDecl>,
}

/// The document profile a model declares: its `profile <name> { … }` blocks,
/// its `region` blocks and the region each document-profile class binds its
/// title to.
///
/// Namespaces are not part of the document profile: they are LML model
/// declarations and are read from the compiled `lutaml-rs` model
/// ([`crate::lml::ModuleSchema::namespaces`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentProfile {
    /// The profiles the model declares, in declaration order.
    pub profiles: Vec<ProfileDecl>,
    /// The regions the model declares, by region name.
    pub regions: BTreeMap<String, Region>,
    /// The region a class of the profile binds its title to, by class path.
    pub class_title_regions: BTreeMap<String, String>,
}

/// The documentation a model's source declares, by declaration: classes,
/// attributes, enums and enum values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelDocumentation {
    /// Class documentation by the class name as the model declares it.
    pub classes: BTreeMap<String, Documentation>,
    /// Attribute documentation by class name and attribute name.
    pub attributes: BTreeMap<String, BTreeMap<String, Documentation>>,
    /// Enum documentation by the enum name as the model declares it.
    pub enums: BTreeMap<String, EnumDocumentation>,
}

/// The documentation of an enum: its own and that of its values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnumDocumentation {
    /// The documentation of the enum declaration.
    pub documentation: Documentation,
    /// The value documentation by value name.
    pub values: BTreeMap<String, Documentation>,
}

/// A parsed model file: the original text, the LML subset handed to
/// `lutaml-rs`, the Selagraph model extension AST and the extension's
/// diagnostics.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelFile {
    /// The complete original model-file text, verbatim.
    pub original: String,
    /// The LutaML LML subset handed to `lutaml-rs`: for a `.selm` file the
    /// original text with the extension spans blanked (every newline kept);
    /// for a `.lml` file the original text unchanged.
    pub lml: String,
    /// The Selagraph model extension parsed from the file.
    pub extension: ModelExtension,
    /// The documentation attached to LML declarations.
    pub documentation: ModelDocumentation,
    /// The derived slots, named instances and transforms the model declares.
    pub constructs: ModelConstructs,
    /// The diagnostics of the Selagraph model extension.
    pub diagnostics: Vec<Diagnostic>,
    /// Whether the model file declares a `profile` or `region` block.
    pub has_document_profile: bool,
    /// Whether the model file carries an annotation line.
    pub has_annotations: bool,
}

impl ModelFile {
    /// Parse a model file of `kind`. The parse never panics: every malformed
    /// Selagraph extension declaration is reported in [`ModelFile::diagnostics`]
    /// (`SG-Model-004`, `SG-Model-005`).
    pub fn parse(original: &str, kind: ModelFileKind) -> Self {
        let tokens = tokenize(original);
        let mut parser = Parser {
            source: original,
            tokens,
            kind,
            extension: ModelExtension::default(),
            documentation: ModelDocumentation::default(),
            constructs: ModelConstructs::default(),
            diagnostics: Vec::new(),
            removed_blocks: Vec::new(),
            construct_spans: Vec::new(),
            annotation_spans: Vec::new(),
            has_document_profile: false,
            has_annotations: false,
        };
        parser.scan_top_level();
        parser.scan_constructs();
        parser.scan_documentation();
        let mut removed = parser.construct_spans.clone();
        if kind == ModelFileKind::Selm {
            removed.extend(parser.removed_blocks.iter().copied());
            for span in &parser.annotation_spans {
                removed.push((span.start, span.end));
            }
        }
        let lml = if !removed.is_empty() {
            blank_spans(original, &removed)
        } else {
            original.to_string()
        };
        ModelFile {
            original: original.to_string(),
            lml,
            extension: std::mem::take(&mut parser.extension),
            documentation: std::mem::take(&mut parser.documentation),
            constructs: std::mem::take(&mut parser.constructs),
            diagnostics: std::mem::take(&mut parser.diagnostics),
            has_document_profile: parser.has_document_profile,
            has_annotations: parser.has_annotations,
        }
    }

    /// The document profile the model declares: its profiles, its regions and
    /// its class title regions.
    pub fn document_profile(&self) -> DocumentProfile {
        let regions = self
            .extension
            .regions
            .iter()
            .map(|region| {
                (
                    region.name.clone(),
                    Region {
                        titles: region.titles.clone(),
                    },
                )
            })
            .collect();
        let mut class_title_regions = BTreeMap::new();
        for profile in &self.extension.profiles {
            for class in &profile.classes {
                if let Some(title) = class
                    .content
                    .as_ref()
                    .and_then(|content| content.title.as_ref())
                {
                    class_title_regions
                        .insert(crate::lml::class_path(&class.name), title.region.clone());
                }
            }
        }
        DocumentProfile {
            profiles: self.extension.profiles.clone(),
            regions,
            class_title_regions,
        }
    }
}

/// Read the `profile` declarations of a model's source (Extension 3,
/// *Declaring a projection*): each `profile <name> { … }` block with the
/// `projection <name> { target: "…" }` blocks and the other document-profile
/// constructs it declares.
///
/// The function also returns the source without the extension blocks (its
/// line count and columns kept, a block replaced by spaces), which is the LML
/// subset handed to `lutaml-rs`. Returns `None` as the source when the model
/// declares no `profile` or `region` block. Diagnostics of malformed
/// declarations are available through [`ModelFile::parse`]; this convenience
/// signature predates them and ignores them.
pub fn extract_profiles(source: &str) -> (Vec<ProfileDecl>, Option<String>) {
    let (profile, stripped) = extract_document_profile(source);
    (profile.profiles, stripped)
}

/// Read the document profile of a model's source (Extension 1, *The document
/// profile*): the `profile` blocks with their declarations, the `region`
/// blocks with their localized titles, and the region each class of a profile
/// binds its title to (`title: region(<name>)`).
///
/// The function also returns the source without the extension blocks (its
/// line count and columns kept, a block replaced by spaces), which is the LML
/// subset handed to `lutaml-rs`. Returns `None` as the source when the model
/// declares no `profile` or `region` block. Diagnostics of malformed
/// declarations are available through [`ModelFile::parse`]. Namespaces are
/// LML declarations, not part of the document profile: they are never
/// stripped here.
pub fn extract_document_profile(source: &str) -> (DocumentProfile, Option<String>) {
    let parsed = ModelFile::parse(source, ModelFileKind::Selm);
    let profile = parsed.document_profile();
    let stripped = parsed.has_document_profile.then(|| parsed.lml.clone());
    (profile, stripped)
}

/// Collect the documentation a model's source declares: `///` doc comments
/// preceding a class, enum, attribute or enum value declaration, and the Core
/// II annotations (`@since: "…"`, `@deprecated: "1.1", replacement: …`)
/// attached to them.
///
/// Like [`extract_document_profile`], the function returns the source without
/// the annotation lines (each annotation line is replaced by spaces of the
/// same length so line and column positions are kept) as `Some` when the
/// source declares any annotation and `None` otherwise. The `///` comment
/// lines stay in the LML subset: they are ordinary LML line comments.
/// Diagnostics of malformed annotations are available through
/// [`ModelFile::parse`]; this convenience signature predates them and ignores
/// them.
pub fn extract_documentation(source: &str) -> (ModelDocumentation, Option<String>) {
    let parsed = ModelFile::parse(source, ModelFileKind::Selm);
    let documentation = parsed.documentation.clone();
    let stripped = parsed.has_annotations.then(|| parsed.lml.clone());
    (documentation, stripped)
}

/// Blank the byte ranges of `spans` in `source`, keeping every newline,
/// carriage return and character column (a non-newline character becomes one
/// space).
fn blank_spans(source: &str, spans: &[(usize, usize)]) -> String {
    let mut spans: Vec<(usize, usize)> = spans
        .iter()
        .map(|(start, end)| ((*start).min(source.len()), (*end).min(source.len())))
        .collect();
    spans.sort_by_key(|(start, _)| *start);
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in spans {
        if start >= end {
            continue;
        }
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    let mut out = String::with_capacity(source.len());
    let mut cursor = 0usize;
    for (start, end) in merged {
        if start > cursor {
            out.push_str(&source[cursor..start]);
        }
        for character in source[start..end].chars() {
            if character == '\n' || character == '\r' {
                out.push(character);
            } else {
                out.push(' ');
            }
        }
        cursor = end;
    }
    if cursor < source.len() {
        out.push_str(&source[cursor..]);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokenKind {
    Word(String),
    Str { value: String, terminated: bool },
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    LParen,
    RParen,
    Colon,
    Comma,
    Semicolon,
    Arrow,
    Equals,
    Newline,
    DocComment(String),
    Annotation(String),
    Other(char),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Token {
    kind: TokenKind,
    span: Span,
}

fn line_end(bytes: &[u8], start: usize) -> usize {
    let mut index = start;
    while index < bytes.len() && bytes[index] != b'\n' {
        index += 1;
    }
    index
}

fn find_subslice(bytes: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || start + needle.len() > bytes.len() {
        return None;
    }
    (start..=bytes.len() - needle.len())
        .find(|&index| &bytes[index..index + needle.len()] == needle)
}

fn unescape_string(raw: &[u8]) -> String {
    let mut out = String::new();
    let mut index = 0usize;
    while index < raw.len() {
        if raw[index] == b'\\' && index + 1 < raw.len() {
            match raw[index + 1] {
                b'n' => out.push('\n'),
                b't' => out.push('\t'),
                b'r' => out.push('\r'),
                other => out.push_str(&String::from_utf8_lossy(&[other])),
            }
            index += 2;
            continue;
        }
        let start = index;
        while index < raw.len() && raw[index] != b'\\' {
            index += 1;
        }
        out.push_str(&String::from_utf8_lossy(&raw[start..index]));
    }
    out
}

fn scan_string(source: &str, start: usize, quote: u8) -> (String, bool, usize) {
    let bytes = source.as_bytes();
    let mut index = start + 1;
    let mut raw = Vec::new();
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if index + 1 < bytes.len() => {
                raw.push(b'\\');
                raw.push(bytes[index + 1]);
                index += 2;
            }
            byte if byte == quote => {
                return (unescape_string(&raw), true, index + 1);
            }
            byte => {
                raw.push(byte);
                index += 1;
            }
        }
    }
    (unescape_string(&raw), false, bytes.len())
}

/// The version value of a transform body line: the string literal, the word
/// or the trimmed line text, without an `=` or `:` marker.
fn transform_version_value(kind: &TokenKind, line_text: &str) -> String {
    match kind {
        TokenKind::Str { value, .. } => value.clone(),
        TokenKind::Word(word) => word.clone(),
        _ => line_text
            .trim()
            .strip_prefix('=')
            .or_else(|| line_text.trim().strip_prefix(':'))
            .unwrap_or(line_text.trim())
            .trim()
            .to_string(),
    }
}

fn tokenize(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    let mut at_line_start = true;
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'\n' => {
                let start = index;
                index += 1;
                tokens.push(Token {
                    kind: TokenKind::Newline,
                    span: Span::from_offsets(source, start, index),
                });
                at_line_start = true;
            }
            b' ' | b'\t' | b'\r' => index += 1,
            b'/' if bytes[index..].starts_with(b"///") && !bytes[index..].starts_with(b"////") => {
                let start = index;
                let end = line_end(bytes, index);
                let raw = &source[start + 3..end];
                let raw = raw.strip_suffix('\r').unwrap_or(raw);
                let text = raw.strip_prefix(' ').unwrap_or(raw).trim_end().to_string();
                tokens.push(Token {
                    kind: TokenKind::DocComment(text),
                    span: Span::from_offsets(source, start, end),
                });
                index = end;
                at_line_start = false;
            }
            b'/' if bytes[index..].starts_with(b"//") => {
                index = line_end(bytes, index);
                at_line_start = false;
            }
            b'/' if bytes[index..].starts_with(b"/*") => {
                let end = match find_subslice(bytes, index + 2, b"*/") {
                    Some(position) => position + 2,
                    None => bytes.len(),
                };
                index = end;
                at_line_start = false;
            }
            b'"' | b'\'' => {
                let start = index;
                let (value, terminated, end) = scan_string(source, index, byte);
                tokens.push(Token {
                    kind: TokenKind::Str { value, terminated },
                    span: Span::from_offsets(source, start, end),
                });
                index = end;
                at_line_start = false;
            }
            b'@' if at_line_start => {
                let start = index;
                let end = line_end(bytes, index);
                let raw = &source[start + 1..end];
                let raw = raw.strip_suffix('\r').unwrap_or(raw);
                tokens.push(Token {
                    kind: TokenKind::Annotation(raw.to_string()),
                    span: Span::from_offsets(source, start, end),
                });
                index = end;
                at_line_start = false;
            }
            b'-' if bytes[index..].starts_with(b"->") => {
                let start = index;
                index += 2;
                tokens.push(Token {
                    kind: TokenKind::Arrow,
                    span: Span::from_offsets(source, start, index),
                });
                at_line_start = false;
            }
            b if b.is_ascii_alphanumeric() || b == b'_' => {
                let start = index;
                let mut end = index + 1;
                while end < bytes.len() {
                    let next = bytes[end];
                    let continues = next.is_ascii_alphanumeric()
                        || next == b'_'
                        || next == b'.'
                        || (next == b'-' && bytes.get(end + 1) != Some(&b'>'));
                    if continues {
                        end += 1;
                    } else {
                        break;
                    }
                }
                tokens.push(Token {
                    kind: TokenKind::Word(source[start..end].to_string()),
                    span: Span::from_offsets(source, start, end),
                });
                index = end;
                at_line_start = false;
            }
            _ => {
                let character = source[index..]
                    .chars()
                    .next()
                    .expect("index is inside the source");
                let end = index + character.len_utf8();
                let kind = match character {
                    '{' => TokenKind::LBrace,
                    '}' => TokenKind::RBrace,
                    '[' => TokenKind::LBracket,
                    ']' => TokenKind::RBracket,
                    '(' => TokenKind::LParen,
                    ')' => TokenKind::RParen,
                    ':' => TokenKind::Colon,
                    ',' => TokenKind::Comma,
                    ';' => TokenKind::Semicolon,
                    '=' => TokenKind::Equals,
                    other => TokenKind::Other(other),
                };
                tokens.push(Token {
                    kind,
                    span: Span::from_offsets(source, index, end),
                });
                index = end;
                at_line_start = false;
            }
        }
    }
    tokens
}

/// Split an annotation's arguments on commas outside quotes.
fn split_annotation_segments(text: &str) -> Result<Vec<&str>, String> {
    let mut segments = Vec::new();
    let mut start = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' if quote.is_some() => escaped = true,
            '"' | '\'' => match quote {
                Some(open) if open == character => quote = None,
                None => quote = Some(character),
                Some(_) => {}
            },
            ',' if quote.is_none() => {
                segments.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if quote.is_some() {
        return Err("unbalanced quote".to_string());
    }
    if escaped {
        return Err("dangling escape in a quoted value".to_string());
    }
    segments.push(&text[start..]);
    Ok(segments)
}

/// Split a `key: value` annotation argument outside quotes.
fn split_annotation_key_value(text: &str) -> Option<(&str, &str)> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' if quote.is_some() => escaped = true,
            '"' | '\'' => match quote {
                Some(open) if open == character => quote = None,
                None => quote = Some(character),
                Some(_) => {}
            },
            ':' if quote.is_none() => return Some((&text[..index], &text[index + 1..])),
            _ => {}
        }
    }
    None
}

/// Unquote an annotation value, checking that a quoted value is terminated
/// with no trailing text.
fn unquote_annotation_value(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    let Some(first) = trimmed.chars().next() else {
        return Ok(String::new());
    };
    if first != '"' && first != '\'' {
        return Ok(trimmed.to_string());
    }
    let mut out = String::new();
    let mut escaped = false;
    for (offset, character) in trimmed.char_indices().skip(1) {
        if escaped {
            out.push(character);
            escaped = false;
            continue;
        }
        if character == '\\' {
            escaped = true;
            continue;
        }
        if character == first {
            let trailing = &trimmed[offset + character.len_utf8()..];
            if !trailing.trim().is_empty() {
                return Err("unexpected text after a quoted value".to_string());
            }
            return Ok(out);
        }
        out.push(character);
    }
    Err("unbalanced quote".to_string())
}

fn parse_annotation(raw: &str) -> Result<Option<AnnotationKind>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("missing annotation name".to_string());
    }
    let name_end = trimmed
        .find(|character: char| character == ':' || character.is_whitespace())
        .unwrap_or(trimmed.len());
    let name = &trimmed[..name_end];
    let rest = trimmed[name_end..].trim_start();
    let rest = rest.strip_prefix(':').map(str::trim_start).unwrap_or(rest);
    if name.eq_ignore_ascii_case("since") {
        let value = unquote_annotation_value(rest)?;
        if value.is_empty() {
            return Err("`@since` names no version".to_string());
        }
        return Ok(Some(AnnotationKind::Since(value)));
    }
    if name.eq_ignore_ascii_case("deprecated") {
        if rest.is_empty() {
            return Ok(Some(AnnotationKind::Deprecated(Deprecation::default())));
        }
        let mut deprecation = Deprecation::default();
        for (position, segment) in split_annotation_segments(rest)?.into_iter().enumerate() {
            let segment = segment.trim();
            if segment.is_empty() {
                return Err("empty annotation argument".to_string());
            }
            if let Some((key, value)) = split_annotation_key_value(segment) {
                let value = unquote_annotation_value(value.trim())?;
                if value.is_empty() {
                    return Err(format!("annotation argument `{}` has no value", key.trim()));
                }
                match key.trim().to_ascii_lowercase().as_str() {
                    "version" | "since" => {
                        if deprecation.version.is_none() {
                            deprecation.version = Some(value);
                        }
                    }
                    "replacement" | "replaced-by" | "replaced_by" | "use" | "by" => {
                        deprecation.replacement = Some(value);
                    }
                    other => {
                        return Err(format!("unknown annotation argument `{other}`"));
                    }
                }
            } else {
                if position != 0 {
                    return Err(format!(
                        "annotation argument `{segment}` is not `key: value`"
                    ));
                }
                let value = unquote_annotation_value(segment)?;
                if value.eq_ignore_ascii_case("false") {
                    return Ok(None);
                }
                if value.is_empty() {
                    return Err("`@deprecated` has an empty version".to_string());
                }
                if !value.eq_ignore_ascii_case("true") && deprecation.version.is_none() {
                    deprecation.version = Some(value);
                }
            }
        }
        return Ok(Some(AnnotationKind::Deprecated(deprecation)));
    }
    Err(format!("unknown annotation `@{name}`"))
}

#[derive(Debug, Clone, Default)]
struct DocumentationBuilder {
    lines: Vec<String>,
    since: Option<String>,
    deprecated: Option<Deprecation>,
    first_span: Option<Span>,
}

impl DocumentationBuilder {
    fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.since.is_none() && self.deprecated.is_none()
    }

    fn push_doc(&mut self, text: String, span: Span) {
        if self.first_span.is_none() {
            self.first_span = Some(span);
        }
        self.lines.push(text);
    }

    fn apply(&mut self, kind: &AnnotationKind, span: Span) {
        if self.first_span.is_none() {
            self.first_span = Some(span);
        }
        match kind {
            AnnotationKind::Since(version) => self.since = Some(version.clone()),
            AnnotationKind::Deprecated(deprecation) => {
                self.deprecated = Some(deprecation.clone());
            }
        }
    }

    fn first_span(&self) -> Option<Span> {
        self.first_span
    }

    fn take(&mut self) -> Documentation {
        let lines = std::mem::take(&mut self.lines);
        let since = self.since.take();
        let deprecated = self.deprecated.take();
        self.first_span = None;
        let text = lines.join("\n");
        let text = text.trim();
        Documentation {
            description: (!text.is_empty()).then(|| text.to_string()),
            since,
            deprecated,
        }
    }
}

/// A declaration context of the documentation scanner.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ConstructFrame {
    Class(String),
    Other,
}

fn is_class_member_keyword(word: &str) -> bool {
    matches!(
        word,
        "class"
            | "interface"
            | "enum"
            | "attribute"
            | "mapping"
            | "constraint"
            | "association"
            | "data_type"
            | "string_format"
            | "instance"
            | "derive"
            | "definition"
            | "abstract"
            | "modifier"
            | "visibility"
            | "namespace"
            | "value"
            | "values"
            | "member_fields"
            | "from_table"
            | "package"
            | "models"
            | "transform"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DocFrame {
    Container,
    Class(String),
    Enum(String),
    Attribute,
    Other,
}

struct ParsedCallable {
    name: String,
    params: Vec<FunctionParam>,
    returns: Option<String>,
    body: String,
    span: Span,
    documentation: Documentation,
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    kind: ModelFileKind,
    extension: ModelExtension,
    documentation: ModelDocumentation,
    constructs: ModelConstructs,
    diagnostics: Vec<Diagnostic>,
    removed_blocks: Vec<(usize, usize)>,
    construct_spans: Vec<(usize, usize)>,
    annotation_spans: Vec<Span>,
    has_document_profile: bool,
    has_annotations: bool,
}

impl<'a> Parser<'a> {
    fn span_at(&self, index: usize) -> Option<Span> {
        self.tokens.get(index).map(|token| token.span)
    }

    fn word_at(&self, index: usize) -> Option<&str> {
        match self.tokens.get(index).map(|token| &token.kind) {
            Some(TokenKind::Word(word)) => Some(word.as_str()),
            _ => None,
        }
    }

    fn skip_newlines(&self, mut index: usize, end: usize) -> usize {
        while index < end && matches!(self.tokens[index].kind, TokenKind::Newline) {
            index += 1;
        }
        index
    }

    fn skip_line(&self, index: usize) -> usize {
        let mut cursor = index;
        while cursor < self.tokens.len() {
            if matches!(self.tokens[cursor].kind, TokenKind::Newline) {
                return cursor + 1;
            }
            cursor += 1;
        }
        self.tokens.len()
    }

    fn matching_brace(&self, open: usize, end: usize) -> Option<usize> {
        let mut depth = 0usize;
        let mut index = open;
        while index < end {
            match self.tokens[index].kind {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(index);
                    }
                }
                _ => {}
            }
            index += 1;
        }
        None
    }

    fn block_end_byte(&self, close: Option<usize>, end: usize) -> usize {
        match close {
            Some(close) => self.tokens[close].span.end,
            None => {
                if end >= self.tokens.len() {
                    self.source.len()
                } else {
                    self.span_at(end.saturating_sub(1))
                        .map(|span| span.end)
                        .unwrap_or(self.source.len())
                }
            }
        }
    }

    fn malformed(&mut self, span: Span, detail: impl Into<String>) {
        self.diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Model-004".to_string(),
            path: String::new(),
            slot: None,
            value: None,
            message: format!(
                "line {}, column {}: malformed Selagraph model-file extension: {}",
                span.line,
                span.column,
                detail.into()
            ),
            span: Some(span),
        });
    }

    fn extension_in_lml(&mut self, span: Span, construct: &str) {
        self.diagnostics.push(Diagnostic { constraint: None, suggestion: None,
            code: "SG-Model-004".to_string(),
            path: String::new(),
            slot: None,
            value: Some(construct.to_string()),
            message: format!(
                "line {}, column {}: the Selagraph model-file extension `{construct}` appears in a plain `.lml` file; use a `.selm` file for a Selagraph model",
                span.line, span.column
            ),
            span: Some(span),
        });
    }

    fn unknown_member(&mut self, span: Span, name: &str, context: &str) {
        self.diagnostics.push(Diagnostic { constraint: None, suggestion: None,
            code: "SG-Model-005".to_string(),
            path: String::new(),
            slot: None,
            value: Some(name.to_string()),
            message: format!(
                "line {}, column {}: `{name}` is not a document-profile declaration the model language defines (in {context})",
                span.line, span.column
            ),
            span: Some(span),
        });
    }

    fn record_doc_comment(&mut self, text: &str, span: Span) {
        self.extension.doc_comments.push(DocCommentDecl {
            text: text.to_string(),
            span,
        });
    }

    fn record_annotation_token(
        &mut self,
        raw: &str,
        span: Span,
        pending: Option<&mut DocumentationBuilder>,
    ) {
        self.has_annotations = true;
        match parse_annotation(raw) {
            Ok(Some(kind)) => {
                if let Some(pending) = pending {
                    pending.apply(&kind, span);
                }
                self.extension
                    .annotations
                    .push(AnnotationDecl { kind, span });
            }
            Ok(None) => {}
            Err(detail) => {
                self.malformed(span, format!("malformed `@{raw}` annotation: {detail}"));
            }
        }
    }

    /// Consume the newlines, semicolons, doc comments and annotations that
    /// precede a profile or region member, accumulating the documentation in
    /// `pending`.
    fn consume_member_docs(
        &mut self,
        index: &mut usize,
        end: usize,
        pending: &mut DocumentationBuilder,
    ) {
        while *index < end {
            match self.tokens[*index].kind.clone() {
                TokenKind::Newline | TokenKind::Semicolon => *index += 1,
                TokenKind::DocComment(text) => {
                    let span = self.tokens[*index].span;
                    self.record_doc_comment(&text, span);
                    pending.push_doc(text, span);
                    *index += 1;
                }
                TokenKind::Annotation(raw) => {
                    let span = self.tokens[*index].span;
                    self.record_annotation_token(&raw, span, Some(pending));
                    *index += 1;
                }
                _ => break,
            }
        }
    }

    /// Consume member trivia inside a nested block: doc comments and
    /// annotations are recorded in the extension AST, without attaching them
    /// to a declaration.
    fn consume_member_trivia(&mut self, index: &mut usize, end: usize) {
        let mut discarded = DocumentationBuilder::default();
        self.consume_member_docs(index, end, &mut discarded);
    }

    /// Consume a member starting at `index` whose grammar is unknown: skip its
    /// value or block up to the end of the line.
    fn skip_member(&self, index: usize, end: usize) -> usize {
        let mut cursor = index;
        let mut parens = 0usize;
        let mut brackets = 0usize;
        while cursor < end {
            match self.tokens[cursor].kind {
                TokenKind::Newline if parens == 0 && brackets == 0 => return cursor + 1,
                TokenKind::LBrace if parens == 0 && brackets == 0 => {
                    return match self.matching_brace(cursor, end) {
                        Some(close) => close + 1,
                        None => end,
                    };
                }
                TokenKind::LParen => {
                    parens += 1;
                    cursor += 1;
                }
                TokenKind::RParen => {
                    parens = parens.saturating_sub(1);
                    cursor += 1;
                }
                TokenKind::LBracket => {
                    brackets += 1;
                    cursor += 1;
                }
                TokenKind::RBracket => {
                    brackets = brackets.saturating_sub(1);
                    cursor += 1;
                }
                _ => cursor += 1,
            }
        }
        end
    }

    /// The extent of a top-level extension block when parsing a plain `.lml`
    /// file: the matching closing brace and the byte end, or the end of the
    /// header line when no brace opens.
    fn block_extent(&self, start: usize) -> (usize, usize) {
        let mut index = start + 1;
        while index < self.tokens.len() {
            match &self.tokens[index].kind {
                TokenKind::LBrace => {
                    return match self.matching_brace(index, self.tokens.len()) {
                        Some(close) => (close + 1, self.tokens[close].span.end),
                        None => (self.tokens.len(), self.source.len()),
                    };
                }
                TokenKind::Newline | TokenKind::RBrace => {
                    return (index + 1, self.tokens[index].span.end);
                }
                _ => index += 1,
            }
        }
        (self.tokens.len(), self.source.len())
    }

    fn at_line_start(&self, byte_offset: usize) -> bool {
        let line_start = self.source[..byte_offset]
            .rfind('\n')
            .map(|index| index + 1)
            .unwrap_or(0);
        self.source[line_start..byte_offset]
            .chars()
            .all(char::is_whitespace)
    }

    fn scan_top_level(&mut self) {
        let mut depth = 0usize;
        let mut index = 0usize;
        while index < self.tokens.len() {
            let kind = self.tokens[index].kind.clone();
            match kind {
                TokenKind::LBrace => {
                    depth += 1;
                    index += 1;
                }
                TokenKind::RBrace => {
                    depth = depth.saturating_sub(1);
                    index += 1;
                }
                TokenKind::Word(word)
                    if depth == 0
                        && word == "profile"
                        && self.at_line_start(self.tokens[index].span.start) =>
                {
                    self.has_document_profile = true;
                    let keyword_span = self.tokens[index].span;
                    if self.kind == ModelFileKind::Lml {
                        let (next, end_byte) = self.block_extent(index);
                        let span = Span::new(
                            keyword_span.start,
                            end_byte,
                            keyword_span.line,
                            keyword_span.column,
                        );
                        self.extension_in_lml(span, "profile");
                        self.removed_blocks.push((keyword_span.start, end_byte));
                        index = next;
                    } else {
                        let (declaration, next, end_byte) = self.parse_profile_block(index);
                        if let Some(declaration) = declaration {
                            self.extension.profiles.push(declaration);
                        }
                        self.removed_blocks.push((keyword_span.start, end_byte));
                        index = next;
                    }
                }
                TokenKind::Word(word)
                    if depth == 0
                        && word == "region"
                        && self.at_line_start(self.tokens[index].span.start) =>
                {
                    self.has_document_profile = true;
                    let keyword_span = self.tokens[index].span;
                    if self.kind == ModelFileKind::Lml {
                        let (next, end_byte) = self.block_extent(index);
                        let span = Span::new(
                            keyword_span.start,
                            end_byte,
                            keyword_span.line,
                            keyword_span.column,
                        );
                        self.extension_in_lml(span, "region");
                        self.removed_blocks.push((keyword_span.start, end_byte));
                        index = next;
                    } else {
                        let (declaration, next, end_byte) = self.parse_region_block(index);
                        if let Some(declaration) = declaration {
                            self.extension.regions.push(declaration);
                        }
                        self.removed_blocks.push((keyword_span.start, end_byte));
                        index = next;
                    }
                }
                _ => index += 1,
            }
        }
    }

    /// Scan the LML-level constructs the model declares beyond classes and
    /// attributes: derived slots (`derive: "…"`), named instances
    /// (`instance name { … }`) and transforms (`transform name { … }`).
    ///
    /// The spans of these constructs are blanked out of the LML subset handed
    /// to `lutaml-rs` (keeping every newline and column) so `lutaml-rs` reads
    /// the declarations it knows without misparsing the extensions; the
    /// constructs are attached to the vocabulary by [`crate::lml`].
    fn scan_constructs(&mut self) {
        let mut frames: Vec<ConstructFrame> = Vec::new();
        let mut pending_class: Option<String> = None;
        let mut index = 0usize;
        while index < self.tokens.len() {
            if self.in_removed_block(self.tokens[index].span) {
                index += 1;
                continue;
            }
            let kind = self.tokens[index].kind.clone();
            match kind {
                TokenKind::Newline | TokenKind::Semicolon => {
                    index += 1;
                }
                TokenKind::LBrace => {
                    let frame = pending_class
                        .take()
                        .map(ConstructFrame::Class)
                        .unwrap_or(ConstructFrame::Other);
                    frames.push(frame);
                    index += 1;
                }
                TokenKind::RBrace => {
                    frames.pop();
                    index += 1;
                }
                TokenKind::Word(word) => {
                    if word == "class" || word == "interface" {
                        let mut next = index + 1;
                        while matches!(
                            self.tokens.get(next).map(|token| &token.kind),
                            Some(
                                TokenKind::Newline
                                    | TokenKind::DocComment(_)
                                    | TokenKind::Annotation(_)
                            )
                        ) {
                            next += 1;
                        }
                        if let Some(TokenKind::Word(name)) =
                            self.tokens.get(next).map(|token| &token.kind)
                        {
                            pending_class = Some(name.clone());
                            index = next + 1;
                            continue;
                        }
                    }
                    let member_start = self.at_member_start(index);
                    let in_class = matches!(frames.last(), Some(ConstructFrame::Class(_)));
                    if in_class && member_start && word == "instance" {
                        if let Some(next) = self.parse_instance_decl_at(index) {
                            index = next;
                            continue;
                        }
                    }
                    if in_class && member_start && word == "attribute" {
                        if let Some(next) = self.parse_derived_attribute_at(index) {
                            index = next;
                            continue;
                        }
                    }
                    if in_class
                        && member_start
                        && !is_class_member_keyword(&word)
                        && self.next_is_colon_within_line(index + 1)
                    {
                        if let Some(next) = self.parse_derived_shorthand_at(index) {
                            index = next;
                            continue;
                        }
                    }
                    if !in_class
                        && matches!(frames.last(), None | Some(ConstructFrame::Other))
                        && word == "transform"
                        && self.at_line_start(self.tokens[index].span.start)
                    {
                        if let Some(next) = self.parse_transform_at(index) {
                            index = next;
                            continue;
                        }
                    }
                    index += 1;
                }
                _ => index += 1,
            }
        }
    }

    fn at_member_start(&self, index: usize) -> bool {
        index == 0
            || matches!(
                self.tokens[index - 1].kind,
                TokenKind::Newline | TokenKind::LBrace | TokenKind::RBrace | TokenKind::Semicolon
            )
    }

    fn next_is_colon_within_line(&self, mut index: usize) -> bool {
        while let Some(token) = self.tokens.get(index) {
            match token.kind {
                TokenKind::Newline => return false,
                TokenKind::Colon => return true,
                _ => index += 1,
            }
        }
        false
    }

    /// The index after the member declaration starting at `start` whose
    /// braces, brackets and parentheses are balanced, or the end of the
    /// source. A declaration ends at a newline outside any nested block.
    fn member_declaration_end(&self, start: usize) -> usize {
        let mut index = start;
        let mut braces = 0usize;
        let mut brackets = 0usize;
        let mut parens = 0usize;
        while index < self.tokens.len() {
            match self.tokens[index].kind {
                TokenKind::LBrace => braces += 1,
                TokenKind::RBrace => {
                    if braces == 0 {
                        return index;
                    }
                    braces -= 1;
                }
                TokenKind::LBracket => brackets += 1,
                TokenKind::RBracket => brackets = brackets.saturating_sub(1),
                TokenKind::LParen => parens += 1,
                TokenKind::RParen => parens = parens.saturating_sub(1),
                TokenKind::Newline if braces == 0 && brackets == 0 && parens == 0 => {
                    return index;
                }
                _ => {}
            }
            index += 1;
        }
        index
    }

    /// Parse an `attribute name, Type { … derive: "…" … }` declaration at
    /// `start`; when it declares a derive option, record the derived slot
    /// and blank the option out of the LML text.
    fn parse_derived_attribute_at(&mut self, start: usize) -> Option<usize> {
        let mut name_index = start + 1;
        while matches!(
            self.tokens.get(name_index).map(|token| &token.kind),
            Some(TokenKind::Newline)
        ) {
            name_index += 1;
        }
        let TokenKind::Word(name) = self.tokens.get(name_index)?.kind.clone() else {
            return None;
        };
        let end = self.member_declaration_end(start);
        if let Some((expression, span)) = self.derive_expression_in(name_index + 1, end) {
            if let Some(class_name) = self.class_before_member(start) {
                self.constructs.derived_slots.push(DerivedSlotDecl {
                    class_name,
                    attribute: name,
                    expression,
                    span,
                });
                self.construct_spans.push((span.start, span.end));
            }
        }
        Some(self.advance_after_member(end))
    }

    /// Parse a shorthand attribute declaration (`aspect: number derive: "…"`)
    /// at `start`; when it declares a derive option, record the derived slot
    /// and blank the option out of the LML text.
    fn parse_derived_shorthand_at(&mut self, start: usize) -> Option<usize> {
        let TokenKind::Word(name) = self.tokens[start].kind.clone() else {
            return None;
        };
        let end = self.member_declaration_end(start);
        if let Some((expression, span)) = self.derive_expression_in(start + 1, end) {
            if let Some(class_name) = self.class_before_member(start) {
                self.constructs.derived_slots.push(DerivedSlotDecl {
                    class_name,
                    attribute: name,
                    expression,
                    span,
                });
                self.construct_spans.push((span.start, span.end));
            }
        }
        Some(self.advance_after_member(end))
    }

    fn advance_after_member(&self, end: usize) -> usize {
        match self.tokens.get(end).map(|token| &token.kind) {
            Some(TokenKind::Newline) => end + 1,
            Some(_) => end,
            None => end,
        }
    }

    fn derive_expression_in(
        &self,
        start: usize,
        end: usize,
    ) -> Option<(String, crate::core::Span)> {
        let mut index = start;
        while index < end {
            let TokenKind::Word(word) = &self.tokens[index].kind else {
                index += 1;
                continue;
            };
            if word != "derive" {
                index += 1;
                continue;
            }
            let mut next = index + 1;
            while matches!(
                self.tokens.get(next).map(|token| &token.kind),
                Some(TokenKind::Newline)
            ) {
                next += 1;
            }
            if !matches!(
                self.tokens.get(next).map(|token| &token.kind),
                Some(TokenKind::Colon | TokenKind::Equals)
            ) {
                index += 1;
                continue;
            }
            next += 1;
            while matches!(
                self.tokens.get(next).map(|token| &token.kind),
                Some(TokenKind::Newline)
            ) {
                next += 1;
            }
            let value_token = self.tokens.get(next)?;
            let (expression, last) = match &value_token.kind {
                TokenKind::Str { value, .. } => (value.clone(), next),
                TokenKind::Word(value) => (value.clone(), next),
                _ => {
                    let last = (next..end)
                        .rev()
                        .find(|position| !matches!(self.tokens[*position].kind, TokenKind::Newline))
                        .unwrap_or(next);
                    let text = self.source
                        [self.tokens[next].span.start..self.tokens[last].span.end]
                        .trim()
                        .to_string();
                    (text, last)
                }
            };
            if expression.is_empty() {
                return None;
            }
            let span = crate::core::Span::new(
                self.tokens[index].span.start,
                self.tokens[last].span.end,
                self.tokens[index].span.line,
                self.tokens[index].span.column,
            );
            return Some((expression, span));
        }
        None
    }

    fn parse_instance_decl_at(&mut self, start: usize) -> Option<usize> {
        let mut index = start + 1;
        while matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Newline)
        ) {
            index += 1;
        }
        let TokenKind::Word(name) = self.tokens.get(index)?.kind.clone() else {
            return None;
        };
        index += 1;
        while matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Newline)
        ) {
            index += 1;
        }
        if matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Colon | TokenKind::Equals)
        ) {
            index += 1;
            while matches!(
                self.tokens.get(index).map(|token| &token.kind),
                Some(TokenKind::Newline)
            ) {
                index += 1;
            }
        }
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBrace)
        ) {
            return None;
        }
        let open = index;
        let close = match self.matching_brace(open, self.tokens.len()) {
            Some(close) => close,
            None => {
                let span = self.tokens[start].span;
                self.malformed(span, format!("the named instance `{name}` is not closed"));
                return Some(self.tokens.len());
            }
        };
        let slots = self.parse_assignments(open + 1, close);
        let class_name = self.class_before_member(start)?;
        let span = crate::core::Span::new(
            self.tokens[start].span.start,
            self.tokens[close].span.end,
            self.tokens[start].span.line,
            self.tokens[start].span.column,
        );
        self.constructs.instances.push(NamedInstanceDecl {
            class_name,
            name,
            slots,
            span,
        });
        self.construct_spans.push((span.start, span.end));
        Some(close + 1)
    }

    /// The name of the class whose body contains `start`: scan the header
    /// declarations and braces up to `start`.
    fn class_before_member(&self, start: usize) -> Option<String> {
        let mut stack: Vec<Option<String>> = Vec::new();
        let mut pending_class: Option<String> = None;
        let mut index = 0usize;
        while index < start {
            if self.in_removed_block(self.tokens[index].span) {
                index += 1;
                continue;
            }
            match &self.tokens[index].kind {
                TokenKind::Word(word) if word == "class" || word == "interface" => {
                    let mut next = index + 1;
                    while matches!(
                        self.tokens.get(next).map(|token| &token.kind),
                        Some(
                            TokenKind::Newline
                                | TokenKind::DocComment(_)
                                | TokenKind::Annotation(_)
                        )
                    ) {
                        next += 1;
                    }
                    if let Some(TokenKind::Word(name)) =
                        self.tokens.get(next).map(|token| &token.kind)
                    {
                        pending_class = Some(name.clone());
                        index = next + 1;
                        continue;
                    }
                }
                TokenKind::LBrace => {
                    stack.push(pending_class.take());
                }
                TokenKind::RBrace => {
                    stack.pop();
                }
                _ => {}
            }
            index += 1;
        }
        stack.into_iter().rev().flatten().next()
    }

    fn parse_assignments(&self, start: usize, end: usize) -> BTreeMap<String, crate::core::Value> {
        let mut slots = BTreeMap::new();
        let mut index = start;
        while index < end {
            match &self.tokens[index].kind {
                TokenKind::Newline | TokenKind::Comma | TokenKind::Semicolon => {
                    index += 1;
                    continue;
                }
                TokenKind::Word(key) => {
                    let key = key.clone();
                    index += 1;
                    while matches!(
                        self.tokens.get(index).map(|token| &token.kind),
                        Some(TokenKind::Newline)
                    ) {
                        index += 1;
                    }
                    if !matches!(
                        self.tokens.get(index).map(|token| &token.kind),
                        Some(TokenKind::Colon | TokenKind::Equals)
                    ) {
                        continue;
                    }
                    index += 1;
                    while matches!(
                        self.tokens.get(index).map(|token| &token.kind),
                        Some(TokenKind::Newline)
                    ) {
                        index += 1;
                    }
                    if index < end {
                        let (value, next) = self.value_at(index, end);
                        slots.insert(key, value);
                        index = next;
                    }
                }
                _ => index += 1,
            }
        }
        slots
    }

    fn value_at(&self, index: usize, end: usize) -> (crate::core::Value, usize) {
        let Some(token) = self.tokens.get(index) else {
            return (crate::core::Value::Nil, index);
        };
        match &token.kind {
            TokenKind::Str { value, .. } => (crate::core::Value::Text(value.clone()), index + 1),
            TokenKind::Word(word) => {
                let value = if word == "true" {
                    crate::core::Value::Boolean(true)
                } else if word == "false" {
                    crate::core::Value::Boolean(false)
                } else if let Ok(number) = word.parse::<f64>() {
                    crate::core::Value::Number(number)
                } else {
                    crate::core::Value::Text(word.clone())
                };
                (value, index + 1)
            }
            TokenKind::LBracket => {
                let mut items = Vec::new();
                let mut cursor = index + 1;
                while cursor < end {
                    match &self.tokens[cursor].kind {
                        TokenKind::RBracket => {
                            cursor += 1;
                            break;
                        }
                        TokenKind::Comma | TokenKind::Newline => cursor += 1,
                        _ => {
                            let (value, next) = self.value_at(cursor, end);
                            items.push(value);
                            cursor = next.max(cursor + 1);
                        }
                    }
                }
                (crate::core::Value::List(items), cursor)
            }
            TokenKind::LBrace => {
                let mut map = BTreeMap::new();
                let mut cursor = index + 1;
                while cursor < end {
                    match &self.tokens[cursor].kind {
                        TokenKind::RBrace => {
                            cursor += 1;
                            break;
                        }
                        TokenKind::Newline | TokenKind::Comma => cursor += 1,
                        TokenKind::Word(key) => {
                            let key = key.clone();
                            cursor += 1;
                            if matches!(
                                self.tokens.get(cursor).map(|token| &token.kind),
                                Some(TokenKind::Colon | TokenKind::Equals)
                            ) {
                                cursor += 1;
                                let (value, next) = self.value_at(cursor, end);
                                map.insert(key, value);
                                cursor = next.max(cursor + 1);
                            }
                        }
                        _ => cursor += 1,
                    }
                }
                (crate::core::Value::Map(map), cursor)
            }
            _ => (crate::core::Value::Nil, index + 1),
        }
    }

    fn parse_transform_at(&mut self, start: usize) -> Option<usize> {
        let mut index = start + 1;
        while matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Newline)
        ) {
            index += 1;
        }
        let Some(TokenKind::Word(name)) = self.tokens.get(index).map(|token| &token.kind) else {
            let span = self.tokens[start].span;
            self.malformed(span, "a `transform` declaration requires a name");
            let end = self.member_declaration_end(start);
            return Some(self.skip_line(end).min(self.tokens.len()));
        };
        let name = name.clone();
        let name_index = index;
        index += 1;
        if matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBrace)
        ) {
            let open = index;
            let close = match self.matching_brace(open, self.tokens.len()) {
                Some(close) => close,
                None => {
                    let span = self.tokens[start].span;
                    self.malformed(span, format!("the transform `{name}` is not closed"));
                    return Some(self.tokens.len());
                }
            };
            let body = self.parse_transform_body(open + 1, close);
            let span = crate::core::Span::new(
                self.tokens[start].span.start,
                self.tokens[close].span.end,
                self.tokens[start].span.line,
                self.tokens[start].span.column,
            );
            self.constructs.transforms.push(TransformDecl {
                name,
                from: body.from,
                to: body.to,
                mappings: body.mappings,
                from_version: body.from_version,
                to_version: body.to_version,
                span,
            });
            self.construct_spans.push((span.start, span.end));
            Some(close + 1)
        } else {
            // A bare transform declaration named after the models it carries
            // an instance between: `transform rice-to-relaton`.
            let line_end = self
                .tokens
                .get(name_index + 1)
                .filter(|token| matches!(token.kind, TokenKind::Newline))
                .map(|token| token.span.start)
                .unwrap_or(self.tokens[name_index].span.end);
            let span = crate::core::Span::new(
                self.tokens[start].span.start,
                line_end,
                self.tokens[start].span.line,
                self.tokens[start].span.column,
            );
            self.constructs.transforms.push(TransformDecl {
                name,
                from: None,
                to: None,
                mappings: Vec::new(),
                from_version: None,
                to_version: None,
                span,
            });
            self.construct_spans.push((span.start, span.end));
            Some(name_index + 1)
        }
    }

    fn parse_transform_body(&mut self, start: usize, end: usize) -> ParsedTransformBody {
        let mut from = None;
        let mut to = None;
        let mut from_version = None;
        let mut to_version = None;
        let mut mappings = Vec::new();
        let mut index = start;
        while index < end {
            match &self.tokens[index].kind {
                TokenKind::Newline | TokenKind::Comma | TokenKind::Semicolon => {
                    index += 1;
                    continue;
                }
                TokenKind::Word(key) => {
                    let key = key.clone();
                    let key_span = self.tokens[index].span;
                    index += 1;
                    if !matches!(
                        self.tokens.get(index).map(|token| &token.kind),
                        Some(TokenKind::Colon | TokenKind::Equals)
                    ) {
                        // Skip the rest of the line.
                        while index < end && !matches!(self.tokens[index].kind, TokenKind::Newline)
                        {
                            index += 1;
                        }
                        continue;
                    }
                    index += 1;
                    while matches!(
                        self.tokens.get(index).map(|token| &token.kind),
                        Some(TokenKind::Newline)
                    ) {
                        index += 1;
                    }
                    if matches!(
                        self.tokens.get(index).map(|token| &token.kind),
                        Some(TokenKind::Equals)
                    ) {
                        index += 1;
                    }
                    while matches!(
                        self.tokens.get(index).map(|token| &token.kind),
                        Some(TokenKind::Newline)
                    ) {
                        index += 1;
                    }
                    let Some(value_token) = self.tokens.get(index) else {
                        break;
                    };
                    let value_start = value_token.span.start;
                    let mut line_last = index;
                    while line_last + 1 < end
                        && !matches!(self.tokens[line_last + 1].kind, TokenKind::Newline)
                    {
                        line_last += 1;
                    }
                    let last_end = self.tokens[line_last].span.end;
                    let line_text = self.source[value_start..last_end].trim().to_string();
                    match key.as_str() {
                        "from" | "source" => {
                            let value = match &value_token.kind {
                                TokenKind::Str { value, .. } => value.clone(),
                                TokenKind::Word(word) => word.clone(),
                                _ => line_text.clone(),
                            };
                            from = Some(value);
                        }
                        "to" | "target" => {
                            let value = match &value_token.kind {
                                TokenKind::Str { value, .. } => value.clone(),
                                TokenKind::Word(word) => word.clone(),
                                _ => line_text.clone(),
                            };
                            to = Some(value);
                        }
                        "from-version" | "from_version" | "source-version" | "source_version"
                        | "version-from" => {
                            from_version =
                                Some(transform_version_value(&value_token.kind, &line_text));
                        }
                        "to-version" | "to_version" | "target-version" | "target_version"
                        | "version-to" => {
                            to_version =
                                Some(transform_version_value(&value_token.kind, &line_text));
                        }
                        _ => {
                            let expression = match &value_token.kind {
                                TokenKind::Str { value, .. } if line_last == index => value.clone(),
                                _ => line_text
                                    .trim()
                                    .strip_prefix('=')
                                    .unwrap_or(line_text.trim())
                                    .trim()
                                    .to_string(),
                            };
                            if expression.is_empty() {
                                self.malformed(
                                    key_span,
                                    format!("the transform mapping `{key}` has no expression"),
                                );
                            } else {
                                mappings.push(TransformMappingDecl {
                                    slot: key,
                                    expression,
                                    span: crate::core::Span::new(
                                        key_span.start,
                                        last_end,
                                        key_span.line,
                                        key_span.column,
                                    ),
                                });
                            }
                        }
                    }
                    // Advance to the end of the line.
                    index = line_last + 1;
                    while index < end && !matches!(self.tokens[index].kind, TokenKind::Newline) {
                        index += 1;
                    }
                }
                _ => index += 1,
            }
        }
        ParsedTransformBody {
            from,
            to,
            mappings,
            from_version,
            to_version,
        }
    }

    fn scan_documentation(&mut self) {
        let mut frames: Vec<DocFrame> = Vec::new();
        let mut pending = DocumentationBuilder::default();
        let mut pending_frame: Option<DocFrame> = None;
        let mut newline_after_pending_frame = false;
        let mut last_was_newline = false;
        let mut index = 0usize;
        let mut saw_block = false;
        while index < self.tokens.len() {
            let token = &self.tokens[index];
            if self.in_removed_block(token.span) {
                saw_block = true;
                index += 1;
                continue;
            }
            if saw_block {
                saw_block = false;
                pending = DocumentationBuilder::default();
            }
            let is_newline = matches!(token.kind, TokenKind::Newline);
            if !is_newline {
                if newline_after_pending_frame && !matches!(token.kind, TokenKind::LBrace) {
                    pending_frame = None;
                }
                newline_after_pending_frame = false;
                if !matches!(
                    token.kind,
                    TokenKind::DocComment(_) | TokenKind::Annotation(_)
                ) {
                    last_was_newline = false;
                }
            }
            match token.kind.clone() {
                TokenKind::Newline => {
                    if last_was_newline && !pending.is_empty() {
                        if self.kind == ModelFileKind::Selm {
                            if let Some(span) = pending.first_span() {
                                self.malformed(
                                    span,
                                    "a documentation comment or annotation is not attached to a declaration",
                                );
                            }
                        }
                        pending = DocumentationBuilder::default();
                    }
                    last_was_newline = true;
                    if pending_frame.is_some() {
                        newline_after_pending_frame = true;
                    }
                    index += 1;
                    continue;
                }
                TokenKind::DocComment(text) => {
                    let span = token.span;
                    if self.kind == ModelFileKind::Lml {
                        self.extension_in_lml(span, "///");
                    } else {
                        last_was_newline = false;
                        self.record_doc_comment(&text, span);
                        pending.push_doc(text, span);
                    }
                }
                TokenKind::Annotation(raw) => {
                    let span = token.span;
                    if self.kind == ModelFileKind::Lml {
                        let name = raw
                            .split(|character: char| character == ':' || character.is_whitespace())
                            .next()
                            .unwrap_or("");
                        let construct = format!("@{name}");
                        self.extension_in_lml(span, &construct);
                    } else {
                        last_was_newline = false;
                        self.annotation_spans.push(span);
                        self.record_annotation_token(&raw, span, Some(&mut pending));
                    }
                }
                TokenKind::Word(word) => {
                    let frame = frames.last().cloned();
                    match word.as_str() {
                        "class"
                            if matches!(
                                frame,
                                None | Some(DocFrame::Container) | Some(DocFrame::Class(_))
                            ) =>
                        {
                            if let Some((name, next)) = self.read_declared_name(index + 1) {
                                let docs = pending.take();
                                if !docs.is_empty() {
                                    self.documentation.classes.insert(name.clone(), docs);
                                }
                                pending_frame = Some(DocFrame::Class(name));
                                index = next;
                                continue;
                            }
                        }
                        "enum"
                            if matches!(
                                frame,
                                None | Some(DocFrame::Container) | Some(DocFrame::Class(_))
                            ) =>
                        {
                            if let Some((name, next)) = self.read_declared_name(index + 1) {
                                let docs = pending.take();
                                if !docs.is_empty() {
                                    self.documentation
                                        .enums
                                        .entry(name.clone())
                                        .or_default()
                                        .documentation = docs;
                                }
                                pending_frame = Some(DocFrame::Enum(name));
                                index = next;
                                continue;
                            }
                        }
                        "attribute" if matches!(frame, Some(DocFrame::Class(_))) => {
                            if let Some((name, next)) = self.read_declared_name(index + 1) {
                                let class = match &frame {
                                    Some(DocFrame::Class(class)) => class.clone(),
                                    _ => unreachable!("the guard checked the frame is a class"),
                                };
                                let docs = pending.take();
                                if !docs.is_empty() {
                                    self.documentation
                                        .attributes
                                        .entry(class)
                                        .or_default()
                                        .insert(name, docs);
                                }
                                pending_frame = Some(DocFrame::Attribute);
                                index = next;
                                continue;
                            }
                        }
                        "value" if matches!(frame, Some(DocFrame::Enum(_))) => {
                            if let Some((name, next)) = self.read_declared_name(index + 1) {
                                let enum_name = match &frame {
                                    Some(DocFrame::Enum(enum_name)) => enum_name.clone(),
                                    _ => unreachable!("the guard checked the frame is an enum"),
                                };
                                let docs = pending.take();
                                if !docs.is_empty() {
                                    self.documentation
                                        .enums
                                        .entry(enum_name)
                                        .or_default()
                                        .values
                                        .insert(name, docs);
                                }
                                pending_frame = Some(DocFrame::Other);
                                index = next;
                                continue;
                            }
                        }
                        "models" | "package" => {
                            if !pending.is_empty() {
                                pending = DocumentationBuilder::default();
                            }
                            pending_frame = Some(DocFrame::Container);
                        }
                        "profile" | "mapping" | "namespace" | "data_type" | "datatype"
                        | "primitive" | "diagram" | "association" | "operation" | "constraint"
                        | "definition" | "from_table" => {
                            if !pending.is_empty() {
                                pending = DocumentationBuilder::default();
                            }
                            if matches!(
                                word.as_str(),
                                "profile"
                                    | "mapping"
                                    | "namespace"
                                    | "data_type"
                                    | "datatype"
                                    | "primitive"
                                    | "diagram"
                                    | "association"
                            ) {
                                pending_frame = Some(DocFrame::Other);
                            }
                        }
                        _ => match frame {
                            Some(DocFrame::Class(class)) => {
                                if self.next_is_colon(index + 1) {
                                    let docs = pending.take();
                                    if !docs.is_empty() {
                                        self.documentation
                                            .attributes
                                            .entry(class)
                                            .or_default()
                                            .insert(word.clone(), docs);
                                    }
                                    pending_frame = Some(DocFrame::Attribute);
                                } else if !pending.is_empty() {
                                    pending = DocumentationBuilder::default();
                                }
                            }
                            Some(DocFrame::Enum(enum_name)) => {
                                if !is_enum_block_keyword(&word) {
                                    let docs = pending.take();
                                    if !docs.is_empty() {
                                        self.documentation
                                            .enums
                                            .entry(enum_name)
                                            .or_default()
                                            .values
                                            .insert(word.clone(), docs);
                                    }
                                } else if !pending.is_empty() {
                                    pending = DocumentationBuilder::default();
                                }
                            }
                            _ => {
                                if !pending.is_empty() {
                                    pending = DocumentationBuilder::default();
                                }
                            }
                        },
                    }
                }
                TokenKind::LBrace => {
                    frames.push(pending_frame.take().unwrap_or(DocFrame::Other));
                }
                TokenKind::RBrace => {
                    frames.pop();
                    pending_frame = None;
                    if !pending.is_empty() {
                        if self.kind == ModelFileKind::Selm {
                            if let Some(span) = pending.first_span() {
                                self.malformed(
                                    span,
                                    "a documentation comment or annotation is not attached to a declaration",
                                );
                            }
                        }
                        pending = DocumentationBuilder::default();
                    }
                }
                TokenKind::Semicolon => {
                    pending_frame = None;
                }
                TokenKind::Str { .. }
                | TokenKind::LBracket
                | TokenKind::RBracket
                | TokenKind::LParen
                | TokenKind::RParen
                | TokenKind::Colon
                | TokenKind::Comma
                | TokenKind::Arrow
                | TokenKind::Equals
                | TokenKind::Other(_) => {}
            }
            index += 1;
        }
        if self.kind == ModelFileKind::Selm && !pending.is_empty() {
            if let Some(span) = pending.first_span() {
                self.malformed(
                    span,
                    "a documentation comment or annotation is not attached to a declaration",
                );
            }
        }
    }

    fn in_removed_block(&self, span: Span) -> bool {
        self.removed_blocks
            .iter()
            .chain(self.construct_spans.iter())
            .any(|(start, end)| span.start >= *start && span.end <= *end)
    }

    fn read_declared_name(&self, mut index: usize) -> Option<(String, usize)> {
        while index < self.tokens.len() {
            match &self.tokens[index].kind {
                TokenKind::Word(name) => return Some((name.clone(), index + 1)),
                TokenKind::Newline
                | TokenKind::DocComment(_)
                | TokenKind::Annotation(_)
                | TokenKind::Other(_) => index += 1,
                _ => return None,
            }
        }
        None
    }

    fn next_is_colon(&self, mut index: usize) -> bool {
        while index < self.tokens.len() {
            match &self.tokens[index].kind {
                TokenKind::Newline => index += 1,
                TokenKind::Colon => return true,
                _ => return false,
            }
        }
        false
    }

    fn parse_profile_block(&mut self, start: usize) -> (Option<ProfileDecl>, usize, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = start + 1;
        index = self.skip_newlines(index, self.tokens.len());
        let Some(name) = self.word_at(index).map(str::to_string) else {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, "a `profile` declaration requires a name");
            let next = self.skip_line(index);
            let end_byte = self
                .span_at(next.saturating_sub(1))
                .map(|span| span.end)
                .unwrap_or(keyword_span.end);
            return (None, next, end_byte);
        };
        index += 1;
        index = self.skip_newlines(index, self.tokens.len());
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBrace)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!("`profile {name}` must open a block with `{{`"),
            );
            let next = self.skip_line(index);
            let end_byte = self
                .span_at(next.saturating_sub(1))
                .map(|span| span.end)
                .unwrap_or(keyword_span.end);
            return (None, next, end_byte);
        }
        let brace_index = index;
        let (close_index, next, end_byte) =
            match self.matching_brace(brace_index, self.tokens.len()) {
                Some(close) => (close, close + 1, self.tokens[close].span.end),
                None => {
                    let span = Span::new(
                        keyword_span.start,
                        self.source.len(),
                        keyword_span.line,
                        keyword_span.column,
                    );
                    self.malformed(span, format!("unterminated `profile {name}` block"));
                    (self.tokens.len(), self.tokens.len(), self.source.len())
                }
            };
        let mut declaration = self.parse_profile_body(&name, brace_index + 1, close_index);
        declaration.name = name;
        declaration.span = Span::new(
            keyword_span.start,
            end_byte,
            keyword_span.line,
            keyword_span.column,
        );
        (Some(declaration), next, end_byte)
    }

    fn parse_profile_body(&mut self, name: &str, start: usize, end: usize) -> ProfileDecl {
        let mut declaration = ProfileDecl {
            name: name.to_string(),
            ..ProfileDecl::default()
        };
        let mut index = start;
        let mut pending = DocumentationBuilder::default();
        while index < end {
            self.consume_member_docs(&mut index, end, &mut pending);
            if index >= end {
                break;
            }
            let token = self.tokens[index].clone();
            let word = match token.kind {
                TokenKind::Word(ref word) => word.clone(),
                _ => {
                    self.malformed(
                        token.span,
                        format!("invalid member line in `profile {name}`"),
                    );
                    index = self.skip_member(index, end);
                    continue;
                }
            };
            let docs = pending.take();
            match word.as_str() {
                "projection" => {
                    let (member, next) = self.parse_projection(index, end, docs);
                    if let Some(member) = member {
                        declaration.projections.push(member);
                    }
                    index = next;
                }
                "class" => {
                    let (member, next) = self.parse_profile_class(index, end, docs, name);
                    if let Some(member) = member {
                        declaration.classes.push(member);
                    }
                    index = next;
                }
                "fn" => {
                    let (member, next) = self.parse_function(index, end, docs);
                    if let Some(member) = member {
                        declaration.functions.push(member);
                    }
                    index = next;
                }
                "template" => {
                    let (member, next) = self.parse_template(index, end, docs);
                    if let Some(member) = member {
                        declaration.templates.push(member);
                    }
                    index = next;
                }
                "view" => {
                    let (member, next) = self.parse_view(index, end, docs);
                    if let Some(member) = member {
                        declaration.views.push(member);
                    }
                    index = next;
                }
                "assert" => {
                    let (member, next) = self.parse_assert(index, end, docs);
                    if let Some(member) = member {
                        declaration.assertions.push(member);
                    }
                    index = next;
                }
                "surface" => {
                    let (member, next) = self.parse_surface(index, end, docs);
                    if let Some(member) = member {
                        declaration.surfaces.push(member);
                    }
                    index = next;
                }
                "config" => {
                    let (member, next) = self.parse_config(index, end, docs);
                    if let Some(member) = member {
                        match &mut declaration.config {
                            Some(config) => config.options.extend(member.options),
                            None => declaration.config = Some(member),
                        }
                    }
                    index = next;
                }
                "meta" => {
                    let (member, next) = self.parse_meta(index, end, docs);
                    if let Some(member) = member {
                        match &mut declaration.meta {
                            Some(meta) => meta.slots.extend(member.slots),
                            None => declaration.meta = Some(member),
                        }
                    }
                    index = next;
                }
                "shorthand" => {
                    let (member, next) = self.parse_shorthand(index, end, docs);
                    if let Some(member) = member {
                        declaration.shorthands.push(member);
                    }
                    index = next;
                }
                other => {
                    self.unknown_member(token.span, other, &format!("the `profile {name}` block"));
                    index = self.skip_member(index, end);
                }
            }
        }
        if let Some(span) = pending.first_span() {
            self.malformed(
                span,
                format!(
                    "a documentation comment or annotation in `profile {name}` is not attached to a declaration"
                ),
            );
        }
        declaration
    }

    fn parse_projection(
        &mut self,
        start: usize,
        end: usize,
        docs: Documentation,
    ) -> (Option<ProjectionDecl>, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = self.skip_newlines(start + 1, end);
        let Some(name) = self.word_at(index).map(str::to_string) else {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, "a `projection` declaration requires a name");
            return (None, self.skip_member(start, end));
        };
        index += 1;
        index = self.skip_newlines(index, end);
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBrace)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!("`projection {name}` must open a block with `{{`"),
            );
            return (None, self.skip_member(index, end));
        }
        let brace_index = index;
        let (close_index, next, end_byte) = match self.matching_brace(brace_index, end) {
            Some(close) => (close, close + 1, self.tokens[close].span.end),
            None => {
                self.malformed(
                    keyword_span,
                    format!("unterminated `projection {name}` block"),
                );
                (end, end, self.block_end_byte(None, end))
            }
        };
        let mut target: Option<String> = None;
        let mut inner = brace_index + 1;
        while inner < close_index {
            self.consume_member_trivia(&mut inner, close_index);
            if inner >= close_index {
                break;
            }
            let token = self.tokens[inner].clone();
            match &token.kind {
                TokenKind::Word(key) if key == "target" => {
                    let mut cursor = inner + 1;
                    if !matches!(
                        self.tokens.get(cursor).map(|token| &token.kind),
                        Some(TokenKind::Colon)
                    ) {
                        let span = self.span_at(cursor).unwrap_or(token.span);
                        self.malformed(
                            span,
                            format!("invalid member line in `projection {name}`: expected `target: <name>`"),
                        );
                        inner = self.skip_member(inner, close_index);
                        continue;
                    }
                    cursor += 1;
                    match self.tokens.get(cursor).map(|token| token.kind.clone()) {
                        Some(TokenKind::Str {
                            value,
                            terminated: true,
                        }) => {
                            target = Some(value);
                            inner = cursor + 1;
                        }
                        Some(TokenKind::Word(value)) => {
                            target = Some(value);
                            inner = cursor + 1;
                        }
                        Some(TokenKind::Str {
                            terminated: false, ..
                        }) => {
                            let span = self.tokens[cursor].span;
                            self.malformed(
                                span,
                                format!("unbalanced quote in the target of `projection {name}`"),
                            );
                            inner = cursor + 1;
                        }
                        _ => {
                            let span = self.span_at(cursor).unwrap_or(token.span);
                            self.malformed(
                                span,
                                format!("`projection {name}` declares no target value"),
                            );
                            inner = self.skip_member(inner, close_index);
                        }
                    }
                }
                TokenKind::Word(key) => {
                    self.unknown_member(token.span, key, &format!("the `projection {name}` block"));
                    inner = self.skip_member(inner, close_index);
                }
                _ => {
                    self.malformed(
                        token.span,
                        format!("invalid member line in `projection {name}`"),
                    );
                    inner = self.skip_member(inner, close_index);
                }
            }
        }
        let Some(target) = target else {
            self.malformed(
                keyword_span,
                format!("`projection {name}` declares no target"),
            );
            return (None, next);
        };
        (
            Some(ProjectionDecl {
                name,
                target,
                span: Span::new(
                    keyword_span.start,
                    end_byte,
                    keyword_span.line,
                    keyword_span.column,
                ),
                documentation: docs,
            }),
            next,
        )
    }

    fn parse_profile_class(
        &mut self,
        start: usize,
        end: usize,
        docs: Documentation,
        profile_name: &str,
    ) -> (Option<ProfileClassDecl>, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = self.skip_newlines(start + 1, end);
        let Some(name) = self.word_at(index).map(str::to_string) else {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, "a profile `class` declaration requires a name");
            return (None, self.skip_member(start, end));
        };
        index += 1;
        index = self.skip_newlines(index, end);
        let mut parent = None;
        if matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Other('<'))
        ) {
            index += 1;
            index = self.skip_newlines(index, end);
            let Some(parent_name) = self.word_at(index).map(str::to_string) else {
                let span = self.span_at(index).unwrap_or(keyword_span);
                self.malformed(
                    span,
                    format!("profile class `{name}` declares no parent after `<`"),
                );
                return (None, self.skip_member(index, end));
            };
            parent = Some(parent_name);
            index += 1;
            index = self.skip_newlines(index, end);
        }
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBrace)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!("profile class `{name}` must open a block with `{{`"),
            );
            return (None, self.skip_member(index, end));
        }
        let brace_index = index;
        let (close_index, next, end_byte) = match self.matching_brace(brace_index, end) {
            Some(close) => (close, close + 1, self.tokens[close].span.end),
            None => {
                self.malformed(
                    keyword_span,
                    format!("unterminated profile class `{name}` block"),
                );
                (end, end, self.block_end_byte(None, end))
            }
        };
        let mut role = None;
        let mut content = None;
        let mut kind = None;
        let mut nature = None;
        let mut layer = None;
        let mut acyclic = None;
        let mut attributes = BTreeMap::new();
        let mut inner = brace_index + 1;
        while inner < close_index {
            self.consume_member_trivia(&mut inner, close_index);
            if inner >= close_index {
                break;
            }
            let token = self.tokens[inner].clone();
            let key = match &token.kind {
                TokenKind::Word(key) => key.clone(),
                _ => {
                    self.malformed(
                        token.span,
                        format!("invalid member line in profile class `{name}`"),
                    );
                    inner = self.skip_member(inner, close_index);
                    continue;
                }
            };
            match key.as_str() {
                "role" => {
                    let (member, next_inner) = self.parse_role(inner, close_index, &name);
                    if let Some(member) = member {
                        role = Some(member);
                    }
                    inner = next_inner;
                }
                "content" => {
                    let (member, next_inner) = self.parse_content(inner, close_index, &name);
                    if let Some(member) = member {
                        content = Some(member);
                    }
                    inner = next_inner;
                }
                "kind" => {
                    let (values, next_inner) =
                        self.parse_enum_member(inner, close_index, &name, "kind");
                    if let Some(values) = values {
                        kind = Some(values);
                    }
                    inner = next_inner;
                }
                "nature" => {
                    let (values, next_inner) =
                        self.parse_enum_member(inner, close_index, &name, "nature");
                    if let Some(values) = values {
                        nature = Some(values);
                    }
                    inner = next_inner;
                }
                "layer" => {
                    let (values, next_inner) =
                        self.parse_enum_member(inner, close_index, &name, "layer");
                    if let Some(values) = values {
                        layer = Some(values);
                    }
                    inner = next_inner;
                }
                "acyclic" => {
                    let (slots, next_inner) = self.parse_acyclic(inner, close_index, &name);
                    if let Some(slots) = slots {
                        acyclic = Some(slots);
                    }
                    inner = next_inner;
                }
                other => {
                    let profile_context = profile_name.to_ascii_lowercase().contains("annotation")
                        || profile_name.to_ascii_lowercase().contains("cham");
                    let annotation_profile = profile_context
                        || parent.as_deref().is_some_and(|parent| {
                            parent.to_ascii_lowercase().contains("annotation")
                        });
                    if annotation_profile {
                        let (attribute, next_inner) =
                            self.parse_profile_attribute(inner, close_index, &name);
                        if let Some((key, value)) = attribute {
                            attributes.insert(key, value);
                        }
                        inner = next_inner;
                    } else {
                        self.unknown_member(
                            token.span,
                            other,
                            &format!("the profile class `{name}`"),
                        );
                        inner = self.skip_member(inner, close_index);
                    }
                }
            }
        }
        (
            Some(ProfileClassDecl {
                name,
                parent,
                span: Span::new(
                    keyword_span.start,
                    end_byte,
                    keyword_span.line,
                    keyword_span.column,
                ),
                role,
                content,
                kind,
                nature,
                layer,
                acyclic,
                attributes,
                documentation: docs,
            }),
            next,
        )
    }

    /// Parse the `acyclic: [<slot>, …]` member of a profile class (Extension
    /// 1, *Constraints*): the reference slots of the class whose chains the
    /// model forbids to cycle. The slot names are checked against the slots
    /// of the class when the model loads (`SG-Model-004` for a name the class
    /// does not declare).
    fn parse_acyclic(
        &mut self,
        start: usize,
        end: usize,
        class_name: &str,
    ) -> (Option<Vec<String>>, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = start + 1;
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Colon)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!(
                    "invalid member line in profile class `{class_name}`: expected `acyclic: [<slot>, …]`"
                ),
            );
            return (None, self.skip_member(start, end));
        }
        index += 1;
        index = self.skip_newlines(index, end);
        if matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBracket)
        ) {
            let open_span = self.tokens[index].span;
            index += 1;
            let mut slots = Vec::new();
            let mut closed = false;
            while index < end {
                match self.tokens[index].kind.clone() {
                    TokenKind::RBracket => {
                        index += 1;
                        closed = true;
                        break;
                    }
                    TokenKind::Newline | TokenKind::Comma | TokenKind::Semicolon => index += 1,
                    TokenKind::DocComment(text) => {
                        let span = self.tokens[index].span;
                        self.record_doc_comment(&text, span);
                        index += 1;
                    }
                    TokenKind::Annotation(raw) => {
                        let span = self.tokens[index].span;
                        self.record_annotation_token(&raw, span, None);
                        index += 1;
                    }
                    TokenKind::Word(name) => {
                        slots.push(name);
                        index += 1;
                    }
                    TokenKind::Str { value, terminated } => {
                        let span = self.tokens[index].span;
                        if terminated {
                            slots.push(value);
                        } else {
                            self.malformed(
                                span,
                                format!(
                                    "unbalanced quote in the `acyclic` list of profile class `{class_name}`"
                                ),
                            );
                        }
                        index += 1;
                    }
                    _ => {
                        let span = self.tokens[index].span;
                        self.malformed(
                            span,
                            format!(
                                "invalid entry in the `acyclic` list of profile class `{class_name}`"
                            ),
                        );
                        index += 1;
                    }
                }
            }
            if !closed {
                self.malformed(
                    open_span,
                    format!("unterminated `acyclic` list in profile class `{class_name}`"),
                );
            }
            return (Some(slots), index);
        }
        // A single un-bracketed slot name is accepted as a one-entry list.
        match self.tokens.get(index).map(|token| token.kind.clone()) {
            Some(TokenKind::Word(name)) => (Some(vec![name]), index + 1),
            Some(TokenKind::Str {
                value,
                terminated: true,
            }) => (Some(vec![value]), index + 1),
            Some(TokenKind::Str {
                terminated: false, ..
            }) => {
                let span = self.span_at(index).unwrap_or(keyword_span);
                self.malformed(
                    span,
                    format!("unbalanced quote in the `acyclic` of profile class `{class_name}`"),
                );
                (None, index + 1)
            }
            _ => {
                let span = self.span_at(index).unwrap_or(keyword_span);
                self.malformed(
                    span,
                    format!("`acyclic` in profile class `{class_name}` declares no slot"),
                );
                (None, index)
            }
        }
    }

    /// Parse an attribute declaration of an annotation profile class:
    /// `cases: [string]` or `number: string`. The value text is kept as
    /// written.
    fn parse_profile_attribute(
        &mut self,
        start: usize,
        end: usize,
        class_name: &str,
    ) -> (Option<(String, String)>, usize) {
        let key_span = self.tokens[start].span;
        let Some(key) = self.word_at(start).map(str::to_string) else {
            return (None, self.skip_member(start, end));
        };
        let mut index = start + 1;
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Colon)
        ) {
            let span = self.span_at(index).unwrap_or(key_span);
            self.malformed(
                span,
                format!(
                    "invalid member line in profile class `{class_name}`: expected `{key}: <type>`"
                ),
            );
            return (None, self.skip_member(start, end));
        }
        let colon_end = self.tokens[index].span.end;
        index += 1;
        let mut depth = 0usize;
        let mut last_end = colon_end;
        while index < end {
            match &self.tokens[index].kind {
                TokenKind::Newline if depth == 0 => break,
                TokenKind::RBrace if depth == 0 => break,
                TokenKind::LBracket | TokenKind::LBrace | TokenKind::LParen => {
                    depth += 1;
                    last_end = self.tokens[index].span.end;
                }
                TokenKind::RBracket | TokenKind::RBrace | TokenKind::RParen => {
                    depth = depth.saturating_sub(1);
                    last_end = self.tokens[index].span.end;
                }
                _ => {
                    last_end = self.tokens[index].span.end;
                }
            }
            index += 1;
        }
        let value = self.source[colon_end.min(self.source.len())..last_end.min(self.source.len())]
            .trim()
            .to_string();
        if value.is_empty() {
            let span = self.span_at(start).unwrap_or(key_span);
            self.malformed(
                span,
                format!("attribute `{key}` of profile class `{class_name}` declares no type"),
            );
            return (None, self.skip_member(start, end));
        }
        (Some((key, value)), index)
    }

    /// Parse a `kind: enum(a, b, c)` or `nature: enum(a, b, c)` member of a
    /// profile class (Extension 8, *Kinds: an open enumeration*).
    fn parse_enum_member(
        &mut self,
        start: usize,
        end: usize,
        class_name: &str,
        key: &str,
    ) -> (Option<Vec<String>>, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = start + 1;
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Colon)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!(
                    "invalid member line in profile class `{class_name}`: expected `{key}: enum(…)`"
                ),
            );
            return (None, self.skip_member(start, end));
        }
        index += 1;
        index = self.skip_newlines(index, end);
        let is_enum = matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Word(word)) if word == "enum"
        );
        if !is_enum {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!(
                    "invalid member line in profile class `{class_name}`: expected `{key}: enum(…)`"
                ),
            );
            return (None, self.skip_member(start, end));
        }
        index += 1;
        index = self.skip_newlines(index, end);
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LParen)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!("`{key}: enum` of profile class `{class_name}` opens no `(`"),
            );
            return (None, self.skip_member(start, end));
        }
        index += 1;
        let mut values = Vec::new();
        loop {
            index = self.skip_newlines(index, end);
            match self.tokens.get(index).map(|token| token.kind.clone()) {
                Some(TokenKind::RParen) => {
                    index += 1;
                    break;
                }
                Some(TokenKind::Word(word)) => {
                    values.push(word);
                    index += 1;
                    index = self.skip_newlines(index, end);
                    if matches!(
                        self.tokens.get(index).map(|token| &token.kind),
                        Some(TokenKind::Comma)
                    ) {
                        index += 1;
                    }
                }
                Some(TokenKind::Str { value, .. }) => {
                    values.push(value);
                    index += 1;
                    index = self.skip_newlines(index, end);
                    if matches!(
                        self.tokens.get(index).map(|token| &token.kind),
                        Some(TokenKind::Comma)
                    ) {
                        index += 1;
                    }
                }
                _ => {
                    let span = self.span_at(index).unwrap_or(keyword_span);
                    self.malformed(
                        span,
                        format!(
                            "`{key}: enum` of profile class `{class_name}` has an invalid value list"
                        ),
                    );
                    return (None, self.skip_member(start, end));
                }
            }
        }
        if values.is_empty() {
            self.malformed(
                keyword_span,
                format!("`{key}: enum` of profile class `{class_name}` declares no value"),
            );
            return (None, start + 1);
        }
        (Some(values), index)
    }

    fn parse_role(
        &mut self,
        start: usize,
        end: usize,
        class_name: &str,
    ) -> (Option<RoleDecl>, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = start + 1;
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Colon)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!(
                    "invalid member line in profile class `{class_name}`: expected `role: <name>`"
                ),
            );
            return (None, self.skip_member(start, end));
        }
        index += 1;
        match self.tokens.get(index).map(|token| token.kind.clone()) {
            Some(TokenKind::Word(role)) => {
                let value_span = self.tokens[index].span;
                (
                    Some(RoleDecl {
                        role,
                        span: Span::new(
                            keyword_span.start,
                            value_span.end,
                            keyword_span.line,
                            keyword_span.column,
                        ),
                    }),
                    index + 1,
                )
            }
            Some(TokenKind::Str {
                value,
                terminated: true,
            }) => {
                let value_span = self.tokens[index].span;
                (
                    Some(RoleDecl {
                        role: value,
                        span: Span::new(
                            keyword_span.start,
                            value_span.end,
                            keyword_span.line,
                            keyword_span.column,
                        ),
                    }),
                    index + 1,
                )
            }
            Some(TokenKind::Str {
                terminated: false, ..
            }) => {
                let span = self.tokens[index].span;
                self.malformed(
                    span,
                    format!("unbalanced quote in the `role` of profile class `{class_name}`"),
                );
                (None, self.skip_member(index, end))
            }
            _ => {
                let span = self.span_at(index).unwrap_or(keyword_span);
                self.malformed(
                    span,
                    format!(
                        "invalid member line in profile class `{class_name}`: `role` declares no value"
                    ),
                );
                (None, self.skip_member(index, end))
            }
        }
    }

    fn parse_content(
        &mut self,
        start: usize,
        end: usize,
        class_name: &str,
    ) -> (Option<ContentModelDecl>, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = start + 1;
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Colon)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!(
                    "invalid member line in profile class `{class_name}`: expected `content: {{ … }}`"
                ),
            );
            return (None, self.skip_member(start, end));
        }
        index += 1;
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBrace)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!(
                    "content model of profile class `{class_name}` must open a block with `{{`"
                ),
            );
            return (None, self.skip_member(index, end));
        }
        let brace_index = index;
        let (close_index, next, end_byte) = match self.matching_brace(brace_index, end) {
            Some(close) => (close, close + 1, self.tokens[close].span.end),
            None => {
                self.malformed(
                    keyword_span,
                    format!("unterminated content model block of profile class `{class_name}`"),
                );
                (end, end, self.block_end_byte(None, end))
            }
        };
        let mut model = ContentModelDecl {
            span: Span::new(
                keyword_span.start,
                end_byte,
                keyword_span.line,
                keyword_span.column,
            ),
            ..ContentModelDecl::default()
        };
        let mut inner = brace_index + 1;
        while inner < close_index {
            self.consume_member_trivia(&mut inner, close_index);
            if inner >= close_index {
                break;
            }
            let token = self.tokens[inner].clone();
            let key = match &token.kind {
                TokenKind::Word(key) => key.clone(),
                _ => {
                    self.malformed(
                        token.span,
                        format!(
                            "invalid member line in the content model of profile class `{class_name}`"
                        ),
                    );
                    inner = self.skip_member(inner, close_index);
                    continue;
                }
            };
            match key.as_str() {
                "requires" | "allows" => {
                    let (entries, next_inner) =
                        self.parse_content_entries(inner, close_index, class_name, &key);
                    if key == "requires" {
                        model.requires = entries;
                    } else {
                        model.allows = entries;
                    }
                    inner = next_inner;
                }
                "title" => {
                    let (title, next_inner) =
                        self.parse_content_title(inner, close_index, class_name);
                    if let Some(title) = title {
                        model.title = Some(title);
                    }
                    inner = next_inner;
                }
                other => {
                    self.unknown_member(
                        token.span,
                        other,
                        &format!("the content model of profile class `{class_name}`"),
                    );
                    inner = self.skip_member(inner, close_index);
                }
            }
        }
        (Some(model), next)
    }

    fn parse_content_entries(
        &mut self,
        start: usize,
        end: usize,
        class_name: &str,
        key: &str,
    ) -> (Vec<ContentEntry>, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = start + 1;
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Colon)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!(
                    "invalid member line in the content model of profile class `{class_name}`: expected `:` after `{key}`"
                ),
            );
            return (Vec::new(), self.skip_member(start, end));
        }
        index += 1;
        if matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBracket)
        ) {
            let open_span = self.tokens[index].span;
            index += 1;
            let mut entries = Vec::new();
            let mut closed = false;
            while index < end {
                match self.tokens[index].kind.clone() {
                    TokenKind::RBracket => {
                        index += 1;
                        closed = true;
                        break;
                    }
                    TokenKind::Newline | TokenKind::Comma | TokenKind::Semicolon => index += 1,
                    TokenKind::DocComment(text) => {
                        let span = self.tokens[index].span;
                        self.record_doc_comment(&text, span);
                        index += 1;
                    }
                    TokenKind::Annotation(raw) => {
                        let span = self.tokens[index].span;
                        self.record_annotation_token(&raw, span, None);
                        index += 1;
                    }
                    TokenKind::Word(name) => {
                        let span = self.tokens[index].span;
                        entries.push(ContentEntry { name, span });
                        index += 1;
                    }
                    TokenKind::Str { value, terminated } => {
                        let span = self.tokens[index].span;
                        if terminated {
                            entries.push(ContentEntry { name: value, span });
                        } else {
                            self.malformed(
                                span,
                                format!("unbalanced quote in the `{key}` list of profile class `{class_name}`"),
                            );
                        }
                        index += 1;
                    }
                    _ => {
                        let span = self.tokens[index].span;
                        self.malformed(
                            span,
                            format!(
                                "invalid entry in the `{key}` list of profile class `{class_name}`"
                            ),
                        );
                        index += 1;
                    }
                }
            }
            if !closed {
                self.malformed(
                    open_span,
                    format!("unterminated `{key}` list in the content model of profile class `{class_name}`"),
                );
            }
            return (entries, index);
        }
        let mut entries = Vec::new();
        loop {
            match self.tokens.get(index).map(|token| token.kind.clone()) {
                Some(TokenKind::Word(name)) => {
                    let span = self.tokens[index].span;
                    entries.push(ContentEntry { name, span });
                    index += 1;
                }
                Some(TokenKind::Str {
                    value,
                    terminated: true,
                }) => {
                    let span = self.tokens[index].span;
                    entries.push(ContentEntry { name: value, span });
                    index += 1;
                }
                Some(TokenKind::Str {
                    terminated: false, ..
                }) => {
                    let span = self.tokens[index].span;
                    self.malformed(
                        span,
                        format!("unbalanced quote in the `{key}` of profile class `{class_name}`"),
                    );
                    return (entries, index + 1);
                }
                _ => {
                    let span = self.span_at(index).unwrap_or(keyword_span);
                    if entries.is_empty() {
                        self.malformed(
                            span,
                            format!(
                                "`{key}` in the content model of profile class `{class_name}` declares no entry"
                            ),
                        );
                    }
                    if matches!(
                        self.tokens.get(index).map(|token| &token.kind),
                        Some(TokenKind::Newline)
                    ) {
                        index += 1;
                    }
                    break;
                }
            }
            if matches!(
                self.tokens.get(index).map(|token| &token.kind),
                Some(TokenKind::Comma)
            ) {
                index += 1;
                continue;
            }
            break;
        }
        (entries, index)
    }

    fn parse_content_title(
        &mut self,
        start: usize,
        end: usize,
        class_name: &str,
    ) -> (Option<TitleRegionDecl>, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = start + 1;
        let expected = format!(
            "malformed `title` in the content model of profile class `{class_name}`: expected `title: region(<name>)`"
        );
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Colon)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, expected);
            return (None, self.skip_member(start, end));
        }
        index += 1;
        if self.word_at(index) != Some("region") {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, expected);
            return (None, self.skip_member(index, end));
        }
        index += 1;
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LParen)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, expected);
            return (None, self.skip_member(index, end));
        }
        index += 1;
        let Some(region) = self.word_at(index).map(str::to_string) else {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, expected);
            return (None, self.skip_member(index, end));
        };
        index += 1;
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::RParen)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, expected);
            return (None, self.skip_member(index, end));
        }
        let close_span = self.tokens[index].span;
        (
            Some(TitleRegionDecl {
                region,
                span: Span::new(
                    keyword_span.start,
                    close_span.end,
                    keyword_span.line,
                    keyword_span.column,
                ),
            }),
            index + 1,
        )
    }

    fn parse_function(
        &mut self,
        start: usize,
        end: usize,
        docs: Documentation,
    ) -> (Option<FunctionDecl>, usize) {
        let (callable, next) = self.parse_callable(start, end, docs, "fn", "function");
        let declaration = callable.map(|callable| FunctionDecl {
            name: callable.name,
            params: callable.params,
            returns: callable.returns,
            body: callable.body,
            span: callable.span,
            documentation: callable.documentation,
        });
        (declaration, next)
    }

    fn parse_template(
        &mut self,
        start: usize,
        end: usize,
        docs: Documentation,
    ) -> (Option<TemplateDecl>, usize) {
        let (callable, next) = self.parse_callable(start, end, docs, "template", "template");
        let declaration = callable.map(|callable| TemplateDecl {
            name: callable.name,
            params: callable.params,
            returns: callable.returns,
            body: callable.body,
            span: callable.span,
            documentation: callable.documentation,
        });
        (declaration, next)
    }

    fn parse_callable(
        &mut self,
        start: usize,
        end: usize,
        docs: Documentation,
        keyword: &str,
        noun: &str,
    ) -> (Option<ParsedCallable>, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = self.skip_newlines(start + 1, end);
        let Some(name) = self.word_at(index).map(str::to_string) else {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, format!("a `{keyword}` declaration requires a name"));
            return (None, self.skip_member(start, end));
        };
        index += 1;
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LParen)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!("{noun} `{name}` must declare its parameters with `(`"),
            );
            return (None, self.skip_member(index, end));
        }
        let open_paren_span = self.tokens[index].span;
        index += 1;
        let mut params = Vec::new();
        let mut closed = false;
        while index < end {
            match self.tokens[index].kind.clone() {
                TokenKind::Newline | TokenKind::Comma => index += 1,
                TokenKind::RParen => {
                    index += 1;
                    closed = true;
                    break;
                }
                TokenKind::LBrace => break,
                TokenKind::DocComment(text) => {
                    let span = self.tokens[index].span;
                    self.record_doc_comment(&text, span);
                    index += 1;
                }
                TokenKind::Annotation(raw) => {
                    let span = self.tokens[index].span;
                    self.record_annotation_token(&raw, span, None);
                    index += 1;
                }
                TokenKind::Word(param_name) => {
                    let param_token = self.tokens[index].clone();
                    index += 1;
                    let mut type_name = None;
                    let mut default = None;
                    let mut end_byte = param_token.span.end;
                    if matches!(
                        self.tokens.get(index).map(|token| &token.kind),
                        Some(TokenKind::Colon)
                    ) {
                        index += 1;
                        let type_start = index;
                        let mut equals_index = None;
                        while index < end
                            && !matches!(
                                self.tokens[index].kind,
                                TokenKind::Comma
                                    | TokenKind::RParen
                                    | TokenKind::Newline
                                    | TokenKind::LBrace
                            )
                        {
                            if matches!(self.tokens[index].kind, TokenKind::Equals)
                                && equals_index.is_none()
                            {
                                equals_index = Some(index);
                            }
                            index += 1;
                        }
                        let type_end = equals_index.unwrap_or(index);
                        if type_end > type_start {
                            let last_span = self.tokens[type_end - 1].span;
                            let raw = self.source
                                [self.tokens[type_start].span.start..last_span.end]
                                .trim()
                                .to_string();
                            if raw.is_empty() {
                                self.malformed(
                                    param_token.span,
                                    format!(
                                        "parameter `{param_name}` of {noun} `{name}` declares no type"
                                    ),
                                );
                            } else {
                                type_name = Some(raw);
                            }
                        } else {
                            self.malformed(
                                param_token.span,
                                format!(
                                    "parameter `{param_name}` of {noun} `{name}` declares no type"
                                ),
                            );
                        }
                        if let Some(equals) = equals_index {
                            if index > equals + 1 {
                                let last_span = self.tokens[index - 1].span;
                                default = Some(
                                    self.source[self.tokens[equals + 1].span.start..last_span.end]
                                        .trim()
                                        .to_string(),
                                );
                            } else {
                                self.malformed(
                                    self.tokens[equals].span,
                                    format!(
                                        "parameter `{param_name}` of {noun} `{name}` declares no default value"
                                    ),
                                );
                            }
                        }
                        if index > type_start {
                            let last_span = self.tokens[index - 1].span;
                            end_byte = last_span.end;
                        }
                    }
                    params.push(FunctionParam {
                        name: param_name,
                        type_name,
                        default,
                        span: Span::new(
                            param_token.span.start,
                            end_byte,
                            param_token.span.line,
                            param_token.span.column,
                        ),
                    });
                }
                _ => {
                    let span = self.tokens[index].span;
                    self.malformed(span, format!("invalid parameter in {noun} `{name}`"));
                    index += 1;
                }
            }
        }
        if !closed {
            self.malformed(
                open_paren_span,
                format!("{noun} `{name}` has an unterminated parameter list"),
            );
            let next = if index < end {
                self.skip_member(index, end)
            } else {
                end
            };
            return (None, next);
        }
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Arrow)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!("{noun} `{name}` must declare its result type with `->`"),
            );
            return (None, self.skip_member(index, end));
        }
        index += 1;
        let returns_start = index;
        while index < end
            && !matches!(
                self.tokens[index].kind,
                TokenKind::LBrace | TokenKind::Newline
            )
        {
            if matches!(
                self.tokens[index].kind,
                TokenKind::Str {
                    terminated: false,
                    ..
                }
            ) {
                let span = self.tokens[index].span;
                self.malformed(
                    span,
                    format!("unbalanced quote in the result type of {noun} `{name}`"),
                );
                return (None, self.skip_member(index, end));
            }
            index += 1;
        }
        if index == returns_start {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!("{noun} `{name}` declares no result type after `->`"),
            );
            return (None, self.skip_member(index, end));
        }
        let returns = self.source
            [self.tokens[returns_start].span.start..self.tokens[index - 1].span.end]
            .trim()
            .to_string();
        index = self.skip_newlines(index, end);
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBrace)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!("{noun} `{name}` must open its body with `{{`"),
            );
            return (None, self.skip_member(index, end));
        }
        let brace_index = index;
        let (span_end_byte, next, body) = match self.matching_brace(brace_index, end) {
            Some(close) => {
                let body_start = self.tokens[brace_index].span.end;
                let body_end = self.tokens[close].span.start;
                let body = self.source[body_start..body_end].trim().to_string();
                let span_end = self.tokens[close].span.end;
                (span_end, close + 1, body)
            }
            None => {
                let body_start = self.tokens[brace_index].span.end;
                let body_end = if end >= self.tokens.len() {
                    self.source.len()
                } else {
                    self.tokens[end].span.start
                };
                let body = self.source[body_start..body_end].trim().to_string();
                self.malformed(
                    keyword_span,
                    format!("unterminated body of {noun} `{name}`"),
                );
                (body_end, end, body)
            }
        };
        (
            Some(ParsedCallable {
                name,
                params,
                returns: Some(returns),
                body,
                span: Span::new(
                    keyword_span.start,
                    span_end_byte,
                    keyword_span.line,
                    keyword_span.column,
                ),
                documentation: docs,
            }),
            next,
        )
    }

    fn parse_view(
        &mut self,
        start: usize,
        end: usize,
        docs: Documentation,
    ) -> (Option<ViewDecl>, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = self.skip_newlines(start + 1, end);
        let Some(type_value) = self.word_at(index).map(str::to_string) else {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, "a `view` declaration requires a type name");
            return (None, self.skip_member(start, end));
        };
        index += 1;
        index = self.skip_newlines(index, end);
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBrace)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!("`view {type_value}` must open a block with `{{`"),
            );
            return (None, self.skip_member(index, end));
        }
        let brace_index = index;
        let (close_index, next, end_byte) = match self.matching_brace(brace_index, end) {
            Some(close) => (close, close + 1, self.tokens[close].span.end),
            None => {
                self.malformed(
                    keyword_span,
                    format!("unterminated `view {type_value}` block"),
                );
                (end, end, self.block_end_byte(None, end))
            }
        };
        let mut show = None;
        let mut inner = brace_index + 1;
        while inner < close_index {
            self.consume_member_trivia(&mut inner, close_index);
            if inner >= close_index {
                break;
            }
            let token = self.tokens[inner].clone();
            match &token.kind {
                TokenKind::Word(key) if key == "show" => {
                    let colon_index = self.skip_newlines(inner + 1, close_index);
                    if !matches!(
                        self.tokens.get(colon_index).map(|token| &token.kind),
                        Some(TokenKind::Colon)
                    ) {
                        let span = self.span_at(colon_index).unwrap_or(token.span);
                        self.malformed(
                            span,
                            format!(
                                "invalid member line in `view {type_value}`: expected `show: <projection>`"
                            ),
                        );
                        inner = self.skip_member(inner, close_index);
                        continue;
                    }
                    let value_index = colon_index + 1;
                    match self.tokens.get(value_index).map(|token| token.kind.clone()) {
                        Some(TokenKind::Str {
                            value,
                            terminated: true,
                        }) => {
                            show = Some(value);
                            inner = value_index + 1;
                        }
                        Some(TokenKind::Word(value)) => {
                            show = Some(value);
                            inner = value_index + 1;
                        }
                        Some(TokenKind::Str {
                            terminated: false, ..
                        }) => {
                            self.malformed(
                                self.tokens[value_index].span,
                                format!("unbalanced quote in the `show` of `view {type_value}`"),
                            );
                            inner = self.skip_member(inner, close_index);
                        }
                        _ => {
                            let span = self.span_at(value_index).unwrap_or(token.span);
                            self.malformed(
                                span,
                                format!("`view {type_value}` declares no `show` projection"),
                            );
                            inner = self.skip_member(inner, close_index);
                        }
                    }
                }
                TokenKind::Word(key) => {
                    self.unknown_member(token.span, key, &format!("the `view {type_value}` block"));
                    inner = self.skip_member(inner, close_index);
                }
                _ => {
                    self.malformed(
                        token.span,
                        format!("invalid member line in `view {type_value}`"),
                    );
                    inner = self.skip_member(inner, close_index);
                }
            }
        }
        let Some(show) = show else {
            self.malformed(
                keyword_span,
                format!("`view {type_value}` declares no `show` projection"),
            );
            return (None, next);
        };
        (
            Some(ViewDecl {
                type_value,
                show,
                span: Span::new(
                    keyword_span.start,
                    end_byte,
                    keyword_span.line,
                    keyword_span.column,
                ),
                documentation: docs,
            }),
            next,
        )
    }

    fn parse_assert(
        &mut self,
        start: usize,
        end: usize,
        docs: Documentation,
    ) -> (Option<AssertDecl>, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = start + 1;
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Colon)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                "invalid member line in `profile`: expected `assert: \"<expression>\"`",
            );
            return (None, self.skip_member(start, end));
        }
        index += 1;
        match self.tokens.get(index).map(|token| token.kind.clone()) {
            Some(TokenKind::Str {
                value,
                terminated: true,
            }) => {
                let end_byte = self.tokens[index].span.end;
                let span = Span::new(
                    keyword_span.start,
                    end_byte,
                    keyword_span.line,
                    keyword_span.column,
                );
                return (
                    Some(AssertDecl {
                        expression: value,
                        span,
                        documentation: docs,
                    }),
                    index + 1,
                );
            }
            Some(TokenKind::Str {
                terminated: false, ..
            }) => {
                self.malformed(
                    self.tokens[index].span,
                    "unbalanced quote in an `assert` expression",
                );
                return (None, self.skip_member(index, end));
            }
            Some(TokenKind::Word(value)) => {
                let end_byte = self.tokens[index].span.end;
                let span = Span::new(
                    keyword_span.start,
                    end_byte,
                    keyword_span.line,
                    keyword_span.column,
                );
                return (
                    Some(AssertDecl {
                        expression: value,
                        span,
                        documentation: docs,
                    }),
                    index + 1,
                );
            }
            Some(TokenKind::Newline) | Some(TokenKind::Semicolon) | None => {
                let span = self.span_at(index).unwrap_or(keyword_span);
                self.malformed(span, "`assert` declares no expression");
                return (None, self.skip_member(index, end));
            }
            _ => {}
        }
        let value_start = index;
        let mut value_end = index;
        while value_end < end
            && !matches!(
                self.tokens[value_end].kind,
                TokenKind::Newline | TokenKind::Semicolon
            )
        {
            value_end += 1;
        }
        if value_end == value_start {
            let span = self.span_at(value_start).unwrap_or(keyword_span);
            self.malformed(span, "`assert` declares no expression");
            return (None, self.skip_member(index, end));
        }
        for token in &self.tokens[value_start..value_end] {
            if matches!(
                token.kind,
                TokenKind::Str {
                    terminated: false,
                    ..
                }
            ) {
                self.malformed(token.span, "unbalanced quote in an `assert` expression");
                return (None, self.skip_member(index, end));
            }
        }
        let start_byte = self.tokens[value_start].span.start;
        let end_byte = self.tokens[value_end - 1].span.end;
        let value = self.source[start_byte..end_byte].trim().to_string();
        (
            Some(AssertDecl {
                expression: value,
                span: Span::new(
                    keyword_span.start,
                    end_byte,
                    keyword_span.line,
                    keyword_span.column,
                ),
                documentation: docs,
            }),
            value_end,
        )
    }

    fn parse_surface(
        &mut self,
        start: usize,
        end: usize,
        docs: Documentation,
    ) -> (Option<SurfaceDecl>, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = self.skip_newlines(start + 1, end);
        let Some(name) = self.word_at(index).map(str::to_string) else {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, "a `surface` declaration requires a name");
            return (None, self.skip_member(start, end));
        };
        index += 1;
        index = self.skip_newlines(index, end);
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBrace)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!("`surface {name}` must open a block with `{{`"),
            );
            return (None, self.skip_member(index, end));
        }
        let brace_index = index;
        let (close_index, next, end_byte) = match self.matching_brace(brace_index, end) {
            Some(close) => (close, close + 1, self.tokens[close].span.end),
            None => {
                self.malformed(keyword_span, format!("unterminated `surface {name}` block"));
                (end, end, self.block_end_byte(None, end))
            }
        };
        let mut members = Vec::new();
        let mut inner = brace_index + 1;
        while inner < close_index {
            self.consume_member_trivia(&mut inner, close_index);
            if inner >= close_index {
                break;
            }
            let token = self.tokens[inner].clone();
            let member_name = match &token.kind {
                TokenKind::Word(word) => word.clone(),
                _ => {
                    self.malformed(
                        token.span,
                        format!("invalid member line in `surface {name}`"),
                    );
                    inner = self.skip_member(inner, close_index);
                    continue;
                }
            };
            if !matches!(
                self.tokens.get(inner + 1).map(|token| &token.kind),
                Some(TokenKind::Colon)
            ) {
                let span = self.span_at(inner + 1).unwrap_or(token.span);
                self.malformed(
                    span,
                    format!("invalid member line in `surface {name}`: expected `{member_name}: <value>`"),
                );
                inner = self.skip_member(inner, close_index);
                continue;
            }
            let value_start = inner + 2;
            let mut value_end = value_start;
            let mut parens = 0usize;
            let mut brackets = 0usize;
            let mut braces = 0usize;
            while value_end < close_index {
                match self.tokens[value_end].kind {
                    TokenKind::Newline | TokenKind::Semicolon
                        if parens == 0 && brackets == 0 && braces == 0 =>
                    {
                        break;
                    }
                    TokenKind::LParen => parens += 1,
                    TokenKind::RParen => parens = parens.saturating_sub(1),
                    TokenKind::LBracket => brackets += 1,
                    TokenKind::RBracket => brackets = brackets.saturating_sub(1),
                    TokenKind::LBrace => braces += 1,
                    TokenKind::RBrace => {
                        if braces == 0 {
                            break;
                        }
                        braces = braces.saturating_sub(1);
                    }
                    _ => {}
                }
                value_end += 1;
            }
            if value_end == value_start {
                let span = self.span_at(value_start).unwrap_or(token.span);
                self.malformed(
                    span,
                    format!("surface member `{member_name}` of `surface {name}` declares no value"),
                );
                inner = self.skip_member(inner, close_index);
                continue;
            }
            for token in &self.tokens[value_start..value_end] {
                if matches!(
                    token.kind,
                    TokenKind::Str {
                        terminated: false,
                        ..
                    }
                ) {
                    self.malformed(
                        token.span,
                        format!("unbalanced quote in surface member `{member_name}` of `surface {name}`"),
                    );
                    break;
                }
            }
            let start_byte = self.tokens[value_start].span.start;
            let end_byte_value = self.tokens[value_end - 1].span.end;
            let value = self.source[start_byte..end_byte_value].trim().to_string();
            members.push(SurfaceMember {
                name: member_name,
                value,
                span: Span::new(
                    token.span.start,
                    end_byte_value,
                    token.span.line,
                    token.span.column,
                ),
            });
            inner = value_end;
        }
        if !members.iter().any(|member| member.name == "parse") {
            self.malformed(
                keyword_span,
                format!("surface `{name}` declares no `parse` operation"),
            );
        }
        if !members.iter().any(|member| member.name == "render") {
            self.malformed(
                keyword_span,
                format!("surface `{name}` declares no `render` operation"),
            );
        }
        (
            Some(SurfaceDecl {
                name,
                members,
                span: Span::new(
                    keyword_span.start,
                    end_byte,
                    keyword_span.line,
                    keyword_span.column,
                ),
                documentation: docs,
            }),
            next,
        )
    }

    fn parse_config(
        &mut self,
        start: usize,
        end: usize,
        docs: Documentation,
    ) -> (Option<ConfigDecl>, usize) {
        let keyword_span = self.tokens[start].span;
        let index = self.skip_newlines(start + 1, end);
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBrace)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, "`config` must open a block with `{`");
            return (None, self.skip_member(index, end));
        }
        let brace_index = index;
        let (close_index, next, end_byte) = match self.matching_brace(brace_index, end) {
            Some(close) => (close, close + 1, self.tokens[close].span.end),
            None => {
                self.malformed(keyword_span, "unterminated `config` block");
                (end, end, self.block_end_byte(None, end))
            }
        };
        let mut options = Vec::new();
        let mut inner = brace_index + 1;
        while inner < close_index {
            self.consume_member_trivia(&mut inner, close_index);
            if inner >= close_index {
                break;
            }
            let token = self.tokens[inner].clone();
            let key = match &token.kind {
                TokenKind::Word(word) => word.clone(),
                _ => {
                    self.malformed(token.span, "invalid member line in `config` block");
                    inner = self.skip_member(inner, close_index);
                    continue;
                }
            };
            if !matches!(
                self.tokens.get(inner + 1).map(|token| &token.kind),
                Some(TokenKind::Colon)
            ) {
                let span = self.span_at(inner + 1).unwrap_or(token.span);
                self.malformed(
                    span,
                    format!("invalid member line in `config` block: expected `{key}: <value>`"),
                );
                inner = self.skip_member(inner, close_index);
                continue;
            }
            let value_index = inner + 2;
            match self.tokens.get(value_index).map(|token| token.kind.clone()) {
                Some(TokenKind::LBrace) => {
                    let some_close = self.matching_brace(value_index, close_index);
                    let Some(value_close) = some_close else {
                        self.malformed(
                            self.tokens[value_index].span,
                            format!("unterminated value of config option `{key}`"),
                        );
                        inner = close_index;
                        continue;
                    };
                    let raw = self.source
                        [self.tokens[value_index].span.start..self.tokens[value_close].span.end]
                        .trim()
                        .to_string();
                    let default = self.config_default(value_index + 1, value_close, &key);
                    options.push(ConfigOption {
                        key,
                        default,
                        value: raw,
                        span: Span::new(
                            token.span.start,
                            self.tokens[value_close].span.end,
                            token.span.line,
                            token.span.column,
                        ),
                    });
                    inner = value_close + 1;
                }
                Some(TokenKind::Str {
                    value,
                    terminated: true,
                }) => {
                    let value_span = self.tokens[value_index].span;
                    options.push(ConfigOption {
                        key,
                        default: None,
                        value,
                        span: Span::new(
                            token.span.start,
                            value_span.end,
                            token.span.line,
                            token.span.column,
                        ),
                    });
                    inner = value_index + 1;
                }
                Some(TokenKind::Str {
                    terminated: false, ..
                }) => {
                    self.malformed(
                        self.tokens[value_index].span,
                        format!("unbalanced quote in config option `{key}`"),
                    );
                    inner = self.skip_member(inner, close_index);
                }
                Some(TokenKind::Word(value)) => {
                    let value_span = self.tokens[value_index].span;
                    options.push(ConfigOption {
                        key,
                        default: None,
                        value,
                        span: Span::new(
                            token.span.start,
                            value_span.end,
                            token.span.line,
                            token.span.column,
                        ),
                    });
                    inner = value_index + 1;
                }
                _ => {
                    let span = self.span_at(value_index).unwrap_or(token.span);
                    self.malformed(span, format!("config option `{key}` declares no value"));
                    inner = self.skip_member(inner, close_index);
                }
            }
        }
        (
            Some(ConfigDecl {
                options,
                span: Span::new(
                    keyword_span.start,
                    end_byte,
                    keyword_span.line,
                    keyword_span.column,
                ),
                documentation: docs,
            }),
            next,
        )
    }

    fn config_default(&mut self, start: usize, end: usize, key: &str) -> Option<String> {
        let mut index = start;
        while index < end {
            if self.word_at(index) == Some("default") {
                let mut cursor = index + 1;
                if matches!(
                    self.tokens.get(cursor).map(|token| &token.kind),
                    Some(TokenKind::Colon)
                ) {
                    cursor += 1;
                    match self.tokens.get(cursor).map(|token| token.kind.clone()) {
                        Some(TokenKind::Str {
                            value,
                            terminated: true,
                        }) => return Some(value),
                        Some(TokenKind::Str {
                            terminated: false, ..
                        }) => {
                            self.malformed(
                                self.tokens[cursor].span,
                                format!("unbalanced quote in the default of config option `{key}`"),
                            );
                            return None;
                        }
                        Some(TokenKind::Word(value)) => return Some(value),
                        _ => {
                            let span = self.span_at(cursor).unwrap_or(self.tokens[index].span);
                            self.malformed(
                                span,
                                format!("config option `{key}` default declares no value"),
                            );
                            return None;
                        }
                    }
                }
            }
            index += 1;
        }
        None
    }

    fn parse_meta(
        &mut self,
        start: usize,
        end: usize,
        docs: Documentation,
    ) -> (Option<MetaDecl>, usize) {
        let keyword_span = self.tokens[start].span;
        let index = self.skip_newlines(start + 1, end);
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBrace)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, "`meta` must open a block with `{`");
            return (None, self.skip_member(index, end));
        }
        let brace_index = index;
        let (close_index, next, end_byte) = match self.matching_brace(brace_index, end) {
            Some(close) => (close, close + 1, self.tokens[close].span.end),
            None => {
                self.malformed(keyword_span, "unterminated `meta` block");
                (end, end, self.block_end_byte(None, end))
            }
        };
        let mut slots = Vec::new();
        let mut inner = brace_index + 1;
        while inner < close_index {
            self.consume_member_trivia(&mut inner, close_index);
            if inner >= close_index {
                break;
            }
            let token = self.tokens[inner].clone();
            let slot_name = match &token.kind {
                TokenKind::Word(word) => word.clone(),
                _ => {
                    self.malformed(token.span, "invalid member line in `meta` block");
                    inner = self.skip_member(inner, close_index);
                    continue;
                }
            };
            if !matches!(
                self.tokens.get(inner + 1).map(|token| &token.kind),
                Some(TokenKind::Colon)
            ) {
                let span = self.span_at(inner + 1).unwrap_or(token.span);
                self.malformed(
                    span,
                    format!("invalid member line in `meta` block: expected `{slot_name}: <type>`"),
                );
                inner = self.skip_member(inner, close_index);
                continue;
            }
            let type_start = inner + 2;
            let mut type_end = type_start;
            while type_end < close_index
                && !matches!(
                    self.tokens[type_end].kind,
                    TokenKind::Newline | TokenKind::Semicolon
                )
            {
                type_end += 1;
            }
            if type_end == type_start {
                let span = self.span_at(type_start).unwrap_or(token.span);
                self.malformed(
                    span,
                    format!("metadata slot `{slot_name}` declares no type"),
                );
                inner = self.skip_member(inner, close_index);
                continue;
            }
            let unterminated: Vec<Span> = self.tokens[type_start..type_end]
                .iter()
                .filter(|value_token| {
                    matches!(
                        value_token.kind,
                        TokenKind::Str {
                            terminated: false,
                            ..
                        }
                    )
                })
                .map(|value_token| value_token.span)
                .collect();
            for span in unterminated {
                self.malformed(
                    span,
                    format!("unbalanced quote in the type of metadata slot `{slot_name}`"),
                );
            }
            let span_start = self.tokens[type_start].span.start;
            let span_end = self.tokens[type_end - 1].span.end;
            let type_name = self.source[span_start..span_end].trim().to_string();
            slots.push(MetaSlot {
                name: slot_name,
                type_name,
                span: Span::new(
                    token.span.start,
                    span_end,
                    token.span.line,
                    token.span.column,
                ),
            });
            inner = type_end;
        }
        (
            Some(MetaDecl {
                slots,
                span: Span::new(
                    keyword_span.start,
                    end_byte,
                    keyword_span.line,
                    keyword_span.column,
                ),
                documentation: docs,
            }),
            next,
        )
    }

    fn parse_shorthand(
        &mut self,
        start: usize,
        end: usize,
        docs: Documentation,
    ) -> (Option<ShorthandDecl>, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = self.skip_newlines(start + 1, end);
        let Some(name) = self.word_at(index).map(str::to_string) else {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, "a `shorthand` declaration requires a name");
            return (None, self.skip_member(start, end));
        };
        index += 1;
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::Colon)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(
                span,
                format!(
                    "invalid shorthand declaration `{name}`: expected `shorthand {name}: <value>`"
                ),
            );
            return (None, self.skip_member(index, end));
        }
        index += 1;
        match self.tokens.get(index).map(|token| token.kind.clone()) {
            Some(TokenKind::Str {
                value,
                terminated: true,
            }) => {
                let value_span = self.tokens[index].span;
                (
                    Some(ShorthandDecl {
                        name,
                        value,
                        span: Span::new(
                            keyword_span.start,
                            value_span.end,
                            keyword_span.line,
                            keyword_span.column,
                        ),
                        documentation: docs,
                    }),
                    index + 1,
                )
            }
            Some(TokenKind::Str {
                terminated: false, ..
            }) => {
                let span = self.tokens[index].span;
                self.malformed(span, format!("unbalanced quote in shorthand `{name}`"));
                (None, self.skip_member(index, end))
            }
            Some(TokenKind::Word(value)) => {
                let value_span = self.tokens[index].span;
                (
                    Some(ShorthandDecl {
                        name,
                        value,
                        span: Span::new(
                            keyword_span.start,
                            value_span.end,
                            keyword_span.line,
                            keyword_span.column,
                        ),
                        documentation: docs,
                    }),
                    index + 1,
                )
            }
            Some(TokenKind::Other(_)) | Some(TokenKind::LBracket) | Some(TokenKind::LBrace) => {
                let value_start = index;
                let mut value_end = index;
                while value_end < end
                    && !matches!(
                        self.tokens[value_end].kind,
                        TokenKind::Newline | TokenKind::Semicolon
                    )
                {
                    value_end += 1;
                }
                let start_byte = self.tokens[value_start].span.start;
                let end_byte_value = self.tokens[value_end - 1].span.end;
                let value = self.source[start_byte..end_byte_value].trim().to_string();
                let value_span = self.tokens[value_end - 1].span;
                (
                    Some(ShorthandDecl {
                        name,
                        value,
                        span: Span::new(
                            keyword_span.start,
                            value_span.end,
                            keyword_span.line,
                            keyword_span.column,
                        ),
                        documentation: docs,
                    }),
                    value_end,
                )
            }
            _ => {
                let span = self.span_at(index).unwrap_or(keyword_span);
                self.malformed(span, format!("shorthand `{name}` declares no value"));
                (None, self.skip_member(index, end))
            }
        }
    }

    fn parse_region_block(&mut self, start: usize) -> (Option<RegionDecl>, usize, usize) {
        let keyword_span = self.tokens[start].span;
        let mut index = self.skip_newlines(start + 1, self.tokens.len());
        let Some(name) = self.word_at(index).map(str::to_string) else {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, "a `region` declaration requires a name");
            let next = self.skip_line(index);
            let end_byte = self
                .span_at(next.saturating_sub(1))
                .map(|span| span.end)
                .unwrap_or(keyword_span.end);
            return (None, next, end_byte);
        };
        index += 1;
        index = self.skip_newlines(index, self.tokens.len());
        if !matches!(
            self.tokens.get(index).map(|token| &token.kind),
            Some(TokenKind::LBrace)
        ) {
            let span = self.span_at(index).unwrap_or(keyword_span);
            self.malformed(span, format!("`region {name}` must open a block with `{{`"));
            let next = self.skip_line(index);
            let end_byte = self
                .span_at(next.saturating_sub(1))
                .map(|span| span.end)
                .unwrap_or(keyword_span.end);
            return (None, next, end_byte);
        }
        let brace_index = index;
        let (close_index, next, end_byte) =
            match self.matching_brace(brace_index, self.tokens.len()) {
                Some(close) => (close, close + 1, self.tokens[close].span.end),
                None => {
                    let span = Span::new(
                        keyword_span.start,
                        self.source.len(),
                        keyword_span.line,
                        keyword_span.column,
                    );
                    self.malformed(span, format!("unterminated `region {name}` block"));
                    (self.tokens.len(), self.tokens.len(), self.source.len())
                }
            };
        let mut titles = BTreeMap::new();
        let mut pending = DocumentationBuilder::default();
        let mut saw_title = false;
        let mut inner = brace_index + 1;
        while inner < close_index {
            self.consume_member_docs(&mut inner, close_index, &mut pending);
            if inner >= close_index {
                break;
            }
            let token = self.tokens[inner].clone();
            let key = match &token.kind {
                TokenKind::Word(key) => key.clone(),
                _ => {
                    self.malformed(
                        token.span,
                        format!("invalid member line in region `{name}`"),
                    );
                    inner = self.skip_member(inner, close_index);
                    continue;
                }
            };
            if key != "title" {
                self.malformed(
                    token.span,
                    format!("unknown member `{key}` in region `{name}`: expected `title: {{ … }}`"),
                );
                inner = self.skip_member(inner, close_index);
                continue;
            }
            saw_title = true;
            if !matches!(
                self.tokens.get(inner + 1).map(|token| &token.kind),
                Some(TokenKind::Colon)
            ) {
                let span = self.span_at(inner + 1).unwrap_or(token.span);
                self.malformed(
                    span,
                    format!(
                        "region `{name}` title must be a localized map `title: {{ <locale>: \"…\" }}`"
                    ),
                );
                inner = self.skip_member(inner, close_index);
                continue;
            }
            let title_brace = inner + 2;
            if !matches!(
                self.tokens.get(title_brace).map(|token| &token.kind),
                Some(TokenKind::LBrace)
            ) {
                let span = self.span_at(title_brace).unwrap_or(token.span);
                self.malformed(
                    span,
                    format!(
                        "region `{name}` title must be a localized map `title: {{ <locale>: \"…\" }}`"
                    ),
                );
                inner = self.skip_member(inner, close_index);
                continue;
            }
            let Some(title_close) = self.matching_brace(title_brace, close_index) else {
                self.malformed(
                    self.tokens[title_brace].span,
                    format!("unterminated title map in region `{name}`"),
                );
                inner = close_index;
                continue;
            };
            let mut cursor = title_brace + 1;
            while cursor < title_close {
                match self.tokens[cursor].kind.clone() {
                    TokenKind::Newline | TokenKind::Comma | TokenKind::Semicolon => cursor += 1,
                    TokenKind::DocComment(text) => {
                        let span = self.tokens[cursor].span;
                        self.record_doc_comment(&text, span);
                        cursor += 1;
                    }
                    TokenKind::Annotation(raw) => {
                        let span = self.tokens[cursor].span;
                        self.record_annotation_token(&raw, span, None);
                        cursor += 1;
                    }
                    TokenKind::Word(locale) => {
                        let locale_span = self.tokens[cursor].span;
                        cursor += 1;
                        let Some(next) = self.parse_region_title_entry(
                            cursor,
                            title_close,
                            &name,
                            locale,
                            locale_span,
                            &mut titles,
                        ) else {
                            break;
                        };
                        cursor = next;
                    }
                    TokenKind::Str {
                        value: locale,
                        terminated: true,
                    } => {
                        let locale_span = self.tokens[cursor].span;
                        cursor += 1;
                        let Some(next) = self.parse_region_title_entry(
                            cursor,
                            title_close,
                            &name,
                            locale,
                            locale_span,
                            &mut titles,
                        ) else {
                            break;
                        };
                        cursor = next;
                    }
                    TokenKind::Str {
                        terminated: false, ..
                    } => {
                        self.malformed(
                            self.tokens[cursor].span,
                            format!("unbalanced quote in region `{name}`"),
                        );
                        cursor += 1;
                    }
                    _ => {
                        let span = self.tokens[cursor].span;
                        self.malformed(span, format!("invalid locale entry in region `{name}`"));
                        cursor += 1;
                    }
                }
            }
            inner = title_close + 1;
        }
        let documentation = pending.take();
        if !saw_title {
            self.malformed(keyword_span, format!("region `{name}` declares no `title`"));
        }
        (
            Some(RegionDecl {
                name,
                titles,
                span: Span::new(
                    keyword_span.start,
                    end_byte,
                    keyword_span.line,
                    keyword_span.column,
                ),
                documentation,
            }),
            next,
            end_byte,
        )
    }

    fn parse_region_title_entry(
        &mut self,
        index: usize,
        end: usize,
        region_name: &str,
        locale: String,
        locale_span: Span,
        titles: &mut BTreeMap<String, String>,
    ) -> Option<usize> {
        let mut cursor = index;
        if !matches!(
            self.tokens.get(cursor).map(|token| &token.kind),
            Some(TokenKind::Colon)
        ) {
            let span = self.span_at(cursor).unwrap_or(locale_span);
            self.malformed(
                span,
                format!("expected `:` after locale `{locale}` in region `{region_name}`"),
            );
            let next = self.skip_line(cursor);
            return Some(next.min(end).max(cursor + 1));
        }
        cursor += 1;
        match self.tokens.get(cursor).map(|token| token.kind.clone()) {
            Some(TokenKind::Str {
                value,
                terminated: true,
            }) => {
                titles.insert(locale, value);
                Some(cursor + 1)
            }
            Some(TokenKind::Str {
                terminated: false, ..
            }) => {
                self.malformed(
                    self.tokens[cursor].span,
                    format!("unbalanced quote in the title of region `{region_name}`"),
                );
                Some(cursor + 1)
            }
            Some(TokenKind::Word(value)) => {
                titles.insert(locale, value);
                Some(cursor + 1)
            }
            _ => {
                let span = self.span_at(cursor).unwrap_or(locale_span);
                self.malformed(
                    span,
                    format!("locale `{locale}` of region `{region_name}` declares no title"),
                );
                if matches!(
                    self.tokens.get(cursor).map(|token| &token.kind),
                    Some(TokenKind::Newline)
                ) {
                    Some(cursor + 1)
                } else {
                    None
                }
            }
        }
    }
}

fn is_enum_block_keyword(word: &str) -> bool {
    matches!(
        word,
        "definition"
            | "class"
            | "enum"
            | "attribute"
            | "mapping"
            | "value"
            | "from_table"
            | "member_fields"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lutaml_rs::lml::LmlRuntime;

    const MODEL_WITH_EXTENSION: &str = r#"lml "1.0"

namespace rice {
  prefix rice
  uri "https://example.org/ns/rice#"
}

models rice {
  /// A requirement states what a sample must satisfy.
  /// It has two lines.
  @since: "1.0"
  class Requirement {
    /// The statement text.
    @deprecated: "1.1", replacement: statement
    attribute statement, String { cardinality 1 }
  }

  class Sample {
    attribute mass, String { cardinality 1 }
  }
}

region rice.scope {
  title: {
    en: "Scope"
    fr: "Domaine d'application"
  }
}

profile rice {
  projection html { target: "html" }
  projection json { target: "json" }

  class Sample {
    role: section
    content: {
      requires: [title, statement]
      allows: [note, table]
      title: region(rice.scope)
    }
  }

  fn rice.fn.percent(m: quantity) -> quantity {
    convert(m * 100, to: "%")
  }

  template entry(s: Sample) -> Sample {
    mass: s.mass
  }

  view Sample {
    show: html
  }

  assert: "count(modules.loaded) > 0"

  surface asciimath {
    parse: ...
    render: ...
  }

  config {
    section.refsig: { default: "Clause" }
    table.caption: { default: "Table" }
  }

  meta {
    language: string
    revdate: date
  }

  shorthand strong: "**"
}
"#;

    #[test]
    fn a_selm_model_file_separates_the_lml_subset_and_parses_the_extension() {
        let parsed = ModelFile::parse(MODEL_WITH_EXTENSION, ModelFileKind::Selm);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        assert_eq!(parsed.original, MODEL_WITH_EXTENSION);
        assert_eq!(
            parsed.lml.lines().count(),
            MODEL_WITH_EXTENSION.lines().count(),
            "the LML subset keeps every line"
        );
        assert!(!parsed.lml.contains("profile rice"), "{}", parsed.lml);
        assert!(!parsed.lml.contains("region rice.scope"), "{}", parsed.lml);
        assert!(!parsed.lml.contains("@since"), "{}", parsed.lml);
        assert!(!parsed.lml.contains("@deprecated"), "{}", parsed.lml);
        assert!(parsed.lml.contains("namespace rice {"), "{}", parsed.lml);
        assert!(parsed.lml.contains("class Requirement"), "{}", parsed.lml);
        assert!(parsed.lml.contains("/// A requirement"), "{}", parsed.lml);
        assert!(parsed.has_document_profile);
        assert!(parsed.has_annotations);

        let profile = parsed.document_profile();
        assert_eq!(profile.regions["rice.scope"].titles["en"], "Scope");
        assert_eq!(profile.class_title_regions["sample"], "rice.scope");
        assert_eq!(profile.profiles.len(), 1);
        assert_eq!(profile.profiles[0].name, "rice");
    }

    #[test]
    fn every_document_profile_construct_is_parsed_with_spans() {
        let parsed = ModelFile::parse(MODEL_WITH_EXTENSION, ModelFileKind::Selm);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let profile = &parsed.extension.profiles[0];
        assert_eq!(profile.name, "rice");
        assert!(profile.span.start < profile.span.end);
        assert_eq!(profile.span.line, 30);

        assert_eq!(profile.projections.len(), 2);
        assert_eq!(profile.projections[0].name, "html");
        assert_eq!(profile.projections[0].target, "html");
        assert!(profile.projections[0].span.start < profile.projections[0].span.end);
        assert_eq!(profile.projections[1].name, "json");
        assert_eq!(profile.projections[1].target, "json");

        assert_eq!(profile.classes.len(), 1);
        let class = &profile.classes[0];
        assert_eq!(class.name, "Sample");
        assert!(class.span.start < class.span.end);
        let role = class.role.as_ref().expect("the class declares a role");
        assert_eq!(role.role, "section");
        assert!(role.span.start < role.span.end);
        let content = class.content.as_ref().expect("the class declares content");
        let required: Vec<&str> = content.requires.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(required, vec!["title", "statement"]);
        let allowed: Vec<&str> = content.allows.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(allowed, vec!["note", "table"]);
        let title = content.title.as_ref().expect("the class binds its title");
        assert_eq!(title.region, "rice.scope");
        assert!(title.span.start < title.span.end);
        assert!(content.span.start < content.span.end);
        assert!(content
            .requires
            .iter()
            .all(|entry| entry.span.start < entry.span.end));

        assert_eq!(profile.functions.len(), 1);
        let function = &profile.functions[0];
        assert_eq!(function.name, "rice.fn.percent");
        assert_eq!(function.params.len(), 1);
        assert_eq!(function.params[0].name, "m");
        assert_eq!(function.params[0].type_name.as_deref(), Some("quantity"));
        assert!(function.params[0].span.start < function.params[0].span.end);
        assert_eq!(function.returns.as_deref(), Some("quantity"));
        assert_eq!(function.body, "convert(m * 100, to: \"%\")");
        assert!(function.span.start < function.span.end);

        assert_eq!(profile.templates.len(), 1);
        let template = &profile.templates[0];
        assert_eq!(template.name, "entry");
        assert_eq!(template.params.len(), 1);
        assert_eq!(template.params[0].name, "s");
        assert_eq!(template.params[0].type_name.as_deref(), Some("Sample"));
        assert_eq!(template.returns.as_deref(), Some("Sample"));
        assert_eq!(template.body, "mass: s.mass");
        assert!(template.span.start < template.span.end);

        assert_eq!(profile.views.len(), 1);
        let view = &profile.views[0];
        assert_eq!(view.type_value, "Sample");
        assert_eq!(view.show, "html");
        assert!(view.span.start < view.span.end);

        assert_eq!(profile.assertions.len(), 1);
        let assertion = &profile.assertions[0];
        assert_eq!(assertion.expression, "count(modules.loaded) > 0");
        assert!(assertion.span.start < assertion.span.end);

        assert_eq!(profile.surfaces.len(), 1);
        let surface = &profile.surfaces[0];
        assert_eq!(surface.name, "asciimath");
        assert_eq!(surface.members.len(), 2);
        assert_eq!(surface.members[0].name, "parse");
        assert_eq!(surface.members[0].value, "...");
        assert_eq!(surface.members[1].name, "render");
        assert_eq!(surface.members[1].value, "...");
        assert!(surface.span.start < surface.span.end);

        let config = profile
            .config
            .as_ref()
            .expect("the profile declares config");
        assert_eq!(config.options.len(), 2);
        assert_eq!(config.options[0].key, "section.refsig");
        assert_eq!(config.options[0].default.as_deref(), Some("Clause"));
        assert_eq!(config.options[1].key, "table.caption");
        assert_eq!(config.options[1].default.as_deref(), Some("Table"));
        assert!(config.options[0].span.start < config.options[0].span.end);

        let meta = profile.meta.as_ref().expect("the profile declares meta");
        assert_eq!(meta.slots.len(), 2);
        assert_eq!(meta.slots[0].name, "language");
        assert_eq!(meta.slots[0].type_name, "string");
        assert_eq!(meta.slots[1].name, "revdate");
        assert_eq!(meta.slots[1].type_name, "date");
        assert!(meta.slots[0].span.start < meta.slots[0].span.end);

        assert_eq!(profile.shorthands.len(), 1);
        assert_eq!(profile.shorthands[0].name, "strong");
        assert_eq!(profile.shorthands[0].value, "**");
        assert!(profile.shorthands[0].span.start < profile.shorthands[0].span.end);
    }

    #[test]
    fn the_documentation_and_annotations_parse_with_spans() {
        let parsed = ModelFile::parse(MODEL_WITH_EXTENSION, ModelFileKind::Selm);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let class = &parsed.documentation.classes["Requirement"];
        assert_eq!(
            class.description.as_deref(),
            Some("A requirement states what a sample must satisfy.\nIt has two lines.")
        );
        assert_eq!(class.since.as_deref(), Some("1.0"));
        assert!(class.deprecated.is_none());
        let statement = &parsed.documentation.attributes["Requirement"]["statement"];
        assert_eq!(
            statement.description.as_deref(),
            Some("The statement text.")
        );
        let deprecation = statement
            .deprecated
            .as_ref()
            .expect("the slot is deprecated");
        assert_eq!(deprecation.version.as_deref(), Some("1.1"));
        assert_eq!(deprecation.replacement.as_deref(), Some("statement"));

        assert_eq!(parsed.extension.annotations.len(), 2);
        assert!(matches!(
            parsed.extension.annotations[0].kind,
            AnnotationKind::Since(ref version) if version == "1.0"
        ));
        assert!(matches!(
            parsed.extension.annotations[1].kind,
            AnnotationKind::Deprecated(_)
        ));
        assert!(
            parsed.extension.annotations[0].span.start < parsed.extension.annotations[0].span.end
        );
        assert!(!parsed.extension.doc_comments.is_empty());
        assert!(
            parsed.extension.doc_comments[0].span.start < parsed.extension.doc_comments[0].span.end
        );
        assert_eq!(
            parsed.extension.doc_comments[0].text,
            "A requirement states what a sample must satisfy."
        );
    }

    #[test]
    fn a_canonical_namespace_passes_through_lutaml_rs_without_rewriting() {
        let source = "lml \"1.0\"\n\nnamespace rice {\n  uri \"https://example.org/ns/rice#\"\n  prefix rice\n}\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n  }\n}\n";
        let parsed = ModelFile::parse(source, ModelFileKind::Lml);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        assert_eq!(
            parsed.lml, source,
            "a plain .lml file is handed over verbatim"
        );
        let runtime = LmlRuntime::from_lml(&parsed.lml)
            .expect("lutaml-rs parses the canonical namespace block");
        let namespace = runtime
            .model()
            .namespaces
            .get("rice")
            .expect("the namespace is compiled");
        assert_eq!(
            namespace.uri.as_deref(),
            Some("https://example.org/ns/rice#")
        );
        assert_eq!(namespace.prefix.as_deref(), Some("rice"));
    }

    #[test]
    fn extract_document_profile_keeps_the_namespace_out_of_the_document_profile() {
        let source = "lml \"1.0\"\n\nnamespace rice {\n  prefix rice\n  uri \"https://example.org/ns/rice#\"\n}\n\nmodels rice {\n  class Sample { attribute mass, String }\n}\n";
        let (profile, stripped) = extract_document_profile(source);
        assert!(profile.profiles.is_empty());
        assert!(profile.regions.is_empty());
        assert!(stripped.is_none(), "a namespace is not stripped");
    }

    #[test]
    fn an_extension_declaration_in_a_plain_lml_file_is_sg_model_004() {
        let source = "lml \"1.0\"\n\n/// A documented class.\n@since: \"1.0\"\nmodels M {\n  class Sample { attribute mass, String }\n}\n\nregion m.scope {\n  title: { en: \"Scope\" }\n}\n\nprofile m {\n  projection html { target: \"html\" }\n}\n";
        let parsed = ModelFile::parse(source, ModelFileKind::Lml);
        assert_eq!(parsed.lml, source, "the LML text is not rewritten");
        assert!(!parsed.diagnostics.is_empty());
        assert!(
            parsed
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.code == "SG-Model-004"),
            "{:?}",
            parsed.diagnostics
        );
        assert!(
            parsed
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains(".selm")),
            "{:?}",
            parsed.diagnostics
        );
        assert!(
            parsed
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.span.is_some()),
            "{:?}",
            parsed.diagnostics
        );
    }

    #[test]
    fn malformed_profile_blocks_are_sg_model_004() {
        let sources = [
            "lml \"1.0\"\n\nprofile {\n  projection html { target: \"html\" }\n}\n",
            "lml \"1.0\"\n\nprofile m {\n  projection html { target: \"html\" }\n",
            "lml \"1.0\"\n\nprofile m {\n  class S {\n    role: \n  }\n}\n",
            "lml \"1.0\"\n\nprofile m {\n  projection p { target: \"html }\n}\n",
            "lml \"1.0\"\n\nprofile m {\n  projection p { }\n}\n",
            "lml \"1.0\"\n\nprofile m {\n  view S { }\n}\n",
            "lml \"1.0\"\n\nprofile m {\n  view S { show: \"html }\n}\n",
            "lml \"1.0\"\n\nprofile m {\n  assert:\n}\n",
            "lml \"1.0\"\n\nprofile m {\n  template t(x: q) -> { }\n}\n",
        ];
        for source in sources {
            let parsed = ModelFile::parse(source, ModelFileKind::Selm);
            assert!(
                parsed
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "SG-Model-004"),
                "expected SG-Model-004 for {source:?}, got {:?}",
                parsed.diagnostics
            );
        }
    }

    #[test]
    fn malformed_region_blocks_are_sg_model_004() {
        let sources = [
            "lml \"1.0\"\n\nregion r {\n}\n",
            "lml \"1.0\"\n\nregion {\n  title: { en: \"Scope\" }\n}\n",
            "lml \"1.0\"\n\nregion r {\n  title: { en: \"Scope }\n}\n",
            "lml \"1.0\"\n\nregion r {\n  title: { en }\n}\n",
        ];
        for source in sources {
            let parsed = ModelFile::parse(source, ModelFileKind::Selm);
            assert!(
                parsed
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "SG-Model-004"),
                "expected SG-Model-004 for {source:?}, got {:?}",
                parsed.diagnostics
            );
        }
    }

    #[test]
    fn malformed_annotations_are_sg_model_004() {
        let sources = [
            "lml \"1.0\"\n\n@since: \"1.0\nmodels M {\n  class S { attribute a, String }\n}\n",
            "lml \"1.0\"\n\n@unknown: \"1.0\"\nmodels M {\n  class S { attribute a, String }\n}\n",
            "lml \"1.0\"\n\nmodels M {\n  @deprecated: \"1.1\", bogus: x\n  class S { attribute a, String }\n}\n",
            "lml \"1.0\"\n\n@since:\nmodels M {\n  class S { attribute a, String }\n}\n",
        ];
        for source in sources {
            let parsed = ModelFile::parse(source, ModelFileKind::Selm);
            assert!(
                parsed
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "SG-Model-004"),
                "expected SG-Model-004 for {source:?}, got {:?}",
                parsed.diagnostics
            );
        }
    }

    #[test]
    fn unknown_profile_members_are_sg_model_005() {
        let sources = [
            "lml \"1.0\"\n\nprofile m {\n  bogus: value\n}\n",
            "lml \"1.0\"\n\nprofile m {\n  class S {\n    colour: red\n  }\n}\n",
            "lml \"1.0\"\n\nprofile m {\n  class S {\n    content: {\n      produces: x\n    }\n  }\n}\n",
            "lml \"1.0\"\n\nprofile m {\n  projection p {\n    bogus: x\n  }\n}\n",
            "lml \"1.0\"\n\nprofile m {\n  view S {\n    bogus: x\n  }\n}\n",
        ];
        for source in sources {
            let parsed = ModelFile::parse(source, ModelFileKind::Selm);
            assert!(
                parsed
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "SG-Model-005"),
                "expected SG-Model-005 for {source:?}, got {:?}",
                parsed.diagnostics
            );
        }
    }

    #[test]
    fn the_standard_fixture_declarations_produce_no_diagnostics() {
        let source = r#"lml "1.0"

namespace iso_standard {
  prefix iso
  uri "https://www.selagraph.org/ns/iso-standard#"
}

models IsoStandard {
  class Section {
    attribute title, String
  }

  class Section.Scope < Section {
    attribute statement, String
  }
}

region iso-standard.scope {
  title: {
    en: "Scope"
    fr: "Domaine d'application"
  }
}

profile iso-standard {
  class Section.Scope {
    role: section
    content: {
      title: region(iso-standard.scope)
    }
  }

  projection html { target: "html" }
}
"#;
        let parsed = ModelFile::parse(source, ModelFileKind::Selm);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        assert_eq!(
            parsed.document_profile().class_title_regions["section.scope"],
            "iso-standard.scope"
        );
    }

    #[test]
    fn a_model_or_namespace_named_profile_is_not_an_extension_block() {
        let source = "lml \"1.0\"\n\nnamespace profile {\n  prefix p\n  uri \"https://example.org/ns/p#\"\n}\n\nmodels region {\n  class Sample { attribute mass, String }\n}\n";
        let parsed = ModelFile::parse(source, ModelFileKind::Lml);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        assert_eq!(parsed.lml, source);
    }

    #[test]
    fn a_compact_profile_class_and_function_parse() {
        let source = r#"lml "1.0"

profile rice {
  class Section.Scope < Section { role: section content: { requires: title allows: [statement, note] title: region(rice.scope.title) } }
  fn rice.fn.identity(x: quantity) -> quantity { x }
  template entry(s: rice.sample) -> rice.sample { s }
  view rice.sample { show: html }
  assert: ""
  shorthand strong: **
}
"#;
        let parsed = ModelFile::parse(source, ModelFileKind::Selm);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let profile = &parsed.extension.profiles[0];
        let class = &profile.classes[0];
        assert_eq!(class.name, "Section.Scope");
        assert_eq!(class.parent.as_deref(), Some("Section"));
        assert_eq!(
            class.role.as_ref().map(|role| role.role.as_str()),
            Some("section")
        );
        let content = class.content.as_ref().expect("the content model parses");
        assert_eq!(content.requires[0].name, "title");
        let allows: Vec<&str> = content
            .allows
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(allows, vec!["statement", "note"]);
        assert_eq!(
            content.title.as_ref().map(|title| title.region.as_str()),
            Some("rice.scope.title")
        );
        let function = &profile.functions[0];
        assert_eq!(function.name, "rice.fn.identity");
        assert_eq!(function.params[0].name, "x");
        assert_eq!(function.returns.as_deref(), Some("quantity"));
        assert_eq!(function.body, "x");
        assert_eq!(
            parsed.document_profile().class_title_regions["section.scope"],
            "rice.scope.title"
        );
        assert_eq!(profile.templates[0].body, "s");
        assert_eq!(profile.views[0].show, "html");
        assert_eq!(profile.assertions[0].expression, "");
        assert_eq!(profile.shorthands[0].name, "strong");
        assert_eq!(profile.shorthands[0].value, "**");
    }

    #[test]
    fn an_orphan_doc_comment_is_sg_model_004() {
        for source in [
            "lml \"1.0\"\n\nmodels M {\n  /// Floating documentation.\n}\n",
            "lml \"1.0\"\n\nmodels M {\n  /// Floating documentation.\n\n  class S { attribute a, String }\n}\n",
            "lml \"1.0\"\n\n@since: \"1.0\"\n\nmodels M {\n  class S { attribute a, String }\n}\n",
        ] {
            let parsed = ModelFile::parse(source, ModelFileKind::Selm);
            assert!(
                parsed
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "SG-Model-004"),
                "expected SG-Model-004 for {source:?}, got {:?}",
                parsed.diagnostics
            );
        }
    }

    #[test]
    fn derived_slots_named_instances_and_transforms_are_extracted() {
        let source = r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  class Grain {
    length: number
    width: number
    aspect: number derive: "length / width"
    attribute read, Number { derive: "aspect * 2" }
  }
  class Variety {
    attribute name, String
    instance indica { name: "indica" }
    instance japonica: { name: "japonica" }
  }
}

transform rice-to-relaton {
  from: rice.sample
  to: relaton.bibliographic-item
  title: title
  total: amount * 2
}
"#;
        let parsed = ModelFile::parse(source, ModelFileKind::Selm);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        assert_eq!(parsed.constructs.derived_slots.len(), 2);
        let aspect = &parsed.constructs.derived_slots[0];
        assert_eq!(aspect.class_name, "Grain");
        assert_eq!(aspect.attribute, "aspect");
        assert_eq!(aspect.expression, "length / width");
        let read = &parsed.constructs.derived_slots[1];
        assert_eq!(read.attribute, "read");
        assert_eq!(read.expression, "aspect * 2");
        assert_eq!(parsed.constructs.instances.len(), 2);
        assert_eq!(parsed.constructs.instances[0].class_name, "Variety");
        assert_eq!(parsed.constructs.instances[0].name, "indica");
        assert_eq!(
            parsed.constructs.instances[0].slots.get("name"),
            Some(&crate::core::Value::Text("indica".into()))
        );
        assert_eq!(parsed.constructs.instances[1].name, "japonica");
        assert_eq!(parsed.constructs.transforms.len(), 1);
        let transform = &parsed.constructs.transforms[0];
        assert_eq!(transform.name, "rice-to-relaton");
        assert_eq!(transform.from.as_deref(), Some("rice.sample"));
        assert_eq!(transform.to.as_deref(), Some("relaton.bibliographic-item"));
        assert_eq!(transform.mappings.len(), 2);
        assert_eq!(transform.mappings[0].slot, "title");
        assert_eq!(transform.mappings[0].expression, "title");
        assert_eq!(transform.mappings[1].expression, "amount * 2");
        // The blanked LML keeps every line and column.
        assert_eq!(parsed.lml.lines().count(), source.lines().count());
        assert_eq!(parsed.lml.len(), source.len());
        assert!(!parsed.lml.contains("derive"));
        assert!(!parsed.lml.contains("instance indica"));
        assert!(!parsed.lml.contains("transform rice-to-relaton"));
    }

    #[test]
    fn a_bare_transform_declaration_parses() {
        let source = "lml \"1.0\"\n\nmodels M {\n  class S { attribute a, String }\n}\n\ntransform rice-to-relaton\n";
        let parsed = ModelFile::parse(source, ModelFileKind::Lml);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        assert_eq!(parsed.constructs.transforms.len(), 1);
        assert_eq!(parsed.constructs.transforms[0].name, "rice-to-relaton");
        assert!(parsed.constructs.transforms[0].from.is_none());
        assert_eq!(parsed.lml.lines().count(), source.lines().count());
        assert_eq!(parsed.lml.len(), source.len());
    }

    #[test]
    fn a_malformed_transform_is_sg_model_004() {
        let parsed = ModelFile::parse("lml \"1.0\"\n\ntransform {\n}\n", ModelFileKind::Selm);
        assert!(
            parsed
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Model-004"),
            "{:?}",
            parsed.diagnostics
        );
    }

    #[test]
    fn a_profile_class_acyclic_declaration_parses() {
        let source = "lml \"1.0\"\n\nmodels M {\n  class Concept {\n    attribute broader, Concept\n    attribute narrower, Concept\n  }\n}\n\nprofile m {\n  class Concept {\n    acyclic: [broader, narrower]\n  }\n}\n";
        let parsed = ModelFile::parse(source, ModelFileKind::Selm);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let class = &parsed.extension.profiles[0].classes[0];
        assert_eq!(
            class.acyclic,
            Some(vec!["broader".to_string(), "narrower".to_string()])
        );
        // A single slot name without brackets is a one-entry acyclic list.
        let single = source.replace("acyclic: [broader, narrower]", "acyclic: broader");
        let parsed = ModelFile::parse(&single, ModelFileKind::Selm);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        assert_eq!(
            parsed.extension.profiles[0].classes[0].acyclic,
            Some(vec!["broader".to_string()])
        );
    }

    #[test]
    fn a_malformed_acyclic_declaration_is_sg_model_004() {
        for declaration in [
            "acyclic broader",
            "acyclic: [broader",
            "acyclic:",
            "acyclic: [broader, ]",
        ] {
            let source = format!(
                "lml \"1.0\"\n\nmodels M {{\n  class Concept {{\n    attribute broader, Concept\n  }}\n}}\n\nprofile m {{\n  class Concept {{\n    {declaration}\n  }}\n}}\n"
            );
            let parsed = ModelFile::parse(&source, ModelFileKind::Selm);
            if declaration == "acyclic: [broader, ]" {
                // A trailing comma is admitted in the list.
                assert!(
                    parsed.diagnostics.is_empty(),
                    "{declaration}: {:?}",
                    parsed.diagnostics
                );
                continue;
            }
            assert!(
                parsed
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "SG-Model-004"),
                "{declaration}: expected SG-Model-004, got {:?}",
                parsed.diagnostics
            );
        }
    }
}
