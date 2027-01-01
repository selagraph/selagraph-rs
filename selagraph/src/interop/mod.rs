//! Surface interoperability (Selagraph Extension 2, *Surfaces and data*).
//!
//! Selagraph reads and writes the surfaces the world uses. [`convert`]
//! imports AsciiDoc, Markdown, reStructuredText, CHAM and Pandoc JSON as
//! surfaces into a Selagraph document and projects a Selagraph graph back to
//! AsciiDoc, Markdown, reStructuredText and CHAM, reporting every construct a
//! surface cannot carry as a [`Loss`].
//!
//! The module declares the round-trip classes of Extension 2, *Round-trip
//! classes and loss reports*: [`round_trip_classes`] names them and
//! [`round_trip`] compares a graph with the graph its surface projection
//! reads back, naming every difference.

use std::path::Path;

use crate::core::{graph_differences, Diagnostic, Document};
use crate::interop::ast::SurfaceDoc;
use crate::projections::Loss;

pub mod aas;
pub mod asciidoc;
pub mod ast;
pub mod cham;
pub mod dita;
pub mod iirds;
pub mod inline;
pub mod jats;
pub mod linkml;
pub mod markdown;
pub mod markdown_write;
pub mod niso_sts;
pub mod owl;
pub mod pandoc;
pub mod rdfxml;
pub mod rst;
pub mod rst_write;
pub mod s1000d;
pub mod shacl;
pub mod standards_xml;
pub mod support;
pub mod turtle;
pub mod vocab;
pub mod xliff;
pub mod zip;

/// A document surface the converter reads or writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// The native Selagraph syntax.
    Sel,
    /// AsciiDoc.
    AsciiDoc,
    /// Markdown.
    Markdown,
    /// reStructuredText.
    Rst,
    /// CHAM (Classical Han with Annotations Markup).
    Cham,
    /// The Pandoc JSON AST.
    PandocJson,
    /// NISO STS (Standards Tag Suite 1.2).
    NisoSts,
    /// JATS 1.4 (Journal Article Tag Suite).
    Jats,
    /// DITA 1.3/2.0 preview (topic or map).
    Dita,
    /// S1000D Issue 6/7 (data module or BREX).
    S1000d,
    /// iiRDS 1.3/H RDF package metadata graph.
    Iirds,
    /// AAS JSON (IDTA 02004 / 02099-1).
    AasJson,
    /// LinkML schema YAML.
    LinkMl,
    /// SHACL 1.2 shapes graph in Turtle.
    Shacl,
    /// OWL 2 ontology in Turtle.
    Owl,
    /// XLIFF 2.2.
    Xliff,
}

impl Surface {
    /// Read a surface name: `sel`, `asciidoc` (`adoc`), `markdown` (`md`),
    /// `rst` (`restructuredtext`), `cham` or `pandoc-json` (`pandoc`), and
    /// the interoperability surfaces: `niso-sts`, `jats`, `dita`, `s1000d`,
    /// `iirds`, `aas-json` (`aas`), `linkml`, `shacl`, `owl` (`turtle`) and
    /// `xliff`.
    pub fn parse_name(name: &str) -> Option<Surface> {
        match name.trim().to_ascii_lowercase().as_str() {
            "sel" | "selagraph" => Some(Surface::Sel),
            "asciidoc" | "adoc" => Some(Surface::AsciiDoc),
            "markdown" | "md" => Some(Surface::Markdown),
            "rst" | "restructuredtext" | "restructured-text" => Some(Surface::Rst),
            "cham" => Some(Surface::Cham),
            "pandoc-json" | "pandoc" | "json-pandoc" => Some(Surface::PandocJson),
            "niso-sts" | "nisosts" | "sts" | "iso-sts" => Some(Surface::NisoSts),
            "jats" | "jats-1.4" | "jats14" => Some(Surface::Jats),
            "dita" | "dita-1.3" | "dita-2.0" | "dita-2" => Some(Surface::Dita),
            "s1000d" | "s1000d-6" | "s1000d-7" | "s1000d-issue-6" | "s1000d-issue-7" => {
                Some(Surface::S1000d)
            }
            "iirds" | "iirds-1.3" | "iirds-h" | "iirds-rdf" | "iirds-package" => {
                Some(Surface::Iirds)
            }
            "aas-json" | "aas" | "aas-environment" | "idta-02004" | "idta-02099-1" => {
                Some(Surface::AasJson)
            }
            "linkml" | "linkml-yaml" | "linkml-schema" => Some(Surface::LinkMl),
            "shacl" | "shacl-1.2" | "shacl-turtle" | "shacl-ttl" => Some(Surface::Shacl),
            "owl" | "owl-turtle" | "owl-ttl" | "turtle" | "ttl" => Some(Surface::Owl),
            "xliff" | "xliff-2.2" | "xliff22" | "xlf" => Some(Surface::Xliff),
            _ => None,
        }
    }

