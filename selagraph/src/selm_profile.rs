//! The Selagraph authoring lens (`selm`) as a canonical LML profile
//! (selagraph/selagraph-rs#162).
//!
//! A `.selm` model file has two layers: the LML model layer and the Selagraph
//! model extension (`profile` and `region` blocks, documentation comments and
//! `@since` / `@deprecated` annotations). This module compiles the extension
//! into canonical LML profile instances in the `selm:` namespace and back:
//!
//! * [`selm_to_canonical`] — parse a `.selm` model file, canonicalize its LML
//!   layer through `lutaml-rs`, declare `require "selm/1.0"` and the `selm`
//!   namespace, and encode every extension declaration as a typed
//!   `selm::*` canonical LML instance;
//! * [`canonical_to_selm`] — read those `selm::*` instances back and render
//!   the `.selm` authoring lens;
//! * [`round_trip`] — verify the canonical form is a fixed point and that the
//!   re-encoded extension graph is identical (lossless semantics).
//!
//! No LML syntax is parsed here: both layers use the `lutaml-rs` LML parser.
//! The extension constructs are those of [`crate::model`].

use std::collections::BTreeMap;
use std::sync::OnceLock;

use lutaml_rs::lml::{
    format_canonical, parse_lml, LmlAttribute, LmlDocument, LmlInstance, LmlLiteral, LmlNamespace,
    LmlRuntime,
};
use serde_json::{json, Value as Json};

use crate::canonical_lml::lml_error_diagnostic;
use crate::core::{Diagnostic, Span};
use crate::lml::{ModuleSchema, Vocabulary};
use crate::model::{
    AssertDecl, ConfigDecl, ConfigOption, ContentEntry, ContentModelDecl, Deprecation,
    Documentation, FunctionDecl, FunctionParam, MetaDecl, MetaSlot, ModelExtension, ModelFile,
    ModelFileKind, ProfileClassDecl, ProfileDecl, ProjectionDecl, RegionDecl, RoleDecl,
    ShorthandDecl, SurfaceDecl, SurfaceMember, TemplateDecl, TitleRegionDecl, ViewDecl,
};
use crate::profile::{
    ProfileManifest, SELM_PROFILE_MODEL, SELM_PROFILE_PREFIX, SELM_PROFILE_URI,
    SELM_PROFILE_VERSION,
};

/// The report of a `.selm` ↔ canonical LML round-trip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelmRoundTrip {
    /// The canonical LML text.
    pub canonical: String,
    /// The `.selm` authoring text decoded from the canonical form.
    pub selm: String,
    /// Whether the canonical form is a fixed point.
    pub fixed_point: bool,
    /// Whether re-encoding the decoded `.selm` gives the same canonical text.
    pub lossless: bool,
}

/// Compile a `.selm` model file to canonical LML.
pub fn selm_to_canonical(source: &str) -> Result<String, Vec<Diagnostic>> {
    let model = ModelFile::parse(source, ModelFileKind::Selm);
    if !model.diagnostics.is_empty() {
        return Err(model.diagnostics);
    }
    let mut document = parse_lml(&model.lml).map_err(|error| vec![lml_error_diagnostic(&error)])?;
    let instances = encode_extension(&model.extension);
    if instances.is_empty() {
        return Ok(format_canonical(&document));
    }
    ensure_selm_profile(&mut document);
    append_instances(&mut document, instances);
    let canonical = format_canonical(&document);
    Ok(canonical)
}

/// Compile canonical LML profile instances back to `.selm` authoring syntax.
pub fn canonical_to_selm(source: &str) -> Result<String, Vec<Diagnostic>> {
    let mut document = parse_lml(source).map_err(|error| vec![lml_error_diagnostic(&error)])?;
    let instances = take_selm_instances(&mut document);
    let extension = decode_extension(&instances);
    let lml = format_canonical(&document);
    let extension_text = render_extension(&extension);
    if extension_text.trim().is_empty() {
        Ok(lml)
    } else if lml.trim().is_empty() {
        Ok(extension_text)
    } else {
        Ok(format!("{}\n{}", lml.trim_end(), extension_text))
    }
}

/// Round-trip a `.selm` model file through canonical LML.
pub fn round_trip(source: &str) -> Result<SelmRoundTrip, Vec<Diagnostic>> {
    let canonical = selm_to_canonical(source)?;
    let fixed_point = crate::canonical_lml::fixed_point_of(&canonical);
    let selm = canonical_to_selm(&canonical)?;
    let reencoded = selm_to_canonical(&selm)?;
    let lossless = reencoded == canonical;
    if !fixed_point || !lossless {
        return Err(vec![Diagnostic {
            constraint: Some("selm profile canonical round-trip".to_string()),
            suggestion: None,
            code: "SG-Lml-002".to_string(),
            path: "selm".to_string(),
            slot: None,
            value: None,
            message: "the Selagraph profile canonical LML round-trip is lossy".to_string(),
            span: None,
        }]);
    }
    Ok(SelmRoundTrip {
        canonical,
        selm,
        fixed_point,
        lossless,
    })
}

