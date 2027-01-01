//! Selagraph projections and flattening.
//!
//! Every output is a projection of the model graph: a projection carries the
//! graph to an output representation — HTML, PDF, SVG, JSON-LD — and a
//! flattening carries it to a flat, configurable format — JSON, YAML, XML,
//! CSV, a text report — according to a declared mapping (Core 0; Extension 3,
//! *Projections and output*).
//!
//! This slice of the projector (selagraph/selagraph#20) serves the flattening
//! targets a pure library produces — `json`, `yaml`, `xml`, `csv`, `text`,
//! `jsonld`, `toml`, `lml`, `urn` and `rdf` — the domain projections `mathml`,
//! `latex`, `omml`, `openmath`, `cml`, `skos` and `rxl`, and the presentation
//! targets `html`, `pdf`, `svg` and `epub` (the accessible EPUB 3 package): the
//! target table (`TARGETS`) dispatches
//! them, and [`project`] resolves them all. An unknown target is the
//! diagnostic `SG-Unresolved-006` naming the target (R3, *Unresolved names*).
//! An `output { … }` directive for a target no projection serves is the same
//! diagnostic, and a projection a loaded model declares resolves by name to
//! its target; [`project_chain`] chains projections left to right.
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
//! # Streaming projections
//!
//! A projection may consume the graph as it is rendered (Core II,
//! *Incremental and streaming evaluation*): [`project_stream`] returns the
//! events of a projection in output order and [`stream_projection`] hands
//! each event to a consumer as it is produced. A node of the graph is
//! rendered into one [`StreamChunk`] carrying the node's path and source
//! span; the [`text`] and [`html`] targets ([`STREAM_TARGETS`]) stream node
//! by node in graph order and the remaining targets are buffered as one
//! chunk. The events of a stream concatenate to exactly the bytes of
//! [`project`].
//!
//! [`text`]: to_text
//! [`html`]: to_html
//!
//! # Source maps
//!
//! [`project_with_map`] returns the projected bytes together with a
//! [`SourceMap`] (selagraph/selagraph#67): the `html`, `text`, `pdf`, `svg`
//! and `json` targets map every rendered node — heading, paragraph, table
//! cell, code block, list item, figure, … — back to the source node path and
//! [`Span`] it came from. A `pdf` entry names a page and a byte offset in the
//! page's content stream; the text targets name a line, a character column
//! and a length. The map does not change the projected bytes — they are the
//! bytes [`project`] returns — and the map is deterministic.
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

use crate::core::{child_path, nearest_candidate, Diagnostic, Document, Node, Span, Value};
use crate::eval::expr::Context;
use crate::eval::templates::{call_template, Parameter, Template, Templates};
use crate::lml::{
    ClassSchema, FieldMapping, ModuleSchema, NamespaceSchema, ProjectionDecl, Vocabulary,
};
use serde_json::{Map as JsonMap, Value as Json};

pub use crate::canonical::canonical;
pub(crate) use sourcemap::{table_cells_with_spans, TableCell};
pub use sourcemap::{OutputPosition, SourceMap, SourceMapEntry, SourceRef};
pub use theme::Theme;

use sourcemap::{char_to_byte, classify_node, content_kind, MapBuilder};

mod cml;
mod epub;
mod highlight;
mod math;
mod numbering;
mod pdf;
mod rxl;
mod skos;
mod sourcemap;
mod stream;
mod theme;

pub use stream::{
    project_stream, project_stream_with_options, stream_projection, ProjectionStream, StreamChunk,
    StreamEvent, STREAM_TARGETS,
};
use stream::{trim_events, StreamOut};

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
    "json", "yaml", "xml", "csv", "text", "jsonld", "html", "pdf", "svg", "epub", "toml", "lml",
    "urn", "rdf", "mathml", "latex", "omml", "openmath", "cml", "skos", "rxl", "niso-sts", "jats",
    "dita", "s1000d", "iirds", "aas-json", "linkml", "shacl", "owl", "xliff", "mermaid",
    "plantuml", "gml", "ps", "png",
];

/// The targets whose output is binary and cannot be handed through the
/// text-based streaming API ([`project_stream`]): `epub` and `png`.
pub const BINARY_TARGETS: &[&str] = &["epub", "png"];

/// The R4 visual and domain projection targets this processor recognises but
/// does not render: the documented unsupported-target set. A projection or
/// output directive for one of these is `SG-Unresolved-006` with the stated
/// reason (Extension 3, *Unknown targets*; R4, *Diagrams and visual*).
pub const UNSUPPORTED_TARGETS: &[(&str, &str)] = &[
    (
        "cgm",
        "the eikogram vector graphic CGM rendering is not implemented by this processor (R4 visual-target amendment)",
    ),
    (
        "emf",
        "the eikogram vector graphic EMF rendering is not implemented by this processor (R4 visual-target amendment)",
    ),
    (
        "wmf",
        "the eikogram vector graphic WMF rendering is not implemented by this processor (R4 visual-target amendment)",
    ),
    (
        "apng",
        "the eikopixel raster APNG rendering is not implemented by this processor (R4 visual-target amendment)",
    ),
    (
        "mng",
        "the eikopixel raster MNG rendering is not implemented by this processor (R4 visual-target amendment)",
    ),
    (
        "jng",
        "the eikopixel raster JNG rendering is not implemented by this processor (R4 visual-target amendment)",
    ),
];

/// The documented reason a recognised R4 target is not served, where it is
/// one of [`UNSUPPORTED_TARGETS`].
pub fn unsupported_target_reason(target: &str) -> Option<&'static str> {
    UNSUPPORTED_TARGETS
        .iter()
        .find(|(name, _)| *name == target)
        .map(|(_, reason)| *reason)
}

/// One entry of the target table: the name of a target and the functions
/// that project a document to it, project it with a source map, and encode
/// a text value produced by a chained projection.
///
/// The table is the single dispatch point of the projector: a target that is
/// not in [`TARGETS`] is the diagnostic `SG-Unresolved-006`.
struct TargetSpec {
    name: &'static str,
    project: ProjectFn,
    project_with_map: Option<ProjectWithMapFn>,
    project_text: Option<ProjectTextFn>,
}

type ProjectFn = fn(&Document, &ProjectOptions) -> Vec<u8>;
type ProjectWithMapFn = fn(&Document, &ProjectOptions) -> (Vec<u8>, SourceMap);
type ProjectTextFn = fn(&str) -> String;

static TARGET_SPECS: &[TargetSpec] = &[
    TargetSpec {
        name: "json",
        project: |document, _| to_json(document).into_bytes(),
        project_with_map: Some(|document, _| {
            let (text, map) = to_json_with_map(document);
            (text.into_bytes(), map)
        }),
        project_text: Some(|text| serde_json::to_string(text).unwrap_or_default()),
    },
    TargetSpec {
        name: "yaml",
        project: |document, _| to_yaml(document).into_bytes(),
        project_with_map: None,
        project_text: Some(|text| serde_yaml_ng::to_string(text).unwrap_or_default()),
    },
    TargetSpec {
        name: "xml",
        project: |document, _| to_xml(document).into_bytes(),
        project_with_map: None,
        project_text: Some(|text| format!("<text>{}</text>\n", xml_text(text))),
    },
    TargetSpec {
        name: "csv",
        project: |document, _| to_csv(document).into_bytes(),
        project_with_map: None,
        project_text: Some(csv_field),
    },
    TargetSpec {
        name: "text",
        project: |document, _| to_text(document).into_bytes(),
        project_with_map: Some(|document, _| {
            let (text, map) = to_text_with_map(document);
            (text.into_bytes(), map)
        }),
        project_text: Some(|text| text.to_string()),
    },
    TargetSpec {
        name: "jsonld",
        project: |document, _| to_jsonld(document).into_bytes(),
        project_with_map: None,
        project_text: Some(|text| serde_json::to_string(text).unwrap_or_default()),
    },
    TargetSpec {
        name: "html",
        project: |document, options| to_html_with_options(document, options.html).into_bytes(),
        project_with_map: Some(|document, options| {
            let (text, map) = to_html_with_options_and_map(document, options.html);
            (text.into_bytes(), map)
        }),
        project_text: Some(html_escape),
    },
    TargetSpec {
        name: "pdf",
        project: |document, _| to_pdf(document),
        project_with_map: Some(|document, _| pdf::to_pdf_with_map(document)),
        project_text: None,
    },
    TargetSpec {
        name: "svg",
        project: |document, _| to_svg(document).into_bytes(),
        project_with_map: Some(|document, _| {
            let (text, map) = to_svg_with_map(document);
            (text.into_bytes(), map)
        }),
        project_text: None,
    },
    TargetSpec {
        name: "epub",
        project: |document, options| epub::to_epub(document, options.html),
        project_with_map: None,
        project_text: None,
    },
    TargetSpec {
        name: "toml",
        project: |document, _| to_toml(document).into_bytes(),
        project_with_map: None,
        project_text: Some(toml_quote),
    },
    TargetSpec {
        name: "lml",
        project: |document, _| to_lml(document).into_bytes(),
        project_with_map: None,
        project_text: Some(lml_quote),
    },
    TargetSpec {
        name: "urn",
        project: |document, _| to_urn(document).into_bytes(),
        project_with_map: None,
        project_text: None,
    },
    TargetSpec {
        name: "rdf",
        project: |document, _| to_rdf(document).into_bytes(),
        project_with_map: None,
        project_text: Some(|text| format!("\"{}\"", rdf_literal_escape(text))),
    },
    TargetSpec {
        name: "mathml",
        project: |document, _| to_mathml(document).into_bytes(),
        project_with_map: None,
        project_text: Some(|text| {
            format!(
                "<math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mtext>{}</mtext></math>",
                math::escape_markup(text)
            )
        }),
    },
    TargetSpec {
        name: "latex",
        project: |document, _| to_latex(document).into_bytes(),
        project_with_map: None,
        project_text: Some(math::escape_latex_text),
    },
    TargetSpec {
        name: "omml",
        project: |document, _| to_omml(document).into_bytes(),
        project_with_map: None,
        project_text: Some(|text| {
            format!(
                "<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\"><m:r><m:t>{}</m:t></m:r></m:oMath>",
                math::escape_markup(text)
            )
        }),
    },
    TargetSpec {
        name: "openmath",
        project: |document, _| to_openmath(document).into_bytes(),
        project_with_map: None,
        project_text: Some(|text| {
            format!(
                "<OMOBJ xmlns=\"http://www.openmath.org/OpenMath\"><OMSTR>{}</OMSTR></OMOBJ>",
                math::escape_markup(text)
            )
        }),
    },
    TargetSpec {
        name: "cml",
        project: |document, _| to_cml(document).into_bytes(),
        project_with_map: None,
        project_text: Some(|text| {
            format!(
                "<cml xmlns=\"http://www.xml-cml.org/schema\"><formula>{}</formula></cml>",
                xml_text(text)
            )
        }),
    },
    TargetSpec {
        name: "skos",
        project: |document, _| to_skos(document).into_bytes(),
        project_with_map: None,
        project_text: Some(|text| {
            format!(
                "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:skos=\"http://www.w3.org/2004/02/skos/core#\"><skos:Concept><skos:prefLabel>{}</skos:prefLabel></skos:Concept></rdf:RDF>",
                xml_text(text)
            )
        }),
    },
    TargetSpec {
        name: "rxl",
        project: |document, _| to_rxl(document).into_bytes(),
        project_with_map: None,
        project_text: Some(|text| {
            format!(
                "<bibdata type=\"standard\"><title format=\"text/plain\" type=\"main\">{}</title></bibdata>",
                xml_text(text)
            )
        }),
    },
    TargetSpec {
        name: "niso-sts",
        project: |document, _| crate::interop::niso_sts::write(document).0.into_bytes(),
        project_with_map: None,
        project_text: Some(|text| format!("<text>{}</text>\n", xml_text(text))),
    },
    TargetSpec {
        name: "jats",
        project: |document, _| crate::interop::jats::write(document).0.into_bytes(),
        project_with_map: None,
        project_text: Some(|text| format!("<text>{}</text>\n", xml_text(text))),
    },
    TargetSpec {
        name: "dita",
        project: |document, _| crate::interop::dita::write(document).0.into_bytes(),
        project_with_map: None,
        project_text: Some(|text| format!("<text>{}</text>\n", xml_text(text))),
    },
    TargetSpec {
        name: "s1000d",
        project: |document, _| crate::interop::s1000d::write(document).0.into_bytes(),
        project_with_map: None,
        project_text: Some(|text| format!("<text>{}</text>\n", xml_text(text))),
    },
    TargetSpec {
        name: "iirds",
        project: |document, _| crate::interop::iirds::write(document).0.into_bytes(),
        project_with_map: None,
        project_text: Some(|text| format!("\"{}\"", rdf_literal_escape(text))),
    },
    TargetSpec {
        name: "aas-json",
        project: |document, _| crate::interop::aas::write(document).0.into_bytes(),
        project_with_map: None,
        project_text: Some(|text| serde_json::to_string(text).unwrap_or_default()),
    },
    TargetSpec {
        name: "linkml",
        project: |document, _| crate::interop::linkml::write(document).0.into_bytes(),
        project_with_map: None,
        project_text: Some(|text| serde_yaml_ng::to_string(text).unwrap_or_default()),
    },
    TargetSpec {
        name: "shacl",
        project: |document, _| crate::interop::shacl::write(document).0.into_bytes(),
        project_with_map: None,
        project_text: Some(|text| format!("\"{}\"", rdf_literal_escape(text))),
    },
    TargetSpec {
        name: "owl",
        project: |document, _| crate::interop::owl::write(document).0.into_bytes(),
        project_with_map: None,
        project_text: Some(|text| format!("\"{}\"", rdf_literal_escape(text))),
    },
    TargetSpec {
        name: "xliff",
        project: |document, _| crate::interop::xliff::write(document).0.into_bytes(),
        project_with_map: None,
        project_text: Some(|text| format!("<text>{}</text>\n", xml_text(text))),
    },
    TargetSpec {
        name: "mermaid",
        project: |document, _| to_mermaid(document).into_bytes(),
        project_with_map: None,
        project_text: Some(|text| text.to_string()),
    },
    TargetSpec {
        name: "plantuml",
        project: |document, _| to_plantuml(document).into_bytes(),
        project_with_map: None,
        project_text: Some(|text| text.to_string()),
    },
    TargetSpec {
        name: "gml",
        project: |document, _| to_gml(document).into_bytes(),
        project_with_map: None,
        project_text: Some(|text| {
            format!(
                "<gml:FeatureCollection xmlns:gml=\"http://www.opengis.net/gml/3.2\"><gml:featureMember>{}</gml:featureMember></gml:FeatureCollection>",
                xml_text(text)
            )
        }),
    },
    TargetSpec {
        name: "ps",
        project: |document, _| to_diagram_ps(document).into_bytes(),
        project_with_map: None,
        project_text: None,
    },
    TargetSpec {
        name: "png",
        project: |document, _| to_diagram_png(document),
        project_with_map: None,
        project_text: None,
    },
];

/// The target table entry served under `name`.
fn target_spec(name: &str) -> Option<&'static TargetSpec> {
    TARGET_SPECS.iter().find(|spec| spec.name == name)
}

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
    let spec = target_spec(target).ok_or_else(|| unknown_target(document, target))?;
    let projected = apply_views(document, target)?;
    if matches!(target, "mermaid" | "plantuml" | "png" | "ps") {
        let mut diagnostics = Vec::new();
        crate::algebra::diagram::validate_diagrams(&projected, &mut diagnostics);
        if !diagnostics.is_empty() {
            return Err(diagnostics);
        }
    }
    Ok((spec.project)(&projected, options))
}

/// Serialize a document whose views were applied to a target: the bytes of
/// the target's projection.
fn serialize_target(document: &Document, target: &str, options: &ProjectOptions) -> Vec<u8> {
    match target_spec(target) {
        Some(spec) => (spec.project)(document, options),
        None => Vec::new(),
    }
}

/// Project a document to a target together with its source map
/// (selagraph/selagraph#67): the bytes of [`project`] and a [`SourceMap`]
/// mapping the rendered output positions back to the source graph.
///
/// The map covers the `html`, `text`, `pdf`, `svg` and `json` targets: one
/// entry per rendered node — heading, paragraph, table cell, code block, list
/// item, figure, … — naming the output range (`line`, `column`, `length` in
/// characters, plus `page` and `offset` for `pdf`) and the source node path
/// and span. The remaining targets carry no map and return an empty one. The
/// projected bytes are the same bytes [`project`] returns, and the map is
/// deterministic: the same graph and target produce the same bytes and the
/// same map.
pub fn project_with_map(
    document: &Document,
    target: &str,
) -> Result<(Vec<u8>, SourceMap), Vec<Diagnostic>> {
    project_with_options_and_map(document, target, &ProjectOptions::default())
}

/// Project a document to a target with explicit projection options, together
/// with its source map.
///
/// As [`project_with_map`], with the options of each target ([`HtmlOptions`]);
/// the projected bytes are the same bytes [`project_with_options`] returns.
pub fn project_with_options_and_map(
    document: &Document,
    target: &str,
    options: &ProjectOptions,
) -> Result<(Vec<u8>, SourceMap), Vec<Diagnostic>> {
    let spec = target_spec(target).ok_or_else(|| unknown_target(document, target))?;
    let projected = apply_views(document, target)?;
    match spec.project_with_map {
        Some(project_with_map) => Ok(project_with_map(&projected, options)),
        None => Ok((
            (spec.project)(&projected, options),
            SourceMap::new(target, Vec::new()),
        )),
    }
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

/// Project a document through a chain of targets, left to right
/// (Extension 3, *Chaining projections*).
///
/// The first target projects the document. Each following target projects
/// the value the previous step produced: its text output is encoded as a
/// value of the next target (an HTML fragment for `html`, an XML `<text>`
/// element for `xml`, a JSON string for `json`, a LaTeX-escaped run for
/// `latex`, a MathML `<mtext>` for `mathml`, …). A step named by a loaded
/// model's projection resolves to the target that projection serves. An
/// unknown target — or a presentational target that cannot consume text
/// (`pdf`, `svg`, `urn`) — returns `SG-Unresolved-006`.
pub fn project_chain(document: &Document, targets: &[&str]) -> Result<Vec<u8>, Vec<Diagnostic>> {
    project_chain_with_options(document, targets, &ProjectOptions::default())
}

/// Project a document through a chain of targets with explicit projection
/// options (see [`project_chain`]).
pub fn project_chain_with_options(
    document: &Document,
    targets: &[&str],
    options: &ProjectOptions,
) -> Result<Vec<u8>, Vec<Diagnostic>> {
    let Some((first, rest)) = targets.split_first() else {
        let mut diagnostic = unknown_target_diagnostic(document, "");
        diagnostic.message = "a projection chain names at least one target".to_string();
        return Err(vec![diagnostic]);
    };
    let first_target =
        chain_target_name(document, first).ok_or_else(|| unknown_target(document, first))?;
    let mut output = project_with_options(document, &first_target, options)?;
    for step in rest {
        let step_name = if *step == "html-fragment" {
            "html"
        } else {
            *step
        };
        let target =
            chain_target_name(document, step_name).ok_or_else(|| unknown_target(document, step))?;
        let spec = target_spec(&target).ok_or_else(|| unknown_target(document, step))?;
        let transform = spec
            .project_text
            .ok_or_else(|| unknown_target(document, step))?;
        let text = String::from_utf8_lossy(&output).into_owned();
        output = transform(&text).into_bytes();
    }
    Ok(output)
}

/// The target a chain step names: a built-in target, or a projection name a
/// loaded model declares whose target this processor serves.
fn chain_target_name(document: &Document, name: &str) -> Option<String> {
    if target_spec(name).is_some() {
        return Some(name.to_string());
    }
    let target = declared_projection_target(document, name, None)?;
    target_spec(&target).is_some().then_some(target)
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

/// What a `show:` name of a view or an output directive resolves to.
enum ProjectionName {
    Resolved(ResolvedProjection),
    /// The name resolves to no template, target or declared projection.
    Unknown,
    /// The name is a projection a loaded model declares, but its target is
    /// not a target this processor serves.
    UnservedTarget(String),
}

/// Resolve the views of a document for one target: every view resolves its
/// `show:` against the document's templates first, then against the
/// projection targets, then against the projections the loaded models
/// declare, with the target's output directive overrides applied. A name
/// that resolves to none of them is `SG-Unresolved-011`; a declared
/// projection whose target is not served is `SG-Unresolved-006`.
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
        match resolve_projection_name(&show, &templates, document, type_value) {
            ProjectionName::Resolved(projection) => {
                resolved.insert(type_value.clone(), projection);
            }
            ProjectionName::Unknown => {
                let (constraint, suggestion) = projection_name_fields(&show, &templates);
                diagnostics.push(Diagnostic {
                    constraint: Some(constraint),
                    suggestion,
                    code: "SG-Unresolved-011".to_string(),
                    path: String::new(),
                    slot: None,
                    value: Some(show.clone()),
                    message: format!(
                        "the view of `{type_value}` names `{show}`, which resolves to no template and no projection target"
                    ),
                    span: None,
                })
            }
            ProjectionName::UnservedTarget(target) => {
                diagnostics.push(unknown_target_diagnostic(document, &target));
            }
        }
    }
    for (type_value, show) in overrides {
        match resolve_projection_name(&show, &templates, document, &type_value) {
            ProjectionName::Resolved(projection) => {
                resolved.insert(type_value, projection);
            }
            ProjectionName::Unknown => {
                let (constraint, suggestion) = projection_name_fields(&show, &templates);
                diagnostics.push(Diagnostic {
                    constraint: Some(constraint),
                    suggestion,
                    code: "SG-Unresolved-011".to_string(),
                    path: String::new(),
                    slot: None,
                    value: Some(show.clone()),
                    message: format!(
                        "the output directive names `{show}` for `{type_value}`, which resolves to no template and no projection target"
                    ),
                    span: None,
                })
            }
            ProjectionName::UnservedTarget(target) => {
                diagnostics.push(unknown_target_diagnostic(document, &target));
            }
        }
    }
    if diagnostics.is_empty() {
        Ok(resolved)
    } else {
        Err(diagnostics)
    }
}