    /// The canonical name of the surface.
    pub fn name(self) -> &'static str {
        match self {
            Surface::Sel => "sel",
            Surface::AsciiDoc => "asciidoc",
            Surface::Markdown => "markdown",
            Surface::Rst => "rst",
            Surface::Cham => "cham",
            Surface::PandocJson => "pandoc-json",
            Surface::NisoSts => "niso-sts",
            Surface::Jats => "jats",
            Surface::Dita => "dita",
            Surface::S1000d => "s1000d",
            Surface::Iirds => "iirds",
            Surface::AasJson => "aas-json",
            Surface::LinkMl => "linkml",
            Surface::Shacl => "shacl",
            Surface::Owl => "owl",
            Surface::Xliff => "xliff",
        }
    }

    /// The canonical surface names: the values a `--from` or `--to` accepts.
    pub fn names() -> &'static str {
        "sel, asciidoc, markdown, rst, cham, pandoc-json, niso-sts, jats, dita, s1000d, iirds, aas-json, linkml, shacl, owl, xliff"
    }

    /// The file extension of the surface (`adoc` for AsciiDoc).
    pub fn extension(self) -> &'static str {
        match self {
            Surface::Sel => "sel",
            Surface::AsciiDoc => "adoc",
            Surface::Markdown => "md",
            Surface::Rst => "rst",
            Surface::Cham => "cham",
            Surface::PandocJson => "json",
            Surface::NisoSts => "sts.xml",
            Surface::Jats => "jats.xml",
            Surface::Dita => "dita.xml",
            Surface::S1000d => "s1000d.xml",
            Surface::Iirds => "iirds.ttl",
            Surface::AasJson => "aas.json",
            Surface::LinkMl => "linkml.yaml",
            Surface::Shacl => "shacl.ttl",
            Surface::Owl => "owl.ttl",
            Surface::Xliff => "xliff",
        }
    }

    /// Whether the surface has a projection (export); `PandocJson` and `Sel`
    /// are import-only in the converter.
    pub fn has_projection(self) -> bool {
        !matches!(self, Surface::Sel | Surface::PandocJson)
    }

    /// Whether the converter reads the surface (every surface but `Sel`).
    pub fn is_importable(self) -> bool {
        self != Surface::Sel
    }

    /// The surface a file extension names (Extension 2, *AsciiDoc, Markdown
    /// and reStructuredText*: a document is read through the surface its file
    /// extension names). The spelling is case-insensitive and accepts the
    /// leading dot.
    pub fn from_extension(extension: &str) -> Option<Surface> {
        match extension
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str()
        {
            "sel" | "selagraph" => Some(Surface::Sel),
            "adoc" | "asciidoc" => Some(Surface::AsciiDoc),
            "md" | "markdown" => Some(Surface::Markdown),
            "rst" | "restructuredtext" | "restructured-text" => Some(Surface::Rst),
            "cham" => Some(Surface::Cham),
            "json" => Some(Surface::PandocJson),
            "jats" => Some(Surface::Jats),
            "niso-sts" | "sts" => Some(Surface::NisoSts),
            "dita" | "ditamap" => Some(Surface::Dita),
            "s1000d" => Some(Surface::S1000d),
            "iirds" => Some(Surface::Iirds),
            "aas" | "aas-json" => Some(Surface::AasJson),
            "linkml" => Some(Surface::LinkMl),
            "shacl" => Some(Surface::Shacl),
            "owl" | "turtle" | "ttl" => Some(Surface::Owl),
            "xlf" | "xliff" => Some(Surface::Xliff),
            _ => None,
        }
    }

    /// The surface a document path names, by its compound extension
    /// (`.jats.xml`, `.iirds.ttl`, `.aas.json`, `.linkml.yaml`, …) or its
    /// plain extension.
    pub fn from_path(path: &Path) -> Option<Surface> {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        for (suffix, surface) in [
            (".jats.xml", Surface::Jats),
            (".niso-sts.xml", Surface::NisoSts),
            (".sts.xml", Surface::NisoSts),
            (".dita.xml", Surface::Dita),
            (".ditamap", Surface::Dita),
            (".s1000d.xml", Surface::S1000d),
            (".dmodule.xml", Surface::S1000d),
            (".brex.xml", Surface::S1000d),
            (".iirds.ttl", Surface::Iirds),
            (".aas.json", Surface::AasJson),
            (".linkml.yaml", Surface::LinkMl),
            (".linkml.yml", Surface::LinkMl),
            (".shacl.ttl", Surface::Shacl),
            (".owl.ttl", Surface::Owl),
            (".xlf", Surface::Xliff),
            (".xliff", Surface::Xliff),
        ] {
            if name.ends_with(suffix) {
                return Some(surface);
            }
        }
        path.extension()
            .and_then(|extension| extension.to_str())
            .and_then(Surface::from_extension)
    }

    /// Detect the surface of a document too ambiguous for its extension alone
    /// (`.xml`, `.ttl`, `.yaml`, `.json`), by its content: the XML root element
    /// and namespace, the Turtle vocabulary, or the JSON shape. Falls back to
    /// [`Surface::from_path`].
    pub fn detect(path: &Path, source: &str) -> Option<Surface> {
        if let Some(surface) = Surface::from_path(path) {
            let extension = path
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(extension.as_str(), "xml" | "ttl" | "yaml" | "yml" | "json") {
                return Some(surface);
            }
        }
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match extension.as_str() {
            "xml" => {
                let root = crate::data::xml::parse(source).ok()?;
                match root.local_name() {
                    "article" => Some(Surface::Jats),
                    "standard" => Some(Surface::NisoSts),
                    "topic" | "map" => Some(Surface::Dita),
                    "dmodule" | "brex" => Some(Surface::S1000d),
                    "xliff" => Some(Surface::Xliff),
                    _ => None,
                }
            }
            "ttl" | "turtle" => {
                if source.contains("iirds:") || source.contains(IIRDS_NS_FRAGMENT) {
                    Some(Surface::Iirds)
                } else if source.contains("NodeShape") || source.contains("sh:targetClass") {
                    Some(Surface::Shacl)
                } else {
                    Some(Surface::Owl)
                }
            }
            "yaml" | "yml" => {
                if source.contains("default_range")
                    || source.contains("default_prefix")
                    || (source.contains("classes:") && source.contains("id:"))
                {
                    Some(Surface::LinkMl)
                } else {
                    None
                }
            }
            "json" => {
                if let Ok(serde_json::Value::Object(object)) =
                    serde_json::from_str::<serde_json::Value>(source)
                {
                    if object.contains_key("assetAdministrationShells")
                        || object.contains_key("submodels")
                        || object.contains_key("conceptDescriptions")
                        || matches!(
                            object.get("modelType").and_then(serde_json::Value::as_str),
                            Some("AssetAdministrationShell" | "Submodel" | "ConceptDescription")
                        )
                    {
                        return Some(Surface::AasJson);
                    }
                }
                Surface::from_path(path)
            }
            _ => Surface::from_path(path),
        }
    }
}