/// The published Selagraph profile model as canonical LML, validated through
/// `lutaml-rs` (returns the canonical text).
pub fn selm_profile_model() -> Result<String, Vec<Diagnostic>> {
    crate::canonical_lml::canonicalize(SELM_PROFILE_MODEL)
}

/// The parsed Selagraph profile model schema (cached): the classes and enums
/// the published `selm` profile model declares (`selm.node`, `selm.slot`,
/// `selm.region`, …).
pub fn module_schema() -> ModuleSchema {
    static SCHEMA: OnceLock<ModuleSchema> = OnceLock::new();
    SCHEMA
        .get_or_init(|| {
            let runtime = LmlRuntime::from_lml(SELM_PROFILE_MODEL)
                .expect("the embedded Selagraph canonical LML profile model parses");
            let mut schema = crate::lml::module_from_runtime(SELM_PROFILE_PREFIX, &runtime);
            schema.original_source = Some(SELM_PROFILE_MODEL.to_string());
            schema
        })
        .clone()
}

/// The Selagraph profile built-in module entry: `use selm` loads the classes
/// of the published `selm` profile model into the vocabulary and exposes them
/// to `types.available` and `model.describe`.
pub fn builtin_module() -> crate::modules::BuiltinModule {
    crate::modules::BuiltinModule {
        name: SELM_PROFILE_PREFIX.to_string(),
        schema: Some(module_schema()),
        regions: Default::default(),
    }
}

/// Whether a model source declares the Selagraph profile: a `selm` namespace
/// declaration, a `require "selm/…"` line, or the reserved namespace URI.
pub fn source_declares_selm(source: &str) -> bool {
    source.contains(SELM_PROFILE_URI)
        || source.contains("require \"selm")
        || source.contains("namespace selm")
}

/// The vocabulary that includes the Selagraph profile classes (for callers
/// that want the `selm` types without loading a document).
pub fn vocabulary() -> Vocabulary {
    let mut vocabulary = Vocabulary::default();
    vocabulary
        .modules
        .insert(SELM_PROFILE_PREFIX.to_string(), module_schema());
    vocabulary.resolve_inheritance();
    vocabulary
}

/// Whether a module schema declares the Selagraph profile.
pub fn schema_is_selm(schema: &ModuleSchema) -> bool {
    schema
        .namespaces
        .values()
        .any(|namespace| namespace.uri.as_deref() == Some(SELM_PROFILE_URI))
        || schema
            .original_source
            .as_deref()
            .is_some_and(source_declares_selm)
}

/// The JSON report of the Selagraph profile: manifest, model and capabilities.
pub fn selm_profile_info() -> Json {
    let manifest = ProfileManifest::selm();
    json!({
        "profile": manifest.to_json(),
        "manifest_lml": manifest.to_lml(),
        "model_lml": SELM_PROFILE_MODEL,
        "canonical_model_lml": selm_profile_model().ok(),
        "capabilities": crate::profile::capabilities_for(&manifest),
    })
}

fn ensure_selm_profile(document: &mut LmlDocument) {
    if !document
        .requires
        .iter()
        .any(|require| crate::profile::parse_requirement(require).profile == SELM_PROFILE_PREFIX)
    {
        document
            .requires
            .push(format!("{SELM_PROFILE_PREFIX}/{SELM_PROFILE_VERSION}"));
    }
    if !document.namespaces.iter().any(|namespace| {
        namespace.name.as_deref() == Some(SELM_PROFILE_PREFIX)
            || namespace.prefix.as_deref() == Some(SELM_PROFILE_PREFIX)
    }) {
        document.namespaces.push(LmlNamespace {
            name: Some(SELM_PROFILE_PREFIX.to_string()),
            prefix: Some(SELM_PROFILE_PREFIX.to_string()),
            uri: Some(SELM_PROFILE_URI.to_string()),
            position: None,
        });
    }
}

fn append_instances(document: &mut LmlDocument, instances: Vec<LmlInstance>) {
    match &mut document.instances {
        Some(collection) => collection.instances.extend(instances),
        None => {
            document.instances = Some(lutaml_rs::lml::LmlInstanceCollection {
                instances,
                ..Default::default()
            });
        }
    }
}

