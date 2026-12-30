//! Selagraph projections and flattening.
//!
//! Every output is a projection of the model graph: a projection carries the
//! graph to an output representation — HTML, PDF, SVG, JSON-LD — and a
//! flattening carries it to a flat, configurable format — JSON, YAML, XML,
//! CSV, a text report — according to a declared mapping (Core 0; Extension 3,
//! *Projections and output*).
//!
//! This slice of the projector (selagraph/selagraph#20) serves the flattening
//! targets a pure library produces — `json`, `yaml`, `xml`, `csv`, `text` and
//! `jsonld` — and the `html`, `pdf` and `svg` presentation targets: [`project`]
//! resolves them all. The remaining presentation target (`rxl`) is a
//! projection of the hub and is not served here: an unknown target is the
//! diagnostic `SG-Unresolved-006` naming the target (R3, *Unresolved names*).
//!
//! # Output shapes
//!
//! A node's default serialization is the typed graph element `{type, id,
//! locale, slots, content}`: `json` writes it as the JSON object, `yaml`
//! serializes the same object through `serde_yaml_ng`, and `xml` writes it as
//! the `<node type="…">` element with `<slots>`, `<content>` and one typed
//! element per value (`<text>`, `<number>`, `<boolean>`, `<nil/>`,
//! `<localized>`, `<list>`, `<map>`, `<reference>`, `<expression>`, `<node>`).
//! `csv` is a flattening: a header row and one row per node of the graph in
//! graph order, the columns `type`, `id`, `locale` followed by the slot
//! columns. `text` is a readable indented report of the same node.
//! `jsonld` types every node by the IRI of its class under its model's
//! namespace (`@type: "prefix:class-path"`) and generates the root
//! `@context` from the loaded namespaces, binding a prefix to its base IRI;
//! a model that declares no namespace is bound under its module name.
//!
//! `pdf` and `svg` are presentation projections of the graph's text: [`to_pdf`]
//! lays the graph out on paged sheets (A4 by default, Letter on request) with
//! the standard 14 PDF fonts, page flow, running heads, page numbers, an
//! outline of the section titles and a deterministic PDF document (correct
//! xref offsets, fixed creation date), and [`to_svg`] writes a deterministic
//! standalone SVG document with the graph's lines in document order. Both
//! skip raw blocks and render headings, paragraphs, table rows and code in
//! their presentation form.
//!
//! A schema's declared mapping is consulted where the vocabulary carries one:
//! for `csv`, a class's key-value field mappings select the columns, their
//! order and their wire names (slots a row does not fill are empty), and
//! otherwise the class's declared slot order (then any remaining slots) fixes
//! the column order; a row of an unloaded type contributes its slots in slot
//! order.
//!
//! # Views as the default projection of a type
//!
//! A view (`view <type> { show: <name> }`; Extension 4) binds a type to its
//! default projection. [`project`] resolves the view of every type before a
//! target projection runs:
//!
//! * the `show:` name is resolved against the document's templates first,
//!   then against the projection targets of [`TARGETS`]; a name that resolves
//!   to neither is the diagnostic `SG-Unresolved-011`;
//! * an output directive for the target being produced
//!   (`document { output { <target> { projection: { <type>: <name> } } } }`)
//!   overrides the view for the types it names;
//! * a view naming a target projects a node of its type through that target:
//!   the node stands as the text of that target's projection (a node whose
//!   view names the target being produced stays in the target's own shape);
//! * a view naming a template applies the template to a node of its type
//!   where the template is a transformation of the node — its result type is
//!   the node's type and its first parameter accepts the node — and leaves
//!   the node in the target's own shape otherwise.
//!
//! Views are applied by [`project`]; the `to_*` serializers write the graph
//! as given.
//!
//! # Numbering, cross-references and the table of contents
//!
//! The presentation targets — `html`, `pdf`, `svg` and `text` — honour the
//! document's `output` directive (selagraph/selagraph#70):
//!
//! ```text
//! document {
//!   output {
//!     numbering { sections: true, figures: true, tables: true, formulas: true }
//!   }
//!   toc: true
//! }
//! ```
//!
//! One numbering pass runs over the graph in document order before rendering,
//! so a cross-reference and its target always agree and the numbers are the
//! same whichever target is produced. Sections number by depth (`1`, `1.2`,
//! `1.2.3`), and figures, tables and formulas number in graph order. A
//! `numbering` declaration enables numbering; every field it omits defaults to
//! `true`. A document without a `numbering` directive is not numbered and
//! keeps its structural output.
//!
//! A cross-reference — `{ xref(#id) }`, a reference `{ #id }` in content, or
//! a `Value::Reference` slot — resolves to the target's label (`Clause 5.2`,
//! `Table 2`, `Figure 3`, `Formula 1`), or to the target's title when the
//! reference names a slot (`#id.title`). The `xref` builtin also takes
//! `locality:` and `style: short` options. HTML writes a cross-reference as a
//! link to the target's anchor; `text`, `pdf` and `svg` write the label.
//!
//! `toc: true` — on the `document` group, on the `output` directive or on a
//! target's own directive (`output { html { toc: false } }`) — emits a table
//! of contents at the start of the `html` projection (a `<nav class="toc">`
//! nested list linking the sections), the `text` projection and the paged
//! `pdf`/`svg` projections (the numbered section titles).
//!
//! # HTML themes and syntax highlighting
//!
//! [`to_html_with_options`] takes [`HtmlOptions`]: a [`Theme`] (`default`,
//! `light`, `dark`, `print`) whose built-in stylesheet is embedded in a
//! `<style>` element, and whether `code`/`pseudocode` blocks are syntax
//! highlighted into escaped `<span class="tok-…">` tokens by their `surface`
//! (`ruby`, `python`, `javascript`, `rust`, `json`, `yaml`, `sh`, `sel`). The
//! default theme embeds no stylesheet and code renders plain escaped, keeping
//! the structural output; the styled themes carry typography, bordered
//! tables, code blocks, admonitions, figures, formula markers, cross-references
//! and the table of contents, are responsive and print-friendly, and bind
//! their dark palette to `prefers-color-scheme: dark`. A surface with no
//! highlighter renders plain escaped code. The document's
//! `output { html { theme: dark, highlight: true } }` directive sets the
//! baseline; an explicit non-default option overrides it.
//!
//! # PDF layout
//!
//! The `pdf` projection is a paged projection governed by Extension 3's page
//! flow and font directives (selagraph/selagraph#71). A document's
//! `output { pdf { … } }` directive sets `page-size` (`a4` or `letter`),
//! page-flow rules by type (`break-before { clause: page }`, `orientation {
//! table: landscape }`, `keep { table: together }`), `font` rules (family,
//! style, weight, size and role `body`/`headings`/`code`, mapped to the
//! standard 14 PDF base fonts), and the running heads (`header`, `footer`,
//! `page-numbers`). A node may also declare `break: page`, `orientation:
//! landscape`/`portrait` and `keep: with-next`/`together` directly. Every
//! page carries the document title on its header and `page N of M` on its
//! footer; section titles become PDF outline (bookmark) objects; figure
//! captions carry the alternative text. A font family the font model does not
//! resolve is reported as `SG-IO-004` (R3).
//!
//! # Determinism, escaping and lossiness
//!
//! Every projection is a pure function of the graph, the target and the
//! vocabulary: the same graph and target produce byte-identical output. Each
//! projection escapes its own syntax (JSON and YAML string escaping through
//! their serializers, XML text and attribute escaping, CSV quoting per RFC
//! 4180) and never relies on the document to escape for it.
//!
//! `json`, `yaml` and `xml` carry the whole graph; `html`, `pdf` and `svg`
//! carry the graph as the structure of a presentation document (see
//! [`to_html`], [`to_pdf`] and [`to_svg`]); `jsonld` carries
//! the graph as a typed semantic resource and is lossy only in that it does
//! not repeat the `@context` on nested nodes. `csv` and `text` are lossy
//! flattenings: a compound slot value (a localized value, list, map or node)
//! is rendered as its compact JSON form in a cell, and the nesting of the
//! graph is flattened to rows or indented lines. [`loss_report`] names every
//! difference of the lossy targets, and [`matrix`] generates the projection
//! matrix from the projection declarations of the loaded models (R4).

use std::collections::{BTreeMap, BTreeSet};

use crate::core::{Diagnostic, Document, Node, Value};
use crate::eval::expr::Context;
use crate::eval::templates::{call_template, Parameter, Template, Templates};
use crate::lml::{
    ClassSchema, FieldMapping, ModuleSchema, NamespaceSchema, ProjectionDecl, Vocabulary,
};
use serde_json::{Map as JsonMap, Value as Json};

pub use crate::canonical::canonical;
pub use theme::Theme;

mod highlight;
mod numbering;
mod pdf;
mod theme;

/// Options of the HTML projection (selagraph/selagraph#72).
///
/// The default options keep the structural output: no stylesheet and plain
/// escaped code. A document's `output { html { theme: … highlight: … } }`
/// directive supplies the baseline; an explicit non-default option overrides
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HtmlOptions {
    /// The stylesheet embedded in `<head>`. [`Theme::Default`] embeds none.
    pub theme: Theme,
    /// Whether `code` and `pseudocode` nodes are syntax highlighted into
    /// `tok-*` spans by their `surface`.
    pub highlight: bool,
}

impl From<&HtmlOptions> for HtmlOptions {
    fn from(options: &HtmlOptions) -> Self {
        *options
    }
}

/// The options of [`project_with_options`]: the per-target options of the
/// projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProjectOptions {
    /// The options of the `html` target.
    pub html: HtmlOptions,
}

/// The target names this slice of the projector serves.
pub const TARGETS: &[&str] = &[
    "json", "yaml", "xml", "csv", "text", "jsonld", "html", "pdf", "svg",
];

/// The base IRI a model's namespace takes in the JSON-LD `@context` when the
/// model declares no namespace of its own.
const DEFAULT_NAMESPACE_BASE: &str = "https://www.selagraph.org/ns/";

/// Project a document to a target, as the bytes of the output.
///
/// The targets of [`TARGETS`] produce the shapes documented on [`to_json`],
/// [`to_yaml`], [`to_xml`], [`to_csv`], [`to_text`], [`to_jsonld`], [`to_html`],
/// [`to_pdf`] and [`to_svg`]. An unknown target returns `SG-Unresolved-006`
/// naming the target and the projected node (Extension 3, *Unknown targets*;
/// R3).
///
/// The projection is deterministic: the same graph and target produce the
/// same bytes. Where a target flattens the graph beyond recovery (`csv` and
/// `text`, see the module documentation) the projection is lossy in the
/// documented way; [`loss_report`] names the loss.
pub fn project(document: &Document, target: &str) -> Result<Vec<u8>, Vec<Diagnostic>> {
    project_with_options(document, target, &ProjectOptions::default())
}

/// Project a document to a target with explicit projection options.
///
/// As [`project`], with the options of each target: the HTML theme and syntax
/// highlighting ([`HtmlOptions`]). A document's `output` directives provide
/// the baseline options; an explicit non-default option overrides them.
/// Numbering, cross-references and the table of contents are read from the
/// document's `output` directive for every presentation target, so they are
/// the same whichever target is produced.
pub fn project_with_options(
    document: &Document,
    target: &str,
    options: &ProjectOptions,
) -> Result<Vec<u8>, Vec<Diagnostic>> {
    if !TARGETS.contains(&target) {
        return Err(unknown_target(document, target));
    }
    let projected = apply_views(document, target)?;
    let output = match target {
        "json" => to_json(&projected).into_bytes(),
        "yaml" => to_yaml(&projected).into_bytes(),
        "xml" => to_xml(&projected).into_bytes(),
        "csv" => to_csv(&projected).into_bytes(),
        "text" => to_text(&projected).into_bytes(),
        "jsonld" => to_jsonld(&projected).into_bytes(),
        "html" => to_html_with_options(&projected, options.html).into_bytes(),
        "pdf" => to_pdf(&projected),
        "svg" => to_svg(&projected).into_bytes(),
        _ => unreachable!("the target was checked against TARGETS"),
    };
    Ok(output)
}

/// The placeholder value a cross-reference (`{ xref(#id) }` or a reference
/// `#id` in content) evaluates to; the presentation projections resolve it
/// with the numbering pass (selagraph/selagraph#70).
pub(crate) fn xref_value(
    target: &str,
    slot: Option<&str>,
    locality: Option<&str>,
    style: Option<&str>,
) -> Value {
    numbering::xref_value(target, slot, locality, style)
}

/// A projection named by a view or an output directive: a template the
/// document declares, or a projection target this engine serves.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ResolvedProjection {
    /// The named template of the document.
    Template(String),
    /// The named projection target.
    Target(String),
}

/// Resolve the views of a document for one target: every view resolves its
/// `show:` against the document's templates first, then against the
/// projection targets, with the target's output directive overrides applied.
/// A name that resolves to neither is `SG-Unresolved-011`.
fn resolve_views(
    document: &Document,
    target: &str,
) -> Result<BTreeMap<String, ResolvedProjection>, Vec<Diagnostic>> {
    let templates = Templates::from_document(document);
    let mut overrides = output_projection_overrides(document, target);
    let mut resolved = BTreeMap::new();
    let mut diagnostics = Vec::new();
    for (type_value, view) in &templates.views {
        let show = overrides
            .remove(type_value)
            .unwrap_or_else(|| view.show.clone());
        match resolve_projection_name(&show, &templates) {
            Some(projection) => {
                resolved.insert(type_value.clone(), projection);
            }
            None => diagnostics.push(Diagnostic {
                code: "SG-Unresolved-011".to_string(),
                path: String::new(),
                slot: None,
                value: Some(show.clone()),
                message: format!(
                    "the view of `{type_value}` names `{show}`, which resolves to no template and no projection target"
                ),
                span: None,
            }),
        }
    }
    for (type_value, show) in overrides {
        match resolve_projection_name(&show, &templates) {
            Some(projection) => {
                resolved.insert(type_value, projection);
            }
            None => diagnostics.push(Diagnostic {
                code: "SG-Unresolved-011".to_string(),
                path: String::new(),
                slot: None,
                value: Some(show.clone()),
                message: format!(
                    "the output directive names `{show}` for `{type_value}`, which resolves to no template and no projection target"
                ),
                span: None,
            }),
        }
    }
    if diagnostics.is_empty() {
        Ok(resolved)
    } else {
        Err(diagnostics)
    }
}

/// Resolve a `show:` name: a template of the document first, then a
/// projection target of [`TARGETS`].
fn resolve_projection_name(show: &str, templates: &Templates) -> Option<ResolvedProjection> {
    let show = show.trim();
    if show.is_empty() {
        return None;
    }
    if templates.template(show).is_some() {
        return Some(ResolvedProjection::Template(show.to_string()));
    }
    if TARGETS.contains(&show) {
        return Some(ResolvedProjection::Target(show.to_string()));
    }
    None
}

/// The output directive's projection overrides for one target: the entries
/// of `document { output { <target> { projection: { <type>: <name> } } } }`.
fn output_projection_overrides(document: &Document, target: &str) -> BTreeMap<String, String> {
    let mut overrides = BTreeMap::new();
    let Some(Value::Node(output)) = document.root.slots.get("output") else {
        return overrides;
    };
    let target_node = match output.slots.get(target) {
        Some(Value::Node(node)) => Some(node.as_ref()),
        _ => output.content.iter().find_map(|value| match value {
            Value::Node(node) if node.type_value == target => Some(node.as_ref()),
            _ => None,
        }),
    };
    let Some(target_node) = target_node else {
        return overrides;
    };
    let Some(Value::Map(projection)) = target_node.slots.get("projection") else {
        return overrides;
    };
    for (type_value, name) in projection {
        if let Value::Text(name) = name {
            overrides.insert(type_value.clone(), name.clone());
        }
    }
    overrides
}

/// Apply the resolved views to the graph: every node of a viewed type is
/// projected by the view's default projection before the target serializes
/// the graph.
fn apply_views(document: &Document, target: &str) -> Result<Document, Vec<Diagnostic>> {
    let resolved = resolve_views(document, target)?;
    if resolved.is_empty() {
        return Ok(document.clone());
    }
    let context = Context::new(document);
    let mut rewritten = document.clone();
    let root = rewritten.root.clone();
    let mut errors = Vec::new();
    let root = apply_views_to_value(
        Value::Node(Box::new(root)),
        document,
        target,
        &resolved,
        &context,
        &mut errors,
    );
    if !errors.is_empty() {
        return Err(errors);
    }
    rewritten.root = match root {
        Value::Node(node) => *node,
        _ => return Ok(document.clone()),
    };
    Ok(rewritten)
}

fn apply_views_to_value(
    value: Value,
    document: &Document,
    target: &str,
    resolved: &BTreeMap<String, ResolvedProjection>,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
) -> Value {
    match value {
        Value::Node(mut node) => {
            let slots = std::mem::take(&mut node.slots);
            for (key, value) in slots {
                node.slots.insert(
                    key,
                    apply_views_to_value(value, document, target, resolved, context, errors),
                );
            }
            let content = std::mem::take(&mut node.content);
            node.content = content
                .into_iter()
                .map(|value| {
                    apply_views_to_value(value, document, target, resolved, context, errors)
                })
                .collect();
            let value = Value::Node(node);
            let node = match &value {
                Value::Node(node) => node,
                _ => unreachable!("the value is a node"),
            };
            let Some(projection) =
                view_projection_for(&node.type_value, resolved, &document.vocabulary)
            else {
                return value;
            };
            match projection {
                ResolvedProjection::Target(name) => {
                    if name == target {
                        return value;
                    }
                    Value::Text(render_node_with_target(document, node, name))
                }
                ResolvedProjection::Template(name) => {
                    let Some(template) = context.templates.template(name) else {
                        return value;
                    };
                    if !template_applies(template, node, document) {
                        return value;
                    }
                    let node_value = value.clone();
                    match call_template(template, &[], &[node_value], context, None) {
                        Ok(result) => result,
                        Err(diagnostic) => {
                            errors.push(diagnostic);
                            value
                        }
                    }
                }
            }
        }
        Value::List(items) => Value::List(
            items
                .into_iter()
                .map(|value| {
                    apply_views_to_value(value, document, target, resolved, context, errors)
                })
                .collect(),
        ),
        Value::Map(map) => Value::Map(
            map.into_iter()
                .map(|(key, value)| {
                    (
                        key,
                        apply_views_to_value(value, document, target, resolved, context, errors),
                    )
                })
                .collect(),
        ),
        other => other,
    }
}