/// The iiRDS namespace fragment used by content detection.
const IIRDS_NS_FRAGMENT: &str = "iirds.tekom.de/iirds#";

/// The direction of a declared fidelity entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FidelityDirection {
    /// Reading an external surface into the model graph.
    Import,
    /// Writing a model graph to the external surface.
    Export,
    /// Projecting and reading back the surface.
    RoundTrip,
}

impl FidelityDirection {
    /// The name of the direction.
    pub fn name(self) -> &'static str {
        match self {
            FidelityDirection::Import => "import",
            FidelityDirection::Export => "export",
            FidelityDirection::RoundTrip => "round-trip",
        }
    }
}

/// One declared fidelity note of an interoperability adapter: what survives,
/// in which direction, and what loss is reported otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterFidelity {
    /// The surface the note covers.
    pub surface: Surface,
    /// The direction of the note.
    pub direction: FidelityDirection,
    /// The construct or class of constructs the note covers.
    pub construct: &'static str,
    /// The round-trip class of the construct.
    pub class: RoundTripClass,
    /// What the loss report names for a lossy or normalized construct.
    pub loss: Option<&'static str>,
}

/// The declared fidelity of every interoperability adapter, by surface and
/// direction (Extension 2, *Round-trip classes and loss reports*).
pub fn adapter_fidelity() -> &'static [AdapterFidelity] {
    use FidelityDirection::{Export, Import, RoundTrip};
    use RoundTripClass::{Lossless, Lossy, Normalized};
    &[
        AdapterFidelity { surface: Surface::NisoSts, direction: Import, construct: "std-meta title, designation, docnumber, edition and language; body sections, paragraphs, lists, tables, figures, code, boxed notes and quotes; back reference list", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::NisoSts, direction: Export, construct: "the ISO document model: sections, paragraphs and common inline markup, lists, tables, figures, code, boxed notes and quotes, references and the metadata fields", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::NisoSts, direction: Export, construct: "node types, slots and inline constructs with no NISO STS element; code language and code-block titles; an unknown XML element on import", class: Lossy, loss: Some("the path of the construct and the fallback paragraph or slot it was written as") },
        AdapterFidelity { surface: Surface::Jats, direction: Import, construct: "article front matter (article-title, journal-title, article-id, volume, issue, pages, year, abstract), body sections and blocks, back references", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::Jats, direction: Export, construct: "the ISO document model: sections, paragraphs and common inline markup, lists, tables, figures, code, boxed notes, quotes, references and the metadata fields", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::Jats, direction: Export, construct: "node types, slots and inline constructs with no JATS element; code language and code-block titles; an unknown XML element on import", class: Lossy, loss: Some("the path of the construct and the fallback paragraph or slot it was written as") },
        AdapterFidelity { surface: Surface::Dita, direction: RoundTrip, construct: "topic title, section nesting, identifiers and locales, paragraphs with DITA inline markup, lists, tables with header rows, figures, code blocks (language in outputclass), notes and quotes; map topicrefs; the DITA 2.0 preview namespace and quote element", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::Dita, direction: RoundTrip, construct: "slots and node types with no DITA element (a note title, a quote attribution, a bibliographic item, an unknown node)", class: Lossy, loss: Some("the path of the construct and the fallback paragraph it was written as") },
        AdapterFidelity { surface: Surface::Dita, direction: Export, construct: "the topic title, section nesting and identifiers, paragraphs with DITA inline markup, lists, tables with header rows, figures, code blocks (language in outputclass), notes and quotes; a map with topicrefs", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::Dita, direction: Export, construct: "slots and node types with no DITA element, a note title, quote attribution/source/locality and a bibliographic item; an unknown DITA version falls back to 1.3", class: Lossy, loss: Some("the path of the construct and the fallback paragraph or slot it was written as") },
        AdapterFidelity { surface: Surface::S1000d, direction: Import, construct: "dmodule and brex identAndStatusSection (dmCode attributes, language, country, issue, date, title), section identifiers and locales, and content description/levelledPara/para/lists/tables/figures/verbatim/notes; brex structureObjectRule and objectUseRule rules", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::S1000d, direction: Export, construct: "data module and BREX identAndStatusSection metadata, levelledPara section nesting with identifiers and locales, paragraphs, lists, tables, figures, verbatim, notes/warnings; BREX rules", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::S1000d, direction: Export, construct: "code language and title, figure alt text, quote attributions, bibliographic items and any node type or slot with no S1000D element", class: Lossy, loss: Some("the path of the construct and the fallback paragraph or slot it was written as") },
        AdapterFidelity { surface: Surface::Iirds, direction: RoundTrip, construct: "the package RDF metadata graph: package IRI, coreMetadata title and identifier, documents and topics with IRIs, titles and language tags, identifiers, topic/document type, lifecycle status and relates-to-information-unit relations", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::Iirds, direction: Import, construct: "the .iirds container (mimetype, META-INF/metadata.rdf, rendition metadata and UTF-8 text rendition content); binary rendition bytes, unreferenced entries and RDF predicates or subjects with no mapping", class: Lossy, loss: Some("the path of the binary rendition, unreferenced entry, subject or predicate") },
        AdapterFidelity { surface: Surface::Iirds, direction: Export, construct: "the .iirds container with mimetype first and stored, META-INF/metadata.rdf and one content entry per rendition carrying a content slot", class: Normalized, loss: Some("a rendition without content, a binary rendition, or a source outside a content subdirectory is reported by path") },
        AdapterFidelity { surface: Surface::Iirds, direction: Export, construct: "a generic document mapped to a package: document title and identifier, section titles as topics, section hierarchy as has-topic relations", class: Normalized, loss: Some("body paragraphs and non-section blocks are reported per node as content the RDF metadata does not carry") },
        AdapterFidelity { surface: Surface::AasJson, direction: RoundTrip, construct: "the AAS environment arrays: shells (id, idShort, administration, asset information including assetType, submodel references), submodels and their submodel elements (Property, MultiLanguageProperty, SubmodelElementCollection/List including typeValueListElement and semanticIdListElement, Range, ReferenceElement, File, Blob, Operation, Entity, relationships, events, Capability, qualifiers), concept descriptions (including administration) and embedded data specifications; remaining unmapped JSON fields are preserved opaquely in extra-* slots", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::AasJson, direction: Export, construct: "a generic document mapped to a shell and submodel: sections to SubmodelElementCollection, paragraphs to string Property, tables/code/quotes/admonitions flattened as documented, inline constructs flattened to text", class: Lossy, loss: Some("the path of the table, block type, code language/title, figure slot, sanitized idShort and inline construct") },
        AdapterFidelity { surface: Surface::LinkMl, direction: RoundTrip, construct: "schema id, name, title, description, default_prefix, default_range, imports, prefixes, classes (description, is_a, abstract, slots, slot_usage, attributes), slots, enums and permissible values, types", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::LinkMl, direction: Import, construct: "LinkML schema keys with no linkml.* slot (rules, subsets, synthetic keys, annotations)", class: Lossy, loss: Some("the path of the schema key and its LinkML name") },
        AdapterFidelity { surface: Surface::LinkMl, direction: Export, construct: "a generic document mapped to a schema: model classes with slots as attributes (range, required, multivalued, description, pattern, bounds), enums and prefixes", class: Normalized, loss: Some("instance content at document; derived slots, enumerated slot values, constants, field mappings and named instances at their path") },
        AdapterFidelity { surface: Surface::Shacl, direction: RoundTrip, construct: "prefixes, node shapes (IRI, target class/objects/subjects, name, description, severity) and property shapes (path, name, description, datatype, class, node kind, minCount, maxCount, pattern, sh:in)", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::Shacl, direction: Import, construct: "SHACL predicates outside the mapped node-shape and property-shape constraints", class: Lossy, loss: Some("the shape path and predicate IRI") },
        AdapterFidelity { surface: Surface::Shacl, direction: Export, construct: "a generic document's model classes, slots, datatypes, required/cardinality, pattern and enumerated values as node/property shapes", class: Normalized, loss: Some("instance content at document; derived slots, constants, named instances and non-scalar slot types at their path") },
        AdapterFidelity { surface: Surface::Shacl, direction: Export, construct: "SHACL 1.2 constraint components beyond the property-shape constraints listed (sh:or, sh:and, sh:node, sh:sparql, ...)", class: Lossy, loss: Some("the shape path and predicate IRI") },
        AdapterFidelity { surface: Surface::Owl, direction: RoundTrip, construct: "prefixes, ontology IRI, classes (IRI, label, comment, subclass, equivalent class), object/datatype/annotation properties (IRI, label, comment, domain, range, superproperty, inverse), named individuals (IRI, type, label)", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::Owl, direction: Import, construct: "OWL triples whose subject or predicate has no owl.* slot", class: Lossy, loss: Some("the subject path and predicate IRI") },
        AdapterFidelity { surface: Surface::Owl, direction: Export, construct: "a generic document's model classes and slots as OWL classes with object/datatype properties, domain, range and labels, and its document nodes as owl:NamedIndividual resources with rdf:type and slot assertions", class: Normalized, loss: Some("document containment (parent/child structure), expressions and references at their path; derived slots, enumerated values, required/collection cardinalities, patterns and named instances at their path") },
        AdapterFidelity { surface: Surface::Xliff, direction: RoundTrip, construct: "an xliff.document: version, srcLang, trgLang, files, units (id, name, file, source, target) in order, segments (id, state, source and target inline markup) and notes (id, appliesTo, category, priority, text)", class: Lossless, loss: None },
        AdapterFidelity { surface: Surface::Xliff, direction: RoundTrip, construct: "originalData, ignorable units, skeleton and unknown unit/note attributes", class: Lossy, loss: Some("the unit path and the element or attribute not carried") },
        AdapterFidelity { surface: Surface::Xliff, direction: Export, construct: "a generic document flattened to units: titles, paragraphs, list items, table rows and code text; unit name carries the source path", class: Lossy, loss: Some("document structure at document; inline constructs, block metadata and unsupported nodes at their path") },
    ]
}