fn is_selm_instance(instance: &LmlInstance) -> bool {
    instance
        .r#type
        .as_deref()
        .is_some_and(|kind| kind.starts_with("selm::"))
}

fn take_selm_instances(document: &mut LmlDocument) -> Vec<LmlInstance> {
    let mut out = Vec::new();
    if document.instance.as_deref().is_some_and(is_selm_instance) {
        if let Some(instance) = document.instance.take() {
            out.push(*instance);
        }
    }
    if let Some(collection) = &mut document.instances {
        let (selm, rest): (Vec<LmlInstance>, Vec<LmlInstance>) =
            std::mem::take(&mut collection.instances)
                .into_iter()
                .partition(is_selm_instance);
        collection.instances = rest;
        out.extend(selm);
    }
    let empty = document.instances.as_ref().is_some_and(|collection| {
        collection.instances.is_empty()
            && collection.imports.is_empty()
            && collection.exports.is_empty()
            && collection.collections.is_empty()
    });
    if empty {
        document.instances = None;
    }
    out
}

// --- encoding: Selagraph extension AST -> canonical LML instances ---------------

fn instance(kind: &str, attributes: Vec<LmlAttribute>) -> LmlInstance {
    LmlInstance {
        r#type: Some(format!("selm::{kind}")),
        attributes,
        ..Default::default()
    }
}

fn string_attr(name: &str, value: &str) -> LmlAttribute {
    LmlAttribute {
        name: Some(name.to_string()),
        value: Some(LmlLiteral::string(value.to_string())),
        ..Default::default()
    }
}

fn list_attr(name: &str, values: &[String]) -> LmlAttribute {
    LmlAttribute {
        name: Some(name.to_string()),
        value: Some(LmlLiteral::array(
            values
                .iter()
                .map(|value| LmlLiteral::string(value.clone()))
                .collect(),
        )),
        ..Default::default()
    }
}

fn map_attr(name: &str, map: &BTreeMap<String, String>) -> LmlAttribute {
    LmlAttribute {
        name: Some(name.to_string()),
        value: Some(LmlLiteral::object(
            map.iter()
                .map(|(key, value)| (key.clone(), LmlLiteral::string(value.clone())))
                .collect(),
        )),
        ..Default::default()
    }
}

fn child_attr(name: &str, instance: LmlInstance) -> LmlAttribute {
    LmlAttribute {
        name: Some(name.to_string()),
        instances: vec![instance],
        ..Default::default()
    }
}

fn documentation_attrs(documentation: &Documentation, attributes: &mut Vec<LmlAttribute>) {
    if let Some(description) = &documentation.description {
        attributes.push(string_attr("description", description));
    }
    if let Some(since) = &documentation.since {
        attributes.push(string_attr("since", since));
    }
    if let Some(deprecated) = &documentation.deprecated {
        if let Some(version) = &deprecated.version {
            attributes.push(string_attr("deprecated_version", version));
        }
        if let Some(replacement) = &deprecated.replacement {
            attributes.push(string_attr("deprecated_replacement", replacement));
        }
    }
}

fn encode_extension(extension: &ModelExtension) -> Vec<LmlInstance> {
    let mut instances = Vec::new();
    for profile in &extension.profiles {
        instances.push(encode_profile(profile));
    }
    for region in &extension.regions {
        instances.push(encode_region(region));
    }
    instances
}

fn encode_profile(profile: &ProfileDecl) -> LmlInstance {
    let mut attributes = vec![string_attr("name", &profile.name)];
    documentation_attrs(&profile.documentation, &mut attributes);
    for projection in &profile.projections {
        attributes.push(child_attr("projection", encode_projection(projection)));
    }
    for class in &profile.classes {
        attributes.push(child_attr("class", encode_profile_class(class)));
    }
    for function in &profile.functions {
        attributes.push(child_attr("function", encode_function(function)));
    }
    for template in &profile.templates {
        attributes.push(child_attr("template_decl", encode_template(template)));
    }
    for view in &profile.views {
        attributes.push(child_attr("view", encode_view(view)));
    }
    for assertion in &profile.assertions {
        attributes.push(child_attr("assertion", encode_assertion(assertion)));
    }
    for surface in &profile.surfaces {
        attributes.push(child_attr("surface", encode_surface(surface)));
    }
    if let Some(config) = &profile.config {
        attributes.push(child_attr("config", encode_config(config)));
    }
    if let Some(meta) = &profile.meta {
        attributes.push(child_attr("meta", encode_meta(meta)));
    }
    for shorthand in &profile.shorthands {
        attributes.push(child_attr("shorthand", encode_shorthand(shorthand)));
    }
    instance("ProfileBlock", attributes)
}