/// The resolved view of a type: the view of the type itself, else the view
/// of its nearest superclass.
fn view_projection_for<'a>(
    type_value: &str,
    resolved: &'a BTreeMap<String, ResolvedProjection>,
    vocabulary: &Vocabulary,
) -> Option<&'a ResolvedProjection> {
    if let Some(projection) = resolved.get(type_value) {
        return Some(projection);
    }
    vocabulary
        .superclasses(type_value)
        .iter()
        .find_map(|ancestor| resolved.get(ancestor))
}

/// Whether a view's template is a transformation of a node of the viewed
/// type: the template's result type is the node's type, its first parameter
/// accepts the node (by type value or the superclass chain), and every
/// further parameter has a default.
fn template_applies(template: &Template, node: &Node, document: &Document) -> bool {
    if template.result_type != node.type_value {
        return false;
    }
    let vocabulary = &document.vocabulary;
    let positional: Vec<&Parameter> = template
        .parameters
        .iter()
        .filter(|parameter| !parameter.is_content())
        .collect();
    let Some(first) = positional.first() else {
        return false;
    };
    let accepts = match first.type_name.as_deref() {
        None => true,
        Some(name) if matches!(name.trim(), "content" | "any" | "value") => true,
        Some(name) => {
            let name = name.trim();
            node.type_value == name
                || node.type_value.starts_with(&format!("{name}."))
                || vocabulary.is_subtype(&node.type_value, name)
                || node.type_value.split_once('.').is_some_and(|(module, _)| {
                    vocabulary
                        .resolve_type_name(module, name)
                        .is_some_and(|expected| vocabulary.is_subtype(&node.type_value, &expected))
                })
        }
    };
    accepts
        && positional
            .iter()
            .skip(1)
            .all(|parameter| parameter.default.is_some())
}

/// Render one node through a projection target.
fn render_node_with_target(document: &Document, node: &Node, target: &str) -> String {
    let single = Document {
        root: node.clone(),
        vocabulary: document.vocabulary.clone(),
    };
    match target {
        "json" => to_json(&single),
        "yaml" => to_yaml(&single),
        "xml" => to_xml(&single),
        "csv" => to_csv(&single),
        "text" => to_text(&single),
        "jsonld" => to_jsonld(&single),
        "html" => to_html(&single),
        "svg" => to_svg(&single),
        "pdf" => String::from_utf8_lossy(&to_pdf(&single)).into_owned(),
        _ => String::new(),
    }
}

/// The diagnostic of a target no projection serves: `SG-Unresolved-006`.
fn unknown_target(document: &Document, target: &str) -> Vec<Diagnostic> {
    vec![unknown_target_diagnostic(document, target)]
}

/// The `SG-Unresolved-006` diagnostic for an unserved target, shared with the
/// evaluator's `project` function.
pub(crate) fn unknown_target_diagnostic(document: &Document, target: &str) -> Diagnostic {
    Diagnostic {
        code: "SG-Unresolved-006".to_string(),
        path: String::new(),
        slot: None,
        value: Some(target.to_string()),
        message: format!(
            "the target `{target}` resolves to no projection of `{}`",
            document.root.type_value
        ),
        span: None,
    }
}

/// Serialize a document's graph to JSON: the typed graph — each node its
/// type, id, locale, slots and content.
///
/// Maps are written in key order (the serializer's map is ordered) and strings
/// are escaped for JSON, so the output is deterministic.
pub fn to_json(document: &Document) -> String {
    serde_json::to_string(&node_json(&document.root)).unwrap_or_else(|_| "{}".to_string())
}

/// Serialize a document's graph to YAML: the same typed graph object as
/// [`to_json`], through `serde_yaml_ng`.
///
/// Strings are escaped for YAML by the serializer; the output is
/// deterministic.
pub fn to_yaml(document: &Document) -> String {
    serde_yaml_ng::to_string(&yaml_value(&node_json(&document.root))).unwrap_or_default()
}

/// Convert the typed graph element to a YAML value so the YAML serializer
/// sees plain scalars and mappings (a `serde_json::Number` serializes through
/// its private newtype otherwise).
fn yaml_value(json: &Json) -> serde_yaml_ng::Value {
    match json {
        Json::Null => serde_yaml_ng::Value::Null,
        Json::Bool(boolean) => serde_yaml_ng::Value::Bool(*boolean),
        Json::Number(number) => {
            let number = match (number.as_i64(), number.as_u64()) {
                (Some(integer), _) => serde_yaml_ng::Number::from(integer),
                (_, Some(integer)) => serde_yaml_ng::Number::from(integer),
                _ => serde_yaml_ng::Number::from(number.as_f64().unwrap_or(0.0)),
            };
            serde_yaml_ng::Value::Number(number)
        }
        Json::String(text) => serde_yaml_ng::Value::String(text.clone()),
        Json::Array(items) => {
            serde_yaml_ng::Value::Sequence(items.iter().map(yaml_value).collect())
        }
        Json::Object(map) => serde_yaml_ng::Value::Mapping(
            map.iter()
                .map(|(key, value)| (serde_yaml_ng::Value::String(key.clone()), yaml_value(value)))
                .collect(),
        ),
    }
}

/// Serialize a document's graph to XML.
///
/// The root is a `<node type="…">` element carrying an optional `id` and
/// `locale` attribute; its children are `<slots>` (one `<slot name="…">` per
/// slot in slot order) and `<content>` (one element per content value). A
/// value is an element named by its kind: `<text>`, `<number>`,
/// `<boolean>`, `<nil/>`, `<localized>` (with `<locale name="…">` children),
/// `<list>`, `<map>` (with `<entry name="…">` children), `<reference>`,
/// `<expression>` or a nested `<node>`.
///
/// XML text and attribute values are escaped (`&`, `<`, `>` and, in an
/// attribute, `"`); the output is deterministic.
pub fn to_xml(document: &Document) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    write_xml_node(&mut out, &document.root, 0);
    out
}

/// Flatten a document's graph to CSV: a header row and one row per node of
/// the graph in graph order.
///
/// The first columns are `type`, `id` and `locale`; the remaining columns are
/// the slot columns, in the order the vocabulary declares them (a class's
/// key-value field mappings select and rename them, else the class's declared
/// slot order, else slot order) and first seen across the rows. A missing
/// value is an empty cell. Cells are quoted per RFC 4180 when they contain a
/// comma, a quote or a line break; a compound slot value is written as its
/// compact JSON form. Flattening is lossy: the graph nesting is reduced to
/// rows.
pub fn to_csv(document: &Document) -> String {
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    let rows: Vec<(&Node, Vec<(String, String)>)> = nodes
        .into_iter()
        .map(|node| (node, node_columns(node, &document.vocabulary)))
        .collect();
    let mut header: Vec<String> = vec!["type".to_string(), "id".to_string(), "locale".to_string()];
    for (_, columns) in &rows {
        for (_, column) in columns {
            if !header.contains(column) {
                header.push(column.clone());
            }
        }
    }
    let mut out = String::new();
    push_csv_row(&mut out, &header);
    for (node, columns) in &rows {
        let mut cells = vec![
            node.type_value.clone(),
            node.id.clone().unwrap_or_default(),
            node.locale.clone().unwrap_or_default(),
        ];
        for column in header.iter().skip(3) {
            let value = columns
                .iter()
                .find(|(_, name)| name == column)
                .and_then(|(slot, _)| node.slots.get(slot));
            cells.push(value.map(value_inline).unwrap_or_default());
        }
        push_csv_row(&mut out, &cells);
    }
    out
}

/// Flatten a document's graph to a text report.
///
/// Every node is an indented block: `node <type>`, then `id`, `locale` and
/// `number` (where the node is numbered) present, `slots:` with one
/// `name: value` line per slot, and `content:` with one indented value per
/// content item (`text: …`, `number: …`, `boolean: …`, `nil`, `localized:`
/// with `locale: text` lines, `list:`, `map:`, `reference: …` — the reference
/// label when it resolves, `#id` otherwise — `expression: = …`, or a nested
/// node block). Text values are written as-is; the text target has no syntax
/// to escape. Where the document's `output` directive sets `toc: true`, a
/// `table of contents:` block listing the (numbered) section titles starts
/// the output. Flattening is lossy: a compound slot value is written inline as
/// its compact JSON form.
pub fn to_text(document: &Document) -> String {
    let presentation = numbering::presentation(document, "text");
    let numbering = numbering::Numbering::compute(&document.root, presentation.numbering);
    let mut out = String::new();
    if presentation.toc && !numbering.toc().is_empty() {
        out.push_str("table of contents:\n");
        for entry in numbering.toc() {
            out.push_str(&format!(
                "{}{}\n",
                "  ".repeat(entry.level + 1),
                entry.label
            ));
        }
    }
    write_text_node(&mut out, &document.root, 0, &numbering);
    out
}

/// Project a document's graph to JSON-LD.
///
/// A node is typed by the IRI of its class under its model's namespace:
/// `@type` is the compact IRI `prefix:class-path`, and the root carries an
/// `@context` binding each prefix to the base IRI of the loaded namespace
/// (Extension 1, *Namespaces*). A model that declares no namespace is bound
/// under its module name to `https://www.selagraph.org/ns/<module>#`. An
/// identifier is `@id`, a locale is `@language`; the slots and content keep
/// the graph's `slots` and `content` members.
///
/// JSON-LD is lossy only in that the `@context` is written once, on the root.
pub fn to_jsonld(document: &Document) -> String {
    let (context, prefixes) = jsonld_namespaces(document);
    let mut object = JsonMap::new();
    object.insert(
        "@context".to_string(),
        Json::Object(
            context
                .into_iter()
                .map(|(prefix, uri)| (prefix, Json::String(uri)))
                .collect(),
        ),
    );
    if let Json::Object(node) = jsonld_node(&document.root, &prefixes) {
        for (key, value) in node {
            object.insert(key, value);
        }
    }
    serde_json::to_string(&Json::Object(object)).unwrap_or_else(|_| "{}".to_string())
}

// --- the typed graph element ------------------------------------------------

fn node_json(node: &Node) -> Json {
    let mut object = JsonMap::new();
    object.insert("type".to_string(), Json::String(node.type_value.clone()));
    if let Some(id) = &node.id {
        object.insert("id".to_string(), Json::String(id.clone()));
    }
    if let Some(locale) = &node.locale {
        object.insert("locale".to_string(), Json::String(locale.clone()));
    }
    let slots: JsonMap<String, Json> = node
        .slots
        .iter()
        .map(|(key, value)| (key.clone(), value_json(value)))
        .collect();
    object.insert("slots".to_string(), Json::Object(slots));
    object.insert(
        "content".to_string(),
        Json::Array(node.content.iter().map(value_json).collect()),
    );
    Json::Object(object)
}

fn value_json(value: &Value) -> Json {
    match value {
        Value::Text(text) => Json::String(text.clone()),
        Value::Number(number) => serde_json::Number::from_f64(*number)
            .map(Json::Number)
            .unwrap_or(Json::Null),
        Value::Quantity(quantity) => Json::String(quantity.render()),
        Value::Boolean(boolean) => Json::Bool(*boolean),
        Value::Nil => Json::Null,
        Value::Localized(map) => Json::Object(
            map.iter()
                .map(|(key, text)| (key.clone(), Json::String(text.clone())))
                .collect(),
        ),
        Value::List(items) => Json::Array(items.iter().map(value_json).collect()),
        Value::Map(map) => Json::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), value_json(value)))
                .collect(),
        ),
        Value::Reference(id) => Json::String(format!("#{id}")),
        Value::Expression(text) => Json::String(format!("= {text}")),
        Value::Node(node) => node_json(node),
    }
}

/// The locale-neutral text of a number, in the same spelling JSON uses.
fn number_text(number: f64) -> String {
    serde_json::Number::from_f64(number)
        .map(|number| number.to_string())
        .unwrap_or_else(|| "null".to_string())
}

/// A value rendered inline: plain text for scalars, the compact JSON form for
/// compound values.
fn value_inline(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Number(number) => number_text(*number),
        Value::Quantity(quantity) => quantity.render(),
        Value::Boolean(boolean) => boolean.to_string(),
        Value::Nil => String::new(),
        Value::Localized(map) => map
            .iter()
            .map(|(locale, text)| format!("{locale}: {text}"))
            .collect::<Vec<_>>()
            .join("; "),
        Value::Reference(id) => format!("#{id}"),
        Value::Expression(text) => format!("= {text}"),
        Value::List(_) | Value::Map(_) | Value::Node(_) => {
            serde_json::to_string(&value_json(value)).unwrap_or_default()
        }
    }
}

// --- XML --------------------------------------------------------------------

fn write_xml_node(out: &mut String, node: &Node, indent: usize) {
    let pad = "  ".repeat(indent);
    out.push_str(&format!(
        "{pad}<node type=\"{}\"",
        xml_attribute(&node.type_value)
    ));
    if let Some(id) = &node.id {
        out.push_str(&format!(" id=\"{}\"", xml_attribute(id)));
    }
    if let Some(locale) = &node.locale {
        out.push_str(&format!(" locale=\"{}\"", xml_attribute(locale)));
    }
    if node.slots.is_empty() && node.content.is_empty() {
        out.push_str("/>\n");
        return;
    }
    out.push_str(">\n");
    if !node.slots.is_empty() {
        out.push_str(&format!("{pad}  <slots>\n"));
        for (key, value) in &node.slots {
            out.push_str(&format!(
                "{pad}    <slot name=\"{}\">\n",
                xml_attribute(key)
            ));
            write_xml_value(out, value, indent + 3);
            out.push_str(&format!("{pad}    </slot>\n"));
        }
        out.push_str(&format!("{pad}  </slots>\n"));
    }
    if !node.content.is_empty() {
        out.push_str(&format!("{pad}  <content>\n"));
        for value in &node.content {
            write_xml_value(out, value, indent + 2);
        }
        out.push_str(&format!("{pad}  </content>\n"));
    }
    out.push_str(&format!("{pad}</node>\n"));
}

fn write_xml_value(out: &mut String, value: &Value, indent: usize) {
    let pad = "  ".repeat(indent);
    match value {
        Value::Text(text) => {
            out.push_str(&format!("{pad}<text>{}</text>\n", xml_text(text)));
        }
        Value::Number(number) => {
            out.push_str(&format!("{pad}<number>{}</number>\n", number_text(*number)));
        }
        Value::Quantity(quantity) => {
            out.push_str(&format!(
                "{pad}<quantity>{}</quantity>\n",
                xml_text(&quantity.render())
            ));
        }
        Value::Boolean(boolean) => {
            out.push_str(&format!("{pad}<boolean>{boolean}</boolean>\n"));
        }
        Value::Nil => out.push_str(&format!("{pad}<nil/>\n")),
        Value::Localized(map) => {
            if map.is_empty() {
                out.push_str(&format!("{pad}<localized/>\n"));
            } else {
                out.push_str(&format!("{pad}<localized>\n"));
                for (locale, text) in map {
                    out.push_str(&format!(
                        "{pad}  <locale name=\"{}\">{}</locale>\n",
                        xml_attribute(locale),
                        xml_text(text)
                    ));
                }
                out.push_str(&format!("{pad}</localized>\n"));
            }
        }
        Value::List(items) => {
            if items.is_empty() {
                out.push_str(&format!("{pad}<list/>\n"));
            } else {
                out.push_str(&format!("{pad}<list>\n"));
                for item in items {
                    write_xml_value(out, item, indent + 1);
                }
                out.push_str(&format!("{pad}</list>\n"));
            }
        }
        Value::Map(map) => {
            if map.is_empty() {
                out.push_str(&format!("{pad}<map/>\n"));
            } else {
                out.push_str(&format!("{pad}<map>\n"));
                for (key, value) in map {
                    out.push_str(&format!("{pad}  <entry name=\"{}\">\n", xml_attribute(key)));
                    write_xml_value(out, value, indent + 2);
                    out.push_str(&format!("{pad}  </entry>\n"));
                }
                out.push_str(&format!("{pad}</map>\n"));
            }
        }
        Value::Reference(id) => {
            out.push_str(&format!("{pad}<reference>#{}</reference>\n", xml_text(id)));
        }
        Value::Expression(text) => {
            out.push_str(&format!(
                "{pad}<expression>= {}</expression>\n",
                xml_text(text)
            ));
        }
        Value::Node(node) => write_xml_node(out, node, indent),
    }
}

/// Escape text for an XML text node.
fn xml_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

/// Escape text for an XML attribute value in double quotes.
fn xml_attribute(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

// --- CSV --------------------------------------------------------------------

/// Every node of the graph in graph order: the node, then the nodes nested in
/// its slot values, then the nodes nested in its content.
fn collect_nodes<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    out.push(node);
    for value in node.slots.values() {
        collect_value_nodes(value, out);
    }
    for value in &node.content {
        collect_value_nodes(value, out);
    }
}

