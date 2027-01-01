//! The JATS 1.4 surface (Journal Article Tag Suite, NISO Z39.96-2024;
//! Extension 2, *Document surfaces*).
//!
//! [`parse`] reads a JATS 1.4 `<article>` (the archiving namespace
//! `http://jats.nlm.nih.gov/ns/archiving/1.4/`): the front matter
//! (`article-title`, `journal-title`, `article-id`, volume, issue, pages,
//! year, `abstract`), the `body` sections and blocks and the `back`
//! references. [`write()`] projects a model graph to a JATS 1.4 article.
//!
//! Survives a round trip: section nesting, identifiers and titles, paragraphs
//! with emphasis, strong, code, cross-references, links, footnotes and inline
//! formulas, bullet and ordered lists, tables with header rows, figures with
//! path and title, code blocks, boxed notes, quotes with attribution, the
//! references and the metadata fields named above.
//!
//! Reported as a loss: a node type, slot, inline construct, raw block or
//! expression with no JATS element or attribute today names its path in the
//! loss report; the remaining content is written as paragraphs. Code language
//! and code-block titles have no JATS `preformat` attribute and are reported.

use crate::core::Document;
use crate::interop::ast::SurfaceDoc;
use crate::interop::standards_xml;
use crate::interop::support::XmlFlavor;
use crate::projections::Loss;

/// The flavor of the JATS 1.4 surface.
pub const FLAVOR: XmlFlavor = XmlFlavor::Jats;

/// Read a JATS 1.4 article into the surface document model.
pub fn parse(source: &str) -> Result<SurfaceDoc, String> {
    standards_xml::parse(FLAVOR, source)
}

/// Project a model graph to a JATS 1.4 article with its loss report.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    standards_xml::write(FLAVOR, document)
}