fn encode_projection(projection: &ProjectionDecl) -> LmlInstance {
    let mut attributes = vec![
        string_attr("name", &projection.name),
        string_attr("target", &projection.target),
    ];
    documentation_attrs(&projection.documentation, &mut attributes);
    instance("Projection", attributes)
}

fn encode_profile_class(class: &ProfileClassDecl) -> LmlInstance {
    let mut attributes = vec![string_attr("name", &class.name)];
    if let Some(parent) = &class.parent {
        attributes.push(string_attr("parent", parent));
    }
    if let Some(role) = &class.role {
        attributes.push(string_attr("role", &role.role));
    }
    if let Some(content) = &class.content {
        attributes.push(child_attr("content", encode_content(content)));
    }
    if let Some(kind) = &class.kind {
        attributes.push(list_attr("kind", kind));
    }
    if let Some(nature) = &class.nature {
        attributes.push(list_attr("nature", nature));
    }
    if let Some(layer) = &class.layer {
        attributes.push(list_attr("layer", layer));
    }
    if let Some(acyclic) = &class.acyclic {
        attributes.push(list_attr("acyclic", acyclic));
    }
    if !class.attributes.is_empty() {
        attributes.push(map_attr("attributes", &class.attributes));
    }
    documentation_attrs(&class.documentation, &mut attributes);
    instance("Class", attributes)
}

fn encode_content(content: &ContentModelDecl) -> LmlInstance {
    let mut attributes = Vec::new();
    if !content.requires.is_empty() {
        attributes.push(list_attr(
            "requires",
            &content
                .requires
                .iter()
                .map(|entry| entry.name.clone())
                .collect::<Vec<_>>(),
        ));
    }
    if !content.allows.is_empty() {
        attributes.push(list_attr(
            "allows",
            &content
                .allows
                .iter()
                .map(|entry| entry.name.clone())
                .collect::<Vec<_>>(),
        ));
    }
    if let Some(title) = &content.title {
        attributes.push(string_attr("title", &title.region));
    }
    instance("ContentModel", attributes)
}

fn encode_params(params: &[FunctionParam]) -> Vec<LmlInstance> {
    params
        .iter()
        .map(|param| {
            let mut attributes = vec![string_attr("name", &param.name)];
            if let Some(type_name) = &param.type_name {
                attributes.push(string_attr("type_name", type_name));
            }
            if let Some(default) = &param.default {
                attributes.push(string_attr("default", default));
            }
            instance("Param", attributes)
        })
        .collect()
}

fn encode_function(function: &FunctionDecl) -> LmlInstance {
    let mut attributes = vec![
        string_attr("name", &function.name),
        string_attr("body", &function.body),
    ];
    if let Some(returns) = &function.returns {
        attributes.push(string_attr("returns", returns));
    }
    for param in encode_params(&function.params) {
        attributes.push(child_attr("param", param));
    }
    documentation_attrs(&function.documentation, &mut attributes);
    instance("Function", attributes)
}

fn encode_template(template: &TemplateDecl) -> LmlInstance {
    let mut attributes = vec![
        string_attr("name", &template.name),
        string_attr("body", &template.body),
    ];
    if let Some(returns) = &template.returns {
        attributes.push(string_attr("returns", returns));
    }
    for param in encode_params(&template.params) {
        attributes.push(child_attr("param", param));
    }
    documentation_attrs(&template.documentation, &mut attributes);
    instance("Template", attributes)
}

fn encode_view(view: &ViewDecl) -> LmlInstance {
    let mut attributes = vec![
        string_attr("name", &view.type_value),
        string_attr("show", &view.show),
    ];
    documentation_attrs(&view.documentation, &mut attributes);
    instance("View", attributes)
}

fn encode_assertion(assertion: &AssertDecl) -> LmlInstance {
    let mut attributes = vec![string_attr("expression", &assertion.expression)];
    documentation_attrs(&assertion.documentation, &mut attributes);
    instance("Assertion", attributes)
}

fn encode_surface(surface: &SurfaceDecl) -> LmlInstance {
    let mut attributes = vec![string_attr("name", &surface.name)];
    for member in &surface.members {
        attributes.push(child_attr(
            "member",
            instance(
                "SurfaceMember",
                vec![
                    string_attr("name", &member.name),
                    string_attr("value", &member.value),
                ],
            ),
        ));
    }
    documentation_attrs(&surface.documentation, &mut attributes);
    instance("Surface", attributes)
}

