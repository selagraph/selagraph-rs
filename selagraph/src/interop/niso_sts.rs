//! The NISO STS surface (NISO Standards Tag Suite, STS 1.2; Extension 2,
//! *Document surfaces*).
//!
//! [`parse`] reads a NISO STS `<standard>` (`http://www.niso.org/schemas/sts/1.2`):
//! the `std-meta` title, designation and identifiers (`docnumber`), the
//! `body` sections and blocks and the `back` references. [`write()`] projects a
//! model graph to a NISO STS standard.
//!
//! Survives a round trip: section nesting, identifiers and titles, paragraphs
//! with common inline markup, lists, tables with header rows, figures, code
//! blocks, boxed notes, quotes with attribution, references, and the metadata
//! title, designation, docnumber, edition and language.
//!
//! Reported as a loss: any node type, slot, inline construct, raw block or
//! expression NISO STS has no element for is named by path; the remaining
//! content is written as paragraphs.

use crate::core::Document;
use crate::interop::ast::SurfaceDoc;
use crate::interop::standards_xml;
use crate::interop::support::XmlFlavor;
use crate::projections::Loss;

/// The flavor of the NISO STS surface.
pub const FLAVOR: XmlFlavor = XmlFlavor::NisoSts;

/// Read a NISO STS standard into the surface document model.
pub fn parse(source: &str) -> Result<SurfaceDoc, String> {
    standards_xml::parse(FLAVOR, source)
}

/// Project a model graph to a NISO STS standard with its loss report.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    standards_xml::write(FLAVOR, document)
}
