//! The value algebra of Extension 6: *Types and values*.
//!
//! The value kinds beyond the scalars of Core I — temporal values and
//! intervals, versions, formulas, units and dimensions and the ISO 24229
//! conversion systems — live here. The parser and the evaluator read them as
//! [`crate::core::Value`] variants; the static checker types them; the
//! projections render them.

pub mod diagram;
pub mod diagram_render;
pub mod formula;
pub mod temporal;
pub mod translit;
pub mod units;
pub mod version;

pub use diagram::{Diagram, DiagramEdge, DiagramError, DiagramNode};
pub use formula::{Formula, FormulaError, FormulaTree};
pub use temporal::{Date, DateTime, Duration, Era, Interval, Temporal, Time};
pub use version::{Version, VersionComponents, VersionError, VersionRegistry, VersionScheme};