fn encode_config(config: &ConfigDecl) -> LmlInstance {
    let mut attributes = Vec::new();
    for option in &config.options {
        let mut option_attributes = vec![
            string_attr("key", &option.key),
            string_attr("value", &option.value),
        ];
        if let Some(default) = &option.default {
            option_attributes.push(string_attr("default", default));
        }
        attributes.push(child_attr(
            "option",
            instance("ConfigOption", option_attributes),
        ));
    }
    documentation_attrs(&config.documentation, &mut attributes);
    instance("Config", attributes)
}

fn encode_meta(meta: &MetaDecl) -> LmlInstance {
    let mut attributes = Vec::new();
    for slot in &meta.slots {
        attributes.push(child_attr(
            "slot",
            instance(
                "MetaSlot",
                vec![
                    string_attr("name", &slot.name),
                    string_attr("type_name", &slot.type_name),
                ],
            ),
        ));
    }
    documentation_attrs(&meta.documentation, &mut attributes);
    instance("Meta", attributes)
}

fn encode_shorthand(shorthand: &ShorthandDecl) -> LmlInstance {
    let mut attributes = vec![
        string_attr("name", &shorthand.name),
        string_attr("value", &shorthand.value),
    ];
    documentation_attrs(&shorthand.documentation, &mut attributes);
    instance("Shorthand", attributes)
}

fn encode_region(region: &RegionDecl) -> LmlInstance {
    let mut attributes = vec![string_attr("name", &region.name)];
    attributes.push(map_attr("titles", &region.titles));
    documentation_attrs(&region.documentation, &mut attributes);
    instance("Region", attributes)
}

// --- decoding: canonical LML instances -> Selagraph extension AST ---------------

fn attr_string(instance: &LmlInstance, name: &str) -> Option<String> {
    instance
        .attributes
        .iter()
        .find(|attribute| attribute.name_str() == name)
        .and_then(|attribute| attribute.value.as_ref())
        .and_then(|literal| literal.as_str())
        .map(str::to_string)
}