/// The round-trip class of a construct (Extension 2, *Round-trip classes*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundTripClass {
    /// `parse(render(graph))` equals the graph, with no loss report.
    Lossless,
    /// `parse(render(graph))` equals the graph after a declared loss report.
    Lossy,
    /// `parse(render(graph))` equals the graph after normalization.
    Normalized,
}

impl RoundTripClass {
    /// The name of the class as declared in Extension 2.
    pub fn name(self) -> &'static str {
        match self {
            RoundTripClass::Lossless => "lossless",
            RoundTripClass::Lossy => "lossy",
            RoundTripClass::Normalized => "normalized",
        }
    }
}

/// A declared round-trip class of a surface construct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstructClass {
    /// The surface that declares the class.
    pub surface: Surface,
    /// The construct the class covers.
    pub construct: &'static str,
    /// The class of the construct.
    pub class: RoundTripClass,
    /// What the loss report names for a lossy or normalized construct.
    pub loss: Option<&'static str>,
}

/// The declared round-trip classes of the surfaces (Extension 2, *Declared
/// classes per surface*).
pub fn round_trip_classes() -> &'static [ConstructClass] {
    &[
        ConstructClass {
            surface: Surface::AsciiDoc,
            construct: "headings, paragraphs, lists, tables and code blocks",
            class: RoundTripClass::Lossless,
            loss: None,
        },
        ConstructClass {
            surface: Surface::AsciiDoc,
            construct: "inline formatting roles with no graph equivalent",
            class: RoundTripClass::Lossy,
            loss: Some("the role and the text it formatted"),
        },
        ConstructClass {
            surface: Surface::Markdown,
            construct: "headings of depth one to six, paragraphs, lists and code",
            class: RoundTripClass::Lossless,
            loss: None,
        },
        ConstructClass {
            surface: Surface::Markdown,
            construct: "a heading of depth beyond six",
            class: RoundTripClass::Lossy,
            loss: Some("the heading and its excess depth"),
        },
        ConstructClass {
            surface: Surface::Markdown,
            construct: "raw HTML",
            class: RoundTripClass::Normalized,
            loss: Some("the raw block is kept as a raw block"),
        },
        ConstructClass {
            surface: Surface::Rst,
            construct: "directives with a model construct (note, warning, code)",
            class: RoundTripClass::Lossless,
            loss: None,
        },
        ConstructClass {
            surface: Surface::Rst,
            construct: "interpreted text roles with no graph equivalent",
            class: RoundTripClass::Lossy,
            loss: Some("the role and the text it interpreted"),
        },
        ConstructClass {
            surface: Surface::NisoSts,
            construct: "std-meta metadata, sections, paragraphs, lists, tables, figures, code, boxed notes, quotes and references",
            class: RoundTripClass::Lossless,
            loss: None,
        },
        ConstructClass {
            surface: Surface::NisoSts,
            construct: "node types, slots and inline constructs with no NISO STS element",
            class: RoundTripClass::Lossy,
            loss: Some("the path of the construct and the fallback it was written as"),
        },
        ConstructClass {
            surface: Surface::Jats,
            construct: "front matter, sections, paragraphs, lists, tables, figures, code, boxed notes, quotes and references",
            class: RoundTripClass::Lossless,
            loss: None,
        },
        ConstructClass {
            surface: Surface::Jats,
            construct: "node types, slots and inline constructs with no JATS element",
            class: RoundTripClass::Lossy,
            loss: Some("the path of the construct and the fallback it was written as"),
        },
        ConstructClass {
            surface: Surface::Dita,
            construct: "topic title, sections with identifiers and locales, blocks, DITA inline markup, map topicrefs and the DITA 2.0 preview namespace and quote element",
            class: RoundTripClass::Lossless,
            loss: None,
        },
        ConstructClass {
            surface: Surface::Dita,
            construct: "slots and node types with no DITA element",
            class: RoundTripClass::Lossy,
            loss: Some("the path of the construct and the fallback it was written as"),
        },
        ConstructClass {
            surface: Surface::S1000d,
            construct: "data module and BREX metadata, levelledPara sections with identifiers and locales, blocks and BREX rules",
            class: RoundTripClass::Lossless,
            loss: None,
        },
        ConstructClass {
            surface: Surface::S1000d,
            construct: "code language and title, figure alt text, quote attributions and bibliographic items",
            class: RoundTripClass::Lossy,
            loss: Some("the path of the construct and the fallback it was written as"),
        },
        ConstructClass {
            surface: Surface::Iirds,
            construct: "the iiRDS package RDF metadata graph (package, core metadata, documents, topics, titles, identifiers and relations)",
            class: RoundTripClass::Lossless,
            loss: None,
        },
        ConstructClass {
            surface: Surface::Iirds,
            construct: "the .iirds container metadata, UTF-8 text rendition content, unmapped RDF predicates and generic document body content",
            class: RoundTripClass::Lossy,
            loss: Some("binary rendition bytes, unreferenced entries, unmapped predicates or body content are named by path"),
        },
        ConstructClass {
            surface: Surface::AasJson,
            construct: "the AAS environment (shells, submodels, submodel elements, qualifiers, administration, concept descriptions, opaque extra fields)",
            class: RoundTripClass::Lossless,
            loss: None,
        },
        ConstructClass {
            surface: Surface::AasJson,
            construct: "a generic Selagraph document flattened to submodel elements",
            class: RoundTripClass::Lossy,
            loss: Some("the path of the table, block, code, figure slot, sanitized idShort or inline construct"),
        },
        ConstructClass {
            surface: Surface::LinkMl,
            construct: "LinkML schema metadata, prefixes, classes, slots, attributes, enums and types",
            class: RoundTripClass::Lossless,
            loss: None,
        },
        ConstructClass {
            surface: Surface::LinkMl,
            construct: "unmapped LinkML schema keys and generic document instance content",
            class: RoundTripClass::Lossy,
            loss: Some("the path of the schema key or document instance content"),
        },
        ConstructClass {
            surface: Surface::Shacl,
            construct: "SHACL 1.2 node shapes and property shapes with the mapped constraints",
            class: RoundTripClass::Lossless,
            loss: None,
        },
        ConstructClass {
            surface: Surface::Shacl,
            construct: "instance content and SHACL constraints outside the mapped property shapes",
            class: RoundTripClass::Lossy,
            loss: Some("document instance content or the shape path and predicate IRI"),
        },
        ConstructClass {
            surface: Surface::Owl,
            construct: "OWL 2 ontology prefixes, classes, properties, individuals and their triples",
            class: RoundTripClass::Lossless,
            loss: None,
        },
        ConstructClass {
            surface: Surface::Owl,
            construct: "document instance content as named individuals and constraints OWL 2 does not express in the generated ontology",
            class: RoundTripClass::Lossy,
            loss: Some("document containment (parent/child structure) or the class/slot path of the constraint"),
        },
        ConstructClass {
            surface: Surface::Xliff,
            construct: "XLIFF 2.2 units with identifier, name, file, source, target, segments with inline markup and notes",
            class: RoundTripClass::Lossless,
            loss: None,
        },
        ConstructClass {
            surface: Surface::Xliff,
            construct: "generic document structure, inline markup and block metadata flattened into units",
            class: RoundTripClass::Lossy,
            loss: Some("document structure, inline constructs, block metadata and unsupported nodes by path"),
        },
    ]
}