/// Resolve a `show:` name: a template of the document first, then a
/// projection target of [`TARGETS`], then a projection a loaded model
/// declares (its target is the target the projection serves).
fn resolve_projection_name(
    show: &str,
    templates: &Templates,
    document: &Document,
    type_value: &str,
) -> ProjectionName {
    let show = show.trim();
    if show.is_empty() {
        return ProjectionName::Unknown;
    }
    if templates.template(show).is_some() {
        return ProjectionName::Resolved(ResolvedProjection::Template(show.to_string()));
    }
    if target_spec(show).is_some() {
        return ProjectionName::Resolved(ResolvedProjection::Target(show.to_string()));
    }
    if let Some(target) = declared_projection_target(document, show, Some(type_value)) {
        if target_spec(&target).is_some() {
            return ProjectionName::Resolved(ResolvedProjection::Target(target));
        }
        return ProjectionName::UnservedTarget(target);
    }
    ProjectionName::Unknown
}

/// The projections the loaded models declare in their profiles, in module,
/// profile and declaration order: `(module, projection name, target)`.
fn declared_projections(document: &Document) -> Vec<(String, String, String)> {
    let mut entries = Vec::new();
    for (module_name, module) in &document.vocabulary.modules {
        for profile in &module.profiles {
            for projection in &profile.projections {
                entries.push((
                    module_name.clone(),
                    projection.name.clone(),
                    projection.target.clone(),
                ));
            }
        }
    }
    entries
}

/// The target of the projection a loaded model declares under `name`: a
/// projection declared by the module of `type_value` first, then by any
/// loaded module.
fn declared_projection_target(
    document: &Document,
    name: &str,
    type_value: Option<&str>,
) -> Option<String> {
    let entries = declared_projections(document);
    if let Some(module) = type_value.and_then(|value| value.split_once('.').map(|(m, _)| m)) {
        if let Some((_, _, target)) = entries
            .iter()
            .find(|(entry_module, projection, _)| entry_module == module && projection == name)
        {
            return Some(target.clone());
        }
    }
    entries
        .into_iter()
        .find(|(_, projection, _)| projection == name)
        .map(|(_, _, target)| target)
}

/// The targets the loaded models declare in their profiles.
fn declared_projection_targets(document: &Document) -> BTreeSet<String> {
    declared_projections(document)
        .into_iter()
        .map(|(_, _, target)| target)
        .collect()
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
    let secured = crate::security::default_view(document)?;
    let document = &secured;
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
                    if target_spec(name).is_none() {
                        errors.push(unknown_target_diagnostic(document, name));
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
    match target_spec(target) {
        Some(spec) => String::from_utf8_lossy(&(spec.project)(&single, &ProjectOptions::default()))
            .into_owned(),
        None => String::new(),
    }
}

/// The diagnostic of a target no projection serves: `SG-Unresolved-006`.
fn unknown_target(document: &Document, target: &str) -> Vec<Diagnostic> {
    vec![unknown_target_diagnostic(document, target)]
}

/// The `SG-Unresolved-006` diagnostic for an unserved target, shared with the
/// evaluator's `project` function.
pub(crate) fn unknown_target_diagnostic(document: &Document, target: &str) -> Diagnostic {
    if let Some(reason) = unsupported_target_reason(target) {
        return Diagnostic {
            constraint: Some(format!("target: enum({})", TARGETS.join(", "))),
            suggestion: Some(format!(
                "Render the projection to one of the served targets: {}.",
                TARGETS.join(", ")
            )),
            code: "SG-Unresolved-006".to_string(),
            path: String::new(),
            slot: None,
            value: Some(target.to_string()),
            message: format!("the target `{target}` is not supported by this processor: {reason}"),
            span: None,
        };
    }
    let suggestion = nearest_candidate(target, TARGETS.iter().copied())
        .map(|nearest| format!("Use \"{nearest}\"."));
    Diagnostic {
        constraint: Some(format!("target: enum({})", TARGETS.join(", "))),
        suggestion,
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

/// The constraint and suggestion of a `SG-Unresolved-011` diagnostic: the
/// template names and projection targets a `show:` name may choose.
fn projection_name_fields(
    show: &str,
    templates: &crate::eval::templates::Templates,
) -> (String, Option<String>) {
    let mut candidates: Vec<&str> = templates.templates.keys().map(String::as_str).collect();
    candidates.extend(TARGETS.iter().copied());
    let suggestion = nearest_candidate(show, candidates.iter().copied())
        .map(|nearest| format!("Use \"{nearest}\"."));
    (format!("show: enum({})", candidates.join(", ")), suggestion)
}

/// Serialize a document's graph to JSON: the typed graph — each node its
/// type, id, locale, slots and content.
///
/// Maps are written in key order (the serializer's map is ordered) and strings
/// are escaped for JSON, so the output is deterministic.
pub fn to_json(document: &Document) -> String {
    serde_json::to_string(&node_json(&document.root)).unwrap_or_else(|_| "{}".to_string())
}

/// Serialize a document's graph to JSON together with its source map: every
/// node of the graph is mapped to the JSON text of its object, and every
/// content text value (a paragraph, list item or table row, and each cell of
/// a table row) to the JSON string that carries it. The output is byte for
/// byte the output of [`to_json`].
fn to_json_with_map(document: &Document) -> (String, SourceMap) {
    let mut out = String::new();
    let mut map = MapBuilder::default();
    write_json_node(&mut out, &document.root, "document", &mut map);
    let map = map.finish_text("json", &out);
    (out, map)
}

/// Write the JSON text of a node — the same text `serde_json` writes for
/// [`node_json`] — recording the source map entries of the node and its
/// content. The members are written in the order `node_json` inserts them
/// (`type`, `id`, `locale`, `slots`, `content`) so the serialization matches
/// `serde_json`'s map order.
fn write_json_node(out: &mut String, node: &Node, path: &str, map: &mut MapBuilder) {
    let kind = classify_node(node);
    let slot = map.open_text(kind, path, node.span, out.len());
    out.push_str("{\"type\":");
    write_json_string(out, &node.type_value);
    if let Some(id) = &node.id {
        out.push_str(",\"id\":");
        write_json_string(out, id);
    }
    if let Some(locale) = &node.locale {
        out.push_str(",\"locale\":");
        write_json_string(out, locale);
    }
    out.push_str(",\"slots\":{");
    for (index, (key, value)) in node.slots.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        write_json_string(out, key);
        out.push(':');
        let slot_path = format!("{path}.{key}");
        let span = node.slot_spans.get(key).copied();
        write_json_value(out, value, &slot_path, span, "slot", map);
    }
    out.push_str("},\"content\":[");
    for (index, value) in node.content.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let span = node.content_spans.get(index).copied().flatten();
        write_json_value(out, value, path, span, kind, map);
    }
    out.push_str("]}");
    map.close_text(slot, out.len());
}

/// Write the JSON text of a value — the same text `serde_json` writes for
/// [`value_json`] — recording its source map entries. `parent_kind` is the
/// kind of the enclosing node, or `slot` for a slot value.
fn write_json_value(
    out: &mut String,
    value: &Value,
    path: &str,
    span: Option<Span>,
    parent_kind: &str,
    map: &mut MapBuilder,
) {
    match value {
        Value::Text(text) => {
            let kind = if parent_kind == "slot" {
                "slot"
            } else {
                content_kind(parent_kind)
            };
            let start = out.len();
            write_json_string(out, text);
            let end = out.len();
            map.push_text(kind, path, span, start, end);
            if kind == "table-row" {
                write_json_table_cells(out, text, path, span, start, map);
            }
        }
        Value::Number(number) => out.push_str(&number_text(*number)),
        Value::Quantity(quantity) => write_json_string(out, &quantity.render()),
        Value::Boolean(boolean) => out.push_str(if *boolean { "true" } else { "false" }),
        Value::Nil => out.push_str("null"),
        Value::Localized(localized) => {
            out.push('{');
            for (index, (locale, text)) in localized.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_json_string(out, locale);
                out.push(':');
                write_json_string(out, text);
            }
            out.push('}');
        }
        Value::List(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_json_value(out, item, path, None, parent_kind, map);
            }
            out.push(']');
        }
        Value::Map(entries) => {
            out.push('{');
            for (index, (key, item)) in entries.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_json_string(out, key);
                out.push(':');
                write_json_value(out, item, path, None, parent_kind, map);
            }
            out.push('}');
        }
        Value::Reference(id) => write_json_string(out, &format!("#{id}")),
        Value::Expression(text) => write_json_string(out, &format!("= {text}")),
        Value::Temporal(temporal) => write_json_string(out, &temporal.render()),
        Value::Interval(interval) => write_json_string(out, &interval.render()),
        Value::Version(version) => write_json_string(out, &version.render()),
        Value::Formula(formula) => write_json_string(out, &formula.render()),
        Value::Node(node) => {
            let child = child_path(path, node);
            write_json_node(out, node, &child, map);
        }
    }
}

/// Record the source map entries of the cells of a table row written as a
/// JSON string literal starting at byte `literal_start` of the output.
fn write_json_table_cells(
    _out: &str,
    text: &str,
    path: &str,
    row_span: Option<Span>,
    literal_start: usize,
    map: &mut MapBuilder,
) {
    for cell in table_cells_with_spans(text, row_span) {
        let (Some(cell_span), true) = (cell.span, cell.char_len > 0) else {
            continue;
        };
        let start_byte = char_to_byte(text, cell.char_offset);
        let end_byte = char_to_byte(text, cell.char_offset + cell.char_len);
        let prefix = escaped_json_inner(&text[..start_byte]);
        let cell_text = escaped_json_inner(&text[start_byte..end_byte]);
        let cell_start = literal_start + 1 + prefix.len();
        let cell_end = cell_start + cell_text.len();
        map.push_text("table-cell", path, Some(cell_span), cell_start, cell_end);
    }
}

/// The escaped content of a JSON string literal: the text `serde_json` writes
/// between the quotes.
fn escaped_json_inner(text: &str) -> String {
    let quoted = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string());
    quoted[1..quoted.len().saturating_sub(1)].to_string()
}

/// Write a JSON string literal the way `serde_json` writes it.
fn write_json_string(out: &mut String, text: &str) {
    match serde_json::to_string(text) {
        Ok(quoted) => out.push_str(&quoted),
        Err(_) => out.push_str("\"\""),
    }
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
    let mut out = StreamOut::buffered();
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
    TextRender {
        numbering: &numbering,
        map: None,
    }
    .write_node(&mut out, &document.root, 0, "document");
    out.into_text()
}

