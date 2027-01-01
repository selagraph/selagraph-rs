//! The DITA surface (Darwin Information Typing Architecture 1.3 and the 2.0
//! preview; Extension 2, *Document surfaces*).
//!
//! [`parse`] reads a DITA `<topic>` (`urn:oasis:names:tc:dita:xsd:topic.xsd:1.3`,
//! or the 2.0 preview namespace) or a DITA `<map>` with its `topicref`s. A
//! topic becomes the ISO document model with nested sections, paragraphs,
//! lists, tables, figures, code blocks, notes and quotes; a map becomes the
//! document title and typed `dita.topicref` nodes. [`write()`] projects a model
//! graph to a DITA 1.3 topic, or to a map when the document carries
//! `dita.topicref` nodes or the `dita-kind: map` metadata.
//!
//! Survives a round trip: topic title, section nesting with identifiers and
//! titles, paragraphs with DITA inline markup (`b`, `i`, `codeph`, `xref`,
//! `fn`, `image`), lists, tables with header rows, figures, code blocks with
//! their language in `outputclass`, notes and quotes.
//!
//! Reported as a loss: slots and node types with no DITA element (for instance
//! a title on a DITA note or a quote attribution) name their path; unknown
//! nodes are written as paragraphs. DITA 2.0 preview differences are not
//! distinguished in the output: the writer emits DITA 1.3 syntax with the
//! `ditaarch:DITAArchVersion` attribute.

use crate::core::Document;
use crate::interop::ast::SurfaceDoc;
use crate::interop::standards_xml;
use crate::interop::support::XmlFlavor;
use crate::projections::Loss;

/// The flavor of the DITA surface.
pub const FLAVOR: XmlFlavor = XmlFlavor::Dita;

/// Read a DITA topic or map into the surface document model.
pub fn parse(source: &str) -> Result<SurfaceDoc, String> {
    standards_xml::parse(FLAVOR, source)
}

/// Project a model graph to a DITA topic or map with its loss report.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    standards_xml::write(FLAVOR, document)
}