/// The path and alias of a native `include` node, as the native syntax
/// writes it (`include "path" [as name]`).
pub(crate) fn include_spec(node: &crate::core::Node) -> Option<crate::surface::IncludeSpec> {
    match node.content.first() {
        Some(crate::core::Value::Text(text)) => crate::surface::parse_include_spec(text),
        _ => None,
    }
}

/// The output of a conversion or projection.
#[derive(Debug, Clone, PartialEq)]
pub struct ConvertOutput {
    /// The converted text.
    pub text: String,
    /// The constructs a lossy surface could not carry.
    pub losses: Vec<Loss>,
    /// The diagnostics the source parse recovered from (for a Selagraph
    /// source that parses with recoverable diagnostics).
    pub diagnostics: Vec<Diagnostic>,
}

/// A round-trip report (Core II, *Round trip*; Extension 2, *Round-trip
/// classes and loss reports*).
#[derive(Debug, Clone, PartialEq)]
pub struct RoundTripReport {
    /// The surface the graph was projected to.
    pub surface: Surface,
    /// The projected text.
    pub text: String,
    /// The class of the round trip.
    pub class: RoundTripClass,
    /// The path of every difference between the graph and the graph read
    /// back from the projected text.
    pub differences: Vec<String>,
    /// The loss report: one entry per difference and every declared loss.
    pub losses: Vec<Loss>,
}

