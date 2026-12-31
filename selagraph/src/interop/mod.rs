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
use crate::projections::Loss;

pub mod asciidoc;
pub mod ast;
pub mod cham;
pub mod inline;
pub mod markdown;
pub mod markdown_write;
pub mod pandoc;
pub mod rst;
pub mod rst_write;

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
}

impl Surface {
    /// Read a surface name: `sel`, `asciidoc` (`adoc`), `markdown` (`md`),
    /// `rst` (`restructuredtext`) or `cham`, or `pandoc-json` (`pandoc`).
    pub fn parse_name(name: &str) -> Option<Surface> {
        match name.trim().to_ascii_lowercase().as_str() {
            "sel" | "selagraph" => Some(Surface::Sel),
            "asciidoc" | "adoc" => Some(Surface::AsciiDoc),
            "markdown" | "md" => Some(Surface::Markdown),
            "rst" | "restructuredtext" | "restructured-text" => Some(Surface::Rst),
            "cham" => Some(Surface::Cham),
            "pandoc-json" | "pandoc" | "json-pandoc" => Some(Surface::PandocJson),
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
        }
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
        }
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
            _ => None,
        }
    }

    /// The surface a document path names, by its extension.
    pub fn from_path(path: &Path) -> Option<Surface> {
        path.extension()
            .and_then(|extension| extension.to_str())
            .and_then(Surface::from_extension)
    }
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
        (
            Surface::AsciiDoc
            | Surface::Markdown
            | Surface::Rst
            | Surface::Cham
            | Surface::PandocJson,
            Surface::Sel,
        ) => import_to_sel(source, from),
        (
            Surface::AsciiDoc
            | Surface::Markdown
            | Surface::Rst
            | Surface::Cham
            | Surface::PandocJson,
            Surface::AsciiDoc | Surface::Markdown | Surface::Rst | Surface::Cham,
        ) => {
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
        (Surface::Sel, Surface::AsciiDoc | Surface::Markdown | Surface::Rst | Surface::Cham) => {
            let (document, diagnostics) = read_sel(source, base)?;
            let projected = project_surface(&document, to)?;
            Ok(ConvertOutput {
                text: projected.text,
                losses: projected.losses,
                diagnostics,
            })
        }
        (Surface::Sel, Surface::PandocJson) => Err(unsupported_target("pandoc-json")),
        (Surface::Sel, Surface::Sel) => unreachable!("from == to returned above"),
        (_, Surface::PandocJson) => Err(unsupported_target_for(from, to)),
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
    match surface {
        Surface::Sel => Ok(ConvertOutput {
            text: source.to_string(),
            losses: Vec::new(),
            diagnostics: Vec::new(),
        }),
        Surface::AsciiDoc => {
            let doc = asciidoc::parse(source);
            Ok(render_import(&doc))
        }
        Surface::Markdown => {
            let doc = markdown::parse(source);
            Ok(render_import(&doc))
        }
        Surface::Rst => match rst::parse(source) {
            Ok(doc) => Ok(render_import(&doc)),
            Err(errors) => Err(errors),
        },
        Surface::Cham => cham::import(source),
        Surface::PandocJson => match pandoc::parse(source) {
            Ok(doc) => Ok(render_import(&doc)),
            Err(message) => Err(vec![Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Surface-001".to_string(),
                path: "document".to_string(),
                slot: None,
                value: None,
                message: format!("pandoc-json: {message}"),
                span: None,
            }]),
        },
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
    match target {
        Surface::AsciiDoc => {
            let (text, losses) = asciidoc::write(document);
            Ok(ConvertOutput {
                text,
                losses,
                diagnostics: Vec::new(),
            })
        }
        Surface::Markdown => {
            let (text, losses) = markdown_write::write(document);
            Ok(ConvertOutput {
                text,
                losses,
                diagnostics: Vec::new(),
            })
        }
        Surface::Rst => {
            let (text, losses) = rst_write::write(document);
            Ok(ConvertOutput {
                text,
                losses,
                diagnostics: Vec::new(),
            })
        }
        Surface::Cham => {
            let (text, losses) = cham::write(document);
            Ok(ConvertOutput {
                text,
                losses,
                diagnostics: Vec::new(),
            })
        }
        Surface::Sel => Err(unsupported_target("sel")),
        Surface::PandocJson => Err(unsupported_target("pandoc-json")),
    }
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