fn collect_value_nodes<'a>(value: &'a Value, out: &mut Vec<&'a Node>) {
    match value {
        Value::Node(node) => collect_nodes(node, out),
        Value::List(items) => {
            for item in items {
                collect_value_nodes(item, out);
            }
        }
        Value::Map(map) => {
            for value in map.values() {
                collect_value_nodes(value, out);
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

/// The slot-to-column pairs of a row, in column-eligible order: the class's
/// key-value field mappings when it declares one, else the class's declared
/// slot order followed by any remaining slot, else the node's slots in slot
/// order.
fn node_columns(node: &Node, vocabulary: &Vocabulary) -> Vec<(String, String)> {
    if let Some(class) = vocabulary.class(&node.type_value) {
        let mappings = csv_field_mappings(class);
        if !mappings.is_empty() {
            return mappings
                .into_iter()
                .map(|mapping| (mapping.slot.clone(), mapping.wire_name.clone()))
                .collect();
        }
        let mut columns = Vec::new();
        let mut seen = BTreeSet::new();
        for slot in &class.slot_order {
            if seen.insert(slot.clone()) {
                columns.push((slot.clone(), slot.clone()));
            }
        }
        for slot in node.slots.keys() {
            if seen.insert(slot.clone()) {
                columns.push((slot.clone(), slot.clone()));
            }
        }
        return columns;
    }
    node.slots
        .keys()
        .map(|slot| (slot.clone(), slot.clone()))
        .collect()
}

/// The field mappings of a class that select the columns of a key-value
/// flattening: the mappings declared for a `csv`, `key_value` (or `hash`)
/// format, else whatever key-value mappings the class declares.
fn csv_field_mappings(class: &ClassSchema) -> Vec<&FieldMapping> {
    let preferred: Vec<&FieldMapping> = class
        .field_mappings
        .iter()
        .filter(|mapping| is_key_value_format(mapping.format.as_deref()))
        .collect();
    if preferred.is_empty() {
        class.field_mappings.iter().collect()
    } else {
        preferred
    }
}

fn is_key_value_format(format: Option<&str>) -> bool {
    format.is_none_or(|format| matches!(format, "csv" | "key_value" | "hash"))
}

fn push_csv_row(out: &mut String, cells: &[String]) {
    for (index, cell) in cells.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&csv_field(cell));
    }
    out.push('\n');
}

/// Quote a CSV field per RFC 4180 when it contains a comma, a quote or a
/// line break; internal quotes are doubled.
fn csv_field(text: &str) -> String {
    if text.contains(',') || text.contains('"') || text.contains('\n') || text.contains('\r') {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

// --- text -------------------------------------------------------------------

fn write_text_node(out: &mut String, node: &Node, indent: usize, numbering: &numbering::Numbering) {
    let pad = "  ".repeat(indent);
    out.push_str(&format!("{pad}node {}\n", node.type_value));
    if let Some(id) = &node.id {
        out.push_str(&format!("{pad}  id: {id}\n"));
    }
    if let Some(locale) = &node.locale {
        out.push_str(&format!("{pad}  locale: {locale}\n"));
    }
    if let Some(number) = numbering.number(node) {
        out.push_str(&format!("{pad}  number: {number}\n"));
    }
    if !node.slots.is_empty() {
        out.push_str(&format!("{pad}  slots:\n"));
        for (key, value) in &node.slots {
            out.push_str(&format!("{pad}    {key}: {}\n", value_inline(value)));
        }
    }
    if !node.content.is_empty() {
        out.push_str(&format!("{pad}  content:\n"));
        for value in &node.content {
            write_text_value(out, value, indent + 2, numbering);
        }
    }
}

fn write_text_value(
    out: &mut String,
    value: &Value,
    indent: usize,
    numbering: &numbering::Numbering,
) {
    let pad = "  ".repeat(indent);
    match value {
        Value::Text(text) => {
            let resolved = numbering::resolve_inline_text(text, numbering);
            out.push_str(&format!("{pad}text: {resolved}\n"));
        }
        Value::Number(number) => {
            out.push_str(&format!("{pad}number: {}\n", number_text(*number)));
        }
        Value::Quantity(quantity) => {
            out.push_str(&format!("{pad}quantity: {}\n", quantity.render()));
        }
        Value::Boolean(boolean) => out.push_str(&format!("{pad}boolean: {boolean}\n")),
        Value::Nil => out.push_str(&format!("{pad}nil\n")),
        Value::Localized(map) => {
            out.push_str(&format!("{pad}localized:\n"));
            for (locale, text) in map {
                out.push_str(&format!("{pad}  {locale}: {text}\n"));
            }
        }
        Value::List(items) => {
            out.push_str(&format!("{pad}list:\n"));
            for item in items {
                write_text_value(out, item, indent + 1, numbering);
            }
        }
        Value::Map(map) => {
            out.push_str(&format!("{pad}map:\n"));
            for (key, value) in map {
                out.push_str(&format!("{pad}  {key}: {}\n", value_inline(value)));
            }
        }
        Value::Reference(reference) => {
            let label = numbering.reference_label(reference, None, None, None);
            out.push_str(&format!("{pad}reference: {label}\n"));
        }
        Value::Expression(text) => out.push_str(&format!("{pad}expression: = {text}\n")),
        Value::Node(node) => {
            if let Some(xref) = numbering::xref_parts(node) {
                let label =
                    numbering.reference_label(xref.target, xref.slot, xref.locality, xref.style);
                out.push_str(&format!("{pad}reference: {label}\n"));
            } else {
                write_text_node(out, node, indent, numbering);
            }
        }
    }
}

// --- JSON-LD ----------------------------------------------------------------

/// The JSON-LD `@context` of the document and the prefix each type-value
/// model segment is written under. The context binds every loaded module's
/// declared namespace (or its module name when no namespace is declared) and
/// every model segment named by a node of the graph.
fn jsonld_namespaces(document: &Document) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut context = BTreeMap::new();
    let mut prefixes = BTreeMap::new();
    for (module_name, module) in &document.vocabulary.modules {
        let (prefix, uri) = module_namespace(module);
        context.entry(prefix.clone()).or_insert(uri);
        prefixes.insert(module_name.clone(), prefix);
    }
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    for node in nodes {
        if let Some((model, _)) = node.type_value.split_once('.') {
            if !prefixes.contains_key(model) {
                let prefix = model.to_string();
                let uri = format!("{DEFAULT_NAMESPACE_BASE}{model}#");
                context.entry(prefix.clone()).or_insert(uri);
                prefixes.insert(model.to_string(), prefix);
            }
        }
    }
    (context, prefixes)
}

/// The prefix and base IRI of a loaded module: the declared namespace of the
/// model, or the module name bound to the default Selagraph namespace base.
fn module_namespace(module: &ModuleSchema) -> (String, String) {
    let declared = module
        .namespaces
        .get(&module.name)
        .filter(|namespace| has_uri(namespace))
        .or_else(|| {
            module
                .namespaces
                .values()
                .find(|namespace| has_uri(namespace))
        });
    if let Some((namespace, uri)) = declared.and_then(|namespace| {
        namespace
            .uri
            .as_deref()
            .filter(|uri| !uri.is_empty())
            .map(|uri| (namespace, uri))
    }) {
        let prefix = namespace
            .prefix
            .clone()
            .filter(|prefix| !prefix.is_empty())
            .or_else(|| (!namespace.name.is_empty()).then(|| namespace.name.clone()))
            .unwrap_or_else(|| module.name.clone());
        return (prefix, uri.to_string());
    }
    (
        module.name.clone(),
        format!("{DEFAULT_NAMESPACE_BASE}{}#", module.name),
    )
}

fn has_uri(namespace: &NamespaceSchema) -> bool {
    namespace.uri.as_deref().is_some_and(|uri| !uri.is_empty())
}

fn jsonld_node(node: &Node, prefixes: &BTreeMap<String, String>) -> Json {
    let mut object = JsonMap::new();
    object.insert(
        "@type".to_string(),
        Json::String(jsonld_type(&node.type_value, prefixes)),
    );
    if let Some(id) = &node.id {
        object.insert("@id".to_string(), Json::String(id.clone()));
    }
    if let Some(locale) = &node.locale {
        object.insert("@language".to_string(), Json::String(locale.clone()));
    }
    let slots: JsonMap<String, Json> = node
        .slots
        .iter()
        .map(|(key, value)| (key.clone(), jsonld_value(value, prefixes)))
        .collect();
    object.insert("slots".to_string(), Json::Object(slots));
    object.insert(
        "content".to_string(),
        Json::Array(
            node.content
                .iter()
                .map(|value| jsonld_value(value, prefixes))
                .collect(),
        ),
    );
    Json::Object(object)
}

fn jsonld_value(value: &Value, prefixes: &BTreeMap<String, String>) -> Json {
    match value {
        Value::Node(node) => jsonld_node(node, prefixes),
        Value::List(items) => Json::Array(
            items
                .iter()
                .map(|item| jsonld_value(item, prefixes))
                .collect(),
        ),
        Value::Map(map) => Json::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), jsonld_value(value, prefixes)))
                .collect(),
        ),
        other => value_json(other),
    }
}

/// The JSON-LD type of a node: the compact IRI `prefix:class-path` of its
/// class under its model's namespace, or the type value itself where the
/// type names no model.
fn jsonld_type(type_value: &str, prefixes: &BTreeMap<String, String>) -> String {
    match type_value.split_once('.') {
        Some((model, class_path)) => match prefixes.get(model) {
            Some(prefix) => format!("{prefix}:{class_path}"),
            None => type_value.to_string(),
        },
        None => type_value.to_string(),
    }
}

// --- HTML -------------------------------------------------------------------

/// Project a document's graph to HTML (Extension 3, *Accessible
/// projections*; *A worked example*).
///
/// The output is a complete HTML document: `<!DOCTYPE html>`, a `<html>`
/// element carrying the document's locale as `lang` and `dir="rtl"` where the
/// locale is written right-to-left (`ar`, `he`, `fa`, `ur`), a `<head>` with
/// the UTF-8 charset and the document title (the root title, or the title of
/// the first section that has one, selected in the document's locale from a
/// localized value), and a `<body>` holding the rendered graph inside a
/// labelled `<main>` landmark. Every element bears the `lang` of the locale in
/// scope — the node's `locale` where it declares one, else the document's —
/// and `dir="rtl"` where that locale is right-to-left. The structure of the
/// graph is the structure of the HTML:
///
/// * the root `document` node is an `<article data-type="document">`;
/// * a section node (a node carrying a `depth` slot) is a `<section>` with
///   its `title` slot as a heading `h1`–`h6` (the heading level is the
///   section depth less one) and its content inside;
/// * a `table` node, or a node whose `format` slot is `table`, is a
///   `<table>` with the `title` slot (localized in the locale in scope) as
///   its `<caption>`, an accessible summary as its `aria-label` (the
///   `summary` slot where declared, else the caption and the shape of the
///   table: `2 rows, 2 columns`), and its content rows (text rows of
///   `|`-separated cells) as `<tr>` rows: the first `header-rows` rows (one
///   by default) are `<th scope="col">` within `<thead>`, the rest `<td>`
///   within `<tbody>`;
/// * a `list` node is a `<ul>`, or an `<ol>` where its `ordered` slot is
///   true, with one `<li>` per content item;
/// * `code`, `verbatim`, `pseudocode`, `diagram` and `output` nodes are
///   `<pre><code>` blocks, their slots as `data-*` attributes;
/// * `note`, `warning`, `tip`, `important`, `caution` and `example` nodes are
///   `<aside class="admonition …">` elements;
/// * a `figure` node is a `<figure>` with an `<img src="…" alt="…">` — the
///   `alt` slot localized in the locale in scope — and a `<figcaption>` from
///   its `title` slot (localized the same way);
/// * a `raw` node whose `target` slot is `html` is passed through verbatim; a
///   raw node of any other target is not rendered (Extension 3, *Raw blocks*);
/// * any other node is a `<div>` carrying its type value and its slots in a
///   `<dl class="slots">` definition list;
/// * a text content value is a `<p>`, a list a `<ul>`, a map a `<dl>`, and a
///   localized value one `<span lang="…">` per locale (with `dir="rtl"` for a
///   right-to-left locale).
///
/// The text-bearing elements carry the locale in scope as `lang` (`<p>`,
/// `<li>`, `<h1>`–`<h6>`, `<caption>`, `<figcaption>`, `<th>`, `<td>`,
/// `<dt>`, `<dd>`, links and spans) so assistive technology pronounces the
/// content in its language; the navigation landmark `<nav class="toc"
/// aria-label="Table of contents">` and the `<main>` landmark are labelled.
///
/// * the document's `output` directive enables numbering
///   (`numbering { sections: true, … }`), resolved cross-references and a
///   table of contents (`toc: true`): numbered sections, tables, figures and
///   formulas carry a `data-number` attribute and a number in their heading,
///   caption or formula marker, a cross-reference is a link labelled with
///   the target's number (`Clause 5.2`, `Table 2`, `Figure 3`), and a
///   `<nav class="toc">` nested list links the sections at the start of the
///   body (selagraph/selagraph#70);
/// * a theme other than [`Theme::Default`] embeds its stylesheet in a
///   `<style>` element in `<head>`; `highlight: true` tokenizes `code` and
///   `pseudocode` blocks into escaped `<span class="tok-…">` spans by their
///   `surface` (selagraph/selagraph#72).
///
/// Every text and attribute value is escaped (`&`, `<`, `>`, `"`), so the
/// projection does not depend on the document to escape for it. The output is
/// deterministic.
pub fn to_html(document: &Document) -> String {
    to_html_with_options(document, HtmlOptions::default())
}

/// Project a document's graph to HTML with explicit options: the embedded
/// stylesheet [`Theme`] and syntax highlighting of code blocks.
///
/// The document's `output { html { theme: … highlight: … } }` directive
/// supplies the baseline; an explicit non-default option overrides it. The
/// rest of the projection is [`to_html`]: numbering, cross-references and the
/// table of contents come from the document's `output` directive.
pub fn to_html_with_options(document: &Document, options: impl Into<HtmlOptions>) -> String {
    let options = options.into();
    let presentation = numbering::presentation(document, "html");
    let numbering = numbering::Numbering::compute(&document.root, presentation.numbering);
    let effective = effective_html_options(document, &options);
    let render = HtmlRender {
        numbering: &numbering,
        highlight: effective.highlight,
    };
    let document_locale = crate::parser::document_locale(&document.root);
    let language = locale_attrs(&document_locale);
    let title = document_title(&document.root, &document_locale);
    let mut out = String::from("<!DOCTYPE html>\n");
    out.push_str(&format!("<html{language}>\n"));
    out.push_str("<head>\n<meta charset=\"utf-8\">\n");
    if let Some(css) = effective.theme.css() {
        out.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
        out.push_str("<style>\n");
        out.push_str(&css);
        if !css.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("</style>\n");
    }
    out.push_str("<title>");
    out.push_str(&html_escape(&title));
    out.push_str("</title>\n</head>\n<body>\n");
    if presentation.toc && !numbering.toc().is_empty() {
        render.write_html_toc(&mut out, &document_locale);
    }
    out.push_str(&format!(
        "<main aria-label=\"{}\"{language}>\n",
        html_escape(&title)
    ));
    render.write_html_node(&mut out, &document.root, 1, &document_locale);
    out.push_str("</main>\n</body>\n</html>\n");
    out
}

/// The options HTML is rendered with: the document's `output { html { … } }`
/// directive, overridden by the explicit non-default options.
fn effective_html_options(document: &Document, options: &HtmlOptions) -> HtmlOptions {
    let (directive_theme, directive_highlight) = numbering::html_directive(document);
    HtmlOptions {
        theme: if options.theme != Theme::Default {
            options.theme
        } else {
            directive_theme.unwrap_or(Theme::Default)
        },
        highlight: options.highlight || directive_highlight.unwrap_or(false),
    }
}

/// The HTML writer's state: the numbering pass, explicitly computed before
/// rendering, and whether code blocks are highlighted.
struct HtmlRender<'a> {
    numbering: &'a numbering::Numbering,
    highlight: bool,
}

struct TocNode<'a> {
    entry: &'a numbering::TocEntry,
    children: Vec<TocNode<'a>>,
}

/// The nesting tree of the table-of-contents entries: each entry is a child
/// of the nearest preceding entry one level shallower.
fn toc_tree(entries: &[numbering::TocEntry]) -> Vec<TocNode<'_>> {
    let mut roots: Vec<TocNode<'_>> = Vec::new();
    let mut stack: Vec<TocNode<'_>> = Vec::new();
    for entry in entries {
        let level = entry.level.min(stack.len());
        while stack.len() > level {
            let done = stack.pop().expect("the stack is non-empty");
            match stack.last_mut() {
                Some(parent) => parent.children.push(done),
                None => roots.push(done),
            }
        }
        stack.push(TocNode {
            entry,
            children: Vec::new(),
        });
    }
    while let Some(done) = stack.pop() {
        match stack.last_mut() {
            Some(parent) => parent.children.push(done),
            None => roots.push(done),
        }
    }
    roots
}

fn document_title(root: &Node, locale: &str) -> String {
    if let Some(title) = localized_text(root.slots.get("title"), locale) {
        return title;
    }
    fn first_title(node: &Node, locale: &str) -> Option<String> {
        for value in &node.content {
            if let Value::Node(child) = value {
                if let Some(title) = localized_text(child.slots.get("title"), locale) {
                    return Some(title);
                }
                if let Some(found) = first_title(child, locale) {
                    return Some(found);
                }
            }
        }
        None
    }
    first_title(root, locale).unwrap_or_else(|| "Selagraph document".to_string())
}

fn html_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

/// The last segment of a type value: the class name (`iso-standard.section.
/// scope` → `scope`), the name a projection reads a node kind from.
fn type_segment(type_value: &str) -> &str {
    type_value.rsplit('.').next().unwrap_or(type_value)
}