/// Convert text from one surface to another.
///
/// Importing (`--from asciidoc|markdown|rst|cham|pandoc-json`, `--to sel`)
/// produces a Selagraph document whose sections and blocks are typed with the
/// ISO document model where the mappings fit, its inline text in the native
/// syntax, and a loss report naming every construct the surface could not
/// carry. Projecting (`--from sel`, `--to asciidoc|markdown|rst|cham`)
/// projects a model graph to the surface with the loss report of the
/// constructs the surface cannot carry.
pub fn convert(source: &str, from: Surface, to: Surface) -> Result<ConvertOutput, Vec<Diagnostic>> {
    convert_with_base(source, from, to, None)
}

/// As [`convert`], resolving the model imports of a Selagraph source relative
/// to `base`.
pub fn convert_with_base(
    source: &str,
    from: Surface,
    to: Surface,
    base: Option<&Path>,
) -> Result<ConvertOutput, Vec<Diagnostic>> {
    if from == to {
        let diagnostics = if from == Surface::Sel {
            read_sel(source, base)?.1
        } else {
            Vec::new()
        };
        return Ok(ConvertOutput {
            text: source.to_string(),
            losses: Vec::new(),
            diagnostics,
        });
    }
    match (from, to) {
        (from, Surface::Sel) => import_to_sel(source, from),
        (Surface::Sel, to) if to.has_projection() => {
            let (document, diagnostics) = read_sel(source, base)?;
            let projected = project_surface(&document, to)?;
            Ok(ConvertOutput {
                text: projected.text,
                losses: projected.losses,
                diagnostics,
            })
        }
        (from, to) if to.has_projection() => {
            let imported = import_to_sel(source, from)?;
            let document = crate::parser::parse(&imported.text)?;
            let projected = project_surface(&document, to)?;
            Ok(ConvertOutput {
                text: projected.text,
                losses: projected
                    .losses
                    .into_iter()
                    .chain(imported.losses)
                    .collect(),
                diagnostics: imported.diagnostics,
            })
        }
        (Surface::Sel, to) => Err(unsupported_target(to.name())),
        (_, to) => Err(unsupported_target_for(from, to)),
    }
}

