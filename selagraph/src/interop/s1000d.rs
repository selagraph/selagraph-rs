//! The S1000D surface (S1000D Issue 6/7 data modules and BREX; Extension 2,
//! *Document surfaces*).
//!
//! [`parse`] reads a S1000D `<dmodule>` — its `identAndStatusSection` data
//! module code, language, issue and date metadata and its `content`
//! (`description`, `levelledPara`, `para`, tables, figures, lists, notes,
//! `verbatim`) — or a S1000D `<brex>` whose `structureObjectRule` and
//! `objectUseRule` rules become typed `s1000d.brex-rule` nodes. [`write()`]
//! projects a model graph to an S1000D Issue 6 data module, or to a BREX when
//! the document carries `s1000d.brex-rule` nodes or the `s1000d-kind: brex`
//! metadata.
//!
//! Survives a round trip: the data module code attributes (`dmCode`), the
//! language, issue number and date, the document title, section titles and
//! nested `levelledPara` structure, paragraphs, lists, tables, figures,
//! `verbatim` blocks, notes/warnings and the BREX rule identifiers, rule
//! kinds, object paths, allowed flags and descriptions.
//!
//! Reported as a loss: section identifiers and locales (S1000D
//! `levelledPara` carries neither), code language and code-block titles, figure
//! alternative text, quote attributions, bibliographic items (written as
//! paragraphs) and any node type or slot with no S1000D element; each names
//! its path. The BREX `identAndStatusSection` metadata beyond the title is
//! read into the document metadata and reported as a loss on import.

use crate::core::Document;
use crate::interop::ast::SurfaceDoc;
use crate::interop::standards_xml;
use crate::interop::support::XmlFlavor;
use crate::projections::Loss;

/// The flavor of the S1000D surface.
pub const FLAVOR: XmlFlavor = XmlFlavor::S1000d;

/// Read an S1000D data module or BREX into the surface document model.
pub fn parse(source: &str) -> Result<SurfaceDoc, String> {
    standards_xml::parse(FLAVOR, source)
}

/// Project a model graph to an S1000D data module or BREX with its loss
/// report.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    standards_xml::write(FLAVOR, document)
}
