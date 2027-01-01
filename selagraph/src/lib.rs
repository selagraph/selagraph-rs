//! The Selagraph reference implementation.
//!
//! Selagraph is a model graph authoring language: a document is a programmable
//! model graph — the text model, LutaML models and imported models as nodes of
//! one graph — computed by a pure evaluator and projected and flattened into
//! every output form (Selagraph Core 0, *The model graph*). The specification
//! is the Core and Extension series at <https://www.selagraph.org/docs/>; the
//! conformance suite every runtime runs is [selagraph/testsuite].
//!
//! Rust-first: the engine is written once here. Every runtime — Ruby, Python,
//! TypeScript — binds to it through `selagraph-ffi` (the C ABI) or its
//! WebAssembly build, and no runtime re-implements a rule of the language.
//!
//! - [`core`] — the model graph: nodes, values and diagnostics.
//! - [`conformance`] — runs the conformance suite.
//! - [`grammar`] — the PARG grammar source and its sealed artifact.
//! - [`parser`] — reads a document through the sealed grammar artifact.
//! - [`cache`] — the vocabulary cache: imported model schemas loaded once and
//!   reused while the document's imports and model files are unchanged.
//! - [`lml`] — the LML model schemas a document imports, through lutaml-rs.
//! - [`validate`] — document-level validation: identifiers, resources,
//!   references, units, schemes, CURIEs, language and script registers and
//!   lexical spans (Extension 5, *The constraints checked*; R3).
//! - [`registers`] — the ISO 639 language and ISO 15924 script registers.
//! - [`model`] — the Selagraph model file: the LML subset through lutaml-rs
//!   plus the Selagraph model extension AST, diagnostics and spans.
//! - [`annotation`] — annotation profiles: the base annotation model, marker
//!   and entry reading, the CHAM profile and its diagnostics (Extension 8).
//! - [`modules`] — the built-in modules: `iso-standard`, `rice`,
//!   `annotation` and `cham`.
//! - [`registry`] — the model registry and the lockfile (Extension 1, *The
//!   model registry and the lockfile*).
//! - [`data`] — data blocks, their formats and their schemas.
//! - [`inline`] — inline constructs read from content.
//! - [`collection`] — collections and cross-document references.
//! - [`change`] — semantic diff, canonical diff, three-way merge, change sets
//!   and review annotations (Extension 10).
//! - [`check`] — static checking of expressions and template calls against the
//!   resolved vocabulary (Core II, *Static checking*).
//! - [`eval`] — evaluates the graph: expressions, templates, rules,
//!   assertions; incrementally through [`eval::IncrementalEvaluator`], which
//!   caches each node under the tuple of its inputs (Core II, *Incremental and
//!   streaming evaluation*).
//! - [`message`] — message formatting: `plural` and `select` variants
//!   resolved by the locale of the node (Extension 6, *Message formatting*).
//! - [`locales`] — the shipped diagnostic message catalogues: localized
//!   templates by diagnostic code, selected by the document locale, the
//!   command line's `--locale` or the language server's `locale` setting
//!   (Extension 3, *Localization*).
//! - [`projections`] — projects and flattens the graph (including the `pdf`,
//!   `svg` and `epub` presentation targets); streams the `text` and `html`
//!   targets node by node in graph order ([`projections::project_stream`]).
//! - [`a11y`] — automated accessibility conformance: WCAG 2.2 AA checks for
//!   the HTML and SVG projections, structural PDF/UA-2 checks and measured
//!   gaps, EPUB 3 accessibility checks and the Accessibility Conformance
//!   Report artifact (selagraph/selagraph-rs#150).
//! - [`localization`] — XLIFF 2.2 export/import with stable segment
//!   identifiers, MessageFormat 2 message output and the localization guide
//!   artifact (selagraph/selagraph-rs#150).
//! - [`provenance`] — signed content provenance manifests with source PID and
//!   hash, component identifiers, timestamp, engine version, optional AI-use
//!   disclosure and the NISO TRACE / C2PA compatibility mapping
//!   (selagraph/selagraph-rs#151).
//! - [`confine`] — path confinement for untrusted documents, imports and
//!   includes shared by the CLI, MCP and LSP (selagraph/selagraph-rs#152).
//! - [`mod@canonical`] — the deterministic canonical serialization of the graph
//!   (Core II, *Canonical serialization of the graph*).
//! - [`schema`] — machine-readable model descriptions and their JSON Schema
//!   projection (Core II, *Machine-readable model descriptions*).
//! - [`vfs`] — the in-memory file map the conformance suite runs from on
//!   targets without a filesystem.
//!
//! Each module reports one stable diagnostic until the issue that fills it
//! lands (selagraph/selagraph#15–#22).
//!
//! [selagraph/testsuite]: https://github.com/selagraph/testsuite

#![deny(unsafe_code)]
// A diagnostic carries its source span by value: it is the public diagnostic
// shape every consumer reads, so its size is intentional.
#![allow(clippy::result_large_err)]

/// The version of the engine: the release the crate publishes under.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The major version of the C ABI (`SELAGRAPH_ABI_VERSION` in
/// `selagraph-ffi/include/selagraph.h`).
///
/// The ABI version is independent of [`VERSION`]: the engine release follows
/// its own versioning and may change in any 1.x revision without an ABI
/// change. It is `1` for the ABI of Edition 1.0 and is bumped only by an
/// incompatible ABI change — a removed or renamed export, a changed parameter
/// or return type, or a changed meaning of an existing field. Additions in
/// 1.x (a new export, a new field of a result, a new diagnostic field) keep
/// the same major.
pub const ABI_VERSION: u32 = 1;

pub mod a11y;
pub mod algebra;
pub mod annotation;
pub mod cache;
pub mod canonical;
pub mod canonical_lml;
pub mod change;
pub mod check;
pub mod collection;
pub mod confine;
pub mod conformance;
pub mod core;
pub mod data;
pub mod eval;
pub mod evaluator;
pub mod fmt;
pub mod grammar;
pub mod inline;
pub mod interop;
pub mod lml;
pub mod locales;
pub mod localization;
pub mod materialize;
pub mod message;
pub mod model;
pub mod model_import;
pub mod modules;
pub mod parser;
pub mod primmel;
pub mod profile;
pub mod projections;
pub mod provenance;
pub mod registers;
pub mod registry;
pub mod schema;
pub mod security;
pub mod selm_profile;
pub mod surface;
pub mod transform;
pub mod validate;
pub mod vfs;

pub use canonical::canonical;

pub use algebra::{Date, DateTime, Duration, Era, Formula, Interval, Temporal, Time, Version};
pub use core::{Diagnostic, Document, Node, Quantity, Span, TypeValue, Value};
pub use eval::templates::{Parameter, Template, Templates, View};
pub use lml::Vocabulary;
pub use parser::{ParseOptions, ParseOutput};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_is_the_crate_version() {
        assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
        assert_eq!(VERSION.split('.').count(), 3);
    }

    #[test]
    fn the_abi_version_is_the_edition_1_major() {
        // The C ABI major is independent of the crate version: 1 for the ABI
        // of Edition 1.0, and additions in 1.x do not bump it.
        assert_eq!(ABI_VERSION, 1);
    }
}