/// The text of a value in `locale`: a text as written, a localized value
/// selected through the fallback chain — the exact tag, its primary language,
/// `en`, then any declared entry — or a map of locale tags to text selected
/// the same way. `None` where the value is absent, empty or not text.
pub(crate) fn localized_text(value: Option<&Value>, locale: &str) -> Option<String> {
    match value? {
        Value::Text(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
        Value::Localized(map) => localized_entry(map, locale),
        Value::Map(map) => {
            let entries: BTreeMap<String, String> = map
                .iter()
                .filter_map(|(tag, value)| match value {
                    Value::Text(text) => Some((tag.clone(), text.clone())),
                    _ => None,
                })
                .collect();
            if entries.is_empty() {
                None
            } else {
                localized_entry(&entries, locale)
            }
        }
        _ => None,
    }
}

/// The entry of a localized map selected for `locale`: the exact tag, its
/// primary language, `en`, then the first non-empty entry.
fn localized_entry(map: &BTreeMap<String, String>, locale: &str) -> Option<String> {
    let non_empty = |text: &String| !text.trim().is_empty();
    if let Some(text) = map.get(locale).filter(|text| non_empty(text)) {
        return Some(text.trim().to_string());
    }
    let language = locale.split(['-', '_']).next().unwrap_or(locale);
    if let Some(text) = map
        .iter()
        .find(|(tag, text)| tag.split(['-', '_']).next() == Some(language) && non_empty(text))
        .map(|(_, text)| text)
    {
        return Some(text.trim().to_string());
    }
    if let Some(text) = map.get("en").filter(|text| non_empty(text)) {
        return Some(text.trim().to_string());
    }
    map.values()
        .find(|text| non_empty(text))
        .map(|text| text.trim().to_string())
}

/// The `lang` attribute of an element in `locale`, and the `dir="rtl"`
/// attribute where the locale is written right-to-left (Extension 3,
/// *Accessible projections*).
fn locale_attrs(locale: &str) -> String {
    let mut attrs = format!(" lang=\"{}\"", html_escape(locale));
    if crate::locales::is_rtl(locale) {
        attrs.push_str(" dir=\"rtl\"");
    }
    attrs
}

impl<'a> HtmlRender<'a> {
    /// The attributes of a node's element: its type value, identifier, the
    /// effective locale (`lang`, and `dir="rtl"` where the locale is
    /// right-to-left) and its number.
    fn html_attrs(&self, node: &Node, locale: &str) -> String {
        let mut attrs = format!(" data-type=\"{}\"", html_escape(&node.type_value));
        if let Some(id) = &node.id {
            attrs.push_str(&format!(" id=\"{}\"", html_escape(id)));
        }
        attrs.push_str(&locale_attrs(locale));
        if let Some(number) = self.numbering.number(node) {
            attrs.push_str(&format!(" data-number=\"{}\"", html_escape(number)));
        }
        attrs
    }

    fn write_html_node(&self, out: &mut String, node: &Node, indent: usize, parent_locale: &str) {
        let locale = match node.locale.as_deref() {
            Some(locale) => locale,
            None => parent_locale,
        };
        let kind = type_segment(&node.type_value);
        if kind == "raw" {
            write_html_raw(out, node);
        } else if kind == "xref" {
            self.write_html_xref(out, node, indent, locale);
        } else if node.slots.contains_key("depth") {
            self.write_html_section(out, node, indent, locale);
        } else if kind == "table"
            || matches!(node.slots.get("format"), Some(Value::Text(format)) if format == "table")
        {
            self.write_html_table(out, node, indent, locale);
        } else if kind == "list" {
            self.write_html_list(out, node, indent, locale);
        } else if is_code_kind(kind) {
            self.write_html_code(out, node, indent, locale);
        } else if is_admonition_kind(kind) {
            self.write_html_admonition(out, node, indent, locale);
        } else if kind == "figure" {
            self.write_html_figure(out, node, indent, locale);
        } else if kind == "formula" {
            self.write_html_formula(out, node, indent, locale);
        } else {
            let tag = if kind == "document" { "article" } else { "div" };
            self.write_html_generic(out, node, indent, tag, locale);
        }
    }

    /// A cross-reference placeholder node: a link to the target labelled with
    /// its resolved reference text.
    fn write_html_xref(&self, out: &mut String, node: &Node, indent: usize, locale: &str) {
        let Some(xref) = numbering::xref_parts(node) else {
            return;
        };
        let label =
            self.numbering
                .reference_label(xref.target, xref.slot, xref.locality, xref.style);
        let pad = "  ".repeat(indent);
        out.push_str(&format!(
            "{pad}<a class=\"xref\" href=\"#{}\"{}>{}</a>\n",
            html_escape(xref.target),
            locale_attrs(locale),
            html_escape(&label)
        ));
    }

    /// The table of contents at the start of the body: a `<nav>` holding a
    /// nested `<ol>` of links to the sections (selagraph/selagraph#70).
    fn write_html_toc(&self, out: &mut String, locale: &str) {
        let tree = toc_tree(self.numbering.toc());
        out.push_str("<nav class=\"toc\" aria-label=\"Table of contents\">\n");
        out.push_str(&format!(
            "  <p class=\"toc-title\"{}>Table of contents</p>\n",
            locale_attrs(locale)
        ));
        self.write_html_toc_list(out, &tree, 1, locale);
        out.push_str("</nav>\n");
    }

    fn write_html_toc_list(
        &self,
        out: &mut String,
        nodes: &[TocNode<'_>],
        indent: usize,
        locale: &str,
    ) {
        if nodes.is_empty() {
            return;
        }
        let pad = "  ".repeat(indent);
        let attrs = locale_attrs(locale);
        out.push_str(&format!("{pad}<ol{attrs}>\n"));
        for node in nodes {
            let label = html_escape(&node.entry.label);
            let link = match &node.entry.id {
                Some(id) => format!("<a href=\"#{}\"{attrs}>{label}</a>", html_escape(id)),
                None => label,
            };
            if node.children.is_empty() {
                out.push_str(&format!("{pad}  <li{attrs}>{link}</li>\n"));
            } else {
                out.push_str(&format!("{pad}  <li{attrs}>{link}\n"));
                self.write_html_toc_list(out, &node.children, indent + 2, locale);
                out.push_str(&format!("{pad}  </li>\n"));
            }
        }
        out.push_str(&format!("{pad}</ol>\n"));
    }
}

/// A `raw` node: its content is passed through verbatim when its `target` is
/// `html`, and not rendered otherwise.
fn write_html_raw(out: &mut String, node: &Node) {
    let target = match node.slots.get("target") {
        Some(Value::Text(target)) => target.trim(),
        _ => "",
    };
    if target != "html" {
        return;
    }
    let text = node
        .content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    out.push_str(&text);
    if !text.ends_with('\n') {
        out.push('\n');
    }
}

fn section_heading_level(node: &Node) -> usize {
    match node.slots.get("depth") {
        Some(Value::Number(depth)) => ((*depth as i64) - 1).clamp(1, 6) as usize,
        _ => 1,
    }
}

impl<'a> HtmlRender<'a> {
    fn write_html_section(&self, out: &mut String, node: &Node, indent: usize, locale: &str) {
        let pad = "  ".repeat(indent);
        out.push_str(&format!(
            "{pad}<section{}>\n",
            self.html_attrs(node, locale)
        ));
        let title = localized_text(node.slots.get("title"), locale).unwrap_or_default();
        let number = self.numbering.number(node);
        if !title.is_empty() || number.is_some() {
            let level = section_heading_level(node);
            let text = self.numbering.heading_text(node, &title);
            out.push_str(&format!(
                "{pad}  <h{level}{locale_attrs}>{}</h{level}>\n",
                html_escape(&text),
                locale_attrs = locale_attrs(locale)
            ));
        }
        self.write_html_slots(out, node, &["title", "depth"], indent + 1, locale);
        self.write_html_content(out, &node.content, indent + 1, locale);
        out.push_str(&format!("{pad}</section>\n"));
    }

    fn write_html_table(&self, out: &mut String, node: &Node, indent: usize, locale: &str) {
        let pad = "  ".repeat(indent);
        let inner = "  ".repeat(indent + 1);
        let cell = "  ".repeat(indent + 3);
        let title = localized_text(node.slots.get("title"), locale);
        let caption = match self.numbering.entry(node) {
            Some(entry) if entry.number.is_some() => Some(entry.caption("Table", title.as_deref())),
            _ => title,
        };
        let header_rows = match node.slots.get("header-rows") {
            Some(Value::Number(number)) => number.max(0.0) as usize,
            _ => 1,
        };
        let rows: Vec<Vec<String>> = node
            .content
            .iter()
            .filter_map(|value| match value {
                Value::Text(text) => Some(table_cells(text)),
                _ => None,
            })
            .filter(|cells| !cells.is_empty())
            .collect();
        let row_count = rows.len();
        let column_count = rows.iter().map(Vec::len).max().unwrap_or(0);
        let summary = localized_text(node.slots.get("summary"), locale).unwrap_or_else(|| {
            let shape = format!(
                "{}, {}",
                count_label(row_count, "row"),
                count_label(column_count, "column")
            );
            match &caption {
                Some(caption) => format!("{caption} ({shape})"),
                None => shape,
            }
        });
        let attrs = self.html_attrs(node, locale);
        out.push_str(&format!(
            "{pad}<table{attrs} aria-label=\"{}\">\n",
            html_escape(&summary)
        ));
        if let Some(caption) = caption {
            out.push_str(&format!(
                "{inner}<caption{}>{}</caption>\n",
                locale_attrs(locale),
                html_escape(&caption)
            ));
        }
        let header_count = header_rows.min(rows.len());
        if header_count > 0 {
            out.push_str(&format!("{inner}<thead>\n"));
            for row in &rows[..header_count] {
                out.push_str(&format!("{inner}  <tr>\n"));
                for text in row {
                    out.push_str(&format!(
                        "{cell}<th scope=\"col\"{}>{}</th>\n",
                        locale_attrs(locale),
                        html_escape(text)
                    ));
                }
                out.push_str(&format!("{inner}  </tr>\n"));
            }
            out.push_str(&format!("{inner}</thead>\n"));
        }
        if rows.len() > header_count {
            out.push_str(&format!("{inner}<tbody>\n"));
            for row in &rows[header_count..] {
                out.push_str(&format!("{inner}  <tr>\n"));
                for text in row {
                    out.push_str(&format!(
                        "{cell}<td{}>{}</td>\n",
                        locale_attrs(locale),
                        html_escape(text)
                    ));
                }
                out.push_str(&format!("{inner}  </tr>\n"));
            }
            out.push_str(&format!("{inner}</tbody>\n"));
        }
        out.push_str(&format!("{pad}</table>\n"));
        self.write_html_slots(
            out,
            node,
            &["title", "header-rows", "format", "summary"],
            indent,
            locale,
        );
    }
}

/// The count with its noun: `1 row`, `2 rows`.
fn count_label(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// The cells of a table row text: `|`-separated, trimmed, with the trailing
/// separator dropped (`Sample | Moisture |` → `["Sample", "Moisture"]`).
fn table_cells(text: &str) -> Vec<String> {
    let mut cells: Vec<String> = text
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect();
    while cells.last().is_some_and(|cell| cell.is_empty()) {
        cells.pop();
    }
    cells
}

impl<'a> HtmlRender<'a> {
    fn write_html_list(&self, out: &mut String, node: &Node, indent: usize, locale: &str) {
        let pad = "  ".repeat(indent);
        let ordered = matches!(node.slots.get("ordered"), Some(Value::Boolean(true)));
        let tag = if ordered { "ol" } else { "ul" };
        out.push_str(&format!("{pad}<{tag}{}>\n", self.html_attrs(node, locale)));
        let attrs = locale_attrs(locale);
        for value in &node.content {
            match value {
                Value::Node(child) => {
                    out.push_str(&format!("{pad}  <li{attrs}>\n"));
                    self.write_html_node(out, child, indent + 2, locale);
                    out.push_str(&format!("{pad}  </li>\n"));
                }
                other => {
                    out.push_str(&format!(
                        "{pad}  <li{attrs}>{}</li>\n",
                        self.html_value(other, locale)
                    ));
                }
            }
        }
        out.push_str(&format!("{pad}</{tag}>\n"));
        self.write_html_slots(out, node, &["ordered"], indent, locale);
    }
}

fn is_code_kind(kind: &str) -> bool {
    matches!(
        kind,
        "code" | "verbatim" | "pseudocode" | "diagram" | "output"
    )
}

impl<'a> HtmlRender<'a> {
    fn write_html_code(&self, out: &mut String, node: &Node, indent: usize, locale: &str) {
        let pad = "  ".repeat(indent);
        let mut attrs = self.html_attrs(node, locale);
        for (key, value) in &node.slots {
            attrs.push_str(&format!(
                " data-{key}=\"{}\"",
                html_escape(&value_inline(value))
            ));
        }
        let text = node
            .content
            .iter()
            .filter_map(|value| match value {
                Value::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let kind = type_segment(&node.type_value);
        let inner = if self.highlight && matches!(kind, "code" | "pseudocode") {
            match node.slots.get("surface") {
                Some(Value::Text(surface)) => {
                    highlight::highlight(&text, surface).unwrap_or_else(|| html_escape(&text))
                }
                _ => html_escape(&text),
            }
        } else {
            html_escape(&text)
        };
        out.push_str(&format!("{pad}<pre{attrs}><code>{inner}</code></pre>\n"));
    }
}

fn is_admonition_kind(kind: &str) -> bool {
    matches!(
        kind,
        "note" | "warning" | "tip" | "important" | "caution" | "example"
    )
}

impl<'a> HtmlRender<'a> {
    fn write_html_admonition(&self, out: &mut String, node: &Node, indent: usize, locale: &str) {
        let pad = "  ".repeat(indent);
        let kind = type_segment(&node.type_value);
        out.push_str(&format!(
            "{pad}<aside class=\"admonition {kind}\"{}>\n",
            self.html_attrs(node, locale)
        ));
        if let Some(title) = localized_text(node.slots.get("title"), locale) {
            out.push_str(&format!(
                "{pad}  <p class=\"title\"{}>{}</p>\n",
                locale_attrs(locale),
                html_escape(&title)
            ));
        }
        self.write_html_slots(out, node, &["title"], indent + 1, locale);
        self.write_html_content(out, &node.content, indent + 1, locale);
        out.push_str(&format!("{pad}</aside>\n"));
    }

    fn write_html_figure(&self, out: &mut String, node: &Node, indent: usize, locale: &str) {
        let pad = "  ".repeat(indent);
        let alt = localized_text(node.slots.get("alt"), locale).unwrap_or_default();
        let src = match node.slots.get("path") {
            Some(Value::Text(path)) => path.clone(),
            _ => node
                .content
                .iter()
                .find_map(|value| match value {
                    Value::Text(text) => {
                        let text = text.trim();
                        let text = text.strip_prefix('!').map(str::trim).unwrap_or(text);
                        (!text.is_empty()).then(|| text.to_string())
                    }
                    _ => None,
                })
                .unwrap_or_default(),
        };
        out.push_str(&format!("{pad}<figure{}>\n", self.html_attrs(node, locale)));
        out.push_str(&format!(
            "{pad}  <img src=\"{}\" alt=\"{}\"{language}>\n",
            html_escape(&src),
            html_escape(&alt),
            language = locale_attrs(locale)
        ));
        let title = localized_text(node.slots.get("title"), locale);
        let caption = match self.numbering.entry(node) {
            Some(entry) if entry.number.is_some() => {
                let fallback = (!alt.trim().is_empty()).then_some(alt.as_str());
                Some(entry.caption("Figure", title.as_deref().or(fallback)))
            }
            _ => title,
        };
        if let Some(caption) = caption {
            out.push_str(&format!(
                "{pad}  <figcaption{}>{}</figcaption>\n",
                locale_attrs(locale),
                html_escape(&caption)
            ));
        }
        self.write_html_slots(out, node, &["alt", "path", "title"], indent + 1, locale);
        for value in &node.content {
            if let Value::Node(child) = value {
                self.write_html_node(out, child, indent + 1, locale);
            }
        }
        out.push_str(&format!("{pad}</figure>\n"));
    }

    /// A formula node: a `<div class="formula">` carrying its number as
    /// `(n)` when numbering is on.
    fn write_html_formula(&self, out: &mut String, node: &Node, indent: usize, locale: &str) {
        let pad = "  ".repeat(indent);
        out.push_str(&format!(
            "{pad}<div class=\"formula\"{}>\n",
            self.html_attrs(node, locale)
        ));
        if let Some(number) = self.numbering.number(node) {
            out.push_str(&format!(
                "{pad}  <span class=\"formula-number\"{}>({})</span>\n",
                locale_attrs(locale),
                html_escape(number)
            ));
        }
        self.write_html_slots(out, node, &[], indent + 1, locale);
        self.write_html_content(out, &node.content, indent + 1, locale);
        out.push_str(&format!("{pad}</div>\n"));
    }

    fn write_html_generic(
        &self,
        out: &mut String,
        node: &Node,
        indent: usize,
        tag: &str,
        locale: &str,
    ) {
        let pad = "  ".repeat(indent);
        out.push_str(&format!("{pad}<{tag}{}>\n", self.html_attrs(node, locale)));
        self.write_html_slots(out, node, &[], indent + 1, locale);
        self.write_html_content(out, &node.content, indent + 1, locale);
        out.push_str(&format!("{pad}</{tag}>\n"));
    }

    /// The slots of a node the surrounding element did not consume, as a
    /// definition list.
    fn write_html_slots(
        &self,
        out: &mut String,
        node: &Node,
        consumed: &[&str],
        indent: usize,
        locale: &str,
    ) {
        let remaining: Vec<(&String, &Value)> = node
            .slots
            .iter()
            .filter(|(key, _)| !consumed.contains(&key.as_str()))
            .collect();
        if remaining.is_empty() {
            return;
        }
        let pad = "  ".repeat(indent);
        let attrs = locale_attrs(locale);
        out.push_str(&format!("{pad}<dl class=\"slots\"{attrs}>\n"));
        for (key, value) in remaining {
            out.push_str(&format!("{pad}  <dt{attrs}>{}</dt>\n", html_escape(key)));
            out.push_str(&format!(
                "{pad}  <dd{attrs}>{}</dd>\n",
                self.html_value(value, locale)
            ));
        }
        out.push_str(&format!("{pad}</dl>\n"));
    }

    fn write_html_content(&self, out: &mut String, content: &[Value], indent: usize, locale: &str) {
        let pad = "  ".repeat(indent);
        let attrs = locale_attrs(locale);
        for value in content {
            match value {
                Value::Node(node) => self.write_html_node(out, node, indent, locale),
                Value::Text(text) => {
                    let parts = numbering::inline_parts(text, self.numbering);
                    if parts.len() == 1 {
                        if let numbering::InlinePart::Text(text) = &parts[0] {
                            out.push_str(&format!("{pad}<p{attrs}>{}</p>\n", html_escape(text)));
                            continue;
                        }
                    }
                    out.push_str(&format!("{pad}<p{attrs}>"));
                    for part in &parts {
                        match part {
                            numbering::InlinePart::Text(text) => out.push_str(&html_escape(text)),
                            numbering::InlinePart::Reference { id, label } => {
                                out.push_str(&format!(
                                    "<a class=\"xref\" href=\"#{}\"{attrs}>{}</a>",
                                    html_escape(id),
                                    html_escape(label)
                                ))
                            }
                        }
                    }
                    out.push_str("</p>\n");
                }
                Value::List(items) => {
                    out.push_str(&format!("{pad}<ul{attrs}>\n"));
                    for item in items {
                        out.push_str(&format!(
                            "{pad}  <li{attrs}>{}</li>\n",
                            self.html_value(item, locale)
                        ));
                    }
                    out.push_str(&format!("{pad}</ul>\n"));
                }
                Value::Map(map) => {
                    out.push_str(&format!("{pad}<dl{attrs}>\n"));
                    for (key, value) in map {
                        out.push_str(&format!("{pad}  <dt{attrs}>{}</dt>\n", html_escape(key)));
                        out.push_str(&format!(
                            "{pad}  <dd{attrs}>{}</dd>\n",
                            self.html_value(value, locale)
                        ));
                    }
                    out.push_str(&format!("{pad}</dl>\n"));
                }
                Value::Nil => {}
                other => out.push_str(&format!(
                    "{pad}<p{attrs}>{}</p>\n",
                    self.html_value(other, locale)
                )),
            }
        }
    }

    /// A slot or content value as HTML text: escaped scalars, a list as
    /// `<ul>`, a map as `<dl>`, a localized value as one `<span lang="…">`
    /// per locale, a reference as a link labelled with its resolved
    /// reference text and a nested node as its own element.
    fn html_value(&self, value: &Value, locale: &str) -> String {
        let attrs = locale_attrs(locale);
        match value {
            Value::Text(text) => html_escape(text),
            Value::Number(number) => html_escape(&number_text(*number)),
            Value::Quantity(quantity) => html_escape(&quantity.render()),
            Value::Boolean(boolean) => boolean.to_string(),
            Value::Nil => String::new(),
            Value::Localized(map) => map
                .iter()
                .map(|(tag, text)| {
                    format!("<span{}>{}</span>", locale_attrs(tag), html_escape(text))
                })
                .collect::<Vec<_>>()
                .join(" "),
            Value::List(items) => format!(
                "<ul{attrs}>{}</ul>",
                items
                    .iter()
                    .map(|item| format!("<li{attrs}>{}</li>", self.html_value(item, locale)))
                    .collect::<String>()
            ),
            Value::Map(map) => format!(
                "<dl{attrs}>{}</dl>",
                map.iter()
                    .map(|(key, value)| format!(
                        "<dt{attrs}>{}</dt><dd{attrs}>{}</dd>",
                        html_escape(key),
                        self.html_value(value, locale)
                    ))
                    .collect::<String>()
            ),
            Value::Reference(reference) => {
                let href = reference.split('.').next().unwrap_or(reference);
                let label = self.numbering.reference_label(reference, None, None, None);
                format!(
                    "<a class=\"xref\" href=\"#{}\"{attrs}>{}</a>",
                    html_escape(href),
                    html_escape(&label)
                )
            }
            Value::Expression(text) => {
                format!("<code{attrs}>= {}</code>", html_escape(text))
            }
            Value::Node(node) => {
                let mut buffer = String::new();
                self.write_html_node(&mut buffer, node, 0, locale);
                buffer.trim().to_string()
            }
        }
    }
}

// --- Paged flow blocks (PDF and SVG) -----------------------------------------

/// The orientation of a page in a paged projection (Extension 3, *Page
/// flow*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlowOrientation {
    Portrait,
    Landscape,
}

/// The page-flow declarations a flow block carries (Extension 3, *Page
/// flow*).
#[derive(Debug, Clone, Default)]
pub(crate) struct FlowProps {
    /// Start a page before the block.
    pub(crate) break_before: bool,
    /// Start a page after the block.
    pub(crate) break_after: bool,
    /// The page orientation the block is laid out on.
    pub(crate) orientation: Option<FlowOrientation>,
    /// Keep the block with the block that follows it.
    pub(crate) keep_with_next: bool,
    /// Identifies the blocks of one kept-together group (a table and its
    /// rows) kept on one page.
    pub(crate) group: Option<usize>,
}

/// The kind of a flow block.
pub(crate) enum FlowKind {
    /// A section heading with its level (`depth - 1`); `outline` is false for
    /// synthetic headings such as the table of contents.
    Heading {
        level: usize,
        text: String,
        outline: bool,
    },
    /// A wrapped paragraph of text.
    Paragraph(String),
    /// The cells of a table row, joined for display.
    TableRow(Vec<String>),
    /// A code-like block, its lines separated by newlines.
    Code(String),
}

/// A semantic block of the graph the page targets lay out: a heading, a
/// paragraph, a table row or a code block, with its page-flow declarations.
pub(crate) struct FlowBlock {
    pub(crate) kind: FlowKind,
    pub(crate) props: FlowProps,
}

/// Extract the blocks of a node's graph in document order: headings,
/// paragraphs, table rows and code blocks; raw blocks are skipped. A node the
/// numbering pass numbered carries its number (`1.2 Title`, `Table 1 — …`),
/// and a cross-reference resolves to its target's label.
///
/// Every block carries the page-flow declarations the node and its ancestors
/// make (Extension 3, *Page flow*): an orientation is inherited down the
/// graph, a break applies to the node's first or last block, `keep` groups
/// the node's blocks or keeps its heading with the next block.
fn flow_blocks(
    node: &Node,
    blocks: &mut Vec<FlowBlock>,
    context: &mut FlowContext<'_>,
    inherited: Option<FlowOrientation>,
) {
    let kind = type_segment(&node.type_value);
    if kind == "raw" {
        return;
    }
    let start = blocks.len();
    let orientation = node_orientation(node, inherited, context.rules);
    let is_table = kind == "table"
        || matches!(node.slots.get("format"), Some(Value::Text(format)) if format == "table");
    flow_node_body(node, kind, blocks, context, orientation);
    apply_node_flow(node, blocks, start, context, is_table);
}

/// The flow context: the numbering pass and the document's page-flow rules.
pub(crate) struct FlowContext<'a> {
    pub(crate) numbering: &'a numbering::Numbering,
    pub(crate) rules: &'a pdf::FlowRules,
    /// The locale the document selects, for localized titles and alt text.
    pub(crate) locale: String,
    next_group: usize,
}

impl<'a> FlowContext<'a> {
    pub(crate) fn new(
        numbering: &'a numbering::Numbering,
        rules: &'a pdf::FlowRules,
        locale: String,
    ) -> Self {
        FlowContext {
            numbering,
            rules,
            locale,
            next_group: 0,
        }
    }

    fn group(&mut self) -> usize {
        let group = self.next_group;
        self.next_group += 1;
        group
    }
}

fn push_flow(blocks: &mut Vec<FlowBlock>, kind: FlowKind, orientation: Option<FlowOrientation>) {
    blocks.push(FlowBlock {
        kind,
        props: FlowProps {
            orientation,
            ..FlowProps::default()
        },
    });
}

fn flow_slot_text<'a>(node: &'a Node, key: &str) -> Option<&'a str> {
    match node.slots.get(key) {
        Some(Value::Text(text)) => Some(text.trim()),
        _ => None,
    }
}

fn node_orientation(
    node: &Node,
    inherited: Option<FlowOrientation>,
    rules: &pdf::FlowRules,
) -> Option<FlowOrientation> {
    if let Some(text) = flow_slot_text(node, "orientation") {
        match text.to_ascii_lowercase().as_str() {
            "landscape" => return Some(FlowOrientation::Landscape),
            "portrait" => return Some(FlowOrientation::Portrait),
            _ => {}
        }
    }
    if rules.landscape_matches(node) {
        return Some(FlowOrientation::Landscape);
    }
    if rules.portrait_matches(node) {
        return Some(FlowOrientation::Portrait);
    }
    inherited
}

fn node_break_before(node: &Node) -> bool {
    if matches!(node.slots.get("break"), Some(Value::Boolean(true))) {
        return true;
    }
    if let Some(text) = flow_slot_text(node, "break") {
        if matches!(
            text.to_ascii_lowercase().as_str(),
            "page" | "always" | "before" | "page-before" | "column"
        ) {
            return true;
        }
    }
    matches!(
        flow_slot_text(node, "break-before")
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("page" | "always" | "before" | "column")
    )
}

fn node_break_after(node: &Node) -> bool {
    if let Some(text) = flow_slot_text(node, "break") {
        if matches!(text.to_ascii_lowercase().as_str(), "after" | "page-after") {
            return true;
        }
    }
    matches!(
        flow_slot_text(node, "break-after")
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("page" | "always" | "after" | "column")
    )
}

fn node_keep(node: &Node) -> Option<String> {
    match flow_slot_text(node, "keep") {
        Some(text) => Some(text.to_ascii_lowercase()),
        None => match node.slots.get("keep") {
            Some(Value::Boolean(false)) => Some("none".to_string()),
            Some(Value::Boolean(true)) => Some("together".to_string()),
            _ => None,
        },
    }
}

/// Apply a node's page-flow declarations to the blocks it emitted.
fn apply_node_flow(
    node: &Node,
    blocks: &mut [FlowBlock],
    start: usize,
    context: &mut FlowContext<'_>,
    default_together: bool,
) {
    let end = blocks.len();
    if start == end {
        return;
    }
    let rules = context.rules;
    let keep = node_keep(node);
    let keep_none = matches!(keep.as_deref(), Some("none" | "split" | "auto" | "off"));
    if node_break_before(node) || rules.break_before_matches(node) {
        blocks[start].props.break_before = true;
    }
    if node_break_after(node) || rules.break_after_matches(node) {
        blocks[end - 1].props.break_after = true;
    }
    let first_is_heading = matches!(blocks[start].kind, FlowKind::Heading { .. });
    let keep_with_next = matches!(keep.as_deref(), Some("with-next" | "keep-with-next"))
        || rules.keep_with_next_matches(node);
    if keep_with_next {
        if first_is_heading {
            blocks[start].props.keep_with_next = true;
        } else {
            blocks[end - 1].props.keep_with_next = true;
        }
    }
    if first_is_heading && !keep_none {
        blocks[start].props.keep_with_next = true;
    }
    if keep_none {
        blocks[start].props.keep_with_next = false;
    }
    let keep_together = matches!(
        keep.as_deref(),
        Some("together" | "keep-together" | "avoid")
    ) || rules.keep_together_matches(node)
        || (default_together && !keep_none);
    if keep_together {
        let group = context.group();
        for block in &mut blocks[start..end] {
            block.props.group = Some(group);
        }
    }
}

fn flow_node_body(
    node: &Node,
    kind: &str,
    blocks: &mut Vec<FlowBlock>,
    context: &mut FlowContext<'_>,
    orientation: Option<FlowOrientation>,
) {
    let numbering = context.numbering;
    if let Some(xref) = numbering::xref_parts(node) {
        let label = numbering.reference_label(xref.target, xref.slot, xref.locality, xref.style);
        push_flow(blocks, FlowKind::Paragraph(label), orientation);
        return;
    }
    if node.slots.contains_key("depth") {
        let title = localized_text(node.slots.get("title"), &context.locale).unwrap_or_default();
        if !title.is_empty() || numbering.number(node).is_some() {
            push_flow(
                blocks,
                FlowKind::Heading {
                    level: section_heading_level(node),
                    text: numbering.heading_text(node, &title),
                    outline: true,
                },
                orientation,
            );
        }
        flow_value_blocks(&node.content, blocks, context, orientation);
        return;
    }
    if kind == "table"
        || matches!(node.slots.get("format"), Some(Value::Text(format)) if format == "table")
    {
        let title = localized_text(node.slots.get("title"), &context.locale);
        match numbering.entry(node) {
            Some(entry) if entry.number.is_some() => {
                push_flow(
                    blocks,
                    FlowKind::Paragraph(entry.caption("Table", title.as_deref())),
                    orientation,
                );
            }
            _ => {
                if let Some(title) = title {
                    push_flow(blocks, FlowKind::Paragraph(title), orientation);
                }
            }
        }
        for value in &node.content {
            match value {
                Value::Text(text) => {
                    let cells = table_cells(text);
                    if !cells.is_empty() {
                        push_flow(blocks, FlowKind::TableRow(cells), orientation);
                    }
                }
                Value::Node(child) => flow_blocks(child, blocks, context, orientation),
                other => {
                    let text = value_inline(other);
                    if !text.trim().is_empty() {
                        push_flow(blocks, FlowKind::Paragraph(text), orientation);
                    }
                }
            }
        }
        return;
    }
    if kind == "figure" {
        if let Some(entry) = numbering.entry(node) {
            if entry.number.is_some() {
                let title = localized_text(node.slots.get("title"), &context.locale);
                let alt = localized_text(node.slots.get("alt"), &context.locale);
                let caption = match (title.as_deref(), alt.as_deref()) {
                    (Some(title), Some(alt)) if !title.eq_ignore_ascii_case(alt) => {
                        format!("{title} ({alt})")
                    }
                    (Some(title), _) => title.to_string(),
                    (None, Some(alt)) => alt.to_string(),
                    (None, None) => String::new(),
                };
                let caption = if caption.is_empty() {
                    None
                } else {
                    Some(caption.as_str())
                };
                push_flow(
                    blocks,
                    FlowKind::Paragraph(entry.caption("Figure", caption)),
                    orientation,
                );
                flow_value_blocks(&node.content, blocks, context, orientation);
                return;
            }
        }
    }
    if kind == "formula" {
        if let Some(number) = numbering.number(node) {
            let text = node
                .content
                .iter()
                .filter_map(|value| match value {
                    Value::Text(text) => Some(text.trim()),
                    _ => None,
                })
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let label = if text.is_empty() {
                format!("Formula {number}")
            } else {
                format!("Formula {number}: {text}")
            };
            push_flow(blocks, FlowKind::Paragraph(label), orientation);
            return;
        }
    }
    if is_code_kind(kind) {
        let text = node
            .content
            .iter()
            .filter_map(|value| match value {
                Value::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        if !text.is_empty() {
            push_flow(blocks, FlowKind::Code(text), orientation);
        }
        return;
    }
    if kind == "list" {
        for value in &node.content {
            match value {
                Value::Node(child) => flow_blocks(child, blocks, context, orientation),
                Value::Text(text) => {
                    if !text.trim().is_empty() {
                        push_flow(
                            blocks,
                            FlowKind::Paragraph(format!("- {}", text.trim())),
                            orientation,
                        );
                    }
                }
                other => {
                    let text = value_inline(other);
                    if !text.trim().is_empty() {
                        push_flow(blocks, FlowKind::Paragraph(text), orientation);
                    }
                }
            }
        }
        return;
    }
    if is_admonition_kind(kind) {
        if let Some(Value::Text(title)) = node.slots.get("title") {
            if !title.trim().is_empty() {
                push_flow(
                    blocks,
                    FlowKind::Paragraph(title.trim().to_string()),
                    orientation,
                );
            }
        }
        flow_value_blocks(&node.content, blocks, context, orientation);
        return;
    }
    flow_value_blocks(&node.content, blocks, context, orientation);
}

fn flow_value_blocks(
    content: &[Value],
    blocks: &mut Vec<FlowBlock>,
    context: &mut FlowContext<'_>,
    orientation: Option<FlowOrientation>,
) {
    let numbering = context.numbering;
    for value in content {
        match value {
            Value::Node(child) => flow_blocks(child, blocks, context, orientation),
            Value::Text(text) => {
                let text = numbering::resolve_inline_text(text, numbering);
                if !text.trim().is_empty() {
                    push_flow(blocks, FlowKind::Paragraph(text), orientation);
                }
            }
            Value::List(items) => {
                if items.iter().all(|item| matches!(item, Value::Node(_))) {
                    flow_value_blocks(items, blocks, context, orientation);
                } else {
                    let text = value_inline(value);
                    if !text.trim().is_empty() {
                        push_flow(blocks, FlowKind::Paragraph(text), orientation);
                    }
                }
            }
            Value::Reference(reference) => {
                let label = numbering.reference_label(reference, None, None, None);
                if !label.trim().is_empty() {
                    push_flow(blocks, FlowKind::Paragraph(label), orientation);
                }
            }
            Value::Nil => {}
            other => {
                let text = value_inline(other);
                if !text.trim().is_empty() {
                    push_flow(blocks, FlowKind::Paragraph(text), orientation);
                }
            }
        }
    }
}

/// The table-of-contents blocks at the start of a paged projection: a heading
/// followed by the numbered titles, one per line, indented by nesting level.
fn toc_flow_blocks(numbering: &numbering::Numbering, blocks: &mut Vec<FlowBlock>) {
    if numbering.toc().is_empty() {
        return;
    }
    push_flow(
        blocks,
        FlowKind::Heading {
            level: 1,
            text: "Table of contents".to_string(),
            outline: false,
        },
        None,
    );
    for entry in numbering.toc() {
        push_flow(
            blocks,
            FlowKind::Paragraph(format!("{}{}", "  ".repeat(entry.level), entry.label)),
            None,
        );
    }
}

/// Wrap text to `max_chars` characters per line: existing newlines split
/// lines, words break at spaces and a word longer than a line is split at a
/// character boundary.
fn wrap_flow_text(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(1);
    let mut lines = Vec::new();
    for source_line in text.split('\n') {
        let source_line = source_line.trim_end_matches('\r');
        if source_line.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        let mut current_chars = 0usize;
        let mut saw_word = false;
        for word in source_line.split_whitespace() {
            saw_word = true;
            let word_chars = word.chars().count();
            if current_chars == 0 {
                if word_chars <= max_chars {
                    current.push_str(word);
                    current_chars = word_chars;
                    continue;
                }
            } else if current_chars + 1 + word_chars <= max_chars {
                current.push(' ');
                current.push_str(word);
                current_chars += 1 + word_chars;
                continue;
            } else {
                lines.push(std::mem::take(&mut current));
                if word_chars <= max_chars {
                    current.push_str(word);
                    current_chars = word_chars;
                    continue;
                }
            }
            let mut chunk = String::new();
            let mut chunk_chars = 0usize;
            for character in word.chars() {
                chunk.push(character);
                chunk_chars += 1;
                if chunk_chars == max_chars {
                    lines.push(std::mem::take(&mut chunk));
                    chunk_chars = 0;
                }
            }
            current = chunk;
            current_chars = chunk_chars;
        }
        if current_chars > 0 {
            lines.push(current);
        } else if !saw_word {
            lines.push(String::new());
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

// --- PDF --------------------------------------------------------------------

/// Report the unresolved font families of the document's output directives
/// as `SG-IO-004` (Extension 3, *Fonts*; R3).
pub(crate) fn validate_fonts(document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    pdf::validate_fonts(document, diagnostics);
}

/// Project a document's graph to a deterministic PDF document.
///
/// The graph is laid out on A4 pages (595 x 842 pt, or Letter 612 x 792 pt
/// when the document's `output { pdf { page-size: letter } }` directive asks
/// for it) with the standard 14 PDF fonts: Helvetica for body text,
/// Helvetica-Bold for headings (sized by the heading level, the section depth
/// less one) and Courier for code. Paragraphs wrap to the page width, table
/// rows are their cells joined by ` | `, and raw blocks are skipped.
///
/// The `output { pdf { … } }` directive and the page-flow slots of the nodes
/// drive the laid-out pages (Extension 3, *Page flow*, *Fonts*): `break` /
/// `break-before` / `break-after` start pages, `orientation:
/// landscape`/`portrait` orients a node's pages, `keep: with-next` /
/// `together` keeps headings with the following block and tables together,
/// `font` rules choose the family, style, weight, size and role of the body,
/// headings and code, and `header` / `footer` / `page-numbers` configure the
/// running heads. Every page carries the document title on its header and
/// `page N of M` on its footer. Section headings are written as PDF outline
/// (bookmark) objects nested by level and pointing at the heading's page and
/// position; figure captions carry the figure's alternative text. An
/// unresolved font is reported as `SG-IO-004` and the rule falls back to the
/// default face.
///
/// Where the document numbers its sections, figures, tables and formulas,
/// their numbers prefix headings and captions and cross-references resolve to
/// their labels; where the document's `output` directive sets `toc: true`, a
/// table of contents listing the numbered titles starts the document. The
/// output has no timestamps and no generated identifiers — the creation date
/// is fixed at `D:19700101000000Z` — so the same graph produces
/// byte-identical bytes.
///
/// The file is `%PDF-1.4`: the catalog, the page tree, the three font
/// resources, one page and one content stream per page, the info object, the
/// outline objects, a cross-reference table with the exact byte offset of
/// every object, the trailer and `%%EOF`.
pub fn to_pdf(document: &Document) -> Vec<u8> {
    pdf::to_pdf(document)
}

// --- SVG --------------------------------------------------------------------

struct SvgLine {
    text: String,
    kind: SvgKind,
}

enum SvgKind {
    Heading(usize),
    Body,
    Code,
}

fn svg_lines(blocks: &[FlowBlock]) -> Vec<SvgLine> {
    let mut lines = Vec::new();
    for block in blocks {
        match &block.kind {
            FlowKind::Heading { level, text, .. } => lines.push(SvgLine {
                text: text.clone(),
                kind: SvgKind::Heading(*level),
            }),
            FlowKind::Paragraph(text) => {
                for line in wrap_flow_text(text, 96) {
                    lines.push(SvgLine {
                        text: line,
                        kind: SvgKind::Body,
                    });
                }
            }
            FlowKind::TableRow(cells) => {
                let text = cells.join(" | ");
                for line in wrap_flow_text(&text, 96) {
                    lines.push(SvgLine {
                        text: line,
                        kind: SvgKind::Body,
                    });
                }
            }
            FlowKind::Code(text) => {
                for source_line in text.split('\n') {
                    let source_line = source_line.trim_end_matches('\r');
                    let wrapped = if source_line.is_empty() {
                        vec![String::new()]
                    } else {
                        wrap_flow_text(source_line, 92)
                    };
                    for line in wrapped {
                        lines.push(SvgLine {
                            text: line,
                            kind: SvgKind::Code,
                        });
                    }
                }
            }
        }
    }
    lines
}

/// Project a document's graph to a deterministic standalone SVG document.
///
/// The graph's text is rendered in document order on a fixed layout: an 800
/// pixel wide canvas whose height is derived from the line count (22 pixels
/// per line). Headings are larger and bold (sized by their level), paragraphs
/// and table rows (` | `-joined cells) are body text, code lines are
/// monospace, and raw blocks are skipped. Where the document numbers its
/// sections, figures, tables and formulas, their numbers prefix headings and
/// captions and cross-references resolve to their labels; where the
/// document's `output` directive sets `toc: true`, a table of contents listing
/// the numbered titles starts the document. Every text run is XML-escaped
/// (`&`, `<`, `>`, `"`), so the same graph produces the same SVG bytes.
pub fn to_svg(document: &Document) -> String {
    const WIDTH: usize = 800;
    const LINE_HEIGHT: usize = 22;
    const MARGIN: usize = 24;
    let presentation = numbering::presentation(document, "svg");
    let numbering = numbering::Numbering::compute(&document.root, presentation.numbering);
    let mut blocks = Vec::new();
    if presentation.toc {
        toc_flow_blocks(&numbering, &mut blocks);
    }
    let rules = pdf::FlowRules::default();
    let locale = crate::parser::document_locale(&document.root);
    let mut context = FlowContext::new(&numbering, &rules, locale);
    flow_blocks(&document.root, &mut blocks, &mut context, None);
    let lines = svg_lines(&blocks);
    let height = (MARGIN * 2 + lines.len() * LINE_HEIGHT).max(48);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\" viewBox=\"0 0 {WIDTH} {height}\">\n"
    );
    out.push_str(&format!(
        "<rect width=\"{WIDTH}\" height=\"{height}\" fill=\"#ffffff\"/>\n"
    ));
    for (index, line) in lines.iter().enumerate() {
        let (size, family, weight) = match line.kind {
            SvgKind::Heading(level) => {
                let size = match level {
                    1 => 24,
                    2 => 21,
                    3 => 19,
                    4 => 17,
                    5 => 16,
                    _ => 15,
                };
                (size, "Helvetica, Arial, sans-serif", Some("bold"))
            }
            SvgKind::Body => (14, "Helvetica, Arial, sans-serif", None),
            SvgKind::Code => (13, "Courier, monospace", None),
        };
        let y = MARGIN + 16 + index * LINE_HEIGHT;
        out.push_str(&format!(
            "<text x=\"{MARGIN}\" y=\"{y}\" font-family=\"{family}\" font-size=\"{size}\""
        ));
        if let Some(weight) = weight {
            out.push_str(&format!(" font-weight=\"{weight}\""));
        }
        out.push_str(&format!(
            " fill=\"#000000\">{}</text>\n",
            html_escape(&line.text)
        ));
    }
    out.push_str("</svg>\n");
    out
}

// --- loss report ------------------------------------------------------------

/// A difference a projection cannot carry: the path of the node (or node
/// slot) and what the output does not represent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loss {
    /// The path of the node or node slot the loss is at.
    pub path: String,
    /// What the projection cannot carry.
    pub reason: String,
}

/// The loss report of projecting `document` to `target` (Core II, *A loss
/// report*; Extension 3, *Determinism, escaping and lossiness*): one [`Loss`]
/// per difference the projection cannot carry.
///
/// `json`, `yaml`, `xml`, `html`, `pdf` and `svg` carry the whole graph and
/// report nothing.
/// `jsonld` reports the `@context` it writes once, on the root. `csv` reports
/// the content it has no column for and every compound slot value it writes
/// as compact JSON in one cell; `text` reports every compound slot value it
/// writes inline. An unknown target is the diagnostic `SG-Unresolved-006`, as
/// for [`project`].
pub fn loss_report(document: &Document, target: &str) -> Result<Vec<Loss>, Vec<Diagnostic>> {
    if !TARGETS.contains(&target) {
        return Err(unknown_target(document, target));
    }
    let mut losses = Vec::new();
    match target {
        "jsonld" => losses.push(Loss {
            path: "@context".to_string(),
            reason: "the @context is written once, on the root, and not repeated on nested nodes"
                .to_string(),
        }),
        "csv" => walk_nodes(&document.root, "document", &mut |node, path| {
            if !node.content.is_empty() {
                losses.push(Loss {
                    path: path.to_string(),
                    reason: "content has no csv column".to_string(),
                });
            }
            compound_slot_losses(
                node,
                path,
                "the compound value is written as its compact JSON form in one cell",
                &mut losses,
            );
        }),
        "text" => walk_nodes(&document.root, "document", &mut |node, path| {
            compound_slot_losses(
                node,
                path,
                "the compound value is written inline as its compact JSON form",
                &mut losses,
            );
        }),
        _ => {}
    }
    Ok(losses)
}

fn compound_slot_losses(node: &Node, path: &str, reason: &str, losses: &mut Vec<Loss>) {
    for (slot, value) in &node.slots {
        if is_compound(value) {
            losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: reason.to_string(),
            });
        }
    }
}

/// Whether a slot value is compound: a localized value, list, map or node the
/// flattening targets write inline as one cell.
fn is_compound(value: &Value) -> bool {
    matches!(
        value,
        Value::Localized(_) | Value::List(_) | Value::Map(_) | Value::Node(_)
    )
}

/// Visit every node of a graph with its path (`document`, `document.#id`,
/// `document.type-value`), in graph order.
fn walk_nodes<'a>(node: &'a Node, path: &str, visit: &mut impl FnMut(&'a Node, &str)) {
    visit(node, path);
    for (slot, value) in &node.slots {
        let slot_path = format!("{path}.{slot}");
        walk_value_nodes(value, &slot_path, visit);
    }
    for value in &node.content {
        walk_value_nodes(value, path, visit);
    }
}

fn walk_value_nodes<'a>(value: &'a Value, base: &str, visit: &mut impl FnMut(&'a Node, &str)) {
    match value {
        Value::Node(child) => {
            let path = crate::core::child_path(base, child);
            walk_nodes(child, &path, visit);
        }
        Value::List(items) => {
            for item in items {
                walk_value_nodes(item, base, &mut *visit);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                walk_value_nodes(item, base, &mut *visit);
            }
        }
        _ => {}
    }
}

// --- projection matrix ------------------------------------------------------

/// A row of the projection matrix (R4, *Projection matrix*): a type of a
/// loaded model, the model, a projection the model declares in a profile and
/// the target the projection serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatrixRow {
    /// The type value of the class: `<module>.<class-path>`.
    pub type_value: String,
    /// The module of the model that declares the type.
    pub model: String,
    /// The name of the projection.
    pub projection: String,
    /// The target the projection serves.
    pub target: String,
    /// The documentation comment (`///`) of the class, where it carries one.
    pub description: Option<String>,
}

/// Generate the projection matrix of a document from the projection
/// declarations of its loaded models (R4, *The matrix and the vocabulary*):
/// one row per class of a model that declares projections in a profile, per
/// projection its profile declares. A model the document does not import
/// contributes no row; a document whose models declare no projection has an
/// empty matrix. Rows are in module, class and declaration order, so the
/// matrix is deterministic.
pub fn matrix(document: &Document) -> Vec<MatrixRow> {
    let mut rows = Vec::new();
    for module in document.vocabulary.modules.values() {
        let projections: Vec<&ProjectionDecl> = module
            .profiles
            .iter()
            .flat_map(|profile| profile.projections.iter())
            .collect();
        if projections.is_empty() {
            continue;
        }
        let mut classes: Vec<&ClassSchema> = module.classes.values().collect();
        classes.sort_by(|left, right| left.type_value.cmp(&right.type_value));
        for class in classes {
            for projection in &projections {
                rows.push(MatrixRow {
                    type_value: class.type_value.clone(),
                    model: module.name.clone(),
                    projection: projection.name.clone(),
                    target: projection.target.clone(),
                    description: class.description.clone(),
                });
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Node;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn scope_document() -> Document {
        crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\nlocale: en\n\nBody.\n",
        )
        .expect("the document parses")
    }

    #[test]
    fn an_unknown_target_is_sg_unresolved_006() {
        let doc = Document {
            root: Node::new("iso-standard.document"),
            vocabulary: Vocabulary::default(),
        };
        let err = project(&doc, "rxl").unwrap_err();
        assert_eq!(err.len(), 1);
        assert_eq!(err[0].code, "SG-Unresolved-006");
        assert_eq!(err[0].value.as_deref(), Some("rxl"));
        assert!(err[0].message.contains("rxl"));
        assert!(err[0].message.contains("iso-standard.document"));
    }

    #[test]
    fn a_document_projects_to_json() {
        let document = scope_document();
        let json = to_json(&document);
        assert!(json.contains("\"type\":\"iso-standard.section.scope\""));
        assert!(json.contains("\"title\":\"Scope\""));
        assert_eq!(project(&document, "json").unwrap(), json.into_bytes());
    }

    #[test]
    fn a_document_projects_to_yaml() {
        let document = scope_document();
        let yaml = to_yaml(&document);
        let parsed: serde_yaml_ng::Value =
            serde_yaml_ng::from_str(&yaml).expect("the YAML output reads");
        let expected: serde_yaml_ng::Value =
            serde_yaml_ng::from_str(&to_json(&document)).expect("the JSON output reads as YAML");
        assert_eq!(parsed, expected);
        assert!(yaml.contains("type: iso-standard.section.scope"));
        assert!(yaml.contains("title: Scope"));
        assert_eq!(project(&document, "yaml").unwrap(), yaml.into_bytes());
    }

    #[test]
    fn a_document_projects_to_xml() {
        let document = scope_document();
        let xml = to_xml(&document);
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
        assert!(xml.contains("<node type=\"document\">"));
        assert!(
            xml.contains("<node type=\"iso-standard.section.scope\" id=\"scope\" locale=\"en\">")
        );
        assert!(xml.contains("<slot name=\"title\">\n"));
        assert!(xml.contains("<text>Scope</text>"));
        assert!(xml.contains("<text>Body.</text>"));
        assert_eq!(project(&document, "xml").unwrap(), xml.into_bytes());
    }

    #[test]
    fn xml_escapes_text_and_attributes() {
        let mut node = Node::new("demo.sample");
        node.id = Some("a\"b&c".to_string());
        node.slots
            .insert("note".to_string(), Value::Text("a < b & \"c\"".to_string()));
        node.content.push(Value::Text("x > y & z".to_string()));
        let document = Document {
            root: node,
            vocabulary: Vocabulary::default(),
        };
        let xml = to_xml(&document);
        assert!(xml.contains("id=\"a&quot;b&amp;c\""));
        assert!(xml.contains("<text>a &lt; b &amp; \"c\"</text>"));
        assert!(xml.contains("<text>x &gt; y &amp; z</text>"));
    }

    #[test]
    fn a_document_projects_to_csv_with_a_header_and_flattened_rows() {
        let document = scope_document();
        let csv = to_csv(&document);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 3, "one header row and one row per node: {csv}");
        assert_eq!(lines[0], "type,id,locale,depth,title");
        assert_eq!(lines[1], "document,,,,");
        assert_eq!(lines[2], "iso-standard.section.scope,scope,en,2.0,Scope");
        assert_eq!(project(&document, "csv").unwrap(), csv.into_bytes());
    }

    #[test]
    fn csv_quotes_commas_quotes_and_line_breaks() {
        let mut node = Node::new("demo.sample");
        node.slots
            .insert("note".to_string(), Value::Text("a, b \"c\"".to_string()));
        let document = Document {
            root: node,
            vocabulary: Vocabulary::default(),
        };
        let csv = to_csv(&document);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "type,id,locale,note");
        assert_eq!(lines[1], "demo.sample,,,\"a, b \"\"c\"\"\"");
    }

    #[test]
    fn csv_uses_a_declared_field_mapping_for_its_columns() {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-projections-{}-{unique}",
            std::process::id()
        ));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(
            models.join("rice.lml"),
            r#"lml "1.0"

namespace rice {
  prefix rice
  uri "https://example.org/ns/rice#"
}

models rice {
  class Sample {
    attribute mass, String
    attribute moisture, String
    attribute grade, String

    mapping key_value {
      map moistureContent to: moisture
      map mass to: mass
    }
  }
}
"#,
        )
        .expect("the model file is written");
        let source =
            "use rice from \"models/rice.lml\"\n\n~~ Scope\ntype: rice.sample\nmass: 2.5 µg\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let csv = to_csv(&document);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "type,id,locale,moistureContent,mass");
        let sample_row = lines
            .iter()
            .find(|line| line.starts_with("rice.sample,"))
            .expect("the sample row is written");
        assert_eq!(*sample_row, "rice.sample,,,,2.5 µg");
        // The declared mapping is a field selection: `grade` is not a column.
        assert!(!lines[0].contains("grade"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_document_projects_to_text() {
        let document = scope_document();
        let text = to_text(&document);
        assert!(text.contains("node iso-standard.section.scope\n"));
        assert!(text.contains("  id: scope\n"));
        assert!(text.contains("  locale: en\n"));
        assert!(text.contains("  slots:\n"));
        assert!(text.contains("    title: Scope\n"));
        assert!(text.contains("  content:\n"));
        assert!(text.contains("    text: Body.\n"));
        assert_eq!(project(&document, "text").unwrap(), text.into_bytes());
    }

    #[test]
    fn a_document_projects_to_jsonld_with_a_context() {
        let document = scope_document();
        let jsonld = to_jsonld(&document);
        let value: Json = serde_json::from_str(&jsonld).expect("the JSON-LD output reads");
        let context = value
            .get("@context")
            .and_then(Json::as_object)
            .expect("the root carries @context");
        assert_eq!(
            context.get("iso-standard").and_then(Json::as_str),
            Some("https://www.selagraph.org/ns/iso-standard#")
        );
        let section = value
            .get("content")
            .and_then(Json::as_array)
            .and_then(|items| items.first())
            .expect("the section is in the content");
        assert_eq!(
            section.get("@type").and_then(Json::as_str),
            Some("iso-standard:section.scope")
        );
        assert_eq!(section.get("@id").and_then(Json::as_str), Some("scope"));
        assert_eq!(section.get("@language").and_then(Json::as_str), Some("en"));
        assert_eq!(project(&document, "jsonld").unwrap(), jsonld.into_bytes());
    }

    #[test]
    fn jsonld_uses_a_declared_namespace_prefix_and_iri() {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-projections-ns-{}-{unique}",
            std::process::id()
        ));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(
            models.join("rice.lml"),
            r#"lml "1.0"

namespace rice {
  prefix r
  uri "https://example.org/ns/rice#"
}

models rice {
  class Sample {
    attribute mass, String
  }
}
"#,
        )
        .expect("the model file is written");
        let source = "use rice from \"models/rice.lml\"\n\n{\ntype: rice.sample\nmass: 2.5 µg\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let value: Json = serde_json::from_str(&to_jsonld(&document)).expect("the JSON-LD reads");
        let context = value
            .get("@context")
            .and_then(Json::as_object)
            .expect("the root carries @context");
        assert_eq!(
            context.get("r").and_then(Json::as_str),
            Some("https://example.org/ns/rice#")
        );
        let sample = value
            .get("content")
            .and_then(Json::as_array)
            .and_then(|items| {
                items
                    .iter()
                    .find(|item| item.get("@type").and_then(Json::as_str) == Some("r:sample"))
            })
            .expect("the sample is in the content");
        assert_eq!(sample.get("@type").and_then(Json::as_str), Some("r:sample"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn every_target_is_deterministic() {
        let document = scope_document();
        for target in TARGETS {
            let first = project(&document, target).expect("the target is served");
            let second = project(&document, target).expect("the target is served");
            assert_eq!(first, second, "the `{target}` projection is deterministic");
        }
    }

    #[test]
    fn a_view_naming_a_target_is_the_default_projection_of_a_type() {
        let document = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nview iso-standard.section.scope {\n  show: text\n}\n\nBody.\n",
        )
        .expect("the document parses");
        let json = String::from_utf8(project(&document, "json").expect("json is served"))
            .expect("the projection is UTF-8");
        // The viewed node is projected through the `text` target: the text
        // form of the node is carried as a string, not as a typed JSON node.
        assert!(
            json.contains("node iso-standard.section.scope\\n  id: scope"),
            "the viewed node is projected through the text target: {json}"
        );
        assert!(
            !json.contains("\"depth\":2.0"),
            "the original node's slots are not in the output: {json}"
        );
    }

    #[test]
    fn a_view_naming_a_template_applies_the_template_to_the_node() {
        let document = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\ntemplate scope-summary(s: iso-standard.section.scope) -> iso-standard.section.scope {\n  title: \"Summary\"\n}\n\nview iso-standard.section.scope {\n  show: scope-summary\n}\n\nBody.\n",
        )
        .expect("the document parses");
        let json = String::from_utf8(project(&document, "json").expect("json is served"))
            .expect("the projection is UTF-8");
        assert!(
            json.contains("\"title\":\"Summary\""),
            "the template replaces the node: {json}"
        );
        assert!(
            !json.contains("\"depth\""),
            "the original node's slots are gone: {json}"
        );
    }

    #[test]
    fn a_view_that_resolves_to_no_template_and_no_target_is_sg_unresolved_011() {
        let document = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\n\nview iso-standard.section.scope {\n  show: nosuchprojection\n}\n",
        )
        .expect("the document parses");
        let err = project(&document, "json").unwrap_err();
        assert!(
            err.iter()
                .any(|diagnostic| diagnostic.code == "SG-Unresolved-011"),
            "expected SG-Unresolved-011, got {err:?}"
        );
        assert!(err[0].message.contains("nosuchprojection"));
    }

    #[test]
    fn an_output_directive_overrides_the_view_for_the_target_it_names() {
        let document = crate::parser::parse(
            "document {\n  output {\n    json {\n      projection: { iso-standard.section.scope: json }\n    }\n  }\n}\n\n~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nview iso-standard.section.scope {\n  show: text\n}\n",
        )
        .expect("the document parses");
        let json = String::from_utf8(project(&document, "json").expect("json is served"))
            .expect("the projection is UTF-8");
        // The override names the target being produced: the node keeps the
        // target's own shape instead of the text projection of its view.
        assert!(
            json.contains("\"type\":\"iso-standard.section.scope\""),
            "the directive override restores the node shape: {json}"
        );
    }

    #[test]
    fn a_document_projects_to_html() {
        let document = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\nlocale: en\n\nRice is < a > grain & more.\n\n{\ntype: table\nheader-rows: 1\ntitle: Measured values\n\n| Sample | Moisture |\n| A | 14.2 % |\n}\n\n{\ntype: raw\ntarget: html\n\n<span>ready-made markup</span>\n}\n\n{\ntype: raw\ntarget: pdf\n\n<pdf-only/>\n}\n",
        )
        .expect("the document parses");
        let html = to_html(&document);
        assert!(
            html.starts_with("<!DOCTYPE html>\n<html lang=\"en\">"),
            "{html}"
        );
        assert!(html.contains("<meta charset=\"utf-8\">"), "{html}");
        assert!(html.contains("<title>Scope</title>"), "{html}");
        assert!(
            html.contains(
                "<section data-type=\"iso-standard.section.scope\" id=\"scope\" lang=\"en\">"
            ),
            "{html}"
        );
        assert!(html.contains("<h1 lang=\"en\">Scope</h1>"), "{html}");
        assert!(
            html.contains("<p lang=\"en\">Rice is &lt; a &gt; grain &amp; more.</p>"),
            "{html}"
        );
        assert!(
            html.contains(
                "<table data-type=\"table\" lang=\"en\" aria-label=\"Measured values (2 rows, 2 columns)\">"
            ),
            "{html}"
        );
        assert!(
            html.contains("<caption lang=\"en\">Measured values</caption>"),
            "{html}"
        );
        assert!(
            html.contains("<th scope=\"col\" lang=\"en\">Sample</th>"),
            "{html}"
        );
        assert!(
            html.contains("<th scope=\"col\" lang=\"en\">Moisture</th>"),
            "{html}"
        );
        assert!(html.contains("<td lang=\"en\">A</td>"), "{html}");
        assert!(html.contains("<td lang=\"en\">14.2 %</td>"), "{html}");
        assert!(
            html.contains("<span>ready-made markup</span>"),
            "the raw html block is passed through verbatim: {html}"
        );
        assert!(
            !html.contains("pdf-only"),
            "the raw block of another target is not rendered: {html}"
        );
        assert!(
            !html.contains("&lt;span&gt;"),
            "the raw block is not escaped: {html}"
        );
        assert_eq!(
            project(&document, "html").unwrap(),
            html.clone().into_bytes(),
            "the html target is served by `project`"
        );
    }

    #[test]
    fn the_html_projection_escapes_code_and_gives_a_figure_its_alt_text() {
        let document = crate::parser::parse(
            "~~ Scope\n\n{\ntype: code\nsurface: ruby\n\nputs \"<hi>\"\n}\n\n{\ntype: figure\nid: fig-1\nalt: \"Moisture loss in hulling\"\n\n! grain.png\n}\n",
        )
        .expect("the document parses");
        let html = to_html(&document);
        assert!(
            html.contains(
                "<pre data-type=\"code\" lang=\"en\" data-surface=\"ruby\"><code>puts &quot;&lt;hi&gt;&quot;</code></pre>"
            ),
            "{html}"
        );
        assert!(
            html.contains("<figure data-type=\"figure\" id=\"fig-1\" lang=\"en\">"),
            "{html}"
        );
        assert!(
            html.contains("<img src=\"grain.png\" alt=\"Moisture loss in hulling\" lang=\"en\">"),
            "{html}"
        );
    }

    #[test]
    fn the_html_projection_of_a_figure_without_alt_text_still_renders() {
        let source = "{\ntype: figure\nid: fig-1\n\n! grain.png\n}\n";
        let output =
            crate::parser::parse_recovering(source, &crate::parser::ParseOptions::default())
                .expect("the document parses with its diagnostic");
        assert!(output
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-IO-005"));
        let html = to_html(&output.document);
        assert!(
            html.contains("<img src=\"grain.png\" alt=\"\" lang=\"en\">"),
            "{html}"
        );
    }

    /// A document in an Arabic locale with a localized section title, figure
    /// and table.
    fn arabic_document() -> Document {
        crate::parser::parse(
            "locale: \"ar\"\n\n~~\n\
             type: iso-standard.section.scope\n\
             id: scope\n\
             title: { en: \"Scope\", ar: \"النطاق\" }\n\n\
             Body.\n\n\
             {\ntype: figure\nid: fig-1\n\
             alt: { en: \"A hulled grain\", ar: \"حبة مقشرة\" }\n\
             title: { en: \"Grain\", ar: \"حبة\" }\n\n\
             ! grain.png\n}\n\n\
             {\ntype: table\nid: tab-1\nheader-rows: 1\n\
             title: { en: \"Samples\", ar: \"العينات\" }\n\n\
             | Sample | Moisture |\n| A | 14.2 % |\n}\n",
        )
        .expect("the Arabic document parses")
    }

    #[test]
    fn an_rtl_locale_renders_lang_and_dir_rtl_on_nodes_and_localized_text() {
        let document = arabic_document();
        let html = to_html(&document);
        assert!(html.contains("<html lang=\"ar\" dir=\"rtl\">"), "{html}");
        assert!(
            html.contains("<main aria-label=\"النطاق\" lang=\"ar\" dir=\"rtl\">"),
            "the main landmark is labelled with the localized document title: {html}"
        );
        assert!(
            html.contains(
                "<section data-type=\"iso-standard.section.scope\" id=\"scope\" lang=\"ar\" dir=\"rtl\">"
            ),
            "{html}"
        );
        assert!(
            html.contains("<h1 lang=\"ar\" dir=\"rtl\">النطاق</h1>"),
            "the section title is localized in Arabic: {html}"
        );
        assert!(
            html.contains("<p lang=\"ar\" dir=\"rtl\">Body.</p>"),
            "{html}"
        );
        assert!(
            html.contains("<figure data-type=\"figure\" id=\"fig-1\" lang=\"ar\" dir=\"rtl\">"),
            "{html}"
        );
        assert!(
            html.contains("<img src=\"grain.png\" alt=\"حبة مقشرة\" lang=\"ar\" dir=\"rtl\">"),
            "the alt text is localized in Arabic: {html}"
        );
        assert!(
            html.contains("<figcaption lang=\"ar\" dir=\"rtl\">حبة</figcaption>"),
            "the figure caption is localized in Arabic: {html}"
        );
        assert!(
            html.contains("<table data-type=\"table\" id=\"tab-1\" lang=\"ar\" dir=\"rtl\" aria-label=\"العينات (2 rows, 2 columns)\">"),
            "{html}"
        );
        assert!(
            html.contains("<caption lang=\"ar\" dir=\"rtl\">العينات</caption>"),
            "{html}"
        );
        assert!(
            html.contains("<th scope=\"col\" lang=\"ar\" dir=\"rtl\">Sample</th>"),
            "header cells keep their scope and take the locale: {html}"
        );
        assert!(
            html.contains("<td lang=\"ar\" dir=\"rtl\">A</td>"),
            "{html}"
        );
    }

    #[test]
    fn localized_titles_and_alts_are_chosen_by_the_document_locale_with_english_fallback() {
        let french = crate::parser::parse(
            "locale: \"fr\"\n\n~~\n\
             type: iso-standard.section.scope\n\
             id: scope\n\
             title: { en: \"Scope\", fr: \"Domaine d'application\" }\n\n\
             {\ntype: figure\nid: fig-1\n\
             alt: { en: \"A hulled grain\", fr: \"Un grain décortiqué\" }\n\
             title: { en: \"Grain\", fr: \"Grain décortiqué\" }\n\n\
             ! grain.png\n}\n",
        )
        .expect("the French document parses");
        let html = to_html(&french);
        assert!(
            html.contains("<h1 lang=\"fr\">Domaine d'application</h1>"),
            "{html}"
        );
        assert!(
            html.contains("<img src=\"grain.png\" alt=\"Un grain décortiqué\" lang=\"fr\">"),
            "{html}"
        );
        assert!(
            html.contains("<figcaption lang=\"fr\">Grain décortiqué</figcaption>"),
            "{html}"
        );
        assert!(!html.contains(" dir=\"rtl\""), "{html}");

        let german = crate::parser::parse(
            "locale: \"de\"\n\n~~\n\
             type: iso-standard.section.scope\n\
             id: scope\n\
             title: { en: \"Scope\", fr: \"Domaine d'application\" }\n\n\
             {\ntype: figure\nid: fig-1\n\
             alt: { en: \"A hulled grain\", fr: \"Un grain décortiqué\" }\n\n\
             ! grain.png\n}\n",
        )
        .expect("the German document parses");
        let html = to_html(&german);
        assert!(
            html.contains("<html lang=\"de\">"),
            "the document language is the declared one: {html}"
        );
        assert!(
            html.contains("<h1 lang=\"de\">Scope</h1>"),
            "untranslated titles fall back to English: {html}"
        );
        assert!(
            html.contains("<img src=\"grain.png\" alt=\"A hulled grain\" lang=\"de\">"),
            "untranslated alt text falls back to English: {html}"
        );
    }

    #[test]
    fn a_table_renders_header_scope_caption_and_an_accessible_summary() {
        let document = crate::parser::parse(
            "{\ntype: table\nid: t1\nheader-rows: 1\n\
             title: Measured values\n\
             summary: Moisture of the two samples\n\n\
             | Sample | Moisture |\n| A | 14.2 % |\n}\n",
        )
        .expect("the document parses");
        let html = to_html(&document);
        assert!(
            html.contains("<table data-type=\"table\" id=\"t1\" lang=\"en\" aria-label=\"Moisture of the two samples\">"),
            "the table carries the declared summary as its accessible label: {html}"
        );
        assert!(
            html.contains("<caption lang=\"en\">Measured values</caption>"),
            "{html}"
        );
        assert!(
            html.contains("<th scope=\"col\" lang=\"en\">Sample</th>"),
            "{html}"
        );
        assert!(
            html.contains("<th scope=\"col\" lang=\"en\">Moisture</th>"),
            "{html}"
        );
        assert!(
            !html.contains("<dt lang=\"en\">summary</dt>"),
            "the summary is consumed by the table, not repeated as a slot: {html}"
        );

        let derived = crate::parser::parse(
            "{\ntype: table\nheader-rows: 1\ntitle: Measured values\n\n| Sample | Moisture |\n| A | 14.2 % |\n}\n",
        )
        .expect("the document parses");
        let html = to_html(&derived);
        assert!(
            html.contains("aria-label=\"Measured values (2 rows, 2 columns)\""),
            "without a summary slot the table summarizes its shape: {html}"
        );
    }

    #[test]
    fn the_html_projection_has_labelled_landmarks_and_a_heading_hierarchy() {
        let document = numbered_document();
        let html = to_html(&document);
        assert!(
            html.contains("<main aria-label=\"Scope\" lang=\"en\">"),
            "{html}"
        );
        assert!(
            html.contains("<nav class=\"toc\" aria-label=\"Table of contents\">"),
            "{html}"
        );
        let first = html
            .find("<h1 lang=\"en\">1 Scope</h1>")
            .expect("scope heading");
        let nested = html
            .find("<h2 lang=\"en\">1.1 Terms</h2>")
            .expect("nested heading");
        let second = html
            .find("<h1 lang=\"en\">2 Clause</h1>")
            .expect("second clause heading");
        assert!(first < nested && nested < second, "{html}");
        assert!(
            html.contains("<img src=\"grain.png\" alt=\"Grain figure\" lang=\"en\">"),
            "the figure has its alternative text: {html}"
        );
        assert!(
            html.contains("<table data-type=\"table\" id=\"tab-1\" lang=\"en\" data-number=\"1\" aria-label=\"Table 1: Measured values (2 rows, 2 columns)\">"),
            "{html}"
        );
        assert!(
            html.contains("<caption lang=\"en\">Table 1: Measured values</caption>"),
            "{html}"
        );
    }

    #[test]
    fn a_heading_level_is_the_section_depth_less_one() {
        let document = crate::parser::parse("~~ Scope\n\n~~~ Clause\n\n~~~~ Subclause\n\nBody.\n")
            .expect("the document parses");
        let html = to_html(&document);
        assert!(html.contains("<h1 lang=\"en\">Scope</h1>"), "{html}");
        assert!(html.contains("<h2 lang=\"en\">Clause</h2>"), "{html}");
        assert!(html.contains("<h3 lang=\"en\">Subclause</h3>"), "{html}");
    }

    #[test]
    fn a_lossy_projection_reports_its_losses() {
        let document = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nBody.\n\n{\ntype: rice.sample\nmass: 2.5 µg\ntags: [a, b]\n}\n",
        )
        .expect("the document parses");
        assert!(loss_report(&document, "json").unwrap().is_empty());
        assert!(loss_report(&document, "yaml").unwrap().is_empty());
        assert!(loss_report(&document, "xml").unwrap().is_empty());
        assert!(loss_report(&document, "html").unwrap().is_empty());
        assert!(loss_report(&document, "pdf").unwrap().is_empty());
        assert!(loss_report(&document, "svg").unwrap().is_empty());
        let csv = loss_report(&document, "csv").unwrap();
        assert!(
            csv.iter()
                .any(|loss| loss.path == "document.#scope" && loss.reason.contains("content")),
            "{csv:?}"
        );
        assert!(
            csv.iter()
                .any(|loss| loss.path == "document.#scope.rice.sample.tags"
                    && loss.reason.contains("compact JSON")),
            "{csv:?}"
        );
        let text = loss_report(&document, "text").unwrap();
        assert!(
            text.iter()
                .any(|loss| loss.path == "document.#scope.rice.sample.tags"),
            "{text:?}"
        );
        assert!(
            !text.iter().any(|loss| loss.path == "document.#scope"),
            "text carries content: {text:?}"
        );
        let jsonld = loss_report(&document, "jsonld").unwrap();
        assert_eq!(jsonld.len(), 1);
        assert_eq!(jsonld[0].path, "@context");
        let err = loss_report(&document, "rxl").unwrap_err();
        assert_eq!(err[0].code, "SG-Unresolved-006");
    }

    #[test]
    fn the_projection_matrix_is_generated_from_the_model_declarations() {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("selagraph-matrix-{}-{unique}", std::process::id()));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(
            models.join("demo.lml"),
            "lml \"1.0\"\n\nprofile demo {\n  projection demo-card { target: \"html\" }\n  projection demo-json { target: \"json\" }\n}\n\nmodels Demo {\n  class Sample {\n    attribute mass, String\n  }\n}\n",
        )
        .expect("the model file is written");
        let document = crate::parser::parse_with_base(
            "use demo from \"models/demo.lml\"\n\n~~ Scope\n\ntype: demo.sample\nmass: 2.5 µg\n",
            Some(&dir),
        )
        .expect("the document and its model import parse");
        let rows = matrix(&document);
        let projected: Vec<(&str, &str, &str, &str)> = rows
            .iter()
            .map(|row| {
                (
                    row.type_value.as_str(),
                    row.model.as_str(),
                    row.projection.as_str(),
                    row.target.as_str(),
                )
            })
            .collect();
        assert_eq!(
            projected,
            vec![
                ("demo.sample", "demo", "demo-card", "html"),
                ("demo.sample", "demo", "demo-json", "json"),
            ]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_document_projects_to_pdf() {
        let document = scope_document();
        let pdf = to_pdf(&document);
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(pdf.ends_with(b"%%EOF"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("(Scope) Tj"), "{text}");
        assert!(text.contains("(Body.) Tj"), "{text}");
        assert_eq!(
            to_pdf(&document),
            pdf,
            "the pdf projection is deterministic"
        );
        assert_eq!(project(&document, "pdf").unwrap(), pdf);
    }

    #[test]
    fn the_pdf_projection_has_valid_xref_offsets_and_escapes_text() {
        let document = crate::parser::parse("~~ Scope\n\nRice is (a) \\ grain µ and 漢.\n")
            .expect("the document parses");
        let pdf = to_pdf(&document);
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("(Rice is \\(a\\) \\\\ grain \\265 and ?.) Tj"),
            "{text}"
        );
        let xref_start = text
            .rfind("\nxref\n")
            .expect("the PDF carries a cross-reference table")
            + 1;
        let mut lines = text[xref_start..].lines();
        assert_eq!(lines.next(), Some("xref"));
        let header = lines.next().expect("the xref subsection header");
        let mut counts = header.split_whitespace();
        assert_eq!(counts.next(), Some("0"));
        let count: usize = counts
            .next()
            .expect("the xref entry count")
            .parse()
            .expect("the xref entry count is a number");
        lines.next().expect("the free entry");
        for object_id in 1..count {
            let entry = lines.next().expect("an xref in-use entry");
            let mut fields = entry.split_whitespace();
            let offset: usize = fields
                .next()
                .expect("an offset")
                .parse()
                .expect("the offset is a number");
            assert_eq!(fields.next(), Some("00000"));
            assert_eq!(fields.next(), Some("n"));
            let expected = format!("{object_id} 0 obj\n");
            assert!(
                pdf[offset..].starts_with(expected.as_bytes()),
                "object {object_id} offset {offset} points at {:?}",
                String::from_utf8_lossy(&pdf[offset..offset + expected.len().min(20)])
            );
        }
        let startxref = text
            .rfind("startxref\n")
            .expect("the PDF carries startxref");
        let offset: usize = text[startxref + "startxref\n".len()..]
            .lines()
            .next()
            .expect("the startxref offset")
            .trim()
            .parse()
            .expect("the startxref offset is a number");
        assert!(pdf[offset..].starts_with(b"xref\n"));
    }

    #[test]
    fn the_pdf_projection_breaks_pages_when_overflowing() {
        let mut root = Node::new("document");
        for index in 0..120 {
            root.content.push(Value::Text(format!(
                "Paragraph {index} with enough words to occupy a full line of the page."
            )));
        }
        let document = Document {
            root,
            vocabulary: Vocabulary::default(),
        };
        let pdf = to_pdf(&document);
        let text = String::from_utf8_lossy(&pdf);
        let pages = text.matches("/Type /Page /Parent").count();
        assert!(pages >= 2, "expected more than one page, got {pages}");
        assert!(
            text.contains(&format!("/Count {pages}")),
            "the page tree counts the pages: {text}"
        );
        assert!(pdf.ends_with(b"%%EOF"));
        assert_eq!(to_pdf(&document), pdf);
    }

    #[test]
    fn the_pdf_projection_renders_headings_tables_code_and_skips_raw() {
        let document = crate::parser::parse(
            "~~ Scope\n\nBody.\n\n{\ntype: table\nheader-rows: 1\n\n| Sample | Moisture |\n| A | 14.2 % |\n}\n\n{\ntype: code\n\nputs \"x\"\n}\n\n{\ntype: raw\ntarget: pdf\n\n<pdf-only/>\n}\n",
        )
        .expect("the document parses");
        let pdf = to_pdf(&document);
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("/F2 20 Tf"),
            "the heading is Helvetica-Bold at level 1: {text}"
        );
        assert!(text.contains("(Sample | Moisture) Tj"), "{text}");
        assert!(text.contains("(A | 14.2 %) Tj"), "{text}");
        assert!(text.contains("/F3 9 Tf"), "code is Courier: {text}");
        assert!(
            text.contains("(puts \\\"x\\\") Tj") || text.contains("(puts \"x\") Tj"),
            "{text}"
        );
        assert!(!text.contains("pdf-only"), "raw blocks are skipped: {text}");
    }

    #[test]
    fn a_document_projects_to_svg() {
        let document = scope_document();
        let svg = to_svg(&document);
        assert!(
            svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""),
            "{svg}"
        );
        assert!(svg.contains("width=\"800\""), "{svg}");
        assert!(svg.contains("font-weight=\"bold\""), "{svg}");
        assert!(svg.contains(">Scope</text>"), "{svg}");
        assert!(svg.contains(">Body.</text>"), "{svg}");
        assert!(svg.ends_with("</svg>\n"));
        assert_eq!(
            to_svg(&document),
            svg,
            "the svg projection is deterministic"
        );
        assert_eq!(project(&document, "svg").unwrap(), svg.into_bytes());
    }

    #[test]
    fn the_svg_projection_escapes_text_and_skips_raw() {
        let document = crate::parser::parse(
            "~~ Scope\n\nRice is < a > grain & \"more\".\n\n{\ntype: table\n\n| Sample | Moisture |\n| A | 14.2 % |\n}\n\n{\ntype: code\n\nputs \"x\"\n}\n\n{\ntype: raw\ntarget: svg\n\n<raw-only/>\n}\n",
        )
        .expect("the document parses");
        let svg = to_svg(&document);
        assert!(
            svg.contains("Rice is &lt; a &gt; grain &amp; &quot;more&quot;."),
            "{svg}"
        );
        assert!(svg.contains(">Sample | Moisture</text>"), "{svg}");
        assert!(svg.contains("font-family=\"Courier, monospace\""), "{svg}");
        assert!(!svg.contains("raw-only"), "raw blocks are skipped: {svg}");
        assert!(svg.contains("height=\""), "{svg}");
    }

    #[test]
    fn a_document_without_model_declarations_has_an_empty_projection_matrix() {
        let document = scope_document();
        assert!(matrix(&document).is_empty());
    }

    /// A numbered document with nested sections, a table, a figure, a formula
    /// and cross-references to them, with a table of contents.
    fn numbered_document() -> Document {
        let document = crate::parser::parse(
            "document {\n  output {\n    numbering { sections: true, figures: true, tables: true, formulas: true }\n  }\n  toc: true\n}\n\n~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nRice is a grain. See { xref(#tab-1) }, { xref(#fig-1) } and { xref(#clause-1) }.\n\n~~~ Terms\ntype: iso-standard.section.terms\nid: terms\n\n~~ Clause\ntype: iso-standard.section.clause\nid: clause-1\n\n{\ntype: table\nid: tab-1\nheader-rows: 1\ntitle: Measured values\n\n| Sample | Moisture |\n| A | 14.2 % |\n}\n\n{\ntype: figure\nid: fig-1\nalt: \"Grain figure\"\ntitle: Grain figure\n\n! grain.png\n}\n\n{ type: math.formula, id: eq-1 | t_90 = x }\n",
        )
        .expect("the document parses");
        crate::eval::evaluate(&document).expect("the document evaluates")
    }

    #[test]
    fn a_numbered_document_projects_to_html_with_numbers_xrefs_and_a_toc() {
        let document = numbered_document();
        let html = to_html(&document);
        assert!(
            html.contains("<nav class=\"toc\" aria-label=\"Table of contents\">"),
            "{html}"
        );
        assert!(
            html.contains("<a href=\"#scope\" lang=\"en\">1 Scope</a>"),
            "{html}"
        );
        assert!(
            html.contains("<a href=\"#terms\" lang=\"en\">1.1 Terms</a>"),
            "{html}"
        );
        assert!(
            html.contains("<a href=\"#clause-1\" lang=\"en\">2 Clause</a>"),
            "{html}"
        );
        assert!(
            html.contains(
                "<section data-type=\"iso-standard.section.scope\" id=\"scope\" lang=\"en\" data-number=\"1\">"
            ),
            "{html}"
        );
        assert!(html.contains("<h1 lang=\"en\">1 Scope</h1>"), "{html}");
        assert!(html.contains("<h2 lang=\"en\">1.1 Terms</h2>"), "{html}");
        assert!(html.contains("<h1 lang=\"en\">2 Clause</h1>"), "{html}");
        assert!(
            html.contains(
                "<table data-type=\"table\" id=\"tab-1\" lang=\"en\" data-number=\"1\" aria-label=\"Table 1: Measured values (2 rows, 2 columns)\">"
            ),
            "{html}"
        );
        assert!(
            html.contains("<caption lang=\"en\">Table 1: Measured values</caption>"),
            "{html}"
        );
        assert!(
            html.contains(
                "<figure data-type=\"figure\" id=\"fig-1\" lang=\"en\" data-number=\"1\">"
            ),
            "{html}"
        );
        assert!(
            html.contains("<figcaption lang=\"en\">Figure 1: Grain figure</figcaption>"),
            "{html}"
        );
        assert!(
            html.contains(
                "<div class=\"formula\" data-type=\"math.formula\" id=\"eq-1\" lang=\"en\" data-number=\"1\">"
            ),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"formula-number\" lang=\"en\">(1)</span>"),
            "{html}"
        );
        assert!(
            html.contains("<a class=\"xref\" href=\"#tab-1\" lang=\"en\">Table 1</a>"),
            "{html}"
        );
        assert!(
            html.contains("<a class=\"xref\" href=\"#fig-1\" lang=\"en\">Figure 1</a>"),
            "{html}"
        );
        assert!(
            html.contains("<a class=\"xref\" href=\"#clause-1\" lang=\"en\">Clause 2</a>"),
            "{html}"
        );
        assert_eq!(
            project(&document, "html").unwrap(),
            html.clone().into_bytes()
        );
    }

    #[test]
    fn a_numbered_document_projects_to_text_with_numbers_xrefs_and_a_toc() {
        let document = numbered_document();
        let text = to_text(&document);
        assert!(
            text.starts_with(
                "table of contents:\n  1 Scope\n    1.1 Terms\n  2 Clause\nnode document\n"
            ),
            "{text}"
        );
        assert!(text.contains("number: 1\n"), "{text}");
        assert!(text.contains("number: 1.1\n"), "{text}");
        assert!(text.contains("id: tab-1\n"), "{text}");
        assert!(text.contains("id: fig-1\n"), "{text}");
        assert!(text.contains("title: Measured values\n"), "{text}");
        assert!(text.contains("reference: Table 1\n"), "{text}");
        assert!(text.contains("reference: Figure 1\n"), "{text}");
        assert!(text.contains("reference: Clause 2\n"), "{text}");
        assert_eq!(
            project(&document, "text").unwrap(),
            text.clone().into_bytes()
        );
    }

    #[test]
    fn the_numbers_toc_and_xrefs_reach_pdf_and_svg() {
        let document = numbered_document();
        let pdf = to_pdf(&document);
        let pdf_text = String::from_utf8_lossy(&pdf);
        assert!(pdf_text.contains("(Table of contents) Tj"), "{pdf_text}");
        assert!(pdf_text.contains("(1 Scope) Tj"), "{pdf_text}");
        assert!(pdf_text.contains("(1.1 Terms) Tj"), "{pdf_text}");
        assert!(
            pdf_text.contains("(Table 1: Measured values) Tj"),
            "{pdf_text}"
        );
        assert!(
            pdf_text.contains("(Figure 1: Grain figure) Tj"),
            "{pdf_text}"
        );
        assert!(pdf_text.contains("(Clause 2) Tj"), "{pdf_text}");
        assert_eq!(
            to_pdf(&document),
            pdf,
            "the pdf projection is deterministic"
        );

        let svg = to_svg(&document);
        assert!(svg.contains(">Table of contents</text>"), "{svg}");
        assert!(svg.contains(">1 Scope</text>"), "{svg}");
        assert!(svg.contains(">1.1 Terms</text>"), "{svg}");
        assert!(svg.contains(">Table 1: Measured values</text>"), "{svg}");
        assert!(svg.contains(">Figure 1: Grain figure</text>"), "{svg}");
        assert!(svg.contains(">Clause 2</text>"), "{svg}");
        assert_eq!(
            to_svg(&document),
            svg,
            "the svg projection is deterministic"
        );
    }

    #[test]
    fn numbering_is_the_same_whichever_target_projects_it() {
        let document = numbered_document();
        for target in ["html", "text", "pdf", "svg"] {
            let first = project(&document, target).unwrap();
            let second = project(&document, target).unwrap();
            assert_eq!(first, second, "the `{target}` projection is deterministic");
            let output = String::from_utf8_lossy(&first);
            assert!(
                output.contains("1.1 Terms"),
                "`{target}` numbers the nested section: {output}"
            );
            if target == "text" {
                assert!(
                    output.contains("number: 1\n"),
                    "`text` numbers the table: {output}"
                );
            } else {
                assert!(
                    output.contains("Table 1: Measured values"),
                    "`{target}` numbers the table: {output}"
                );
            }
        }
    }

    #[test]
    fn a_toc_requires_the_toc_directive_and_numbering_stands_without_it() {
        let document = crate::parser::parse(
            "document {\n  output {\n    numbering { sections: true }\n  }\n}\n\n~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nBody.\n",
        )
        .expect("the document parses");
        let html = to_html(&document);
        assert!(html.contains("<h1 lang=\"en\">1 Scope</h1>"), "{html}");
        assert!(!html.contains("<nav class=\"toc\""), "{html}");
        let text = to_text(&document);
        assert!(!text.contains("table of contents:"), "{text}");
    }

    #[test]
    fn an_xref_resolves_a_named_slot_and_a_bare_reference_in_content() {
        let document = crate::parser::parse(
            "document {\n  output {\n    numbering { sections: true }\n  }\n}\n\n~~ Scope\ntype: iso-standard.section.scope\nid: clause-1\n\nSee { xref(#clause-1.title) }, { #clause-1 } and { type: link, target: #clause-1 | link }.\n",
        )
        .expect("the document parses");
        let document = crate::eval::evaluate(&document).expect("the document evaluates");
        let html = to_html(&document);
        assert!(
            html.contains("<a class=\"xref\" href=\"#clause-1\" lang=\"en\">Scope</a>"),
            "{html}"
        );
        assert!(
            html.contains("<a class=\"xref\" href=\"#clause-1\" lang=\"en\">Clause 1</a>"),
            "{html}"
        );
        let text = to_text(&document);
        assert!(text.contains("reference: Scope\n"), "{text}");
        assert!(text.contains("reference: Clause 1\n"), "{text}");
        // The bare reference stands as a cross-reference, not a splice of the
        // target node into the text.
        assert_eq!(
            html.matches("data-type=\"iso-standard.section.scope\"")
                .count(),
            1,
            "the target section is rendered once: {html}"
        );
    }

    #[test]
    fn the_html_options_embed_a_theme_and_highlight_code() {
        let document = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\n{\ntype: table\nheader-rows: 1\n\n| Sample | Moisture |\n| A | 14.2 % |\n}\n\n{\ntype: code\nsurface: ruby\n\ndef greet(name)\n  puts \"<hi>\"\nend\n}\n\n{\ntype: code\nsurface: cobol\n\nDISPLAY \"HI\"\n}\n",
        )
        .expect("the document parses");
        let default = to_html(&document);
        assert!(
            !default.contains("<style>"),
            "the default stays structural: {default}"
        );
        assert!(
            !default.contains("tok-"),
            "the default is not highlighted: {default}"
        );

        let highlighted = to_html_with_options(
            &document,
            HtmlOptions {
                theme: Theme::Light,
                highlight: true,
            },
        );
        assert!(
            highlighted.contains("<style>\n:root { color-scheme: light;"),
            "{highlighted}"
        );
        assert!(
            highlighted.contains("prefers-color-scheme: dark"),
            "{highlighted}"
        );
        assert!(highlighted.contains("@media print"), "{highlighted}");
        assert!(
            highlighted.contains("table { border-collapse: collapse"),
            "{highlighted}"
        );
        assert!(highlighted.contains("tok-keyword"), "{highlighted}");
        assert!(
            highlighted.contains("<span class=\"tok-keyword\">def</span>"),
            "{highlighted}"
        );
        assert!(
            highlighted.contains("<span class=\"tok-string\">&quot;&lt;hi&gt;&quot;</span>"),
            "{highlighted}"
        );
        assert!(
            highlighted.contains("<pre data-type=\"code\" lang=\"en\" data-surface=\"cobol\"><code>DISPLAY &quot;HI&quot;</code></pre>"),
            "an unknown surface renders plain escaped code: {highlighted}"
        );
        assert!(
            !highlighted.contains("<hi>"),
            "the code is escaped: {highlighted}"
        );
        assert_eq!(
            highlighted,
            to_html_with_options(
                &document,
                HtmlOptions {
                    theme: Theme::Light,
                    highlight: true
                }
            ),
            "the html projection is deterministic"
        );
    }

    #[test]
    fn the_theme_option_changes_the_stylesheet() {
        let document = scope_document();
        let light = to_html_with_options(
            &document,
            HtmlOptions {
                theme: Theme::Light,
                highlight: false,
            },
        );
        let dark = to_html_with_options(
            &document,
            HtmlOptions {
                theme: Theme::Dark,
                highlight: false,
            },
        );
        let print = to_html_with_options(
            &document,
            HtmlOptions {
                theme: Theme::Print,
                highlight: false,
            },
        );
        assert!(light.contains(":root { color-scheme: light;"));
        assert!(dark.contains(":root { color-scheme: dark;"));
        assert!(dark.contains("--bg: #0d1117;"));
        assert!(print.contains("@media print"));
        assert_ne!(light, dark);
        assert_ne!(light, print);
        assert_ne!(dark, print);
        assert_eq!(
            project_with_options(
                &document,
                "html",
                &ProjectOptions {
                    html: HtmlOptions {
                        theme: Theme::Dark,
                        highlight: false,
                    },
                },
            )
            .unwrap(),
            dark.into_bytes()
        );
    }

    #[test]
    fn the_document_html_directive_sets_the_theme_and_highlighting() {
        let document = crate::parser::parse(
            "document {\n  output {\n    html { theme: dark, highlight: true }\n  }\n}\n\n~~ Scope\n\n{\ntype: code\nsurface: python\n\ndef f():\n    return 1\n}\n",
        )
        .expect("the document parses");
        let html = to_html(&document);
        assert!(html.contains(":root { color-scheme: dark;"), "{html}");
        assert!(
            html.contains("<span class=\"tok-keyword\">def</span>"),
            "{html}"
        );
        // An explicit non-default option overrides the directive.
        let light = to_html_with_options(
            &document,
            HtmlOptions {
                theme: Theme::Light,
                highlight: false,
            },
        );
        assert!(light.contains(":root { color-scheme: light;"), "{light}");
        assert!(
            light.contains("<span class=\"tok-keyword\">def</span>"),
            "{light}"
        );
    }

    #[test]
    fn highlighted_code_is_escaped_and_cannot_inject_markup() {
        let document = crate::parser::parse(
            "~~ Scope\n\n{\ntype: code\nsurface: javascript\n\nconst x = \"</code><script>alert(1)</script>\";\n}\n",
        )
        .expect("the document parses");
        let html = to_html_with_options(
            &document,
            HtmlOptions {
                theme: Theme::Light,
                highlight: true,
            },
        );
        assert!(!html.contains("<script>"), "{html}");
        assert!(!html.contains("</code><script"), "{html}");
        assert!(
            html.contains("&lt;/code&gt;&lt;script&gt;alert(1)&lt;/script&gt;"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"tok-keyword\">const</span>"),
            "{html}"
        );
    }

    #[test]
    fn an_unevaluated_document_resolves_its_written_xrefs_in_the_presentations() {
        let document = crate::parser::parse(
            "document {\n  output {\n    numbering { sections: true, tables: true }\n  }\n}\n\n~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nSee { xref(#clause-1) } and { #tab-1 }.\n\n~~~ Clause\ntype: iso-standard.section.clause\nid: clause-1\n\n{\ntype: table\nid: tab-1\n\n| A |\n}\n",
        )
        .expect("the document parses");
        let html = to_html(&document);
        assert!(
            html.contains(
                "<p lang=\"en\">See <a class=\"xref\" href=\"#clause-1\" lang=\"en\">Clause 1.1</a> and <a class=\"xref\" href=\"#tab-1\" lang=\"en\">Table 1</a>.</p>"
            ),
            "{html}"
        );
        let text = to_text(&document);
        assert!(
            text.contains("text: See Clause 1.1 and Table 1.\n"),
            "{text}"
        );
        let pdf = String::from_utf8_lossy(&to_pdf(&document)).into_owned();
        assert!(pdf.contains("(See Clause 1.1 and Table 1.) Tj"), "{pdf}");
        let svg = to_svg(&document);
        assert!(svg.contains(">See Clause 1.1 and Table 1.</text>"), "{svg}");
    }
}