/// Flatten a document's graph to a text report together with its source map:
/// every node block header, every content text line (a paragraph, list item,
/// table row, code line, …) and every table cell of a row is mapped to the
/// node or content span it came from. The output is byte for byte the output
/// of [`to_text`].
fn to_text_with_map(document: &Document) -> (String, SourceMap) {
    let presentation = numbering::presentation(document, "text");
    let numbering = numbering::Numbering::compute(&document.root, presentation.numbering);
    let mut out = StreamOut::buffered();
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
    let mut render = TextRender {
        numbering: &numbering,
        map: Some(MapBuilder::default()),
    };
    render.write_node(&mut out, &document.root, 0, "document");
    let map = render
        .map
        .take()
        .map(|map| map.finish_text("text", out.as_str()))
        .unwrap_or_else(|| SourceMap::new("text", Vec::new()));
    (out.into_text(), map)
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

// --- TOML -------------------------------------------------------------------

/// Serialize a document's graph to TOML: the same typed graph object as
/// [`to_json`] written as TOML key-value assignments (`type`, `id`, `locale`,
/// `slots`, `content`), with nested objects as TOML inline tables and arrays
/// as TOML arrays.
///
/// TOML has no null value: a `nil` value is written as the empty string. All
/// strings are escaped for TOML basic strings and the output is deterministic.
pub fn to_toml(document: &Document) -> String {
    let mut out = String::new();
    if let Json::Object(map) = node_json(&document.root) {
        for (key, value) in &map {
            out.push_str(&format!("{} = {}\n", toml_key(key), toml_inline(value)));
        }
    }
    out
}

fn toml_key(key: &str) -> String {
    if !key.is_empty()
        && key
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
    {
        key.to_string()
    } else {
        toml_quote(key)
    }
}

/// Quote a string as a TOML basic string.
fn toml_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other if (other as u32) < 0x20 || other == '\u{7f}' => {
                out.push_str(&format!("\\u{:04X}", other as u32));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn toml_inline(value: &Json) -> String {
    match value {
        Json::Null => "\"\"".to_string(),
        Json::Bool(flag) => flag.to_string(),
        Json::Number(number) => number.to_string(),
        Json::String(text) => toml_quote(text),
        Json::Array(items) => format!(
            "[{}]",
            items.iter().map(toml_inline).collect::<Vec<_>>().join(", ")
        ),
        Json::Object(map) => {
            if map.is_empty() {
                "{}".to_string()
            } else {
                format!(
                    "{{ {} }}",
                    map.iter()
                        .map(|(key, value)| format!("{} = {}", toml_key(key), toml_inline(value)))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
    }
}

/// Serialize a document's graph to LutaML (LML) instance text: the node as
/// an `instance <type>` block whose slots are `name = value` assignments and
/// whose nested nodes are nested `instance` values. Compound values are LML
/// map, list and string literals; a list whose items are all nodes is a list
/// of instances.
///
/// The output is deterministic and escapes strings for LML quoted strings
/// (`\\`, `\"`, `\n`, `\t`, `\r`). This is the legacy-compatible `lml`
/// projection; the canonical LML serializer is
/// [`crate::canonical_lml::to_canonical_lml`] (used by `export` and the
/// LML interchange API).
pub fn to_lml(document: &Document) -> String {
    let mut out = String::new();
    write_lml_node(&mut out, &document.root, 0, &document.vocabulary, "");
    out
}

fn write_lml_node(
    out: &mut String,
    node: &Node,
    indent: usize,
    vocabulary: &Vocabulary,
    prefix: &str,
) {
    let pad = "  ".repeat(indent);
    let inner = "  ".repeat(indent + 1);
    let bare_type = is_lml_word(&node.type_value);
    if bare_type {
        out.push_str(&format!("{pad}{prefix}instance {}", node.type_value));
        if let Some(id) = &node.id {
            out.push_str(&format!(" {}", lml_quote(id)));
        }
    } else {
        // An LML instance header reads the type as a word without hyphens; a
        // Selagraph kebab-case type name is carried as the quoted instance
        // name instead, and the node's identifier becomes an `id` slot.
        out.push_str(&format!(
            "{pad}{prefix}instance {}",
            lml_quote(&node.type_value)
        ));
    }
    out.push_str(" {\n");
    if !bare_type {
        if let Some(id) = &node.id {
            out.push_str(&format!("{inner}id = {}\n", lml_quote(id)));
        }
    }
    for slot in lml_slot_order(node, vocabulary) {
        let Some(value) = node.slots.get(&slot) else {
            continue;
        };
        match value {
            Value::Node(child) => {
                write_lml_node(
                    out,
                    child,
                    indent + 1,
                    vocabulary,
                    &format!("{} = ", lml_key(&slot)),
                );
            }
            Value::List(items)
                if !items.is_empty() && items.iter().all(|item| matches!(item, Value::Node(_))) =>
            {
                out.push_str(&format!("{inner}{} = [\n", lml_key(&slot)));
                for item in items {
                    if let Value::Node(child) = item {
                        write_lml_node(out, child, indent + 2, vocabulary, "");
                    }
                }
                out.push_str(&format!("{inner}]\n"));
            }
            other => {
                out.push_str(&format!(
                    "{inner}{} = {}\n",
                    lml_key(&slot),
                    lml_literal(other)
                ));
            }
        }
    }
    for value in &node.content {
        match value {
            Value::Text(text) => {
                out.push_str(&format!("{inner}content = {}\n", lml_quote(text)));
            }
            Value::Node(child) => {
                write_lml_node(out, child, indent + 1, vocabulary, "content = ");
            }
            Value::List(items)
                if !items.is_empty() && items.iter().all(|item| matches!(item, Value::Node(_))) =>
            {
                out.push_str(&format!("{inner}content = [\n"));
                for item in items {
                    if let Value::Node(child) = item {
                        write_lml_node(out, child, indent + 2, vocabulary, "");
                    }
                }
                out.push_str(&format!("{inner}]\n"));
            }
            other => {
                out.push_str(&format!("{inner}content = {}\n", lml_literal(other)));
            }
        }
    }
    out.push_str(&format!("{pad}}}\n"));
}

/// The slots of a node in LML order: the class's declared slot order, then
/// the remaining slots by name.
fn lml_slot_order(node: &Node, vocabulary: &Vocabulary) -> Vec<String> {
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

fn lml_key(key: &str) -> String {
    if is_lml_word(key) {
        key.to_string()
    } else {
        lml_quote(key)
    }
}

/// Whether a name can be written as a bare word in LML: non-empty and made of
/// the characters the LML reader's word rule accepts.
fn is_lml_word(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '.'))
}

fn lml_quote(text: &str) -> String {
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

fn lml_literal(value: &Value) -> String {
    match value {
        Value::Text(text) => lml_quote(text),
        Value::Number(number) => number_text(*number),
        Value::Quantity(quantity) => lml_quote(&quantity.render()),
        Value::Boolean(flag) => flag.to_string(),
        Value::Nil => "null".to_string(),
        Value::Localized(map) => format!(
            "{{ {} }}",
            map.iter()
                .map(|(locale, text)| format!("{} = {}", lml_quote(locale), lml_quote(text)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::List(items) => format!(
            "[{}]",
            items.iter().map(lml_literal).collect::<Vec<_>>().join(", ")
        ),
        Value::Map(map) => format!(
            "{{ {} }}",
            map.iter()
                .map(|(key, value)| format!("{} = {}", lml_key(key), lml_literal(value)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Reference(id) => lml_quote(&format!("#{id}")),
        Value::Expression(text) => lml_quote(&format!("= {text}")),
        Value::Temporal(temporal) => lml_quote(&temporal.render()),
        Value::Interval(interval) => lml_quote(&interval.render()),
        Value::Version(version) => lml_quote(&version.render()),
        Value::Formula(formula) => lml_quote(&formula.render()),
        Value::Node(node) => {
            lml_quote(&serde_json::to_string(&node_json(node)).unwrap_or_default())
        }
    }
}

// --- URN --------------------------------------------------------------------

/// Project a document's identifier to a URN (R4, *Documents and values*:
/// `pubid.* → urn`).
///
/// The first `pubid.*` node of the graph is the identifier. An ISO identifier
/// renders the RFC 5141 shape `urn:iso:std:<publisher>:<number>[:<part>]
/// [:<stage>][:<year>][:ed-<edition>][:<language>]`; another pubid flavour
/// renders `urn:<flavour>:<number>` with its edition where declared. A graph
/// without a `pubid.*` node renders its root type and identifier.
pub fn to_urn(document: &Document) -> String {
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    if let Some(node) = nodes.iter().find(|node| {
        node.type_value
            .split_once('.')
            .is_some_and(|(model, _)| model == "pubid")
            || node.type_value == "pubid"
    }) {
        return node_urn(node);
    }
    node_urn(&document.root)
}

fn node_urn(node: &Node) -> String {
    let segment = node
        .type_value
        .split_once('.')
        .map(|(_, class)| class.to_string())
        .unwrap_or_else(|| node.type_value.clone());
    let flavour = urn_slot(node, "flavour").unwrap_or(segment);
    let lower = flavour.to_ascii_lowercase();
    if lower == "iso" {
        if let Some(number) = urn_slot(node, "docnumber").or_else(|| urn_slot(node, "number")) {
            let publisher = urn_slot(node, "prefix")
                .or_else(|| urn_slot(node, "publisher"))
                .unwrap_or_else(|| "iso".to_string())
                .to_ascii_lowercase();
            let mut parts = vec![
                "urn".to_string(),
                "iso".to_string(),
                "std".to_string(),
                publisher,
                number,
            ];
            if let Some(part) = urn_slot(node, "partnumber") {
                parts.push(format!("-{part}"));
            }
            if let Some(stage) = urn_slot(node, "typed-stage").or_else(|| urn_slot(node, "stage")) {
                if stage.starts_with("stage-") {
                    parts.push(stage);
                } else {
                    parts.push(format!("stage-{stage}"));
                }
            }
            if let Some(year) = urn_slot(node, "year") {
                parts.push(year);
            }
            if let Some(edition) = urn_slot(node, "edition") {
                parts.push(format!("ed-{edition}"));
            }
            if let Some(language) = urn_slot(node, "language") {
                parts.push(language);
            }
            return parts.join(":");
        }
    }
    let number = urn_slot(node, "number")
        .or_else(|| urn_slot(node, "docnumber"))
        .or_else(|| urn_slot(node, "isbn"))
        .or_else(|| node.id.clone())
        .unwrap_or_default();
    let namespace = lower.replace(' ', "-");
    let mut out = format!("urn:{namespace}");
    if !number.is_empty() {
        out.push(':');
        out.push_str(&number);
    }
    if let Some(edition) = urn_slot(node, "edition") {
        out.push_str(&format!(":ed-{edition}"));
    }
    out
}

fn urn_slot(node: &Node, key: &str) -> Option<String> {
    let text = match node.slots.get(key)? {
        Value::Text(text) => text.trim().to_string(),
        Value::Number(number) => {
            if number.is_finite()
                && number.fract() == 0.0
                && number.abs() <= 9_007_199_254_740_992.0
            {
                format!("{}", *number as i64)
            } else {
                number_text(*number)
            }
        }
        Value::Quantity(quantity) => quantity.render(),
        _ => return None,
    };
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

// --- RDF --------------------------------------------------------------------

/// Project a document's graph to RDF in Turtle (R4, *Documents and values*:
/// `any node → rdf`).
///
/// Every node is a resource typed by the IRI of its class under its model's
/// namespace; its identifier is `#<id>` (or a generated `urn:selagraph:<path>`
/// IRI where it has none). Slots and content become predicates in the type's
/// namespace: text, numbers, booleans and quantities are literals, localized
/// values are language-tagged literals, references and nested nodes are IRI
/// resources (the nested node's triples follow), and lists are repeated
/// statements. The prefixes are the model namespaces of the JSON-LD context.
/// The output is deterministic.
pub fn to_rdf(document: &Document) -> String {
    let (context, prefixes) = jsonld_namespaces(document);
    let mut out = String::new();
    out.push_str("@prefix rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .\n");
    out.push_str("@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .\n");
    for (prefix, uri) in &context {
        if matches!(prefix.as_str(), "rdf" | "xsd") {
            continue;
        }
        out.push_str(&format!("@prefix {prefix}: <{}> .\n", rdf_iri_escape(uri)));
    }
    out.push('\n');
    let mut builder = RdfBuilder::default();
    rdf_collect(
        &mut builder,
        &document.root,
        "document",
        &context,
        &prefixes,
    );
    builder.write(&mut out);
    out
}

#[derive(Default)]
struct RdfBuilder {
    order: Vec<String>,
    statements: BTreeMap<String, Vec<(String, String)>>,
}

impl RdfBuilder {
    fn add(&mut self, subject: String, predicate: String, object: String) {
        if !self.statements.contains_key(&subject) {
            self.order.push(subject.clone());
        }
        self.statements
            .entry(subject)
            .or_default()
            .push((predicate, object));
    }

    fn write(&self, out: &mut String) {
        for subject in &self.order {
            let Some(statements) = self.statements.get(subject) else {
                continue;
            };
            if statements.is_empty() {
                continue;
            }
            out.push_str(&format!("<{subject}> "));
            for (index, (predicate, object)) in statements.iter().enumerate() {
                if index > 0 {
                    out.push_str("    ");
                }
                if predicate == "a" {
                    out.push('a');
                } else {
                    out.push_str(&format!("<{predicate}>"));
                }
                out.push(' ');
                out.push_str(object);
                if index + 1 == statements.len() {
                    out.push_str(" .\n");
                } else {
                    out.push_str(" ;\n");
                }
            }
        }
    }
}

fn rdf_collect(
    builder: &mut RdfBuilder,
    node: &Node,
    path: &str,
    context: &BTreeMap<String, String>,
    prefixes: &BTreeMap<String, String>,
) {
    let subject = rdf_subject(node, path);
    let (namespace, type_iri) = rdf_type(node, context, prefixes);
    builder.add(
        subject.clone(),
        "a".to_string(),
        format!("<{}>", rdf_iri_escape(&type_iri)),
    );
    for (slot, value) in &node.slots {
        let predicate = format!("{namespace}{}", rdf_iri_escape(slot));
        rdf_value(
            builder,
            &subject,
            &predicate,
            value,
            &format!("{path}.{slot}"),
            context,
            prefixes,
        );
    }
    for value in &node.content {
        let predicate = format!("{namespace}content");
        rdf_value(
            builder, &subject, &predicate, value, path, context, prefixes,
        );
    }
}

fn rdf_value(
    builder: &mut RdfBuilder,
    subject: &str,
    predicate: &str,
    value: &Value,
    path: &str,
    context: &BTreeMap<String, String>,
    prefixes: &BTreeMap<String, String>,
) {
    match value {
        Value::Text(text) => builder.add(
            subject.to_string(),
            predicate.to_string(),
            format!("\"{}\"", rdf_literal_escape(text)),
        ),
        Value::Number(number) => {
            if number.is_finite() {
                builder.add(
                    subject.to_string(),
                    predicate.to_string(),
                    number_text(*number),
                );
            }
        }
        Value::Quantity(quantity) => builder.add(
            subject.to_string(),
            predicate.to_string(),
            format!("\"{}\"", rdf_literal_escape(&quantity.render())),
        ),
        Value::Boolean(flag) => {
            builder.add(subject.to_string(), predicate.to_string(), flag.to_string())
        }
        Value::Nil => {}
        Value::Localized(map) => {
            for (locale, text) in map {
                builder.add(
                    subject.to_string(),
                    predicate.to_string(),
                    format!(
                        "\"{}\"@{}",
                        rdf_literal_escape(text),
                        rdf_iri_escape(locale)
                    ),
                );
            }
        }
        Value::List(items) => {
            for item in items {
                rdf_value(builder, subject, predicate, item, path, context, prefixes);
            }
        }
        Value::Map(map) => {
            for (key, entry) in map {
                let nested = format!("{predicate}.{}", rdf_iri_escape(key));
                rdf_value(builder, subject, &nested, entry, path, context, prefixes);
            }
        }
        Value::Reference(id) => builder.add(
            subject.to_string(),
            predicate.to_string(),
            format!("<#{}>", rdf_iri_escape(id)),
        ),
        Value::Expression(text) => builder.add(
            subject.to_string(),
            predicate.to_string(),
            format!("\"{}\"", rdf_literal_escape(&format!("= {text}"))),
        ),
        Value::Temporal(temporal) => builder.add(
            subject.to_string(),
            predicate.to_string(),
            format!("\"{}\"", rdf_literal_escape(&temporal.render())),
        ),
        Value::Interval(interval) => builder.add(
            subject.to_string(),
            predicate.to_string(),
            format!("\"{}\"", rdf_literal_escape(&interval.render())),
        ),
        Value::Version(version) => builder.add(
            subject.to_string(),
            predicate.to_string(),
            format!("\"{}\"", rdf_literal_escape(&version.render())),
        ),
        Value::Formula(formula) => builder.add(
            subject.to_string(),
            predicate.to_string(),
            format!("\"{}\"", rdf_literal_escape(&formula.render())),
        ),
        Value::Node(child) => {
            let child_path = child_path(path, child);
            let child_subject = rdf_subject(child, &child_path);
            builder.add(
                subject.to_string(),
                predicate.to_string(),
                format!("<{}>", rdf_iri_escape(&child_subject)),
            );
            rdf_collect(builder, child, &child_path, context, prefixes);
        }
    }
}

/// The namespace base and class IRI of a node's type.
fn rdf_type(
    node: &Node,
    context: &BTreeMap<String, String>,
    prefixes: &BTreeMap<String, String>,
) -> (String, String) {
    let type_value = &node.type_value;
    if let Some((model, class_path)) = type_value.split_once('.') {
        let prefix = prefixes
            .get(model)
            .cloned()
            .unwrap_or_else(|| model.to_string());
        let namespace = context
            .get(&prefix)
            .cloned()
            .unwrap_or_else(|| format!("{DEFAULT_NAMESPACE_BASE}{model}#"));
        let iri = format!("{namespace}{class_path}");
        return (namespace, iri);
    }
    let namespace = format!("{DEFAULT_NAMESPACE_BASE}{type_value}#");
    let iri = format!("{namespace}{type_value}");
    (namespace, iri)
}

fn rdf_subject(node: &Node, path: &str) -> String {
    match &node.id {
        Some(id) => format!("#{}", rdf_iri_escape(id)),
        None => format!("urn:selagraph:{}", rdf_iri_escape(path)),
    }
}

/// Escape text for a Turtle literal string.
fn rdf_literal_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other if (other as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04X}", other as u32));
            }
            other => out.push(other),
        }
    }
    out
}

/// Percent-encode an IRI so it is a safe Turtle IRI reference, preserving the
/// characters an IRI may carry directly.
fn rdf_iri_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_ascii_alphanumeric()
            || matches!(
                character,
                '-' | '.'
                    | '_'
                    | '~'
                    | ':'
                    | '/'
                    | '?'
                    | '#'
                    | '@'
                    | '!'
                    | '$'
                    | '&'
                    | '\''
                    | '('
                    | ')'
                    | '*'
                    | '+'
                    | ','
                    | ';'
                    | '='
                    | '%'
                    | '['
                    | ']'
            )
        {
            out.push(character);
        } else {
            let mut buffer = [0u8; 4];
            for byte in character.encode_utf8(&mut buffer).as_bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

// --- formulas ----------------------------------------------------------------

/// Project a document's formulas to MathML (Extension 3, *A formula
/// projection*; R4, *Mathematics and units*: `math.formula → mathml`).
///
/// Every `math.formula` node of the graph is rendered in graph order through
/// the Extension 6 formula model (`crate::algebra::Formula`) in the surface
/// its `surface` slot declares (AsciiMath by default); formulas are separated
/// by newlines. A document with no formula has an empty output. The output is
/// deterministic.
pub fn to_mathml(document: &Document) -> String {
    formula_projection(document, "mathml")
}

/// Project a document's formulas to LaTeX (R4, *Mathematics and units*:
/// `math.formula → latex`), the same formulas as [`to_mathml`], separated by
/// newlines.
pub fn to_latex(document: &Document) -> String {
    formula_projection(document, "latex")
}

/// Project a document's formulas to OMML (R4, *Mathematics and units*:
/// `math.formula → omml`), the same formulas as [`to_mathml`], separated by
/// newlines.
pub fn to_omml(document: &Document) -> String {
    formula_projection(document, "omml")
}

/// Project a document's formulas to OpenMath (R4, *Mathematics and units*:
/// `math.formula → openmath`), the same formulas as [`to_mathml`], separated
/// by newlines.
pub fn to_openmath(document: &Document) -> String {
    formula_projection(document, "openmath")
}

/// Project a document's `chem.substance` nodes to Chemical Markup Language
/// (R4, *Mathematics and units*: `chem.substance → cml`): one `<molecule>`
/// per substance inside a `<cml>` document, in graph order.
pub fn to_cml(document: &Document) -> String {
    cml::to_cml(document)
}

/// Project a document's `glossarist.concept` nodes to a SKOS RDF/XML graph
/// (R4, *Documents and values*: `glossarist.concept → skos`): one
/// `skos:Concept` per concept, in graph order.
pub fn to_skos(document: &Document) -> String {
    skos::to_skos(document)
}

/// Project a document to Relaton XML (R4, *Documents and values*:
/// `document.document → rxl`): its bibliographic record (the `bibdata` node,
/// or the first `relaton.bibliographic-item` node) as a `<bibdata>` element,
/// or several records wrapped in a `<relaton-collection>`.
pub fn to_rxl(document: &Document) -> String {
    rxl::to_rxl(document)
}

/// Whether a node is a diagram node (Extension 2, *Mermaid and PlantUML*;
/// Extension 9, *Diagrams*).
fn is_diagram_node(node: &Node) -> bool {
    crate::algebra::diagram::is_diagram_node(node)
}

/// Whether a node is a geospatial feature of the GML model (R4, *Diagrams and
/// visual*: `gml.feature → gml`).
fn is_gml_feature_node(node: &Node) -> bool {
    node.type_value == "gml.feature"
        || (node.type_value.starts_with("gml.") && type_segment(&node.type_value) == "feature")
}

fn diagram_parse_diagnostic(
    node: &Node,
    error: &crate::algebra::diagram::DiagramError,
) -> Diagnostic {
    Diagnostic {
        constraint: Some(format!(
            "{}.surface: enum({})",
            node.type_value,
            crate::algebra::diagram::DIAGRAM_SURFACES.join(", ")
        )),
        suggestion: Some(format!(
            "Write the diagram in the {} surface.",
            crate::algebra::diagram::DIAGRAM_SURFACES.join(" or ")
        )),
        code: "SG-Surface-001".to_string(),
        path: String::new(),
        slot: Some("surface".to_string()),
        value: crate::algebra::diagram::diagram_surface(node),
        message: format!("the diagram surface cannot parse its text: {error}"),
        span: node.slot_span("surface").or(node.span),
    }
}

/// Render every diagram node of `document` through the diagram model to
/// `target` (`mermaid` or `plantuml`), separated by newlines.
fn diagram_projection(document: &Document, target: &str) -> Result<String, Vec<Diagnostic>> {
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    let mut rendered = Vec::new();
    for node in nodes {
        if !is_diagram_node(node) {
            continue;
        }
        let Some(surface) = crate::algebra::diagram::diagram_surface(node) else {
            continue;
        };
        let source = crate::algebra::diagram::diagram_source(node);
        let diagram = crate::algebra::diagram::Diagram::parse(&surface, &source)
            .map_err(|error| vec![diagram_parse_diagnostic(node, &error)])?;
        let text = diagram
            .render(target)
            .map_err(|error| vec![diagram_parse_diagnostic(node, &error)])?;
        rendered.push(text);
    }
    Ok(rendered.join("\n"))
}

/// Project every diagram node of a document to Mermaid source (R4,
/// *Diagrams and visual*: `diagram (Mermaid) → mermaid`): each diagram is read
/// through the diagram model — so a PlantUML diagram converts to Mermaid and a
/// Mermaid diagram round-trips — and the outputs are separated by newlines.
pub fn to_mermaid(document: &Document) -> String {
    diagram_projection(document, "mermaid").unwrap_or_default()
}

/// Project every diagram node of a document to PlantUML source (R4,
/// *Diagrams and visual*: `diagram (PlantUML) → plantuml`), as [`to_mermaid`].
pub fn to_plantuml(document: &Document) -> String {
    diagram_projection(document, "plantuml").unwrap_or_default()
}

/// The diagram nodes of a document parsed through the diagram model, in
/// graph order. A node whose surface does not parse is skipped here: the
/// projection pipeline reports it as `SG-Surface-001` before rendering.
fn diagram_models(document: &Document) -> Vec<crate::algebra::diagram::Diagram> {
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    let mut diagrams = Vec::new();
    for node in nodes {
        if !is_diagram_node(node) {
            continue;
        }
        let Some(surface) = crate::algebra::diagram::diagram_surface(node) else {
            continue;
        };
        let source = crate::algebra::diagram::diagram_source(node);
        if let Ok(diagram) = crate::algebra::diagram::Diagram::parse(&surface, &source) {
            diagrams.push(diagram);
        }
    }
    diagrams
}

/// Project every diagram node of a document to a PostScript 3 document (R4,
/// *Diagrams and visual*: the visual target `ps`): one page per diagram, laid
/// out by the diagram model. The target carries diagram nodes only; every
/// other node is reported in the loss report. A document with no diagram node
/// produces one empty page.
pub fn to_diagram_ps(document: &Document) -> String {
    let diagrams = diagram_models(document);
    let refs: Vec<&crate::algebra::diagram::Diagram> = diagrams.iter().collect();
    crate::algebra::diagram_render::render_ps_document(&refs)
}

/// Project every diagram node of a document to a PNG image (R4, *Diagrams and
/// visual*: the visual target `png`): the diagram layouts stacked in one
/// truecolour image. The target carries diagram nodes only; every other node
/// is reported in the loss report. A document with no diagram node produces a
/// blank white canvas.
pub fn to_diagram_png(document: &Document) -> Vec<u8> {
    let diagrams = diagram_models(document);
    let refs: Vec<&crate::algebra::diagram::Diagram> = diagrams.iter().collect();
    crate::algebra::diagram_render::render_png_document(&refs)
}

fn gml_name(name: &str) -> String {
    let mut out = String::new();
    for character in name.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.') {
            out.push(character);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "value".to_string()
    } else if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("_{out}")
    } else {
        out
    }
}

fn write_gml_value(out: &mut String, indent: usize, name: &str, value: &Value) {
    let pad = "  ".repeat(indent);
    let name = gml_name(name);
    match value {
        Value::Node(child) => write_gml_node(out, indent, child),
        Value::List(items) => {
            for item in items {
                write_gml_value(out, indent, &name, item);
            }
        }
        Value::Map(map) => {
            out.push_str(&format!("{pad}<gml:{name}>\n"));
            for (key, item) in map {
                write_gml_value(out, indent + 1, key, item);
            }
            out.push_str(&format!("{pad}</gml:{name}>\n"));
        }
        Value::Localized(localized) => {
            for (locale, text) in localized {
                out.push_str(&format!(
                    "{pad}<gml:{name} xml:lang=\"{}\">{}</gml:{name}>\n",
                    xml_text(locale),
                    xml_text(text)
                ));
            }
        }
        other => {
            out.push_str(&format!(
                "{pad}<gml:{name}>{}</gml:{name}>\n",
                xml_text(&value_inline(other))
            ));
        }
    }
}

fn write_gml_node(out: &mut String, indent: usize, node: &Node) {
    let pad = "  ".repeat(indent);
    let tag = gml_name(type_segment(&node.type_value));
    match &node.id {
        Some(id) => out.push_str(&format!("{pad}<gml:{tag} gml:id=\"{}\">\n", xml_text(id))),
        None => out.push_str(&format!("{pad}<gml:{tag}>\n")),
    }
    if let Some(name) = node.slots.get("name") {
        out.push_str(&format!(
            "{pad}  <gml:name>{}</gml:name>\n",
            xml_text(&value_inline(name))
        ));
    }
    for (slot, value) in &node.slots {
        if matches!(slot.as_str(), "name" | "surface") {
            continue;
        }
        write_gml_value(out, indent + 1, slot, value);
    }
    for value in &node.content {
        match value {
            Value::Node(child) => write_gml_node(out, indent + 1, child),
            Value::Text(text) if !text.trim().is_empty() => {
                out.push_str(&format!(
                    "{pad}  <gml:description>{}</gml:description>\n",
                    xml_text(text.trim())
                ));
            }
            other => {
                let text = value_inline(other);
                if !text.trim().is_empty() {
                    out.push_str(&format!(
                        "{pad}  <gml:description>{}</gml:description>\n",
                        xml_text(text.trim())
                    ));
                }
            }
        }
    }
    out.push_str(&format!("{pad}</gml:{tag}>\n"));
}

/// Project the `gml.feature` nodes of a document to GML 3.2 (R4, *Diagrams and
/// visual*: `gml.feature → gml`): a `gml:FeatureCollection` with one
/// `gml:featureMember` per feature, its slots written as child elements and
/// its child geometry nodes nested. A document with no GML feature has an
/// empty output.
pub fn to_gml(document: &Document) -> String {
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    let features: Vec<&Node> = nodes
        .into_iter()
        .filter(|node| is_gml_feature_node(node))
        .collect();
    if features.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<gml:FeatureCollection xmlns:gml=\"http://www.opengis.net/gml/3.2\">\n",
    );
    for feature in features {
        out.push_str("  <gml:featureMember>\n");
        write_gml_node(&mut out, 2, feature);
        out.push_str("  </gml:featureMember>\n");
    }
    out.push_str("</gml:FeatureCollection>\n");
    out
}

/// Whether a node is a formula node: `math.formula`, or any node whose type
/// leaf is `formula`.
fn is_formula_node(node: &Node) -> bool {
    node.type_value == "math.formula" || type_segment(&node.type_value) == "formula"
}

/// Whether a node is a chemistry substance: `chem.substance`, or any node
/// whose type leaf is `substance`.
fn is_substance_node(node: &Node) -> bool {
    node.type_value == "chem.substance" || type_segment(&node.type_value) == "substance"
}

/// Whether a node is a terminology concept: `glossarist.concept`, or any node
/// whose type leaf is `concept`.
fn is_concept_node(node: &Node) -> bool {
    node.type_value == "glossarist.concept" || type_segment(&node.type_value) == "concept"
}

/// Whether a node is a bibliographic record: `relaton.bibliographic-item`, or
/// any node whose type leaf is `bibliographic-item` or `bibdata`.
fn is_bibliographic_node(node: &Node) -> bool {
    node.type_value == "relaton.bibliographic-item"
        || matches!(
            type_segment(&node.type_value),
            "bibliographic-item" | "bibdata"
        )
}

fn formula_projection(document: &Document, target: &str) -> String {
    let mut sources = Vec::new();
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    for node in nodes {
        if is_formula_node(node) {
            let surface = match node.slots.get("surface") {
                Some(Value::Text(surface)) => surface.trim().to_string(),
                _ => "asciimath".to_string(),
            };
            let text = formula_source(node);
            if !text.is_empty() {
                sources.push(math::render(&surface, &text, target).unwrap_or(text));
            }
        }
    }
    collect_formula_values(&document.root, target, &mut sources);
    sources.join("\n")
}

/// Collect the rendered formula values (Extension 6 `Value::Formula`) of the
/// graph in graph order.
fn collect_formula_values(node: &Node, target: &str, out: &mut Vec<String>) {
    for value in node.slots.values() {
        collect_formula_value(value, target, out);
    }
    for value in &node.content {
        collect_formula_value(value, target, out);
    }
}

fn collect_formula_value(value: &Value, target: &str, out: &mut Vec<String>) {
    match value {
        Value::Formula(formula) => {
            if let Some(rendered) = formula.render_to(target) {
                out.push(rendered);
            }
        }
        Value::Node(child) => collect_formula_values(child, target, out),
        Value::List(items) => {
            for item in items {
                collect_formula_value(item, target, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_formula_value(item, target, out);
            }
        }
        _ => {}
    }
}

fn formula_source(node: &Node) -> String {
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
    if !text.is_empty() {
        return text;
    }
    for key in ["body", "expression", "source"] {
        if let Some(text) = node
            .slots
            .get(key)
            .and_then(|value| match value {
                Value::Text(text) => Some(text.trim()),
                _ => None,
            })
            .filter(|text| !text.is_empty())
        {
            return text.to_string();
        }
    }
    String::new()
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
        Value::Temporal(temporal) => Json::String(temporal.render()),
        Value::Interval(interval) => Json::String(interval.render()),
        Value::Version(version) => Json::String(version.render()),
        Value::Formula(formula) => Json::String(formula.render()),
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
        Value::Temporal(temporal) => temporal.render(),
        Value::Interval(interval) => interval.render(),
        Value::Version(version) => version.render(),
        Value::Formula(formula) => formula.render(),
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
        Value::Temporal(temporal) => {
            out.push_str(&format!(
                "{pad}<temporal>{}</temporal>\n",
                xml_text(&temporal.render())
            ));
        }
        Value::Interval(interval) => {
            out.push_str(&format!(
                "{pad}<interval>{}</interval>\n",
                xml_text(&interval.render())
            ));
        }
        Value::Version(version) => {
            out.push_str(&format!(
                "{pad}<version>{}</version>\n",
                xml_text(&version.render())
            ));
        }
        Value::Formula(formula) => {
            out.push_str(&format!(
                "{pad}<formula>{}</formula>\n",
                xml_text(&formula.render())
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

/// The text of a scalar value: a text, number, quantity, localized value
/// (its first entry), temporal, interval, version, formula or boolean.
/// `None` for a compound value (a list, map, node, reference or nil) or an
/// empty text.
pub(crate) fn scalar_text(value: &Value) -> Option<String> {
    let text = match value {
        Value::Text(text) => text.trim().to_string(),
        Value::Number(number) => {
            if number.is_finite()
                && number.fract() == 0.0
                && number.abs() <= 9_007_199_254_740_992.0
            {
                format!("{}", *number as i64)
            } else {
                format!("{number}")
            }
        }
        Value::Quantity(quantity) => quantity.render(),
        Value::Localized(map) => map.values().next().cloned().unwrap_or_default(),
        Value::Temporal(temporal) => temporal.render(),
        Value::Interval(interval) => interval.render(),
        Value::Version(version) => version.render(),
        Value::Formula(formula) => formula.render(),
        Value::Boolean(flag) => flag.to_string(),
        _ => return None,
    };
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// The language of a node: its locale tag, or its `locale`, `language` or
/// `lang` slot.
pub(crate) fn node_language(node: &Node) -> Option<String> {
    if let Some(locale) = node
        .locale
        .as_ref()
        .map(|locale| locale.trim())
        .filter(|locale| !locale.is_empty())
    {
        return Some(locale.to_string());
    }
    for key in ["locale", "language", "lang"] {
        if let Some(text) = node.slots.get(key).and_then(scalar_text) {
            return Some(text);
        }
    }
    None
}

/// The text of a node: its text content, or its `text`, `content` or `title`
/// slot.
pub(crate) fn node_text(node: &Node) -> String {
    let content = node
        .content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !content.is_empty() {
        return content;
    }
    for key in ["text", "content", "title"] {
        if let Some(text) = node.slots.get(key).and_then(scalar_text) {
            if !text.is_empty() {
                return text;
            }
        }
    }
    String::new()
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
        | Value::Expression(_)
        | Value::Temporal(_)
        | Value::Interval(_)
        | Value::Version(_)
        | Value::Formula(_) => {}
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

/// The text writer's state: the numbering pass and, when a source map is
/// requested, the map being recorded.
struct TextRender<'a> {
    numbering: &'a numbering::Numbering,
    map: Option<MapBuilder>,
}

/// Whether a node is an annotation marker node (`annotation.marker`,
/// `cham.marker` or a domain profile's `*.marker`).
fn is_annotation_marker_node(node: &Node) -> bool {
    let leaf = type_segment(&node.type_value);
    leaf == "marker"
        && (node.type_value.starts_with("annotation.")
            || node.type_value.starts_with("cham.")
            || node.slots.contains_key("target")
            || node.slots.contains_key("text"))
}

/// Whether a node is an annotation entry or annotation node
/// (`annotation.entry`, `cham.annotation`, and a profile's `*.annotation`).
fn is_annotation_entry_node(node: &Node) -> bool {
    let leaf = type_segment(&node.type_value);
    let module = node
        .type_value
        .split_once('.')
        .map(|(m, _)| m)
        .unwrap_or("");
    (leaf == "entry" || leaf == "annotation")
        && (matches!(module, "annotation" | "cham") || node.slots.contains_key("kind"))
}

fn annotation_marker_parts(node: &Node) -> (String, String) {
    let target = match node.slots.get("target") {
        Some(Value::Text(text)) => text.clone(),
        _ => node
            .id
            .as_deref()
            .map(|id| match id.strip_prefix('m') {
                Some(rest)
                    if !rest.is_empty()
                        && rest.chars().all(|character| character.is_ascii_digit()) =>
                {
                    rest.to_string()
                }
                _ => id.to_string(),
            })
            .unwrap_or_default(),
    };
    let text = match node.slots.get("text") {
        Some(Value::Text(text)) => text.clone(),
        _ => node
            .content
            .iter()
            .find_map(|value| match value {
                Value::Text(text) => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default(),
    };
    (target, text)
}

fn annotation_entry_parts(node: &Node) -> (String, String, String) {
    let kind = match node.slots.get("kind") {
        Some(Value::Text(text)) => text.clone(),
        _ => String::new(),
    };
    let target = match node.slots.get("target") {
        Some(Value::Text(text)) => text.clone(),
        Some(Value::Reference(id)) => format!("#{id}"),
        _ => String::new(),
    };
    let text = match node.slots.get("text") {
        Some(Value::Text(text)) => text.clone(),
        _ => match node.slots.get("parameters") {
            Some(value) => value_inline(value),
            None => node
                .content
                .iter()
                .find_map(|value| match value {
                    Value::Text(text) => Some(text.clone()),
                    _ => None,
                })
                .unwrap_or_default(),
        },
    };
    (target, kind, text)
}

impl<'a> TextRender<'a> {
    fn push_text(
        &mut self,
        kind: &'static str,
        path: &str,
        span: Option<Span>,
        start: usize,
        end: usize,
    ) {
        if let Some(map) = &mut self.map {
            map.push_text(kind, path, span, start, end);
        }
    }

    fn write_node(&mut self, out: &mut StreamOut, node: &Node, indent: usize, path: &str) {
        // The node's lines are one chunk of a streaming projection: the
        // node's own lines, then the chunks of its children.
        out.begin_node(path, node.span.or(node.type_span));
        let pad = "  ".repeat(indent);
        let start = out.len();
        if is_annotation_marker_node(node) {
            let (target, text) = annotation_marker_parts(node);
            out.push_str(&format!("{pad}marker {target}: {text}\n"));
            self.push_text("node", path, node.span.or(node.type_span), start, out.len());
            out.end_node();
            return;
        }
        if is_annotation_entry_node(node) {
            let (target, kind, text) = annotation_entry_parts(node);
            if text.is_empty() {
                out.push_str(&format!("{pad}annotation {kind} -> {target}\n"));
            } else {
                out.push_str(&format!("{pad}annotation {kind} -> {target}: {text}\n"));
            }
            self.push_text("node", path, node.span.or(node.type_span), start, out.len());
            out.end_node();
            return;
        }
        out.push_str(&format!("{pad}node {}\n", node.type_value));
        self.push_text(
            classify_node(node),
            path,
            node.span.or(node.type_span),
            start,
            out.len(),
        );
        if let Some(id) = &node.id {
            out.push_str(&format!("{pad}  id: {id}\n"));
        }
        if let Some(locale) = &node.locale {
            out.push_str(&format!("{pad}  locale: {locale}\n"));
        }
        if let Some(number) = self.numbering.number(node) {
            out.push_str(&format!("{pad}  number: {number}\n"));
        }
        if !node.slots.is_empty() {
            out.push_str(&format!("{pad}  slots:\n"));
            for (key, value) in &node.slots {
                let start = out.len();
                out.push_str(&format!("{pad}    {key}: {}\n", value_inline(value)));
                let slot_path = format!("{path}.{key}");
                self.push_text(
                    "slot",
                    &slot_path,
                    node.slot_spans.get(key).copied(),
                    start,
                    out.len(),
                );
            }
        }
        if !node.content.is_empty() {
            out.push_str(&format!("{pad}  content:\n"));
            let parent_kind = classify_node(node);
            for (index, value) in node.content.iter().enumerate() {
                let span = node.content_spans.get(index).copied().flatten();
                self.write_value(out, value, indent + 2, path, span, parent_kind);
            }
        }
        out.end_node();
    }

    fn write_value(
        &mut self,
        out: &mut StreamOut,
        value: &Value,
        indent: usize,
        path: &str,
        span: Option<Span>,
        parent_kind: &str,
    ) {
        let pad = "  ".repeat(indent);
        let kind = if parent_kind == "slot" {
            "slot"
        } else {
            content_kind(parent_kind)
        };
        match value {
            Value::Text(text) => {
                let resolved = numbering::resolve_inline_text(text, self.numbering);
                out.push_str(&format!("{pad}text: "));
                let value_start = out.len();
                out.push_str(&resolved);
                let value_end = out.len();
                out.push('\n');
                self.push_text(kind, path, span, value_start, value_end);
                if kind == "table-row" {
                    self.write_table_cells(out.as_str(), text, &resolved, path, span, value_start);
                }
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
                    self.write_value(out, item, indent + 1, path, None, parent_kind);
                }
            }
            Value::Map(map) => {
                out.push_str(&format!("{pad}map:\n"));
                for (key, value) in map {
                    out.push_str(&format!("{pad}  {key}: {}\n", value_inline(value)));
                }
            }
            Value::Reference(reference) => {
                let label = self.numbering.reference_label(reference, None, None, None);
                let start = out.len();
                out.push_str(&format!("{pad}reference: {label}\n"));
                self.push_text("reference", path, span, start, out.len());
            }
            Value::Expression(text) => out.push_str(&format!("{pad}expression: = {text}\n")),
            Value::Temporal(temporal) => {
                out.push_str(&format!("{pad}temporal: {}\n", temporal.render()));
            }
            Value::Interval(interval) => {
                out.push_str(&format!("{pad}interval: {}\n", interval.render()));
            }
            Value::Version(version) => {
                out.push_str(&format!("{pad}version: {}\n", version.render()));
            }
            Value::Formula(formula) => {
                out.push_str(&format!("{pad}formula: {}\n", formula.render()));
            }
            Value::Node(node) => {
                let child = child_path(path, node);
                if let Some(xref) = numbering::xref_parts(node) {
                    let label = self.numbering.reference_label(
                        xref.target,
                        xref.slot,
                        xref.locality,
                        xref.style,
                    );
                    let start = out.len();
                    out.push_str(&format!("{pad}reference: {label}\n"));
                    self.push_text(
                        "reference",
                        &child,
                        node.span.or(node.type_span),
                        start,
                        out.len(),
                    );
                } else {
                    self.write_node(out, node, indent, &child);
                }
            }
        }
    }

    /// Record the cell entries of a table row line: each cell's character
    /// range in the rendered row text maps to the cell's source span.
    fn write_table_cells(
        &mut self,
        out: &str,
        text: &str,
        resolved: &str,
        path: &str,
        row_span: Option<Span>,
        value_start: usize,
    ) {
        let mut cursor = 0usize;
        for cell in table_cells_with_spans(text, row_span) {
            if cell.char_len == 0 {
                continue;
            }
            let Some(cell_span) = cell.span else {
                continue;
            };
            let offset = if resolved == text {
                Some(cell.char_offset)
            } else {
                find_char_offset(resolved, &cell.text, cursor)
            };
            let Some(offset) = offset else {
                continue;
            };
            cursor = offset + cell.char_len;
            let start = value_start + char_to_byte(resolved, offset);
            let end = start + cell.text.len();
            if end > out.len() {
                continue;
            }
            if let Some(map) = &mut self.map {
                map.push_text("table-cell", path, Some(cell_span), start, end);
            }
        }
    }
}

/// The character offset of `needle` in `haystack`, searching from character
/// `from` on.
fn find_char_offset(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    let start_byte = char_to_byte(haystack, from);
    let byte = haystack[start_byte..].find(needle)? + start_byte;
    Some(haystack[..byte].chars().count())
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
    render_html(document, options.into(), false).0
}

/// Project a document's graph to HTML with explicit options together with its
/// source map: every rendered element — heading (section), paragraph, table,
/// table row, table cell, list, list item, code block, admonition, figure,
/// formula and generic node — is mapped to the source node, content value or
/// table cell it came from. The output is byte for byte the output of
/// [`to_html_with_options`].
fn to_html_with_options_and_map(
    document: &Document,
    options: impl Into<HtmlOptions>,
) -> (String, SourceMap) {
    let (html, map) = render_html(document, options.into(), true);
    let map = map
        .map(|map| map.finish_text("html", &html))
        .unwrap_or_else(|| SourceMap::new("html", Vec::new()));
    (html, map)
}

/// Render a document's graph to HTML, collecting its source map when
/// `with_map` is set.
fn render_html(
    document: &Document,
    options: HtmlOptions,
    with_map: bool,
) -> (String, Option<MapBuilder>) {
    let frame = html_frame(document, options);
    let mut out = StreamOut::buffered_with(frame.preamble.clone());
    let mut render = HtmlRender {
        numbering: &frame.numbering,
        highlight: frame.highlight,
        map: with_map.then(MapBuilder::default),
    };
    render.write_html_node(
        &mut out,
        &document.root,
        1,
        "document",
        &frame.document_locale,
    );
    out.push_str(&frame.closing);
    (out.into_text(), render.map)
}

/// The frame of an HTML document: the numbering pass, the effective options,
/// the bytes that precede the root node (doctype, head, table of contents
/// and the opening `<main>`) and the bytes that follow it.
struct HtmlFrame {
    numbering: numbering::Numbering,
    highlight: bool,
    document_locale: String,
    preamble: String,
    closing: String,
}

/// Compute the frame of the HTML projection of a document. The frame is
/// shared by the batch projection ([`render_html`]) and the streaming one.
fn html_frame(document: &Document, options: HtmlOptions) -> HtmlFrame {
    let presentation = numbering::presentation(document, "html");
    let numbering = numbering::Numbering::compute(&document.root, presentation.numbering);
    let effective = effective_html_options(document, &options);
    let document_locale = crate::parser::document_locale(&document.root);
    let language = locale_attrs(&document_locale);
    let title = document_title(&document.root, &document_locale);
    let mut out = StreamOut::buffered();
    out.push_str("<!DOCTYPE html>\n");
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
        let render = HtmlRender {
            numbering: &numbering,
            highlight: effective.highlight,
            map: None,
        };
        render.write_html_toc(&mut out, &document_locale);
    }
    out.push_str(&format!(
        "<main aria-label=\"{}\"{language}>\n",
        html_escape(&title)
    ));
    HtmlFrame {
        numbering,
        highlight: effective.highlight,
        document_locale,
        preamble: out.into_text(),
        closing: "</main>\n</body>\n</html>\n".to_string(),
    }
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
/// rendering, whether code blocks are highlighted and, when a source map is
/// requested, the map being recorded.
struct HtmlRender<'a> {
    numbering: &'a numbering::Numbering,
    highlight: bool,
    map: Option<MapBuilder>,
}

impl<'a> HtmlRender<'a> {
    fn push_text(
        &mut self,
        kind: &'static str,
        path: &str,
        span: Option<Span>,
        start: usize,
        end: usize,
    ) {
        if let Some(map) = &mut self.map {
            map.push_text(kind, path, span, start, end);
        }
    }

    fn open_text(
        &mut self,
        kind: &'static str,
        path: &str,
        span: Option<Span>,
        start: usize,
    ) -> Option<usize> {
        self.map
            .as_mut()
            .and_then(|map| map.open_text(kind, path, span, start))
    }

    fn close_text(&mut self, slot: Option<usize>, end: usize) {
        if let Some(map) = &mut self.map {
            map.close_text(slot, end);
        }
    }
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

    fn write_html_node(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        indent: usize,
        path: &str,
        parent_locale: &str,
    ) {
        // The element of a node surrounds its children: in a streaming
        // projection its opening bytes are a chunk before them and its
        // closing bytes a chunk after them, both under the node's path.
        out.begin_node(path, node.span.or(node.type_span));
        let locale = match node.locale.as_deref() {
            Some(locale) => locale,
            None => parent_locale,
        };
        let kind = type_segment(&node.type_value);
        if kind == "raw" {
            let start = out.len();
            write_html_raw(out, node);
            self.push_text("raw", path, node.span.or(node.type_span), start, out.len());
        } else if kind == "xref" {
            self.write_html_xref(out, node, indent, path, locale);
        } else if node.slots.contains_key("depth") {
            self.write_html_section(out, node, indent, path, locale);
        } else if kind == "table"
            || matches!(node.slots.get("format"), Some(Value::Text(format)) if format == "table")
        {
            self.write_html_table(out, node, indent, path, locale);
        } else if kind == "list" {
            self.write_html_list(out, node, indent, path, locale);
        } else if is_code_kind(kind) {
            self.write_html_code(out, node, indent, path, locale);
        } else if is_admonition_kind(kind) {
            self.write_html_admonition(out, node, indent, path, locale);
        } else if kind == "figure" {
            self.write_html_figure(out, node, indent, path, locale);
        } else if kind == "formula" {
            self.write_html_formula(out, node, indent, path, locale);
        } else if is_annotation_marker_node(node) {
            self.write_html_annotation_marker(out, node, indent, path, locale);
        } else if is_annotation_entry_node(node) {
            self.write_html_annotation(out, node, indent, path, locale);
        } else {
            let tag = if kind == "document" { "article" } else { "div" };
            self.write_html_generic(out, node, indent, tag, path, locale);
        }
        out.end_node();
    }

    /// A cross-reference placeholder node: a link to the target labelled with
    /// its resolved reference text.
    fn write_html_xref(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        indent: usize,
        path: &str,
        locale: &str,
    ) {
        let Some(xref) = numbering::xref_parts(node) else {
            return;
        };
        let label =
            self.numbering
                .reference_label(xref.target, xref.slot, xref.locality, xref.style);
        let pad = "  ".repeat(indent);
        let start = out.len();
        out.push_str(&format!(
            "{pad}<a class=\"xref\" href=\"#{}\"{}>{}</a>\n",
            html_escape(xref.target),
            locale_attrs(locale),
            html_escape(&label)
        ));
        self.push_text(
            "reference",
            path,
            node.span.or(node.type_span),
            start,
            out.len(),
        );
    }

    /// The table of contents at the start of the body: a `<nav>` holding a
    /// nested `<ol>` of links to the sections (selagraph/selagraph#70).
    fn write_html_toc(&self, out: &mut StreamOut, locale: &str) {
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
        out: &mut StreamOut,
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
fn write_html_raw(out: &mut StreamOut, node: &Node) {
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
    fn write_html_section(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        indent: usize,
        path: &str,
        locale: &str,
    ) {
        let pad = "  ".repeat(indent);
        let slot = self.open_text("heading", path, node.span.or(node.type_span), out.len());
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
        self.write_html_slots(out, node, &["title", "depth"], indent + 1, path, locale);
        self.write_html_content(out, node, indent + 1, path, locale);
        out.push_str(&format!("{pad}</section>\n"));
        self.close_text(slot, out.len());
    }
}

impl<'a> HtmlRender<'a> {
    fn write_html_table(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        indent: usize,
        path: &str,
        locale: &str,
    ) {
        let pad = "  ".repeat(indent);
        let inner = "  ".repeat(indent + 1);
        let slot = self.open_text("table", path, node.span.or(node.type_span), out.len());
        let title = localized_text(node.slots.get("title"), locale);
        let caption = match self.numbering.entry(node) {
            Some(entry) if entry.number.is_some() => Some(entry.caption("Table", title.as_deref())),
            _ => title,
        };
        let header_rows = match node.slots.get("header-rows") {
            Some(Value::Number(number)) => number.max(0.0) as usize,
            _ => 1,
        };
        let rows: Vec<(Vec<TableCell>, Option<Span>)> = node
            .content
            .iter()
            .enumerate()
            .filter_map(|(index, value)| match value {
                Value::Text(text) => {
                    let row_span = node.content_spans.get(index).copied().flatten();
                    let cells = table_cells_with_spans(text, row_span);
                    (!cells.is_empty()).then_some((cells, row_span))
                }
                _ => None,
            })
            .collect();
        let row_count = rows.len();
        let column_count = rows.iter().map(|(cells, _)| cells.len()).max().unwrap_or(0);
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
            for (cells, row_span) in &rows[..header_count] {
                self.write_html_row(out, cells, *row_span, true, indent, path, locale);
            }
            out.push_str(&format!("{inner}</thead>\n"));
        }
        if rows.len() > header_count {
            out.push_str(&format!("{inner}<tbody>\n"));
            for (cells, row_span) in &rows[header_count..] {
                self.write_html_row(out, cells, *row_span, false, indent, path, locale);
            }
            out.push_str(&format!("{inner}</tbody>\n"));
        }
        out.push_str(&format!("{pad}</table>\n"));
        self.close_text(slot, out.len());
        self.write_html_slots(
            out,
            node,
            &["title", "header-rows", "format", "summary"],
            indent,
            path,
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

impl<'a> HtmlRender<'a> {
    /// One table row: a `<tr>` of `<th>` cells when `header` is set, `<td>`
    /// cells otherwise.
    #[allow(clippy::too_many_arguments)]
    fn write_html_row(
        &mut self,
        out: &mut StreamOut,
        cells: &[TableCell],
        row_span: Option<Span>,
        header: bool,
        indent: usize,
        path: &str,
        locale: &str,
    ) {
        let inner = "  ".repeat(indent + 1);
        let cell_pad = "  ".repeat(indent + 3);
        let attrs = locale_attrs(locale);
        let row_slot = self.open_text("table-row", path, row_span, out.len());
        out.push_str(&format!("{inner}  <tr>\n"));
        for cell in cells {
            let start = out.len();
            if header {
                out.push_str(&format!(
                    "{cell_pad}<th scope=\"col\"{attrs}>{}</th>\n",
                    html_escape(&cell.text)
                ));
            } else {
                out.push_str(&format!(
                    "{cell_pad}<td{attrs}>{}</td>\n",
                    html_escape(&cell.text)
                ));
            }
            self.push_text("table-cell", path, cell.span.or(row_span), start, out.len());
        }
        out.push_str(&format!("{inner}  </tr>\n"));
        self.close_text(row_slot, out.len());
    }
}

impl<'a> HtmlRender<'a> {
    fn write_html_list(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        indent: usize,
        path: &str,
        locale: &str,
    ) {
        let pad = "  ".repeat(indent);
        let ordered = matches!(node.slots.get("ordered"), Some(Value::Boolean(true)));
        let tag = if ordered { "ol" } else { "ul" };
        let slot = self.open_text("list", path, node.span.or(node.type_span), out.len());
        out.push_str(&format!("{pad}<{tag}{}>\n", self.html_attrs(node, locale)));
        let attrs = locale_attrs(locale);
        for (index, value) in node.content.iter().enumerate() {
            let span = node
                .content_spans
                .get(index)
                .copied()
                .flatten()
                .or(node.span);
            match value {
                Value::Node(child) => {
                    let child_path = child_path(path, child);
                    let item =
                        self.open_text("list-item", &child_path, child.span.or(span), out.len());
                    out.push_str(&format!("{pad}  <li{attrs}>\n"));
                    self.write_html_node(out, child, indent + 2, &child_path, locale);
                    out.push_str(&format!("{pad}  </li>\n"));
                    self.close_text(item, out.len());
                }
                other => {
                    let start = out.len();
                    out.push_str(&format!("{pad}  <li{attrs}>"));
                    self.write_html_value(out, other, path, locale);
                    out.push_str("</li>\n");
                    self.push_text("list-item", path, span, start, out.len());
                }
            }
        }
        out.push_str(&format!("{pad}</{tag}>\n"));
        self.close_text(slot, out.len());
        self.write_html_slots(out, node, &["ordered"], indent, path, locale);
    }
}

fn is_code_kind(kind: &str) -> bool {
    matches!(
        kind,
        "code" | "verbatim" | "pseudocode" | "diagram" | "output"
    )
}

impl<'a> HtmlRender<'a> {
    fn write_html_code(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        indent: usize,
        path: &str,
        locale: &str,
    ) {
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
        let start = out.len();
        out.push_str(&format!("{pad}<pre{attrs}><code>{inner}</code></pre>\n"));
        self.push_text("code", path, node.span.or(node.type_span), start, out.len());
    }
}

fn is_admonition_kind(kind: &str) -> bool {
    matches!(
        kind,
        "note" | "warning" | "tip" | "important" | "caution" | "example"
    )
}

impl<'a> HtmlRender<'a> {
    fn write_html_admonition(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        indent: usize,
        path: &str,
        locale: &str,
    ) {
        let pad = "  ".repeat(indent);
        let kind = type_segment(&node.type_value);
        let slot = self.open_text("admonition", path, node.span.or(node.type_span), out.len());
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
        self.write_html_slots(out, node, &["title"], indent + 1, path, locale);
        self.write_html_content(out, node, indent + 1, path, locale);
        out.push_str(&format!("{pad}</aside>\n"));
        self.close_text(slot, out.len());
    }

    fn write_html_figure(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        indent: usize,
        path: &str,
        locale: &str,
    ) {
        let pad = "  ".repeat(indent);
        let slot = self.open_text("figure", path, node.span.or(node.type_span), out.len());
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
        self.write_html_slots(
            out,
            node,
            &["alt", "path", "title"],
            indent + 1,
            path,
            locale,
        );
        for value in &node.content {
            if let Value::Node(child) = value {
                let child_path = child_path(path, child);
                self.write_html_node(out, child, indent + 1, &child_path, locale);
            }
        }
        out.push_str(&format!("{pad}</figure>\n"));
        self.close_text(slot, out.len());
    }

    /// A formula node: a `<div class="formula">` carrying its number as
    /// `(n)` when numbering is on.
    fn write_html_formula(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        indent: usize,
        path: &str,
        locale: &str,
    ) {
        let pad = "  ".repeat(indent);
        let slot = self.open_text("formula", path, node.span.or(node.type_span), out.len());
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
        self.write_html_slots(out, node, &[], indent + 1, path, locale);
        self.write_html_content(out, node, indent + 1, path, locale);
        out.push_str(&format!("{pad}</div>\n"));
        self.close_text(slot, out.len());
    }

    fn write_html_annotation_marker(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        indent: usize,
        path: &str,
        locale: &str,
    ) {
        let pad = "  ".repeat(indent);
        let (target, text) = annotation_marker_parts(node);
        let start = out.len();
        out.push_str(&format!(
            "{pad}<span class=\"annotation-marker\" data-target=\"{}\"{}>{}</span>\n",
            html_escape(&target),
            locale_attrs(locale),
            html_escape(&text)
        ));
        self.push_text("node", path, node.span.or(node.type_span), start, out.len());
    }

    fn write_html_annotation(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        indent: usize,
        path: &str,
        locale: &str,
    ) {
        let pad = "  ".repeat(indent);
        let (target, kind, text) = annotation_entry_parts(node);
        let layer = match node.slots.get("layer") {
            Some(Value::Text(text)) => format!(" data-layer=\"{}\"", html_escape(text)),
            _ => String::new(),
        };
        let slot = self.open_text("node", path, node.span.or(node.type_span), out.len());
        out.push_str(&format!(
            "{pad}<aside class=\"annotation\" data-kind=\"{}\" data-target=\"{}\"{}{}>\n",
            html_escape(&kind),
            html_escape(&target),
            layer,
            locale_attrs(locale)
        ));
        if !text.is_empty() {
            out.push_str(&format!(
                "{pad}  <p{}>{}</p>\n",
                locale_attrs(locale),
                html_escape(&text)
            ));
        }
        self.write_html_slots(
            out,
            node,
            &["text", "kind", "target", "layer"],
            indent + 1,
            path,
            locale,
        );
        self.write_html_content(out, node, indent + 1, path, locale);
        out.push_str(&format!("{pad}</aside>\n"));
        self.close_text(slot, out.len());
    }

    fn write_html_generic(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        indent: usize,
        tag: &str,
        path: &str,
        locale: &str,
    ) {
        let pad = "  ".repeat(indent);
        let slot = self.open_text(
            classify_node(node),
            path,
            node.span.or(node.type_span),
            out.len(),
        );
        out.push_str(&format!("{pad}<{tag}{}>\n", self.html_attrs(node, locale)));
        self.write_html_slots(out, node, &[], indent + 1, path, locale);
        self.write_html_content(out, node, indent + 1, path, locale);
        out.push_str(&format!("{pad}</{tag}>\n"));
        self.close_text(slot, out.len());
    }

    /// The slots of a node the surrounding element did not consume, as a
    /// definition list.
    fn write_html_slots(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        consumed: &[&str],
        indent: usize,
        path: &str,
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
            let slot_path = format!("{path}.{key}");
            out.push_str(&format!("{pad}  <dd{attrs}>"));
            self.write_html_value(out, value, &slot_path, locale);
            out.push_str("</dd>\n");
        }
        out.push_str(&format!("{pad}</dl>\n"));
    }

    fn write_html_content(
        &mut self,
        out: &mut StreamOut,
        node: &Node,
        indent: usize,
        path: &str,
        locale: &str,
    ) {
        let pad = "  ".repeat(indent);
        let attrs = locale_attrs(locale);
        let parent_kind = classify_node(node);
        for (index, value) in node.content.iter().enumerate() {
            let span = node
                .content_spans
                .get(index)
                .copied()
                .flatten()
                .or(node.span);
            match value {
                Value::Node(child) => {
                    let child_path = child_path(path, child);
                    self.write_html_node(out, child, indent, &child_path, locale);
                }
                Value::Text(text) => {
                    let start = out.len();
                    let parts = numbering::inline_parts(text, self.numbering);
                    if parts.len() == 1 {
                        if let numbering::InlinePart::Text(text) = &parts[0] {
                            out.push_str(&format!("{pad}<p{attrs}>{}</p>\n", html_escape(text)));
                            self.push_text(content_kind(parent_kind), path, span, start, out.len());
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
                    self.push_text(content_kind(parent_kind), path, span, start, out.len());
                }
                Value::List(items) => {
                    let start = out.len();
                    out.push_str(&format!("{pad}<ul{attrs}>\n"));
                    for item in items {
                        out.push_str(&format!("{pad}  <li{attrs}>"));
                        self.write_html_value(out, item, path, locale);
                        out.push_str("</li>\n");
                    }
                    out.push_str(&format!("{pad}</ul>\n"));
                    self.push_text("list", path, span, start, out.len());
                }
                Value::Map(map) => {
                    let start = out.len();
                    out.push_str(&format!("{pad}<dl{attrs}>\n"));
                    for (key, value) in map {
                        out.push_str(&format!("{pad}  <dt{attrs}>{}</dt>\n", html_escape(key)));
                        out.push_str(&format!("{pad}  <dd{attrs}>"));
                        self.write_html_value(out, value, path, locale);
                        out.push_str("</dd>\n");
                    }
                    out.push_str(&format!("{pad}</dl>\n"));
                    self.push_text("map", path, span, start, out.len());
                }
                Value::Nil => {}
                other => {
                    let start = out.len();
                    out.push_str(&format!("{pad}<p{attrs}>"));
                    self.write_html_value(out, other, path, locale);
                    out.push_str("</p>\n");
                    self.push_text(content_kind(parent_kind), path, span, start, out.len());
                }
            }
        }
    }

    /// Write a slot or content value as HTML text: escaped scalars, a list as
    /// `<ul>`, a map as `<dl>`, a localized value as one `<span lang="…">`
    /// per locale, a reference as a link labelled with its resolved
    /// reference text and a nested node as its own element.
    fn write_html_value(&mut self, out: &mut StreamOut, value: &Value, path: &str, locale: &str) {
        let attrs = locale_attrs(locale);
        match value {
            Value::Text(text) => out.push_str(&html_escape(text)),
            Value::Number(number) => out.push_str(&html_escape(&number_text(*number))),
            Value::Quantity(quantity) => out.push_str(&html_escape(&quantity.render())),
            Value::Boolean(boolean) => out.push_str(if *boolean { "true" } else { "false" }),
            Value::Nil => {}
            Value::Localized(map) => {
                let mut first = true;
                for (tag, text) in map {
                    if !first {
                        out.push(' ');
                    }
                    first = false;
                    out.push_str(&format!(
                        "<span{}>{}</span>",
                        locale_attrs(tag),
                        html_escape(text)
                    ));
                }
            }
            Value::List(items) => {
                out.push_str(&format!("<ul{attrs}>"));
                for item in items {
                    out.push_str(&format!("<li{attrs}>"));
                    self.write_html_value(out, item, path, locale);
                    out.push_str("</li>");
                }
                out.push_str("</ul>");
            }
            Value::Map(map) => {
                out.push_str(&format!("<dl{attrs}>"));
                for (key, item) in map {
                    out.push_str(&format!("<dt{attrs}>{}</dt><dd{attrs}>", html_escape(key)));
                    self.write_html_value(out, item, path, locale);
                    out.push_str("</dd>");
                }
                out.push_str("</dl>");
            }
            Value::Reference(reference) => {
                let href = reference.split('.').next().unwrap_or(reference);
                let label = self.numbering.reference_label(reference, None, None, None);
                out.push_str(&format!(
                    "<a class=\"xref\" href=\"#{}\"{attrs}>{}</a>",
                    html_escape(href),
                    html_escape(&label)
                ));
            }
            Value::Expression(text) => {
                out.push_str(&format!("<code{attrs}>= {}</code>", html_escape(text)));
            }
            Value::Temporal(temporal) => out.push_str(&html_escape(&temporal.render())),
            Value::Interval(interval) => out.push_str(&html_escape(&interval.render())),
            Value::Version(version) => out.push_str(&html_escape(&version.render())),
            Value::Formula(formula) => out.push_str(&html_escape(&formula.render())),
            Value::Node(node) => {
                let child = child_path(path, node);
                if out.is_streaming() {
                    // A nested node is rendered on its own and trimmed as the
                    // batch renderer trims it; its chunks keep their nodes.
                    let events =
                        nested_html_events(self.numbering, self.highlight, node, &child, locale);
                    out.emit_events(events);
                    return;
                }
                let mut buffer = StreamOut::buffered();
                let mut nested = HtmlRender {
                    numbering: self.numbering,
                    highlight: self.highlight,
                    map: self.map.is_some().then(MapBuilder::default),
                };
                nested.write_html_node(&mut buffer, node, 0, &child, locale);
                let buffer = buffer.into_text();
                let trimmed = buffer.trim();
                if trimmed.is_empty() {
                    return;
                }
                let leading = buffer.len() - buffer.trim_start().len();
                let shift = out.len() as isize - leading as isize;
                out.push_str(trimmed);
                if let (Some(map), Some(nested_map)) = (&mut self.map, nested.map) {
                    map.append_shifted(nested_map, shift, out.len());
                }
            }
        }
    }
}

/// Render a nested node on its own for an inline slot or list item as the
/// events of a streaming projection, trimmed as the batch renderer trims the
/// node's buffer.
fn nested_html_events(
    numbering: &numbering::Numbering,
    highlight: bool,
    node: &Node,
    child: &str,
    locale: &str,
) -> Vec<StreamEvent> {
    let mut events = Vec::new();
    {
        let mut collect = |event| events.push(event);
        let mut buffer = StreamOut::streamed(&mut collect);
        let mut nested = HtmlRender {
            numbering,
            highlight,
            map: None,
        };
        nested.write_html_node(&mut buffer, node, 0, child, locale);
        buffer.finish();
    }
    trim_events(events)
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

/// A cell of a table row in a paged projection: its text and its source span.
#[derive(Debug, Clone)]
pub(crate) struct FlowCell {
    pub(crate) text: String,
    pub(crate) span: Option<Span>,
}

/// The source of a flow block: the kind of the rendered node, the node path
/// and the source span (for a source map).
#[derive(Debug, Clone)]
pub(crate) struct FlowSource {
    pub(crate) kind: &'static str,
    pub(crate) path: String,
    pub(crate) span: Option<Span>,
}

/// The accessibility structure role of a flow block
/// (selagraph/selagraph-rs#181): a table row with its table, row number and
/// header flag; a figure or a formula with its alternative text; or a
/// caption. The PDF projection emits PDF structure elements (`Table`, `TR`,
/// `TH`/`TD`, `Figure` `/Alt`, `Formula` `/Alt`, `Caption`) from the role;
/// the text and SVG projections ignore it.
#[derive(Debug, Clone, Default)]
pub(crate) enum FlowRole {
    #[default]
    None,
    TableRow {
        table: usize,
        header: bool,
    },
    Figure {
        alt: Option<String>,
    },
    Formula {
        alt: Option<String>,
    },
    TableCaption {
        table: usize,
    },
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
    TableRow(Vec<FlowCell>),
    /// A code-like block, its lines separated by newlines.
    Code(String),
}

/// A semantic block of the graph the page targets lay out: a heading, a
/// paragraph, a table row or a code block, with its page-flow declarations.
pub(crate) struct FlowBlock {
    pub(crate) kind: FlowKind,
    pub(crate) props: FlowProps,
    pub(crate) source: Option<FlowSource>,
    /// The locale in scope for the block's text, for font selectors and
    /// localized running text.
    pub(crate) locale: String,
    /// The accessibility structure role of the block (selagraph/selagraph-rs#181).
    pub(crate) role: FlowRole,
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
    path: &str,
) {
    let kind = type_segment(&node.type_value);
    if kind == "raw" {
        return;
    }
    let saved_locale = context.locale.clone();
    if let Some(locale) = &node.locale {
        context.locale = locale.clone();
    }
    let start = blocks.len();
    let orientation = node_orientation(node, inherited, context.rules);
    let is_table = kind == "table"
        || matches!(node.slots.get("format"), Some(Value::Text(format)) if format == "table");
    flow_node_body(node, kind, blocks, context, orientation, path);
    apply_node_flow(node, blocks, start, context, is_table);
    context.locale = saved_locale;
}

/// The flow context: the numbering pass and the document's page-flow rules.
pub(crate) struct FlowContext<'a> {
    pub(crate) numbering: &'a numbering::Numbering,
    pub(crate) rules: &'a pdf::FlowRules,
    /// The locale the document selects, for localized titles and alt text.
    pub(crate) locale: String,
    /// Whether diagram nodes are left out of the text flow because the target
    /// renders them as graphics (the `svg` document projection embeds the
    /// diagram model's SVG).
    pub(crate) skip_diagrams: bool,
    next_group: usize,
    next_table: usize,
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
            skip_diagrams: false,
            next_group: 0,
            next_table: 0,
        }
    }

    fn group(&mut self) -> usize {
        let group = self.next_group;
        self.next_group += 1;
        group
    }

    /// The identifier of the next table, for the table structure elements of
    /// the PDF projection.
    fn table(&mut self) -> usize {
        let table = self.next_table;
        self.next_table += 1;
        table
    }
}

fn push_flow(
    blocks: &mut Vec<FlowBlock>,
    kind: FlowKind,
    orientation: Option<FlowOrientation>,
    source: Option<FlowSource>,
    locale: &str,
) {
    blocks.push(FlowBlock {
        kind,
        props: FlowProps {
            orientation,
            ..FlowProps::default()
        },
        source,
        locale: locale.to_string(),
        role: FlowRole::None,
    });
}

/// Set the accessibility role of the block just pushed.
fn set_last_role(blocks: &mut [FlowBlock], role: FlowRole) {
    if let Some(block) = blocks.last_mut() {
        block.role = role;
    }
}

/// Set the accessibility role of the blocks from `start` whose role is still
/// unset (the figure or formula content blocks emitted after a caption).
fn set_role_from(blocks: &mut [FlowBlock], start: usize, role: FlowRole) {
    for block in blocks[start..].iter_mut() {
        if matches!(block.role, FlowRole::None) {
            block.role = role.clone();
        }
    }
}

/// The source of a flow block emitted for a node: the kind of the rendered
/// node, the node path and its source span.
fn node_source(node: &Node, kind: &'static str, path: &str) -> Option<FlowSource> {
    Some(FlowSource {
        kind,
        path: path.to_string(),
        span: node.span.or(node.type_span),
    })
}

/// The source of a flow block emitted for a content value.
fn content_source(kind: &'static str, path: &str, span: Option<Span>) -> Option<FlowSource> {
    Some(FlowSource {
        kind,
        path: path.to_string(),
        span,
    })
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
    path: &str,
) {
    let numbering = context.numbering;
    if context.skip_diagrams && is_diagram_node(node) {
        return;
    }
    let node_kind = classify_node(node);
    let source = node_source(node, node_kind, path);
    if let Some(xref) = numbering::xref_parts(node) {
        let label = numbering.reference_label(xref.target, xref.slot, xref.locality, xref.style);
        push_flow(
            blocks,
            FlowKind::Paragraph(label),
            orientation,
            source,
            &context.locale,
        );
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
                source.clone(),
                &context.locale,
            );
        }
        flow_value_blocks(node, blocks, context, orientation, path);
        return;
    }
    if kind == "table"
        || matches!(node.slots.get("format"), Some(Value::Text(format)) if format == "table")
    {
        let title = localized_text(node.slots.get("title"), &context.locale);
        let header_rows = match node.slots.get("header-rows") {
            Some(Value::Number(number)) => number.max(0.0) as usize,
            _ => 1,
        };
        let table = context.table();
        match numbering.entry(node) {
            Some(entry) if entry.number.is_some() => {
                push_flow(
                    blocks,
                    FlowKind::Paragraph(entry.caption("Table", title.as_deref())),
                    orientation,
                    source,
                    &context.locale,
                );
                set_last_role(blocks, FlowRole::TableCaption { table });
            }
            _ => {
                if let Some(title) = title {
                    push_flow(
                        blocks,
                        FlowKind::Paragraph(title),
                        orientation,
                        source,
                        &context.locale,
                    );
                    set_last_role(blocks, FlowRole::TableCaption { table });
                }
            }
        }
        let mut row = 0usize;
        for (index, value) in node.content.iter().enumerate() {
            let span = node.content_spans.get(index).copied().flatten();
            match value {
                Value::Text(text) => {
                    let cells = table_cells_with_spans(text, span);
                    if !cells.is_empty() {
                        let cells: Vec<FlowCell> = cells
                            .into_iter()
                            .map(|cell| FlowCell {
                                text: cell.text,
                                span: cell.span,
                            })
                            .collect();
                        push_flow(
                            blocks,
                            FlowKind::TableRow(cells),
                            orientation,
                            content_source("table-row", path, span.or(node.span)),
                            &context.locale,
                        );
                        set_last_role(
                            blocks,
                            FlowRole::TableRow {
                                table,
                                header: row < header_rows,
                            },
                        );
                        row += 1;
                    }
                }
                Value::Node(child) => {
                    let child_path = child_path(path, child);
                    flow_blocks(child, blocks, context, orientation, &child_path);
                }
                other => {
                    let text = value_inline(other);
                    if !text.trim().is_empty() {
                        push_flow(
                            blocks,
                            FlowKind::Paragraph(text),
                            orientation,
                            content_source("table", path, span.or(node.span)),
                            &context.locale,
                        );
                    }
                }
            }
        }
        return;
    }
    if kind == "figure" {
        let alt = localized_text(node.slots.get("alt"), &context.locale);
        let mut caption_block: Option<usize> = None;
        if let Some(entry) = numbering.entry(node) {
            if entry.number.is_some() {
                let title = localized_text(node.slots.get("title"), &context.locale);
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
                    source,
                    &context.locale,
                );
                set_last_role(blocks, FlowRole::Figure { alt: alt.clone() });
                caption_block = Some(blocks.len() - 1);
            }
        }
        let start = blocks.len();
        flow_value_blocks(node, blocks, context, orientation, path);
        if blocks.len() != start && caption_block.is_none() {
            // An unnumbered figure: its content blocks carry the Figure role
            // with the alternative text.
            set_role_from(blocks, start, FlowRole::Figure { alt });
        }
        return;
    }
    if kind == "formula" {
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
        if let Some(number) = numbering.number(node) {
            let label = if text.is_empty() {
                format!("Formula {number}")
            } else {
                format!("Formula {number}: {text}")
            };
            push_flow(
                blocks,
                FlowKind::Paragraph(label),
                orientation,
                source,
                &context.locale,
            );
            let alt = if text.is_empty() {
                None
            } else {
                Some(text.clone())
            };
            set_last_role(blocks, FlowRole::Formula { alt });
            return;
        }
        let start = blocks.len();
        flow_value_blocks(node, blocks, context, orientation, path);
        let alt = if text.is_empty() { None } else { Some(text) };
        set_role_from(blocks, start, FlowRole::Formula { alt });
        return;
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
            push_flow(
                blocks,
                FlowKind::Code(text),
                orientation,
                source,
                &context.locale,
            );
        }
        return;
    }
    if kind == "list" {
        for (index, value) in node.content.iter().enumerate() {
            let span = node
                .content_spans
                .get(index)
                .copied()
                .flatten()
                .or(node.span);
            match value {
                Value::Node(child) => {
                    let child_path = child_path(path, child);
                    flow_blocks(child, blocks, context, orientation, &child_path);
                }
                Value::Text(text) => {
                    if !text.trim().is_empty() {
                        push_flow(
                            blocks,
                            FlowKind::Paragraph(format!("- {}", text.trim())),
                            orientation,
                            content_source("list-item", path, span),
                            &context.locale,
                        );
                    }
                }
                other => {
                    let text = value_inline(other);
                    if !text.trim().is_empty() {
                        push_flow(
                            blocks,
                            FlowKind::Paragraph(text),
                            orientation,
                            content_source("list-item", path, span),
                            &context.locale,
                        );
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
                    content_source("admonition", path, node.slot_span("title")),
                    &context.locale,
                );
            }
        }
        flow_value_blocks(node, blocks, context, orientation, path);
        return;
    }
    flow_value_blocks(node, blocks, context, orientation, path);
}

fn flow_value_blocks(
    node: &Node,
    blocks: &mut Vec<FlowBlock>,
    context: &mut FlowContext<'_>,
    orientation: Option<FlowOrientation>,
    path: &str,
) {
    let numbering = context.numbering;
    let parent_kind = classify_node(node);
    for (index, value) in node.content.iter().enumerate() {
        let span = node
            .content_spans
            .get(index)
            .copied()
            .flatten()
            .or(node.span);
        match value {
            Value::Node(child) => {
                let child_path = child_path(path, child);
                flow_blocks(child, blocks, context, orientation, &child_path);
            }
            Value::Text(text) => {
                let text = numbering::resolve_inline_text(text, numbering);
                if !text.trim().is_empty() {
                    let source_span = if parent_kind == "figure" {
                        node.span.or(span)
                    } else {
                        span
                    };
                    push_flow(
                        blocks,
                        FlowKind::Paragraph(text),
                        orientation,
                        content_source(content_kind(parent_kind), path, source_span),
                        &context.locale,
                    );
                }
            }
            Value::List(items) => {
                if items.iter().all(|item| matches!(item, Value::Node(_))) {
                    for item in items {
                        if let Value::Node(child) = item {
                            let child_path = child_path(path, child);
                            flow_blocks(child, blocks, context, orientation, &child_path);
                        }
                    }
                } else {
                    let text = value_inline(value);
                    if !text.trim().is_empty() {
                        push_flow(
                            blocks,
                            FlowKind::Paragraph(text),
                            orientation,
                            content_source(content_kind(parent_kind), path, span),
                            &context.locale,
                        );
                    }
                }
            }
            Value::Reference(reference) => {
                let label = numbering.reference_label(reference, None, None, None);
                if !label.trim().is_empty() {
                    push_flow(
                        blocks,
                        FlowKind::Paragraph(label),
                        orientation,
                        content_source("reference", path, span),
                        &context.locale,
                    );
                }
            }
            Value::Nil => {}
            other => {
                let text = value_inline(other);
                if !text.trim().is_empty() {
                    push_flow(
                        blocks,
                        FlowKind::Paragraph(text),
                        orientation,
                        content_source(content_kind(parent_kind), path, span),
                        &context.locale,
                    );
                }
            }
        }
    }
}

/// The table-of-contents blocks at the start of a paged projection: a heading
/// followed by the numbered titles, one per line, indented by nesting level.
fn toc_flow_blocks(numbering: &numbering::Numbering, blocks: &mut Vec<FlowBlock>, locale: &str) {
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
        None,
        locale,
    );
    for entry in numbering.toc() {
        push_flow(
            blocks,
            FlowKind::Paragraph(format!("{}{}", "  ".repeat(entry.level), entry.label)),
            None,
            None,
            locale,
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

/// Report a directive of the document's `output { … }` for a target that no
/// projection serves as `SG-Unresolved-006` (Extension 3, *Output directives*
/// and *Unknown targets*; R3).
///
/// A target is served when the engine serves it (`TARGETS`), when a loaded
/// model declares a projection for it, or when it is a recognised directive
/// target name (`site`). The option groups and fields of the directive
/// itself (`numbering`, `toc`, `title`, `projection`) are not targets.
pub(crate) fn validate_output_targets(document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    let Some(output) = output_directive_value(&document.root) else {
        return;
    };
    let declared = declared_projection_targets(document);
    match output {
        Value::Node(node) => {
            for raw in output_directory_entries(node) {
                let key = raw.split('{').next().unwrap_or(&raw).trim();
                if key.is_empty() || output_option_key(key) || output_target_known(key, &declared) {
                    continue;
                }
                let span = node.slot_span(&raw).or(node.slot_span(key)).or(node.span);
                diagnostics.push(output_target_diagnostic(document, key, span));
            }
        }
        Value::Map(map) => {
            for (raw, value) in map {
                let key = raw.split('{').next().unwrap_or(raw).trim();
                if !matches!(value, Value::Node(_) | Value::List(_))
                    || key.is_empty()
                    || output_option_key(key)
                    || output_target_known(key, &declared)
                {
                    continue;
                }
                diagnostics.push(output_target_diagnostic(
                    document,
                    key,
                    document.root.slot_span("output"),
                ));
            }
        }
        _ => {}
    }
}

/// The document's `output` directive, where it declares one.
fn output_directive_value(root: &Node) -> Option<&Value> {
    if let Some(value @ Value::Node(_)) = root.slots.get("output") {
        return Some(value);
    }
    if let Some(value @ Value::Map(_)) = root.slots.get("output") {
        return Some(value);
    }
    root.content
        .iter()
        .find(|value| matches!(value, Value::Node(child) if child.type_value == "output"))
}

/// The target entries of the `output` directive: its group slots (a target
/// directive is a group) and its content group nodes, by name.
fn output_directory_entries(node: &Node) -> Vec<String> {
    let mut names = BTreeSet::new();
    for key in node.slots.keys() {
        names.insert(key.clone());
    }
    for value in &node.content {
        if let Value::Node(child) = value {
            let name = match child.slots.get("head") {
                Some(Value::Text(head)) => head
                    .split_whitespace()
                    .next()
                    .unwrap_or(head.as_str())
                    .to_string(),
                _ => child.type_value.clone(),
            };
            if !name.is_empty() && name != "head" {
                names.insert(name);
            }
        }
    }
    names.into_iter().collect()
}

fn output_option_key(key: &str) -> bool {
    matches!(key, "numbering" | "toc" | "title" | "projection")
}

fn output_target_known(target: &str, declared: &BTreeSet<String>) -> bool {
    target_spec(target).is_some() || target == "site" || declared.contains(target)
}

fn output_target_diagnostic(document: &Document, target: &str, span: Option<Span>) -> Diagnostic {
    let mut diagnostic = unknown_target_diagnostic(document, target);
    diagnostic.path = "document.output".to_string();
    diagnostic.slot = Some(target.to_string());
    diagnostic.span = span;
    diagnostic
}

/// Project a document's graph to a deterministic PDF document.
///
/// The graph is laid out on A4 pages (595 x 842 pt, or Letter 612 x 792 pt
/// when the document's `output { pdf { page-size: letter } }` directive asks
/// for it) with the font model's standard 14 faces: Helvetica for body text,
/// Helvetica-Bold for headings (sized by the heading level, the section depth
/// less one) and Courier for code, embedded as Type 3 font subsets with
/// `/ToUnicode` maps (selagraph/selagraph-rs#181). Paragraphs wrap to the page
/// width, table rows are their cells, and raw blocks are skipped.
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
/// The file is `%PDF-2.0` and is tagged for PDF/UA-2 structural conformance
/// (selagraph/selagraph-rs#150, #181): the catalog carries `/MarkInfo <<
/// /Marked true >>`, the `/StructTreeRoot` structure tree (a Document element
/// with `H1`–`H6`, `P`, `Caption`, `Figure`/`Formula` with `/Alt`, and
/// `Table`/`TR`/`TH`/`TD` table structure elements, marked-content
/// references and a `/ParentTree`), `/Lang`, `/ViewerPreferences <<
/// /DisplayDocTitle true >>` and an XMP metadata stream declaring
/// `pdfuaid:part` 2. Every block and table cell draw is a marked-content
/// sequence, fonts are embedded Type 3 subsets with `/ToUnicode` maps, and
/// running heads and page numbers are typed `/Artifact` pagination sequences.
/// The rest of the file is the page tree, one page and one content stream per
/// page, the info object, the outline objects, a cross-reference table with
/// the exact byte offset of every object, the trailer and `%%EOF`. Full
/// PDF/UA-2 validation runs in the external gate (`scripts/a11y-gate.py`);
/// see [`crate::a11y::PDF_UA_GAPS`].
pub fn to_pdf(document: &Document) -> Vec<u8> {
    pdf::to_pdf(document)
}

// --- EPUB -------------------------------------------------------------------

/// Project a document's graph to an accessible EPUB 3 package
/// (selagraph/selagraph-rs#150).
///
/// The package is a deterministic ZIP archive: the `mimetype` entry
/// (`application/epub+zip`), `META-INF/container.xml`, `EPUB/content.opf`
/// with the Dublin Core metadata and the EPUB Accessibility 1.1
/// `schema:accessMode`, `schema:accessModeSufficient`,
/// `schema:accessibilityFeature`, `schema:accessibilityHazard` and
/// `schema:accessibilitySummary` properties, `EPUB/nav.xhtml` (a navigation
/// document with `epub:type="toc"`) and `EPUB/content.xhtml` (the semantic
/// HTML projection made XML-well-formed). The HTML projection options (theme,
/// syntax highlighting) apply to the content document.
pub fn to_epub(document: &Document) -> Vec<u8> {
    epub::to_epub(document, HtmlOptions::default())
}

/// Project a document to an accessible EPUB 3 package with explicit HTML
/// options (see [`to_epub`]).
pub fn to_epub_with_options(document: &Document, options: impl Into<HtmlOptions>) -> Vec<u8> {
    epub::to_epub(document, options.into())
}

// --- SVG --------------------------------------------------------------------

struct SvgLine {
    text: String,
    kind: SvgKind,
    source: Option<FlowSource>,
    cells: Vec<FlowCell>,
}

enum SvgKind {
    Heading(usize),
    Body,
    Code,
}

fn svg_lines(blocks: &[FlowBlock]) -> Vec<SvgLine> {
    let mut lines = Vec::new();
    for block in blocks {
        let source = block.source.clone();
        match &block.kind {
            FlowKind::Heading { level, text, .. } => lines.push(SvgLine {
                text: text.clone(),
                kind: SvgKind::Heading(*level),
                source,
                cells: Vec::new(),
            }),
            FlowKind::Paragraph(text) => {
                for line in wrap_flow_text(text, 96) {
                    lines.push(SvgLine {
                        text: line,
                        kind: SvgKind::Body,
                        source: source.clone(),
                        cells: Vec::new(),
                    });
                }
            }
            FlowKind::TableRow(cells) => {
                let text = cells
                    .iter()
                    .map(|cell| cell.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" | ");
                let wrapped = wrap_flow_text(&text, 96);
                let single = wrapped.len() == 1;
                for line in wrapped {
                    lines.push(SvgLine {
                        text: line,
                        kind: SvgKind::Body,
                        source: source.clone(),
                        cells: if single { cells.clone() } else { Vec::new() },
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
                            source: source.clone(),
                            cells: Vec::new(),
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
/// monospace, and raw blocks are skipped. When the document declares
/// `output { svg { accessible: true } }` the root carries `role="img"`,
/// `aria-labelledby="svg-title svg-desc"` and `lang` / `xml:lang`, and a
/// `<title id="svg-title">` and `<desc id="svg-desc">` precede the content
/// (Extension 3, *Accessible projections*); without the directive the SVG
/// bytes are unchanged. Where the document numbers its
/// sections, figures, tables and formulas, their numbers prefix headings and
/// captions and cross-references resolve to their labels; where the
/// document's `output` directive sets `toc: true`, a table of contents listing
/// the numbered titles starts the document. Every text run is XML-escaped
/// (`&`, `<`, `>`, `"`), so the same graph produces the same SVG bytes.
pub fn to_svg(document: &Document) -> String {
    render_svg(document, false).0
}

/// Project a document's graph to SVG together with its source map: every
/// rendered line (heading, paragraph line, table row line and its cells, code
/// line) is mapped to the source node, content value or table cell it came
/// from. The output is byte for byte the output of [`to_svg`].
fn to_svg_with_map(document: &Document) -> (String, SourceMap) {
    let (svg, map) = render_svg(document, true);
    let map = map
        .map(|map| map.finish_text("svg", &svg))
        .unwrap_or_else(|| SourceMap::new("svg", Vec::new()));
    (svg, map)
}

/// Render a document's graph to SVG, collecting its source map when
/// `with_map` is set.
fn render_svg(document: &Document, with_map: bool) -> (String, Option<MapBuilder>) {
    const WIDTH: usize = 800;
    const LINE_HEIGHT: usize = 22;
    const MARGIN: usize = 24;
    let presentation = numbering::presentation(document, "svg");
    let numbering = numbering::Numbering::compute(&document.root, presentation.numbering);
    let locale = crate::parser::document_locale(&document.root);
    let mut blocks = Vec::new();
    if presentation.toc {
        toc_flow_blocks(&numbering, &mut blocks, &locale);
    }
    let rules = pdf::FlowRules::default();
    let mut context = FlowContext::new(&numbering, &rules, locale.clone());
    context.skip_diagrams = true;
    flow_blocks(&document.root, &mut blocks, &mut context, None, "document");
    let lines = svg_lines(&blocks);
    let diagrams = diagram_models(document);
    let diagram_gap = 16usize;
    let diagrams_height: usize = diagrams
        .iter()
        .map(|diagram| diagram.dimensions().1 + diagram_gap)
        .sum();
    let flow_height = MARGIN * 2 + lines.len() * LINE_HEIGHT;
    let height = (flow_height + diagrams_height).max(48);
    let mut map = with_map.then(MapBuilder::default);
    let accessible = numbering::svg_accessible(document);
    let mut out = if accessible {
        let title = document_title(&document.root, &locale);
        let heading_count = lines
            .iter()
            .filter(|line| matches!(line.kind, SvgKind::Heading(_)))
            .count();
        let description = if diagrams.is_empty() {
            format!(
                "{title} — {heading_count} heading(s), {} line(s).",
                lines.len()
            )
        } else {
            format!(
                "{title} — {heading_count} heading(s), {} line(s), {} diagram(s).",
                lines.len(),
                diagrams.len()
            )
        };
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\" viewBox=\"0 0 {WIDTH} {height}\" role=\"img\" aria-labelledby=\"svg-title svg-desc\" lang=\"{}\" xml:lang=\"{}\">\n<title id=\"svg-title\">{}</title>\n<desc id=\"svg-desc\">{}</desc>\n",
            html_escape(&locale),
            html_escape(&locale),
            html_escape(&title),
            html_escape(&description),
        )
    } else {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\" viewBox=\"0 0 {WIDTH} {height}\">\n"
        )
    };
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
        let line_start = out.len();
        out.push_str(&format!(
            "<text x=\"{MARGIN}\" y=\"{y}\" font-family=\"{family}\" font-size=\"{size}\""
        ));
        if let Some(weight) = weight {
            out.push_str(&format!(" font-weight=\"{weight}\""));
        }
        out.push_str(" fill=\"#000000\">");
        let text_start = out.len();
        out.push_str(&html_escape(&line.text));
        out.push_str("</text>\n");
        let Some(map) = &mut map else {
            continue;
        };
        let Some(source) = &line.source else {
            continue;
        };
        if line.text.is_empty() {
            continue;
        }
        map.push_text(
            source.kind,
            &source.path,
            source.span,
            line_start,
            out.len(),
        );
        let mut cursor = 0usize;
        for cell in &line.cells {
            if cell.text.is_empty() {
                continue;
            }
            let Some(offset) = find_char_offset(&line.text, &cell.text, cursor) else {
                continue;
            };
            cursor = offset + cell.text.chars().count();
            let byte_start = char_to_byte(&line.text, offset);
            let byte_end = byte_start + cell.text.len();
            let prefix = html_escape(&line.text[..byte_start]);
            let cell_text = html_escape(&line.text[byte_start..byte_end]);
            let cell_start = text_start + prefix.len();
            let cell_end = cell_start + cell_text.len();
            map.push_text(
                "table-cell",
                &source.path,
                cell.span.or(source.span),
                cell_start,
                cell_end,
            );
        }
    }
    let mut diagram_y = flow_height;
    for diagram in &diagrams {
        let (_, diagram_height) = diagram.dimensions();
        let svg = diagram.to_svg();
        let inner = svg
            .split_once('\n')
            .map(|(_, rest)| rest)
            .unwrap_or(&svg)
            .trim_end()
            .strip_suffix("</svg>")
            .unwrap_or("");
        out.push_str(&format!(
            "<g class=\"diagram\" transform=\"translate(0, {diagram_y})\">\n{inner}</g>\n"
        ));
        diagram_y += diagram_height + diagram_gap;
    }
    out.push_str("</svg>\n");
    (out, map)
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
/// `json`, `yaml`, `xml`, `toml`, `lml`, `rdf`, `html`, `pdf` and `svg`
/// carry the whole graph and report nothing.
/// `jsonld` reports the `@context` it writes once, on the root. `csv` reports
/// the content it has no column for and every compound slot value it writes
/// as compact JSON in one cell; `text` reports every compound slot value it
/// writes inline. The formula targets (`mathml`, `latex`, `omml`,
/// `openmath`), `cml`, `skos` and `rxl` carry only their nodes —
/// `math.formula` (and semantic formula values), `chem.substance`,
/// `glossarist.concept` and the bibliographic record (`bibdata` /
/// `relaton.bibliographic-item`) respectively — and report every other node
/// of the graph. An unknown target is the diagnostic `SG-Unresolved-006`, as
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
        "mathml" | "latex" | "omml" | "openmath" => selective_losses(
            document,
            &format!("the {target} projection carries only `math.formula` nodes"),
            is_formula_node,
            &mut losses,
        ),
        "cml" => selective_losses(
            document,
            "the cml projection carries only `chem.substance` nodes",
            is_substance_node,
            &mut losses,
        ),
        "skos" => selective_losses(
            document,
            "the skos projection carries only `glossarist.concept` nodes",
            is_concept_node,
            &mut losses,
        ),
        "rxl" => selective_losses(
            document,
            "the rxl projection carries only the bibliographic record",
            is_bibliographic_node,
            &mut losses,
        ),
        "niso-sts" => losses.extend(crate::interop::niso_sts::write(document).1),
        "jats" => losses.extend(crate::interop::jats::write(document).1),
        "dita" => losses.extend(crate::interop::dita::write(document).1),
        "s1000d" => losses.extend(crate::interop::s1000d::write(document).1),
        "iirds" => losses.extend(crate::interop::iirds::write(document).1),
        "aas-json" => losses.extend(crate::interop::aas::write(document).1),
        "linkml" => losses.extend(crate::interop::linkml::write(document).1),
        "shacl" => losses.extend(crate::interop::shacl::write(document).1),
        "owl" => losses.extend(crate::interop::owl::write(document).1),
        "xliff" => losses.extend(crate::interop::xliff::write(document).1),
        "mermaid" | "plantuml" | "png" | "ps" => selective_losses(
            document,
            &format!("the {target} projection carries only diagram nodes"),
            is_diagram_node,
            &mut losses,
        ),
        "gml" => selective_losses(
            document,
            "the gml projection carries only `gml.feature` nodes",
            is_gml_feature_node,
            &mut losses,
        ),
        _ => {}
    }
    Ok(losses)
}

/// Record a loss at every node of the graph the selective projection
/// `carries` does not accept.
fn selective_losses(
    document: &Document,
    reason: &str,
    carries: fn(&Node) -> bool,
    losses: &mut Vec<Loss>,
) {
    walk_nodes(&document.root, "document", &mut |node, path| {
        if !carries(node) {
            losses.push(Loss {
                path: path.to_string(),
                reason: reason.to_string(),
            });
        }
    });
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
    /// Whether this processor serves the target.
    pub served: bool,
    /// The diagnostic code of an unserved target (`SG-Unresolved-006`).
    pub diagnostic: Option<&'static str>,
    /// The documented reason an unserved target is not served.
    pub reason: Option<&'static str>,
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
                let served = TARGETS.contains(&projection.target.as_str());
                let reason = unsupported_target_reason(&projection.target);
                rows.push(MatrixRow {
                    type_value: class.type_value.clone(),
                    model: module.name.clone(),
                    projection: projection.name.clone(),
                    target: projection.target.clone(),
                    description: class.description.clone(),
                    served,
                    diagnostic: (!served).then_some("SG-Unresolved-006"),
                    reason: if served {
                        None
                    } else {
                        Some(reason.unwrap_or("the target is not served by this processor"))
                    },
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
        let err = project(&doc, "htmk").unwrap_err();
        assert_eq!(err.len(), 1);
        assert_eq!(err[0].code, "SG-Unresolved-006");
        assert_eq!(err[0].value.as_deref(), Some("htmk"));
        assert!(err[0].message.contains("htmk"));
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
    fn a_document_projects_to_toml_with_the_graph_object() {
        let document = scope_document();
        let toml = to_toml(&document);
        assert!(toml.contains("type = \"document\""), "{toml}");
        assert!(toml.contains("slots = {"), "{toml}");
        assert!(toml.contains("content = [{"), "{toml}");
        assert!(
            toml.contains("type = \"iso-standard.section.scope\""),
            "{toml}"
        );
        assert!(toml.contains("title = \"Scope\""), "{toml}");
        assert!(toml.contains("depth = 2.0"), "{toml}");
        assert!(toml.contains("\"Body.\""), "{toml}");
        assert_eq!(to_toml(&document), toml, "TOML is deterministic");
        assert_eq!(project(&document, "toml").unwrap(), toml.into_bytes());
    }

    #[test]
    fn toml_escapes_strings_and_writes_nil_as_empty_string() {
        let mut node = Node::new("demo.sample");
        node.id = Some("a\"b\\c".to_string());
        node.slots.insert(
            "note".to_string(),
            Value::Text("line 1\nline 2".to_string()),
        );
        node.slots.insert("empty".to_string(), Value::Nil);
        let document = Document {
            root: node,
            vocabulary: Vocabulary::default(),
        };
        let toml = to_toml(&document);
        assert!(toml.contains("id = \"a\\\"b\\\\c\""), "{toml}");
        assert!(toml.contains("note = \"line 1\\nline 2\""), "{toml}");
        assert!(toml.contains("empty = \"\""), "{toml}");
    }

    #[test]
    fn a_document_projects_to_lml_instance_text() {
        let document = scope_document();
        let lml = to_lml(&document);
        assert!(lml.starts_with("instance document {\n"), "{lml}");
        assert!(
            lml.contains("instance \"iso-standard.section.scope\" {"),
            "{lml}"
        );
        assert!(lml.contains("id = \"scope\""), "{lml}");
        assert!(lml.contains("title = \"Scope\""), "{lml}");
        assert!(lml.contains("content = \"Body.\""), "{lml}");
        assert_eq!(to_lml(&document), lml, "LML is deterministic");
        assert_eq!(project(&document, "lml").unwrap(), lml.into_bytes());
    }

    #[test]
    fn lml_instance_text_is_valid_lml_and_escapes_strings() {
        let document = scope_document();
        let lml = to_lml(&document);
        if let Err(error) = lutaml_rs::lml::parse_lml(&lml) {
            panic!("the LML projection parses: {error:?}\n{lml}");
        }
        let mut node = Node::new("demo.sample");
        node.id = Some("s\"1".to_string());
        node.slots
            .insert("note".to_string(), Value::Text("a \"b\"\nc".to_string()));
        node.slots.insert(
            "tags".to_string(),
            Value::List(vec![Value::Text("x".into())]),
        );
        let document = Document {
            root: node,
            vocabulary: Vocabulary::default(),
        };
        let lml = to_lml(&document);
        assert!(lml.contains("note = \"a \\\"b\\\"\\nc\""), "{lml}");
        assert!(lml.contains("tags = [\"x\"]"), "{lml}");
        assert!(lml.contains("instance demo.sample \"s\\\"1\" {"), "{lml}");
    }

    #[test]
    fn a_pubid_identifier_projects_to_a_urn() {
        let mut identifier = Node::new("pubid.iso");
        identifier
            .slots
            .insert("docnumber".to_string(), Value::Number(17301.0));
        identifier
            .slots
            .insert("partnumber".to_string(), Value::Number(1.0));
        identifier
            .slots
            .insert("edition".to_string(), Value::Number(2.0));
        identifier.slots.insert(
            "typed-stage".to_string(),
            Value::Text("stage-30".to_string()),
        );
        let mut root = Node::new("document");
        root.content.push(Value::Node(Box::new(identifier)));
        let document = Document {
            root,
            vocabulary: Vocabulary::default(),
        };
        assert_eq!(to_urn(&document), "urn:iso:std:iso:17301:-1:stage-30:ed-2");
        assert_eq!(
            String::from_utf8(project(&document, "urn").unwrap()).unwrap(),
            "urn:iso:std:iso:17301:-1:stage-30:ed-2"
        );
    }

    #[test]
    fn a_document_projects_to_rdf_turtle() {
        let document = scope_document();
        let rdf = to_rdf(&document);
        assert!(rdf.starts_with("@prefix rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .\n"));
        assert!(rdf.contains("@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .\n"));
        assert!(
            rdf.contains("@prefix iso-standard: <https://www.selagraph.org/ns/iso-standard#> ."),
            "{rdf}"
        );
        assert!(
            rdf.contains("<#scope> a <https://www.selagraph.org/ns/iso-standard#section.scope>"),
            "{rdf}"
        );
        assert!(
            rdf.contains("<https://www.selagraph.org/ns/iso-standard#title> \"Scope\""),
            "{rdf}"
        );
        assert!(rdf.contains("\"Body.\""), "{rdf}");
        assert_eq!(to_rdf(&document), rdf, "RDF is deterministic");
        assert_eq!(project(&document, "rdf").unwrap(), rdf.into_bytes());
    }

    fn formula_document() -> Document {
        crate::parser::parse(
            "{\ntype: math.formula\nsurface: asciimath\nid: eq-1\n\nt_90 = (0.5 (x - mu)^2) / sigma\n}\n",
        )
        .expect("the formula parses")
    }

    #[test]
    fn a_formula_projects_to_mathml_and_latex() {
        let document = formula_document();
        let mathml = to_mathml(&document);
        assert!(
            mathml.starts_with("<math xmlns=\"http://www.w3.org/1998/Math/MathML\">"),
            "{mathml}"
        );
        assert!(mathml.contains("<mi>t_90</mi>"), "{mathml}");
        assert!(mathml.contains("<mo>=</mo>"), "{mathml}");
        assert!(mathml.contains("<mfrac>"), "{mathml}");
        assert!(mathml.contains("<msup>"), "{mathml}");
        assert!(mathml.contains("<mi>mu</mi>"), "{mathml}");
        assert!(mathml.contains("<mi>sigma</mi>"), "{mathml}");
        assert_eq!(to_mathml(&document), mathml, "MathML is deterministic");
        assert_eq!(project(&document, "mathml").unwrap(), mathml.into_bytes());
        let latex = to_latex(&document);
        assert!(latex.contains("t_{90} = "), "{latex}");
        assert!(latex.contains("\\frac{"), "{latex}");
        assert!(latex.contains("\\mu"), "{latex}");
        assert!(latex.contains("\\sigma"), "{latex}");
        assert!(latex.contains("^{2}"), "{latex}");
        assert_eq!(to_latex(&document), latex, "LaTeX is deterministic");
        assert_eq!(project(&document, "latex").unwrap(), latex.into_bytes());
    }

    #[test]
    fn a_formula_projects_to_omml_and_openmath() {
        let document = formula_document();
        let omml = to_omml(&document);
        assert!(omml.starts_with("<m:oMath"), "{omml}");
        assert!(omml.contains("<m:f>"), "{omml}");
        assert!(omml.contains("<m:sSup>"), "{omml}");
        assert_eq!(to_omml(&document), omml, "OMML is deterministic");
        assert_eq!(project(&document, "omml").unwrap(), omml.into_bytes());
        let openmath = to_openmath(&document);
        assert!(openmath.starts_with("<OMOBJ"), "{openmath}");
        assert!(openmath.contains("arith1"), "{openmath}");
        assert!(openmath.contains("divide"), "{openmath}");
        assert_eq!(
            to_openmath(&document),
            openmath,
            "OpenMath is deterministic"
        );
        assert_eq!(
            project(&document, "openmath").unwrap(),
            openmath.into_bytes()
        );
        // A formula value of another surface projects through the same model.
        let document = crate::parser::parse("{\ntype: math.formula\nsurface: umath\n\nx²\n}\n")
            .expect("the formula parses");
        assert!(
            to_omml(&document).contains("<m:sSup>"),
            "{:?}",
            to_omml(&document)
        );
        assert!(to_openmath(&document).contains("<OMOBJ"));
    }

    #[test]
    fn a_formula_projection_uses_the_formula_model_and_its_surface() {
        // A semantic Extension 6 formula value projects through the formula
        // model, and a latexmath node is read in its declared surface.
        let formula = crate::algebra::Formula::parse("asciimath", "a / b").expect("the formula");
        let mut node = Node::new("demo.sample");
        node.slots
            .insert("value".to_string(), Value::Formula(Box::new(formula)));
        let document = Document {
            root: node,
            vocabulary: Vocabulary::default(),
        };
        let mathml = to_mathml(&document);
        assert!(mathml.contains("<mfrac>"), "{mathml}");
        assert_eq!(to_latex(&document), "\\frac{a}{b}");

        let document =
            crate::parser::parse("{\ntype: math.formula\nsurface: latexmath\n\n\\frac{a}{b}\n}\n")
                .expect("the formula parses");
        assert!(to_mathml(&document).contains("<mfrac>"));
        assert_eq!(to_latex(&document), "\\frac{a}{b}");
    }

    #[test]
    fn a_substance_and_a_concept_project_to_cml_and_skos() {
        let document = crate::parser::parse(
            "{\ntype: chem.substance\nid: water\nidentity: \"InChI=1S/H2O/h1H2\"\n\nH2O\n}\n",
        )
        .expect("the document parses");
        let cml = to_cml(&document);
        assert!(cml.contains("<molecule id=\"water\">"), "{cml}");
        assert!(cml.contains("<atom id=\"a3\" elementType=\"O\"/>"), "{cml}");
        assert_eq!(to_cml(&document), cml, "CML is deterministic");
        assert_eq!(project(&document, "cml").unwrap(), cml.into_bytes());

        let document = crate::parser::parse(
            "{\ntype: glossarist.concept\nid: paddy\ndesignation { text: paddy, locale: \"en\", status: preferred }\n}\n",
        )
        .expect("the document parses");
        let skos = to_skos(&document);
        assert!(
            skos.contains("<skos:Concept rdf:about=\"#paddy\">"),
            "{skos}"
        );
        assert!(
            skos.contains("<skos:prefLabel xml:lang=\"en\">paddy</skos:prefLabel>"),
            "{skos}"
        );
        assert_eq!(to_skos(&document), skos, "SKOS is deterministic");
        assert_eq!(project(&document, "skos").unwrap(), skos.into_bytes());
    }

    #[test]
    fn a_document_projects_its_bibliographic_record_to_rxl() {
        let document = crate::parser::parse(
            "bibdata {\n  type: relaton.bibliographic-item\n  id: iso-17301-1\n  identifier { type: pubid.iso, docnumber: 17301, partnumber: 1, year: 2016 }\n  title: { en: \"Rice\" }\n  docnumber: 17301\n  language: en\n  script: latn\n}\n\n~~ Scope\n\nBody.\n",
        )
        .expect("the document parses");
        let rxl = to_rxl(&document);
        assert!(rxl.starts_with("<bibdata type=\"standard\">\n"), "{rxl}");
        assert!(
            rxl.contains("<docidentifier type=\"ISO\">ISO 17301-1:2016</docidentifier>"),
            "{rxl}"
        );
        assert!(
            rxl.contains("<title language=\"en\" format=\"text/plain\" type=\"main\">Rice</title>"),
            "{rxl}"
        );
        assert_eq!(to_rxl(&document), rxl, "RXL is deterministic");
        assert_eq!(project(&document, "rxl").unwrap(), rxl.into_bytes());
        let losses = loss_report(&document, "rxl").unwrap();
        assert!(
            losses
                .iter()
                .any(|loss| loss.path == "document" && loss.reason.contains("bibliographic")),
            "{losses:?}"
        );
        assert!(
            !losses.iter().any(|loss| loss.path == "document.bibdata"),
            "the bibliographic record is carried: {losses:?}"
        );
    }

    #[test]
    fn a_projection_chain_runs_left_to_right() {
        let document = formula_document();
        let chain = project_chain(&document, &["mathml", "html"]).expect("the chain projects");
        let mathml = to_mathml(&document);
        assert_eq!(chain, html_escape(&mathml).into_bytes());
        // A second step with `html-fragment` is an HTML fragment too.
        let fragment =
            project_chain(&document, &["mathml", "html-fragment"]).expect("the chain projects");
        assert_eq!(fragment, chain);
        // The new targets encode and decode chained text as their syntax.
        let omml = String::from_utf8(
            project_chain(&document, &["mathml", "omml"]).expect("the chain projects"),
        )
        .expect("the chained projection is UTF-8");
        assert!(omml.starts_with("<m:oMath xmlns:m="), "{omml}");
        assert!(
            omml.contains("&lt;math"),
            "the MathML text is escaped: {omml}"
        );
        let openmath = String::from_utf8(
            project_chain(&document, &["latex", "openmath"]).expect("the chain projects"),
        )
        .expect("the chained projection is UTF-8");
        assert!(openmath.starts_with("<OMOBJ xmlns="), "{openmath}");
        let cml = String::from_utf8(
            project_chain(&document, &["text", "cml"]).expect("the chain projects"),
        )
        .expect("the chained projection is UTF-8");
        assert!(cml.starts_with("<cml xmlns="), "{cml}");
        let skos = String::from_utf8(
            project_chain(&document, &["text", "skos"]).expect("the chain projects"),
        )
        .expect("the chained projection is UTF-8");
        assert!(skos.contains("<skos:prefLabel>"), "{skos}");
        let rxl = String::from_utf8(
            project_chain(&document, &["text", "rxl"]).expect("the chain projects"),
        )
        .expect("the chained projection is UTF-8");
        assert!(rxl.starts_with("<bibdata"), "{rxl}");
        assert!(rxl.contains("<title"), "{rxl}");

        let scope = scope_document();
        let json_yaml = project_chain(&scope, &["json", "yaml"]).expect("the chain projects");
        let expected = serde_yaml_ng::to_string(&to_json(&scope)).expect("the YAML string");
        assert_eq!(json_yaml, expected.into_bytes());
        let text_json = project_chain(&scope, &["text", "json"]).expect("the chain projects");
        assert_eq!(
            text_json,
            serde_json::to_string(&to_text(&scope))
                .unwrap()
                .into_bytes()
        );
        assert_eq!(
            project_chain(&scope, &["text", "text"]).unwrap(),
            to_text(&scope).into_bytes()
        );
        assert_eq!(
            project_chain(&document, &["mathml", "pdf"]).unwrap_err()[0].code,
            "SG-Unresolved-006"
        );
        assert_eq!(
            project_chain(&document, &["nosuchtarget"]).unwrap_err()[0].code,
            "SG-Unresolved-006"
        );
    }

    #[test]
    fn an_unknown_output_directive_target_is_sg_unresolved_006() {
        let source = "document {\n  output {\n    paper {\n      size: a4\n    }\n  }\n}\n\n~~ Scope\n\nBody.\n";
        let output =
            crate::parser::parse_recovering(source, &crate::parser::ParseOptions::default())
                .expect("the document recovers");
        let diagnostic = output
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Unresolved-006")
            .unwrap_or_else(|| panic!("expected SG-Unresolved-006, got {:?}", output.diagnostics));
        assert_eq!(diagnostic.value.as_deref(), Some("paper"));
        assert!(diagnostic.message.contains("paper"), "{diagnostic:?}");
        assert_eq!(diagnostic.path, "document.output");
        assert_eq!(diagnostic.slot.as_deref(), Some("paper"));
    }

    #[test]
    fn known_output_directive_targets_are_not_diagnosed() {
        let source = "document {\n  output {\n    numbering { sections: true }\n    toc: false\n    pdf {\n      font {\n        family: \"Source Serif\"\n        role: body\n      }\n    }\n    html { theme: dark }\n    site {\n      font {\n        family: \"Source Sans\"\n        role: body\n      }\n    }\n  }\n}\n\n~~ Scope\n\nBody.\n";
        let output =
            crate::parser::parse_recovering(source, &crate::parser::ParseOptions::default())
                .expect("the document recovers");
        assert!(
            !output
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Unresolved-006"),
            "{:?}",
            output.diagnostics
        );
        assert!(
            !output
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-IO-004"),
            "the spec's font families resolve: {:?}",
            output.diagnostics
        );
    }

    #[test]
    fn a_declared_projection_name_resolves_to_its_target() {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-declared-projection-{}-{unique}",
            std::process::id()
        ));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(
            models.join("demo.selm"),
            "lml \"1.0\"\n\nprofile demo {\n  projection demo-card { target: \"html\" }\n  projection demo-json { target: \"json\" }\n  projection demo-cml { target: \"cml\" }\n}\n\nmodels Demo {\n  class Sample {\n    attribute mass, String\n  }\n}\n",
        )
        .expect("the model file is written");
        let source = "use demo from \"models/demo.selm\"\n\n{\ntype: demo.sample\nid: s1\nmass: 2.5 µg\n}\n\nview demo.sample {\n  show: demo-json\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let json = String::from_utf8(project(&document, "json").expect("json is served"))
            .expect("the projection is UTF-8");
        assert!(
            json.contains("\"type\":\"demo.sample\""),
            "the view's declared projection resolves to the json target: {json}"
        );
        let html = String::from_utf8(project(&document, "html").expect("html is served"))
            .expect("the projection is UTF-8");
        assert!(
            html.contains("demo.sample"),
            "the declared projection resolves to the json target for an html render: {html}"
        );
        // A target a loaded model declares is a known output directive target.
        let sourced = format!(
            "{source}\ndocument {{\n  output {{\n    cml {{\n      flavor: strict\n    }}\n  }}\n}}\n"
        );
        let output = crate::parser::parse_recovering(
            &sourced,
            &crate::parser::ParseOptions {
                base: Some(&dir),
                ..Default::default()
            },
        )
        .expect("the document recovers");
        assert!(
            !output
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Unresolved-006"),
            "a declared projection target is recognized: {:?}",
            output.diagnostics
        );
        std::fs::remove_dir_all(&dir).ok();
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
        assert!(loss_report(&document, "toml").unwrap().is_empty());
        assert!(loss_report(&document, "lml").unwrap().is_empty());
        assert!(loss_report(&document, "rdf").unwrap().is_empty());
        let mathml = loss_report(&document, "mathml").unwrap();
        assert!(
            mathml
                .iter()
                .any(|loss| loss.path == "document" && loss.reason.contains("math.formula")),
            "{mathml:?}"
        );
        assert!(
            mathml.iter().any(|loss| loss.path == "document.#scope"),
            "{mathml:?}"
        );
        let cml = loss_report(&document, "cml").unwrap();
        assert!(
            cml.iter()
                .any(|loss| loss.path == "document" && loss.reason.contains("chem.substance")),
            "{cml:?}"
        );
        let skos = loss_report(&document, "skos").unwrap();
        assert!(
            skos.iter()
                .any(|loss| loss.path == "document" && loss.reason.contains("glossarist.concept")),
            "{skos:?}"
        );
        let formula = formula_document();
        let mathml = loss_report(&formula, "mathml").unwrap();
        assert_eq!(
            mathml
                .iter()
                .map(|loss| loss.path.as_str())
                .collect::<Vec<_>>(),
            vec!["document"],
            "the formula node is carried; the document root is not a formula"
        );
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
        let err = loss_report(&document, "htmk").unwrap_err();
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
            models.join("demo.selm"),
            "lml \"1.0\"\n\nprofile demo {\n  projection demo-card { target: \"html\" }\n  projection demo-json { target: \"json\" }\n}\n\nmodels Demo {\n  class Sample {\n    attribute mass, String\n  }\n}\n",
        )
        .expect("the model file is written");
        let document = crate::parser::parse_with_base(
            "use demo from \"models/demo.selm\"\n\n~~ Scope\n\ntype: demo.sample\nmass: 2.5 µg\n",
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
        assert!(
            text.contains("(Sample) Tj") && text.contains("(Moisture) Tj"),
            "{text}"
        );
        assert!(
            text.contains("(A) Tj") && text.contains("(14.2 %) Tj"),
            "{text}"
        );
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

    /// A document with every kind of rendered node a source map covers: a
    /// heading, a paragraph, a code block, a list with two items, a table
    /// with a header row and a figure.
    fn source_map_document() -> (&'static str, Document) {
        let source = "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nRice is a grain.\n\n{\ntype: code\nsurface: ruby\n\nputs \"hi\"\n}\n\n{\ntype: list\n\n- one\n- two\n}\n\n{\ntype: table\nid: tab-1\nheader-rows: 1\ntitle: Measured values\n\n| Sample | Moisture |\n| A | 14.2 % |\n}\n\n{\ntype: figure\nid: fig-1\nalt: \"A bag of rice\"\n\n! grain.png\n}\n";
        let document = crate::parser::parse(source).expect("the document parses");
        (source, document)
    }

    fn source_slice(source: &str, span: Span) -> &str {
        &source[span.start..span.end]
    }

    /// The one-based line and character column of the first occurrence of
    /// `needle` in `output`.
    fn output_position(output: &str, needle: &str) -> (usize, usize) {
        let byte = output
            .find(needle)
            .unwrap_or_else(|| panic!("`{needle}` is in the output"));
        let before = &output[..byte];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        (line, column)
    }

    fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack
            .windows(needle.len())
            .position(|window| window == needle)
    }

    fn pdf_streams(pdf: &[u8]) -> Vec<Vec<u8>> {
        let mut streams = Vec::new();
        let needle = b"stream\n";
        let mut start = 0usize;
        while let Some(found) = find_bytes(&pdf[start..], needle) {
            let content_start = start + found + needle.len();
            let end = find_bytes(&pdf[content_start..], b"\nendstream")
                .map(|index| content_start + index)
                .unwrap_or(pdf.len());
            // Page content streams carry text objects; skip the embedded
            // Type 3 glyph streams and ToUnicode CMaps.
            let body = &pdf[content_start..end];
            if body.windows(3).any(|window| window == b"BT\n") {
                streams.push(body.to_vec());
            }
            start = end + b"\nendstream".len();
            if start >= pdf.len() {
                break;
            }
        }
        streams
    }

    #[test]
    fn a_source_map_maps_the_html_heading_and_table_cells_to_their_source_spans() {
        let (source, document) = source_map_document();
        let (bytes, map) = project_with_map(&document, "html").expect("html projects");
        let html = String::from_utf8(bytes.clone()).expect("html is UTF-8");
        assert_eq!(
            bytes,
            project(&document, "html").unwrap(),
            "the map does not change the rendered bytes"
        );
        assert_eq!(map.target, "html");
        let section = match &document.root.content[0] {
            Value::Node(node) => node,
            other => panic!("the first content value is the section, got {other:?}"),
        };
        let section_span = section.span.expect("the section carries its heading span");

        // The heading: the output position of the heading element (and of the
        // title inside it) resolves to the section node and its source span.
        for needle in ["<h1 lang=\"en\">Scope</h1>", "Scope</h1>"] {
            let (line, column) = output_position(&html, needle);
            let entry = map
                .lookup(line, column)
                .unwrap_or_else(|| panic!("`{needle}` is mapped"));
            assert_eq!(entry.kind, "heading", "{entry:?}");
            assert_eq!(entry.source.path, "document.#scope");
            assert_eq!(entry.source.span, section_span);
            assert_eq!(source_slice(source, entry.source.span), "~~ Scope");
        }

        // The table cell: the output position of the cell text resolves to
        // the cell's own source span within the table node.
        let (line, column) = output_position(&html, "Sample</th>");
        let cell = map.lookup(line, column).expect("the cell is mapped");
        assert_eq!(cell.kind, "table-cell", "{cell:?}");
        assert_eq!(cell.source.path, "document.#scope.#tab-1");
        assert_eq!(source_slice(source, cell.source.span), "Sample");
        let (line, column) = output_position(&html, "Moisture</th>");
        let cell = map.lookup(line, column).expect("the second cell is mapped");
        assert_eq!(cell.kind, "table-cell", "{cell:?}");
        assert_eq!(source_slice(source, cell.source.span), "Moisture");
        let (line, column) = output_position(&html, "14.2 %</td>");
        let cell = map.lookup(line, column).expect("the body cell is mapped");
        assert_eq!(cell.kind, "table-cell", "{cell:?}");
        assert_eq!(source_slice(source, cell.source.span), "14.2 %");

        // The paragraph, the code block, the list item and the figure are
        // covered as well.
        let (line, column) = output_position(&html, "Rice is a grain.</p>");
        let paragraph = map.lookup(line, column).expect("the paragraph is mapped");
        assert_eq!(paragraph.kind, "paragraph", "{paragraph:?}");
        assert_eq!(
            source_slice(source, paragraph.source.span),
            "Rice is a grain."
        );
        let (line, column) = output_position(&html, "puts");
        let code = map.lookup(line, column).expect("the code block is mapped");
        assert_eq!(code.kind, "code", "{code:?}");
        let (line, column) = output_position(&html, "<li lang=\"en\">two</li>");
        let item = map.lookup(line, column).expect("the list item is mapped");
        assert_eq!(item.kind, "list-item", "{item:?}");
        assert_eq!(source_slice(source, item.source.span), "two");
        let (line, column) = output_position(&html, "<figure");
        let figure = map.lookup(line, column).expect("the figure is mapped");
        assert_eq!(figure.kind, "figure", "{figure:?}");
        assert_eq!(figure.source.path, "document.#scope.#fig-1");

        // The reverse lookup: a source byte offset finds the innermost entry
        // whose span contains it, and its output position looks back.
        let cell_offset = source
            .find("Sample")
            .expect("the cell text is in the source");
        let located = map
            .lookup_source(cell_offset)
            .expect("the cell offset maps back to its output");
        assert_eq!(located.kind, "table-cell");
        assert_eq!(source_slice(source, located.source.span), "Sample");
        let looked_up = map
            .lookup(located.output.line, located.output.column)
            .expect("the output position of the cell maps to the source");
        assert_eq!(looked_up.source.span, located.source.span);
        assert_eq!(
            map.lookup_source(0).expect("the heading offset").kind,
            "heading"
        );
        assert!(map.lookup(1, 1).is_none(), "the doctype line is not mapped");
        assert!(map.lookup_source(source.len()).is_none());

        // Every entry carries a real span of the source and a node path.
        for entry in &map.entries {
            assert!(entry.source.path.starts_with("document"), "{entry:?}");
            assert!(entry.source.span.start < entry.source.span.end, "{entry:?}");
            assert!(entry.source.span.end <= source.len(), "{entry:?}");
            assert!(source.is_char_boundary(entry.source.span.start));
            assert!(source.is_char_boundary(entry.source.span.end));
            assert!(!source_slice(source, entry.source.span).is_empty());
            assert!(entry.output.length > 0, "{entry:?}");
        }
    }

    #[test]
    fn every_mapped_target_covers_every_rendered_node_kind() {
        let (source, document) = source_map_document();
        let per_target: &[(&str, &[&str])] = &[
            (
                "html",
                &[
                    "heading",
                    "paragraph",
                    "table",
                    "table-row",
                    "table-cell",
                    "code",
                    "list",
                    "list-item",
                    "figure",
                ],
            ),
            (
                "text",
                &[
                    "heading",
                    "paragraph",
                    "table",
                    "table-row",
                    "table-cell",
                    "code",
                    "list",
                    "list-item",
                    "figure",
                ],
            ),
            (
                "svg",
                &[
                    "heading",
                    "paragraph",
                    "table",
                    "table-row",
                    "table-cell",
                    "code",
                    "list-item",
                    "figure",
                ],
            ),
            (
                "pdf",
                &[
                    "heading",
                    "paragraph",
                    "table",
                    "table-row",
                    "table-cell",
                    "code",
                    "list-item",
                    "figure",
                ],
            ),
            (
                "json",
                &[
                    "heading",
                    "paragraph",
                    "table",
                    "table-row",
                    "table-cell",
                    "code",
                    "list",
                    "list-item",
                    "figure",
                ],
            ),
        ];
        for (target, kinds) in per_target {
            let (bytes, map) = project_with_map(&document, target).expect("the target projects");
            assert_eq!(
                bytes,
                project(&document, target).unwrap(),
                "{target}: the map does not change the rendered bytes"
            );
            assert_eq!(map.target, *target);
            for kind in *kinds {
                assert!(
                    map.entries.iter().any(|entry| entry.kind == *kind),
                    "{target} misses a `{kind}` entry: {:?}",
                    map.entries
                        .iter()
                        .map(|entry| &entry.kind)
                        .collect::<Vec<_>>()
                );
            }
            for entry in &map.entries {
                assert!(
                    entry.source.path.starts_with("document"),
                    "{target}: {entry:?}"
                );
                assert!(
                    entry.source.span.start < entry.source.span.end,
                    "{target}: {entry:?}"
                );
                assert!(entry.source.span.end <= source.len(), "{target}: {entry:?}");
                assert!(source.is_char_boundary(entry.source.span.start));
                assert!(source.is_char_boundary(entry.source.span.end));
                if *target == "pdf" {
                    assert!(entry.output.page.is_some(), "{target}: {entry:?}");
                    assert!(entry.output.offset.is_some(), "{target}: {entry:?}");
                } else {
                    assert!(entry.output.page.is_none(), "{target}: {entry:?}");
                    assert!(entry.output.offset.is_none(), "{target}: {entry:?}");
                }
            }
        }
    }

    #[test]
    fn a_source_map_looks_up_the_table_cell_of_every_text_target() {
        let (source, document) = source_map_document();
        for target in ["text", "svg", "json"] {
            let (bytes, map) = project_with_map(&document, target).expect("the target projects");
            let output = String::from_utf8(bytes).expect("the output is UTF-8");
            let cell_offset = source
                .find("Sample")
                .expect("the cell text is in the source");
            let entry = map
                .lookup_source(cell_offset)
                .unwrap_or_else(|| panic!("{target}: the cell offset maps back"));
            assert_eq!(entry.kind, "table-cell", "{target}: {entry:?}");
            assert_eq!(source_slice(source, entry.source.span), "Sample");
            let looked_up = map
                .lookup(entry.output.line, entry.output.column)
                .unwrap_or_else(|| panic!("{target}: the cell output position looks back"));
            assert_eq!(looked_up.source.span, entry.source.span, "{target}");
            assert!(
                output.contains("Sample"),
                "{target}: the cell text is in the output"
            );
        }
    }

    #[test]
    fn the_pdf_source_map_locates_blocks_by_page_and_offset() {
        let (source, document) = source_map_document();
        let (bytes, map) = project_with_map(&document, "pdf").expect("pdf projects");
        assert_eq!(bytes, project(&document, "pdf").unwrap());
        let streams = pdf_streams(&bytes);
        assert!(!streams.is_empty(), "the PDF has content streams");
        let heading = map
            .entries_of_kind("heading")
            .next()
            .expect("the heading is mapped");
        assert_eq!(heading.source.path, "document.#scope");
        assert_eq!(source_slice(source, heading.source.span), "~~ Scope");
        let page = heading
            .output
            .page
            .expect("the PDF position carries a page");
        let offset = heading
            .output
            .offset
            .expect("the PDF position carries an offset");
        let stream = &streams[page - 1];
        assert!(
            stream[offset..].starts_with(b"BT\n"),
            "the heading offset starts a text object: {:?}",
            String::from_utf8_lossy(&stream[offset..offset + 12])
        );
        assert!(
            String::from_utf8_lossy(&stream[offset..]).contains("(Scope) Tj"),
            "the heading text object draws the title"
        );
        let located = map
            .lookup_page_offset(page, offset)
            .expect("the page and offset look back to the heading");
        assert_eq!(located.kind, "heading");
        assert_eq!(located.source.span, heading.source.span);

        let cell = map
            .entries_of_kind("table-cell")
            .next()
            .expect("the table cell is mapped");
        let cell_page = cell.output.page.expect("the cell carries a page");
        let cell_offset = cell.output.offset.expect("the cell carries an offset");
        let cell_text = source_slice(source, cell.source.span);
        let cell_stream = &streams[cell_page - 1];
        assert!(
            cell_stream[cell_offset..].starts_with(cell_text.as_bytes()),
            "the cell offset points at the cell text: {:?}",
            String::from_utf8_lossy(&cell_stream[cell_offset..cell_offset + 16])
        );
        let located = map
            .lookup_page_offset(cell_page, cell_offset)
            .expect("the page and offset look back to the cell");
        assert_eq!(located.kind, "table-cell");
        assert_eq!(located.source.span, cell.source.span);
    }

    #[test]
    fn a_source_map_is_deterministic_and_its_json_has_the_map_shape() {
        let (_, document) = source_map_document();
        for target in TARGETS {
            let (first_bytes, first_map) = project_with_map(&document, target).expect("projects");
            let (second_bytes, second_map) = project_with_map(&document, target).expect("projects");
            assert_eq!(
                first_bytes, second_bytes,
                "{target}: bytes are deterministic"
            );
            assert_eq!(first_map, second_map, "{target}: the map is deterministic");
            assert_eq!(first_map.to_json(), second_map.to_json(), "{target}");
            assert_eq!(
                first_bytes,
                project(&document, target).unwrap(),
                "{target}: the mapped output is the unmapped output"
            );
            if matches!(*target, "html" | "text" | "pdf" | "svg" | "json") {
                assert!(!first_map.is_empty(), "{target} has entries");
            } else {
                assert!(first_map.is_empty(), "{target} carries no map");
            }
        }
        let (_, map) = project_with_map(&document, "html").expect("html projects");
        let json: serde_json::Value =
            serde_json::from_str(&map.to_json()).expect("the map JSON parses");
        assert_eq!(json["target"], "html");
        let first = &json["entries"][0];
        assert!(first["output"]["line"].is_u64(), "{first}");
        assert!(first["output"]["column"].is_u64(), "{first}");
        assert!(first["output"]["length"].is_u64(), "{first}");
        assert!(first["source"]["path"].is_string(), "{first}");
        for key in ["start", "end", "line", "column"] {
            assert!(first["source"]["span"][key].is_u64(), "{key}: {first}");
        }
        assert!(first["type"].is_string(), "{first}");
        let pretty: serde_json::Value =
            serde_json::from_str(&map.to_json_pretty()).expect("the pretty JSON parses");
        assert_eq!(json, pretty);
    }

    #[test]
    fn the_html_source_map_honours_the_projection_options() {
        let (source, document) = source_map_document();
        let options = ProjectOptions {
            html: HtmlOptions {
                theme: Theme::Dark,
                highlight: true,
            },
        };
        let (bytes, map) =
            project_with_options_and_map(&document, "html", &options).expect("html projects");
        assert_eq!(
            bytes,
            project_with_options(&document, "html", &options).unwrap(),
            "the map does not change the themed, highlighted output"
        );
        let html = String::from_utf8(bytes).expect("html is UTF-8");
        assert!(html.contains("tok-"), "the code is highlighted: {html}");
        let (line, column) = output_position(&html, "puts");
        let code = map.lookup(line, column).expect("the code block is mapped");
        assert_eq!(code.kind, "code", "{code:?}");
        assert_eq!(source_slice(source, code.source.span), "{");
    }
}