fn attr_list(instance: &LmlInstance, name: &str) -> Vec<String> {
    instance
        .attributes
        .iter()
        .find(|attribute| attribute.name_str() == name)
        .and_then(|attribute| attribute.value.as_ref())
        .map(|literal| {
            literal
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

fn attr_map(instance: &LmlInstance, name: &str) -> BTreeMap<String, String> {
    instance
        .attributes
        .iter()
        .find(|attribute| attribute.name_str() == name)
        .and_then(|attribute| attribute.value.as_ref())
        .and_then(|literal| literal.as_object())
        .map(|object| {
            object
                .iter()
                .filter_map(|(key, value)| {
                    value.as_str().map(|text| (key.clone(), text.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn child_instances<'a>(instance: &'a LmlInstance, name: &str) -> Vec<&'a LmlInstance> {
    instance
        .attributes
        .iter()
        .filter(|attribute| attribute.name_str() == name)
        .flat_map(|attribute| attribute.instances.iter())
        .collect()
}

fn first_child<'a>(instance: &'a LmlInstance, name: &str) -> Option<&'a LmlInstance> {
    child_instances(instance, name).into_iter().next()
}

fn documentation_of(instance: &LmlInstance) -> Documentation {
    let description = attr_string(instance, "description");
    let since = attr_string(instance, "since");
    let deprecated_version = attr_string(instance, "deprecated_version");
    let deprecated_replacement = attr_string(instance, "deprecated_replacement");
    let deprecated = if deprecated_version.is_some() || deprecated_replacement.is_some() {
        Some(Deprecation {
            version: deprecated_version,
            replacement: deprecated_replacement,
        })
    } else {
        None
    };
    Documentation {
        description,
        since,
        deprecated,
    }
}

fn default_span() -> Span {
    Span::new(0, 0, 1, 1)
}

fn decode_extension(instances: &[LmlInstance]) -> ModelExtension {
    let mut extension = ModelExtension::default();
    for item in instances {
        let kind = item.r#type.as_deref().unwrap_or("");
        match kind {
            "selm::ProfileBlock" => {
                extension.profiles.push(decode_profile(item));
            }
            "selm::Region" => extension.regions.push(decode_region(item)),
            _ => {}
        }
    }
    extension
}

fn decode_profile(instance: &LmlInstance) -> ProfileDecl {
    let mut profile = ProfileDecl {
        name: attr_string(instance, "name").unwrap_or_default(),
        span: default_span(),
        documentation: documentation_of(instance),
        ..Default::default()
    };
    for child in child_instances(instance, "projection") {
        profile.projections.push(ProjectionDecl {
            name: attr_string(child, "name").unwrap_or_default(),
            target: attr_string(child, "target").unwrap_or_default(),
            span: default_span(),
            documentation: documentation_of(child),
        });
    }
    for child in child_instances(instance, "class") {
        profile.classes.push(decode_profile_class(child));
    }
    for child in child_instances(instance, "function") {
        profile.functions.push(decode_function(child));
    }
    for child in child_instances(instance, "template_decl") {
        profile.templates.push(decode_template(child));
    }
    for child in child_instances(instance, "view") {
        profile.views.push(ViewDecl {
            type_value: attr_string(child, "name")
                .or_else(|| attr_string(child, "type_value"))
                .unwrap_or_default(),
            show: attr_string(child, "show").unwrap_or_default(),
            span: default_span(),
            documentation: documentation_of(child),
        });
    }
    for child in child_instances(instance, "assertion") {
        profile.assertions.push(AssertDecl {
            expression: attr_string(child, "expression").unwrap_or_default(),
            span: default_span(),
            documentation: documentation_of(child),
        });
    }
    for child in child_instances(instance, "surface") {
        let mut surface = SurfaceDecl {
            name: attr_string(child, "name").unwrap_or_default(),
            members: Vec::new(),
            span: default_span(),
            documentation: documentation_of(child),
        };
        for member in child_instances(child, "member") {
            surface.members.push(SurfaceMember {
                name: attr_string(member, "name").unwrap_or_default(),
                value: attr_string(member, "value").unwrap_or_default(),
                span: default_span(),
            });
        }
        profile.surfaces.push(surface);
    }
    if let Some(child) = first_child(instance, "config") {
        let mut config = ConfigDecl {
            options: Vec::new(),
            span: default_span(),
            documentation: documentation_of(child),
        };
        for option in child_instances(child, "option") {
            config.options.push(ConfigOption {
                key: attr_string(option, "key").unwrap_or_default(),
                default: attr_string(option, "default"),
                value: attr_string(option, "value").unwrap_or_default(),
                span: default_span(),
            });
        }
        profile.config = Some(config);
    }
    if let Some(child) = first_child(instance, "meta") {
        let mut meta = MetaDecl {
            slots: Vec::new(),
            span: default_span(),
            documentation: documentation_of(child),
        };
        for slot in child_instances(child, "slot") {
            meta.slots.push(MetaSlot {
                name: attr_string(slot, "name").unwrap_or_default(),
                type_name: attr_string(slot, "type_name").unwrap_or_default(),
                span: default_span(),
            });
        }
        profile.meta = Some(meta);
    }
    for child in child_instances(instance, "shorthand") {
        profile.shorthands.push(ShorthandDecl {
            name: attr_string(child, "name").unwrap_or_default(),
            value: attr_string(child, "value").unwrap_or_default(),
            span: default_span(),
            documentation: documentation_of(child),
        });
    }
    profile
}

fn decode_profile_class(instance: &LmlInstance) -> ProfileClassDecl {
    let class = ProfileClassDecl {
        name: attr_string(instance, "name").unwrap_or_default(),
        parent: attr_string(instance, "parent"),
        span: default_span(),
        role: attr_string(instance, "role").map(|role| RoleDecl {
            role,
            span: default_span(),
        }),
        content: first_child(instance, "content").map(decode_content),
        kind: instance
            .attributes
            .iter()
            .find(|attribute| attribute.name_str() == "kind")
            .map(|_| attr_list(instance, "kind")),
        nature: instance
            .attributes
            .iter()
            .find(|attribute| attribute.name_str() == "nature")
            .map(|_| attr_list(instance, "nature")),
        layer: instance
            .attributes
            .iter()
            .find(|attribute| attribute.name_str() == "layer")
            .map(|_| attr_list(instance, "layer")),
        acyclic: instance
            .attributes
            .iter()
            .find(|attribute| attribute.name_str() == "acyclic")
            .map(|_| attr_list(instance, "acyclic")),
        attributes: attr_map(instance, "attributes"),
        documentation: documentation_of(instance),
    };
    class
}

fn decode_content(instance: &LmlInstance) -> ContentModelDecl {
    ContentModelDecl {
        requires: attr_list(instance, "requires")
            .into_iter()
            .map(|name| ContentEntry {
                name,
                span: default_span(),
            })
            .collect(),
        allows: attr_list(instance, "allows")
            .into_iter()
            .map(|name| ContentEntry {
                name,
                span: default_span(),
            })
            .collect(),
        title: attr_string(instance, "title").map(|region| TitleRegionDecl {
            region,
            span: default_span(),
        }),
        span: default_span(),
    }
}

fn decode_params(instance: &LmlInstance) -> Vec<FunctionParam> {
    child_instances(instance, "param")
        .into_iter()
        .map(|param| FunctionParam {
            name: attr_string(param, "name").unwrap_or_default(),
            type_name: attr_string(param, "type_name"),
            default: attr_string(param, "default"),
            span: default_span(),
        })
        .collect()
}

fn decode_function(instance: &LmlInstance) -> FunctionDecl {
    FunctionDecl {
        name: attr_string(instance, "name").unwrap_or_default(),
        params: decode_params(instance),
        returns: attr_string(instance, "returns"),
        body: attr_string(instance, "body").unwrap_or_default(),
        span: default_span(),
        documentation: documentation_of(instance),
    }
}

fn decode_template(instance: &LmlInstance) -> TemplateDecl {
    TemplateDecl {
        name: attr_string(instance, "name").unwrap_or_default(),
        params: decode_params(instance),
        returns: attr_string(instance, "returns"),
        body: attr_string(instance, "body").unwrap_or_default(),
        span: default_span(),
        documentation: documentation_of(instance),
    }
}

fn decode_region(instance: &LmlInstance) -> RegionDecl {
    RegionDecl {
        name: attr_string(instance, "name").unwrap_or_default(),
        titles: attr_map(instance, "titles"),
        span: default_span(),
        documentation: documentation_of(instance),
    }
}

// --- rendering: Selagraph extension AST -> `.selm` authoring syntax ------------

fn escape_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn annotation_value(text: &str) -> String {
    if !text.is_empty()
        && text.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
        })
    {
        text.to_string()
    } else {
        escape_string(text)
    }
}

fn render_documentation(documentation: &Documentation) -> String {
    let mut out = String::new();
    if let Some(description) = &documentation.description {
        for line in description.lines() {
            out.push_str(&format!("/// {line}\n"));
        }
    }
    if let Some(since) = &documentation.since {
        out.push_str(&format!("@since: {}\n", escape_string(since)));
    }
    if let Some(deprecated) = &documentation.deprecated {
        let version = deprecated.version.clone().unwrap_or_default();
        match &deprecated.replacement {
            Some(replacement) => out.push_str(&format!(
                "@deprecated: {}, replacement: {}\n",
                escape_string(&version),
                annotation_value(replacement)
            )),
            None => out.push_str(&format!("@deprecated: {}\n", escape_string(&version))),
        }
    }
    out
}

fn render_extension(extension: &ModelExtension) -> String {
    let mut blocks = Vec::new();
    for region in &extension.regions {
        blocks.push(render_region(region));
    }
    for profile in &extension.profiles {
        blocks.push(render_profile(profile));
    }
    if blocks.is_empty() {
        String::new()
    } else {
        let mut out = String::new();
        for block in blocks {
            out.push('\n');
            out.push_str(&block);
            out.push('\n');
        }
        out
    }
}

fn render_region(region: &RegionDecl) -> String {
    let mut out = render_documentation(&region.documentation);
    out.push_str(&format!("region {} {{\n", region.name));
    out.push_str("  title: {\n");
    for (locale, title) in &region.titles {
        out.push_str(&format!("    {locale}: {}\n", escape_string(title)));
    }
    out.push_str("  }\n}\n");
    out
}

fn render_profile(profile: &ProfileDecl) -> String {
    let mut out = render_documentation(&profile.documentation);
    out.push_str(&format!("profile {} {{\n", profile.name));
    for projection in &profile.projections {
        out.push_str(&render_documentation(&projection.documentation));
        out.push_str(&format!(
            "  projection {} {{ target: {} }}\n",
            projection.name,
            escape_string(&projection.target)
        ));
    }
    for class in &profile.classes {
        out.push_str(&render_profile_class(class));
    }
    for function in &profile.functions {
        out.push_str(&render_documentation(&function.documentation));
        let params: Vec<String> = function.params.iter().map(render_param).collect();
        let returns = function
            .returns
            .as_ref()
            .map(|returns| format!(" -> {returns}"))
            .unwrap_or_default();
        out.push_str(&format!(
            "  fn {}({}){returns} {{\n    {}\n  }}\n",
            function.name,
            params.join(", "),
            function.body
        ));
    }
    for template in &profile.templates {
        out.push_str(&render_documentation(&template.documentation));
        let params: Vec<String> = template.params.iter().map(render_param).collect();
        let returns = template
            .returns
            .as_ref()
            .map(|returns| format!(" -> {returns}"))
            .unwrap_or_default();
        out.push_str(&format!(
            "  template {}({}){returns} {{\n    {}\n  }}\n",
            template.name,
            params.join(", "),
            template.body
        ));
    }
    for view in &profile.views {
        out.push_str(&render_documentation(&view.documentation));
        out.push_str(&format!(
            "  view {} {{\n    show: {}\n  }}\n",
            view.type_value, view.show
        ));
    }
    for assertion in &profile.assertions {
        out.push_str(&render_documentation(&assertion.documentation));
        out.push_str(&format!(
            "  assert: {}\n",
            escape_string(&assertion.expression)
        ));
    }
    for surface in &profile.surfaces {
        out.push_str(&render_documentation(&surface.documentation));
        out.push_str(&format!("  surface {} {{\n", surface.name));
        for member in &surface.members {
            out.push_str(&format!("    {}: {}\n", member.name, member.value));
        }
        out.push_str("  }\n");
    }
    if let Some(config) = &profile.config {
        out.push_str(&render_documentation(&config.documentation));
        out.push_str("  config {\n");
        for option in &config.options {
            let value = if option.value.is_empty() {
                option
                    .default
                    .as_ref()
                    .map(|default| format!("{{ default: {} }}", escape_string(default)))
                    .unwrap_or_else(|| "{}".to_string())
            } else {
                option.value.clone()
            };
            out.push_str(&format!("    {}: {}\n", option.key, value));
        }
        out.push_str("  }\n");
    }
    if let Some(meta) = &profile.meta {
        out.push_str(&render_documentation(&meta.documentation));
        out.push_str("  meta {\n");
        for slot in &meta.slots {
            out.push_str(&format!("    {}: {}\n", slot.name, slot.type_name));
        }
        out.push_str("  }\n");
    }
    for shorthand in &profile.shorthands {
        out.push_str(&render_documentation(&shorthand.documentation));
        out.push_str(&format!(
            "  shorthand {}: {}\n",
            shorthand.name,
            escape_string(&shorthand.value)
        ));
    }
    out.push_str("}\n");
    out
}

fn render_param(param: &FunctionParam) -> String {
    let mut out = param.name.clone();
    if let Some(type_name) = &param.type_name {
        out.push_str(&format!(": {type_name}"));
    }
    if let Some(default) = &param.default {
        out.push_str(&format!(" = {}", escape_string(default)));
    }
    out
}

fn render_profile_class(class: &ProfileClassDecl) -> String {
    let mut out = render_documentation(&class.documentation);
    match &class.parent {
        Some(parent) => out.push_str(&format!("  class {} < {parent} {{\n", class.name)),
        None => out.push_str(&format!("  class {} {{\n", class.name)),
    }
    if let Some(role) = &class.role {
        out.push_str(&format!("    role: {}\n", role.role));
    }
    if let Some(content) = &class.content {
        out.push_str("    content: {\n");
        if !content.requires.is_empty() {
            let names: Vec<&str> = content
                .requires
                .iter()
                .map(|entry| entry.name.as_str())
                .collect();
            out.push_str(&format!("      requires: [{}]\n", names.join(", ")));
        }
        if !content.allows.is_empty() {
            let names: Vec<&str> = content
                .allows
                .iter()
                .map(|entry| entry.name.as_str())
                .collect();
            out.push_str(&format!("      allows: [{}]\n", names.join(", ")));
        }
        if let Some(title) = &content.title {
            out.push_str(&format!("      title: region({})\n", title.region));
        }
        out.push_str("    }\n");
    }
    if let Some(kind) = &class.kind {
        out.push_str(&format!("    kind: enum({})\n", kind.join(", ")));
    }
    if let Some(nature) = &class.nature {
        out.push_str(&format!("    nature: enum({})\n", nature.join(", ")));
    }
    if let Some(layer) = &class.layer {
        out.push_str(&format!("    layer: enum({})\n", layer.join(", ")));
    }
    if let Some(acyclic) = &class.acyclic {
        out.push_str(&format!("    acyclic: [{}]\n", acyclic.join(", ")));
    }
    for (name, type_name) in &class.attributes {
        out.push_str(&format!("    {name}: {type_name}\n"));
    }
    out.push_str("  }\n");
    out
}

/// The extension declaration counts of a `.selm` source (used by tests).
pub fn extension_summary(source: &str) -> Json {
    let model = ModelFile::parse(source, ModelFileKind::Selm);
    let extension = &model.extension;
    json!({
        "profiles": extension.profiles.len(),
        "regions": extension.regions.len(),
        "diagnostics": model.diagnostics.iter().map(|d| d.code.clone()).collect::<Vec<_>>(),
    })
}