fn unsupported_target(target: &str) -> Vec<Diagnostic> {
    vec![Diagnostic {
        constraint: Some("target: an export surface, not an import surface".to_string()),
        suggestion: None,
        code: "SG-Unresolved-006".to_string(),
        path: "document".to_string(),
        slot: None,
        value: Some(target.to_string()),
        message: format!("the surface `{target}` is an import surface: it has no projection"),
        span: None,
    }]
}

fn unsupported_target_for(from: Surface, to: Surface) -> Vec<Diagnostic> {
    let _ = from;
    unsupported_target(to.name())
}

/// Import a surface text into a Selagraph document, returning the native text
/// and the loss report of the surface.
pub fn import_to_sel(source: &str, surface: Surface) -> Result<ConvertOutput, Vec<Diagnostic>> {
    let parsed: Result<SurfaceDoc, String> = match surface {
        Surface::Sel => {
            return Ok(ConvertOutput {
                text: source.to_string(),
                losses: Vec::new(),
                diagnostics: Vec::new(),
            })
        }
        Surface::AsciiDoc => Ok(asciidoc::parse(source)),
        Surface::Markdown => Ok(markdown::parse(source)),
        Surface::Rst => {
            return match rst::parse(source) {
                Ok(doc) => Ok(render_import(&doc)),
                Err(errors) => Err(errors),
            }
        }
        Surface::Cham => return cham::import(source),
        Surface::PandocJson => pandoc::parse(source),
        Surface::NisoSts => niso_sts::parse(source),
        Surface::Jats => jats::parse(source),
        Surface::Dita => dita::parse(source),
        Surface::S1000d => s1000d::parse(source),
        Surface::Iirds => iirds::parse(source),
        Surface::AasJson => aas::parse(source),
        Surface::LinkMl => linkml::parse(source),
        Surface::Shacl => shacl::parse(source),
        Surface::Owl => owl::parse(source),
        Surface::Xliff => xliff::parse(source),
    };
    match parsed {
        Ok(doc) => Ok(render_import(&doc)),
        Err(message) => Err(vec![support::surface_diagnostic(surface.name(), message)]),
    }
}

fn render_import(doc: &ast::SurfaceDoc) -> ConvertOutput {
    let (text, losses) = ast::render_sel(doc);
    ConvertOutput {
        text,
        losses,
        diagnostics: Vec::new(),
    }
}

/// Import a surface text straight to a model graph.
///
/// The surface text is read into the surface document model, rendered as
/// Selagraph and parsed; the loss report of the surface import is returned
/// alongside the graph.
pub fn import_to_document(
    source: &str,
    surface: Surface,
) -> Result<(Document, Vec<Loss>), Vec<Diagnostic>> {
    let imported = import_to_sel(source, surface)?;
    let document = crate::parser::parse(&imported.text)?;
    Ok((document, imported.losses))
}

/// Project a model graph to a surface, reporting the losses of the surface.
pub fn project_surface(
    document: &Document,
    target: Surface,
) -> Result<ConvertOutput, Vec<Diagnostic>> {
    if let Some((text, losses)) = export_surface(document, target) {
        return Ok(ConvertOutput {
            text,
            losses,
            diagnostics: Vec::new(),
        });
    }
    match target {
        Surface::Sel => Err(unsupported_target("sel")),
        Surface::PandocJson => Err(unsupported_target("pandoc-json")),
        _ => Err(unsupported_target(target.name())),
    }
}

/// The text and loss report of projecting `document` to an export surface, or
/// `None` where the surface has no projection.
pub fn export_surface(document: &Document, surface: Surface) -> Option<(String, Vec<Loss>)> {
    match surface {
        Surface::Sel | Surface::PandocJson => None,
        Surface::AsciiDoc => Some(asciidoc::write(document)),
        Surface::Markdown => Some(markdown_write::write(document)),
        Surface::Rst => Some(rst_write::write(document)),
        Surface::Cham => Some(cham::write(document)),
        Surface::NisoSts => Some(niso_sts::write(document)),
        Surface::Jats => Some(jats::write(document)),
        Surface::Dita => Some(dita::write(document)),
        Surface::S1000d => Some(s1000d::write(document)),
        Surface::Iirds => Some(iirds::write(document)),
        Surface::AasJson => Some(aas::write(document)),
        Surface::LinkMl => Some(linkml::write(document)),
        Surface::Shacl => Some(shacl::write(document)),
        Surface::Owl => Some(owl::write(document)),
        Surface::Xliff => Some(xliff::write(document)),
    }
}

/// The loss report of projecting `document` to an export surface (the same
/// entries as [`export_surface`] produces), or `None` where the surface has no
/// projection.
pub fn export_losses(document: &Document, surface: Surface) -> Option<Vec<Loss>> {
    export_surface(document, surface).map(|(_, losses)| losses)
}

/// Read a Selagraph document with the parser's recovery: the graph and the
/// diagnostics the parse recovered from.
pub fn read_sel(
    source: &str,
    base: Option<&Path>,
) -> Result<(Document, Vec<Diagnostic>), Vec<Diagnostic>> {
    let options = crate::parser::ParseOptions {
        base,
        ..crate::parser::ParseOptions::default()
    };
    let output = crate::parser::parse_recovering(source, &options)?;
    Ok((output.document, output.diagnostics))
}

/// Round-trip a model graph through a surface (Core II, *Round trip*;
/// Extension 2, *Round-trip classes and loss reports*).
///
/// The graph is projected to the surface, the projected text is read back
/// into a graph and the two graphs are compared. The report names every
/// difference by path and carries the declared losses of the surface, so the
/// loss report names each difference.
pub fn round_trip(
    document: &Document,
    surface: Surface,
) -> Result<RoundTripReport, Vec<Diagnostic>> {
    if surface == Surface::Sel {
        return Ok(RoundTripReport {
            surface,
            text: String::new(),
            class: RoundTripClass::Lossless,
            differences: Vec::new(),
            losses: Vec::new(),
        });
    }
    let projected = project_surface(document, surface)?;
    let back = if surface == Surface::Sel {
        document.clone()
    } else {
        import_to_document(&projected.text, surface)?.0
    };
    let differences = graph_differences(&document.root, &back.root);
    let mut losses = projected.losses;
    for difference in &differences {
        if !losses.iter().any(|loss| loss.path == *difference) {
            losses.push(Loss {
                path: difference.clone(),
                reason: format!(
                    "the {} projection does not carry this value through a round trip",
                    surface.name()
                ),
            });
        }
    }
    let class = if differences.is_empty() && losses.is_empty() {
        RoundTripClass::Lossless
    } else {
        RoundTripClass::Lossy
    };
    Ok(RoundTripReport {
        surface,
        text: projected.text,
        class,
        differences,
        losses,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_parse_their_names() {
        assert_eq!(Surface::parse_name("sel"), Some(Surface::Sel));
        assert_eq!(Surface::parse_name("asciidoc"), Some(Surface::AsciiDoc));
        assert_eq!(Surface::parse_name("adoc"), Some(Surface::AsciiDoc));
        assert_eq!(Surface::parse_name("markdown"), Some(Surface::Markdown));
        assert_eq!(Surface::parse_name("md"), Some(Surface::Markdown));
        assert_eq!(
            Surface::parse_name("pandoc-json"),
            Some(Surface::PandocJson)
        );
        assert_eq!(Surface::parse_name("nope"), None);
    }

    #[test]
    fn the_declared_classes_cover_the_specification_table() {
        let classes = round_trip_classes();
        assert!(classes
            .iter()
            .any(|entry| entry.surface == Surface::AsciiDoc
                && entry.class == RoundTripClass::Lossless));
        assert!(classes
            .iter()
            .any(|entry| entry.surface == Surface::Markdown
                && entry.construct.contains("depth beyond six")
                && entry.class == RoundTripClass::Lossy));
        assert!(classes
            .iter()
            .any(|entry| entry.surface == Surface::Markdown
                && entry.construct == "raw HTML"
                && entry.class == RoundTripClass::Normalized
                && entry.loss.is_some()));
    }

    #[test]
    fn asciidoc_imports_as_a_model_fill_in_that_checks_clean() {
        let source = "\
= Sample standard
:docnumber: 123
:edition: 1
:language: en

== Scope

This document specifies the sample { type: math.formula, surface: asciimath | t_90 }.

== Terms and definitions

* rice
* paddy

== Normative references

* [[[iso712,ISO 712]]] Cereals and cereal products — Determination of moisture content

[source,ruby]
----
puts \"hello\"
----
";
        let output = convert(source, Surface::AsciiDoc, Surface::Sel).expect("the import converts");
        let document = crate::parser::parse(&output.text).expect("the imported text parses");
        assert_eq!(document.root.type_value, "iso-standard.document");
        assert_eq!(
            document.root.slots.get("title"),
            Some(&crate::core::Value::Text("Sample standard".to_string()))
        );
        let sections: Vec<&crate::core::Node> = collect_sections(&document.root);
        let scope = sections
            .iter()
            .find(|node| node.type_value == "iso-standard.section.scope")
            .expect("Scope is typed with the ISO document model");
        assert_eq!(
            scope.slots.get("title"),
            Some(&crate::core::Value::Text("Scope".to_string()))
        );
        let terms = sections
            .iter()
            .find(|node| node.type_value == "iso-standard.section.terms")
            .expect("Terms and definitions delegates its title");
        assert!(terms.slots.contains_key("title-from"));
        assert!(sections
            .iter()
            .any(|node| node.type_value == "iso-standard.section.normref"));
        assert!(crate::check::check(&document).is_empty());
        assert!(crate::eval::evaluate(&document).is_ok());
    }

    fn collect_sections(node: &crate::core::Node) -> Vec<&crate::core::Node> {
        let mut out = Vec::new();
        for value in &node.content {
            if let crate::core::Value::Node(child) = value {
                if child.slots.contains_key("depth") {
                    out.push(child.as_ref());
                }
                out.extend(collect_sections(child.as_ref()));
            }
        }
        out
    }
}
