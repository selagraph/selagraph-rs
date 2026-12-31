//! Units, dimensions and conversions (Extension 6, *Numbers and quantities*;
//! Extension 9, *Units and quantities*).
//!
//! A unit expression names a unit of the units model: a base unit with an SI
//! prefix (`µg`, `mg`, `km`), a derived unit (`%`, `°C`) or a product and
//! quotient of them (`m/s²`, `mg/kg`). Each unit expression has a dimension —
//! the exponents of the base dimensions — and a factor to the base unit of
//! that dimension. A conversion is explicit and names its target unit; an
//! operation on incompatible dimensions is a diagnostic; an unknown unit is
//! `SG-Unresolved-004`.
//!
//! The units model may also declare its own units as `units.unit` (or
//! `unitsml.unit`) nodes with a `symbol`, a `name` and a `dimension`; they are
//! read alongside the built-in table.

use std::collections::BTreeMap;
use std::fmt;

use crate::core::{Document, Node, Value};

/// A dimension: the exponents of the base dimensions of a unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Dimension {
    /// Mass (M).
    pub mass: i8,
    /// Length (L).
    pub length: i8,
    /// Time (T).
    pub time: i8,
    /// Thermodynamic temperature (Θ).
    pub temperature: i8,
    /// Electric current (I).
    pub current: i8,
    /// Amount of substance (N).
    pub amount: i8,
    /// Luminous intensity (J).
    pub luminous_intensity: i8,
}

impl Dimension {
    /// The dimensionless dimension.
    pub const NONE: Dimension = Dimension {
        mass: 0,
        length: 0,
        time: 0,
        temperature: 0,
        current: 0,
        amount: 0,
        luminous_intensity: 0,
    };

    fn mass() -> Self {
        Dimension {
            mass: 1,
            ..Dimension::NONE
        }
    }

    fn length() -> Self {
        Dimension {
            length: 1,
            ..Dimension::NONE
        }
    }

    fn time() -> Self {
        Dimension {
            time: 1,
            ..Dimension::NONE
        }
    }

    fn temperature() -> Self {
        Dimension {
            temperature: 1,
            ..Dimension::NONE
        }
    }

    fn current() -> Self {
        Dimension {
            current: 1,
            ..Dimension::NONE
        }
    }

    fn amount() -> Self {
        Dimension {
            amount: 1,
            ..Dimension::NONE
        }
    }

    fn luminous_intensity() -> Self {
        Dimension {
            luminous_intensity: 1,
            ..Dimension::NONE
        }
    }

    /// Whether the dimension is dimensionless.
    pub fn is_none(&self) -> bool {
        *self == Dimension::NONE
    }

    fn add(&self, other: &Dimension) -> Dimension {
        Dimension {
            mass: self.mass + other.mass,
            length: self.length + other.length,
            time: self.time + other.time,
            temperature: self.temperature + other.temperature,
            current: self.current + other.current,
            amount: self.amount + other.amount,
            luminous_intensity: self.luminous_intensity + other.luminous_intensity,
        }
    }

    fn subtract(&self, other: &Dimension) -> Dimension {
        Dimension {
            mass: self.mass - other.mass,
            length: self.length - other.length,
            time: self.time - other.time,
            temperature: self.temperature - other.temperature,
            current: self.current - other.current,
            amount: self.amount - other.amount,
            luminous_intensity: self.luminous_intensity - other.luminous_intensity,
        }
    }

    fn scaled(&self, exponent: i8) -> Dimension {
        Dimension {
            mass: self.mass * exponent,
            length: self.length * exponent,
            time: self.time * exponent,
            temperature: self.temperature * exponent,
            current: self.current * exponent,
            amount: self.amount * exponent,
            luminous_intensity: self.luminous_intensity * exponent,
        }
    }

    /// The name of the dimension for diagnostics: `mass`, `length`,
    /// `length·time^-2`, `dimensionless`.
    pub fn describe(&self) -> String {
        if self.is_none() {
            return "dimensionless".to_string();
        }
        let parts: [(&str, i8); 7] = [
            ("mass", self.mass),
            ("length", self.length),
            ("time", self.time),
            ("temperature", self.temperature),
            ("current", self.current),
            ("amount", self.amount),
            ("luminous-intensity", self.luminous_intensity),
        ];
        parts
            .iter()
            .filter(|(_, exponent)| *exponent != 0)
            .map(|(name, exponent)| {
                if *exponent == 1 {
                    (*name).to_string()
                } else {
                    format!("{name}^{exponent}")
                }
            })
            .collect::<Vec<_>>()
            .join("·")
    }
}

impl fmt::Display for Dimension {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.describe())
    }
}

/// A parsed unit expression: its dimension, the factor to the base unit of
/// that dimension and, for a single affine unit (`°C`), its offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnitExpr {
    /// The dimension of the unit expression.
    pub dimension: Dimension,
    /// The multiplicative factor to the base unit of the dimension.
    pub factor: f64,
    /// The additive offset to the base unit (`273.15` for `°C`).
    pub offset: f64,
}

impl UnitExpr {
    fn simple(dimension: Dimension, factor: f64, offset: f64) -> Self {
        UnitExpr {
            dimension,
            factor,
            offset,
        }
    }

    fn multiply(&self, other: &UnitExpr) -> UnitExpr {
        UnitExpr {
            dimension: self.dimension.add(&other.dimension),
            factor: self.factor * other.factor,
            offset: self.offset.max(other.offset),
        }
    }

    fn divide(&self, other: &UnitExpr) -> UnitExpr {
        UnitExpr {
            dimension: self.dimension.subtract(&other.dimension),
            factor: self.factor / other.factor,
            offset: self.offset,
        }
    }

    fn power(&self, exponent: i8) -> UnitExpr {
        UnitExpr {
            dimension: self.dimension.scaled(exponent),
            factor: self.factor.powi(i32::from(exponent)),
            offset: if exponent == 1 { self.offset } else { 0.0 },
        }
    }
}

struct UnitDef {
    dimension: Dimension,
    factor: f64,
    offset: f64,
}

fn base_unit(symbol: &str) -> Option<UnitDef> {
    let def = match symbol {
        "g" => UnitDef {
            dimension: Dimension::mass(),
            factor: 1.0,
            offset: 0.0,
        },
        "t" | "tonne" => UnitDef {
            dimension: Dimension::mass(),
            factor: 1e6,
            offset: 0.0,
        },
        "m" => UnitDef {
            dimension: Dimension::length(),
            factor: 1.0,
            offset: 0.0,
        },
        "s" => UnitDef {
            dimension: Dimension::time(),
            factor: 1.0,
            offset: 0.0,
        },
        "min" => UnitDef {
            dimension: Dimension::time(),
            factor: 60.0,
            offset: 0.0,
        },
        "h" => UnitDef {
            dimension: Dimension::time(),
            factor: 3600.0,
            offset: 0.0,
        },
        "d" => UnitDef {
            dimension: Dimension::time(),
            factor: 86_400.0,
            offset: 0.0,
        },
        "L" | "l" => UnitDef {
            // One litre is one cubic decimetre.
            dimension: Dimension::length().scaled(3),
            factor: 1e-3,
            offset: 0.0,
        },
        "K" => UnitDef {
            dimension: Dimension::temperature(),
            factor: 1.0,
            offset: 0.0,
        },
        "°C" => UnitDef {
            dimension: Dimension::temperature(),
            factor: 1.0,
            offset: 273.15,
        },
        "A" => UnitDef {
            dimension: Dimension::current(),
            factor: 1.0,
            offset: 0.0,
        },
        "mol" => UnitDef {
            dimension: Dimension::amount(),
            factor: 1.0,
            offset: 0.0,
        },
        "cd" => UnitDef {
            dimension: Dimension::luminous_intensity(),
            factor: 1.0,
            offset: 0.0,
        },
        "%" => UnitDef {
            dimension: Dimension::NONE,
            factor: 0.01,
            offset: 0.0,
        },
        "1" => UnitDef {
            dimension: Dimension::NONE,
            factor: 1.0,
            offset: 0.0,
        },
        "rad" => UnitDef {
            dimension: Dimension::NONE,
            factor: 1.0,
            offset: 0.0,
        },
        "Hz" => UnitDef {
            dimension: Dimension::time().scaled(-1),
            factor: 1.0,
            offset: 0.0,
        },
        "N" => UnitDef {
            dimension: Dimension {
                mass: 1,
                length: 1,
                time: -2,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "Pa" => UnitDef {
            dimension: Dimension {
                mass: 1,
                length: -1,
                time: -2,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "J" => UnitDef {
            dimension: Dimension {
                mass: 1,
                length: 2,
                time: -2,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "W" => UnitDef {
            dimension: Dimension {
                mass: 1,
                length: 2,
                time: -3,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "C" => UnitDef {
            dimension: Dimension {
                current: 1,
                time: 1,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "V" => UnitDef {
            dimension: Dimension {
                mass: 1,
                length: 2,
                time: -3,
                current: -1,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "F" => UnitDef {
            dimension: Dimension {
                mass: -1,
                length: -2,
                time: 4,
                current: 2,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "Ω" | "ohm" => UnitDef {
            dimension: Dimension {
                mass: 1,
                length: 2,
                time: -3,
                current: -2,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "S" => UnitDef {
            dimension: Dimension {
                mass: -1,
                length: -2,
                time: 3,
                current: 2,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "Wb" => UnitDef {
            dimension: Dimension {
                mass: 1,
                length: 2,
                time: -2,
                current: -1,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "T" => UnitDef {
            dimension: Dimension {
                mass: 1,
                time: -2,
                current: -1,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "H" => UnitDef {
            dimension: Dimension {
                mass: 1,
                length: 2,
                time: -2,
                current: -2,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "lm" => UnitDef {
            dimension: Dimension::luminous_intensity(),
            factor: 1.0,
            offset: 0.0,
        },
        "lx" => UnitDef {
            dimension: Dimension {
                length: -2,
                luminous_intensity: 1,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "Bq" => UnitDef {
            dimension: Dimension::time().scaled(-1),
            factor: 1.0,
            offset: 0.0,
        },
        "Gy" | "Sv" => UnitDef {
            dimension: Dimension {
                length: 2,
                time: -2,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "kat" => UnitDef {
            dimension: Dimension {
                amount: 1,
                time: -1,
                ..Dimension::NONE
            },
            factor: 1.0,
            offset: 0.0,
        },
        "Å" | "angstrom" => UnitDef {
            dimension: Dimension::length(),
            factor: 1e-10,
            offset: 0.0,
        },
        "bar" => UnitDef {
            dimension: Dimension {
                mass: 1,
                length: -1,
                time: -2,
                ..Dimension::NONE
            },
            factor: 1e5,
            offset: 0.0,
        },
        "eV" => UnitDef {
            dimension: Dimension {
                mass: 1,
                length: 2,
                time: -2,
                ..Dimension::NONE
            },
            factor: 1.602_176_634e-19,
            offset: 0.0,
        },
        "atm" => UnitDef {
            dimension: Dimension {
                mass: 1,
                length: -1,
                time: -2,
                ..Dimension::NONE
            },
            factor: 101_325.0,
            offset: 0.0,
        },
        _ => return None,
    };
    Some(def)
}

fn named_unit(name: &str) -> Option<UnitDef> {
    let lower = name.trim().to_ascii_lowercase();
    let (dimension, factor, offset) = match lower.as_str() {
        "gram" => (Dimension::mass(), 1.0, 0.0),
        "kilogram" => (Dimension::mass(), 1e3, 0.0),
        "milligram" => (Dimension::mass(), 1e-3, 0.0),
        "microgram" => (Dimension::mass(), 1e-6, 0.0),
        "nanogram" => (Dimension::mass(), 1e-9, 0.0),
        "tonne" => (Dimension::mass(), 1e6, 0.0),
        "metre" | "meter" => (Dimension::length(), 1.0, 0.0),
        "kilometre" | "kilometer" => (Dimension::length(), 1e3, 0.0),
        "centimetre" | "centimeter" => (Dimension::length(), 1e-2, 0.0),
        "millimetre" | "millimeter" => (Dimension::length(), 1e-3, 0.0),
        "micrometre" | "micrometer" => (Dimension::length(), 1e-6, 0.0),
        "nanometre" | "nanometer" => (Dimension::length(), 1e-9, 0.0),
        "second" => (Dimension::time(), 1.0, 0.0),
        "millisecond" => (Dimension::time(), 1e-3, 0.0),
        "minute" => (Dimension::time(), 60.0, 0.0),
        "hour" => (Dimension::time(), 3600.0, 0.0),
        "day" => (Dimension::time(), 86_400.0, 0.0),
        "litre" | "liter" => (Dimension::length().scaled(3), 1e-3, 0.0),
        "millilitre" | "milliliter" => (Dimension::length().scaled(3), 1e-6, 0.0),
        "percent" => (Dimension::NONE, 0.01, 0.0),
        "kelvin" => (Dimension::temperature(), 1.0, 0.0),
        "celsius" | "degree-celsius" => (Dimension::temperature(), 1.0, 273.15),
        "radian" => (Dimension::NONE, 1.0, 0.0),
        _ => return None,
    };
    Some(UnitDef {
        dimension,
        factor,
        offset,
    })
}

fn prefix_factor(prefix: &str) -> Option<f64> {
    Some(match prefix {
        "da" => 10.0,
        "k" => 1e3,
        "h" => 1e2,
        "d" => 1e-1,
        "c" => 1e-2,
        "m" => 1e-3,
        "µ" | "u" => 1e-6,
        "n" => 1e-9,
        "p" => 1e-12,
        "f" => 1e-15,
        "a" => 1e-18,
        "z" => 1e-21,
        "y" => 1e-24,
        "r" => 1e-27,
        "q" => 1e-30,
        "M" => 1e6,
        "G" => 1e9,
        "T" => 1e12,
        "P" => 1e15,
        "E" => 1e18,
        "Z" => 1e21,
        "Y" => 1e24,
        "R" => 1e27,
        "Q" => 1e30,
        _ => return None,
    })
}

/// Normalize the two spellings of the micro sign and trim.
fn normalize(unit: &str) -> String {
    unit.trim().replace('μ', "µ")
}

fn lookup_symbol(symbol: &str, extra: &BTreeMap<String, UnitExpr>) -> Option<UnitExpr> {
    if let Some(def) = base_unit(symbol) {
        return Some(UnitExpr::simple(def.dimension, def.factor, def.offset));
    }
    // The long names of the common units, as the units model and its
    // `units.quantity` slots spell them (`microgram`, `kilogram`, …).
    if let Some(def) = named_unit(symbol) {
        return Some(UnitExpr::simple(def.dimension, def.factor, def.offset));
    }
    // An SI prefix on a base unit: `kg`, `mg`, `µg`, `km`, `cm`, `mL`, `ms`.
    const PREFIXES: &[&str] = &[
        "da", "k", "h", "d", "c", "m", "µ", "u", "n", "p", "f", "a", "z", "y", "r", "q", "M", "G",
        "T", "P", "E", "Z", "Y", "R", "Q",
    ];
    for prefix in PREFIXES {
        let Some(rest) = symbol.strip_prefix(prefix) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        // Only the multiplicative base units take a prefix (an affine unit
        // such as `°C` does not).
        let base = match rest {
            "g" | "m" | "s" | "L" | "l" | "K" | "A" | "mol" | "cd" | "Hz" | "N" | "Pa" | "J"
            | "W" | "C" | "V" | "F" | "Ω" | "ohm" | "S" | "Wb" | "T" | "H" | "lm" | "lx" | "Bq"
            | "Gy" | "Sv" | "kat" | "bar" | "eV" => base_unit(rest)?,
            _ => continue,
        };
        let factor = prefix_factor(prefix)?;
        return Some(UnitExpr::simple(
            base.dimension,
            factor * base.factor,
            base.offset,
        ));
    }
    if let Some(found) = extra.get(symbol) {
        return Some(*found);
    }
    None
}

/// Parse a unit expression against the built-in units table.
pub fn parse_unit(unit: &str) -> Option<UnitExpr> {
    parse_unit_with(unit, &BTreeMap::new())
}

/// Parse a unit expression against the built-in units and the units the
/// document declares.
pub fn parse_unit_in(unit: &str, document: &Document) -> Option<UnitExpr> {
    let extra = declared_units(document);
    parse_unit_with(unit, &extra)
}

fn parse_unit_with(unit: &str, extra: &BTreeMap<String, UnitExpr>) -> Option<UnitExpr> {
    let normalized = normalize(unit);
    let chars: Vec<char> = normalized.chars().collect();
    let (expr, next) = parse_product(&chars, 0, extra)?;
    if chars[next..]
        .iter()
        .all(|character| character.is_whitespace())
    {
        Some(expr)
    } else {
        None
    }
}

fn skip_spaces(chars: &[char], mut index: usize) -> usize {
    while index < chars.len() && chars[index].is_whitespace() {
        index += 1;
    }
    index
}

fn parse_product(
    chars: &[char],
    start: usize,
    extra: &BTreeMap<String, UnitExpr>,
) -> Option<(UnitExpr, usize)> {
    let (mut left, mut index) = parse_factor(chars, start, extra)?;
    loop {
        index = skip_spaces(chars, index);
        match chars.get(index) {
            Some('*') | Some('·') | Some('⋅') => {
                let (right, next) = parse_factor(chars, index + 1, extra)?;
                left = left.multiply(&right);
                index = next;
            }
            Some('/') => {
                let (right, next) = parse_factor(chars, index + 1, extra)?;
                left = left.divide(&right);
                index = next;
            }
            _ => return Some((left, index)),
        }
    }
}

fn parse_factor(
    chars: &[char],
    start: usize,
    extra: &BTreeMap<String, UnitExpr>,
) -> Option<(UnitExpr, usize)> {
    let mut index = skip_spaces(chars, start);
    let mut expr = if chars.get(index) == Some(&'(') {
        let (inner, next) = parse_product(chars, index + 1, extra)?;
        index = skip_spaces(chars, next);
        if chars.get(index) != Some(&')') {
            return None;
        }
        index += 1;
        inner
    } else {
        let name_start = index;
        while index < chars.len() && is_unit_name_char(chars[index]) {
            index += 1;
        }
        let name: String = chars[name_start..index].iter().collect();
        if name.is_empty() {
            return None;
        }
        lookup_symbol(&name, extra)?
    };
    index = skip_spaces(chars, index);
    if let Some(exponent) = parse_exponent(chars, &mut index) {
        expr = expr.power(exponent);
    }
    Some((expr, index))
}

fn is_unit_name_char(character: char) -> bool {
    character.is_alphabetic() || matches!(character, '%' | '°' | 'µ' | 'Ω' | 'Å')
}

fn parse_exponent(chars: &[char], index: &mut usize) -> Option<i8> {
    let start = *index;
    if chars.get(*index) == Some(&'^') {
        *index += 1;
        let negative = chars.get(*index) == Some(&'-') || chars.get(*index) == Some(&'−');
        if negative {
            *index += 1;
        }
        let digits_start = *index;
        while *index < chars.len() && chars[*index].is_ascii_digit() {
            *index += 1;
        }
        if digits_start == *index {
            *index = start;
            return None;
        }
        let digits: String = chars[digits_start..*index].iter().collect();
        let value: i8 = digits.parse().ok()?;
        Some(if negative { -value } else { value })
    } else {
        let negative = chars.get(*index) == Some(&'⁻');
        if negative {
            *index += 1;
        }
        let mut value: Option<i8> = None;
        while let Some(&character) = chars.get(*index) {
            let Some(digit) = superscript_digit(character) else {
                break;
            };
            value = Some(value.unwrap_or(0) * 10 + digit);
            *index += 1;
        }
        match value {
            Some(value) => Some(if negative { -value } else { value }),
            None => {
                *index = start;
                None
            }
        }
    }
}

fn superscript_digit(character: char) -> Option<i8> {
    Some(match character {
        '⁰' => 0,
        '¹' => 1,
        '²' => 2,
        '³' => 3,
        '⁴' => 4,
        '⁵' => 5,
        '⁶' => 6,
        '⁷' => 7,
        '⁸' => 8,
        '⁹' => 9,
        _ => return None,
    })
}

/// The symbols of the built-in units table, in table order: the candidate
/// values a diagnostic suggestion names for an unknown unit.
pub const UNIT_SYMBOLS: &[&str] = &[
    "g", "m", "s", "min", "h", "d", "L", "l", "K", "°C", "A", "mol", "cd", "%", "1", "rad", "Ω",
    "ohm", "kg", "mg", "µg", "km", "cm", "mm", "mL", "ms",
];

/// The symbols a unit suggestion may name: the built-in units and the symbols
/// the document declares in its units model.
pub fn unit_candidates(document: &Document) -> Vec<String> {
    let mut candidates: Vec<String> = UNIT_SYMBOLS.iter().map(|s| s.to_string()).collect();
    for symbol in declared_units(document).keys() {
        if !candidates.contains(symbol) {
            candidates.push(symbol.clone());
        }
    }
    candidates
}

/// Whether a unit expression names a unit of the units model: the built-in
/// table or a unit the document declares. `None` names the unknown unit.
pub fn unknown_unit(unit: &str, document: &Document) -> Option<String> {
    if parse_unit(unit).is_some() {
        return None;
    }
    match parse_unit_in(unit, document) {
        Some(_) => None,
        None => Some(unit.trim().to_string()),
    }
}

/// The units a document declares in the units model: `units.unit` and
/// `unitsml.unit` nodes with a `symbol`, a `name` and a `dimension`.
pub fn declared_units(document: &Document) -> BTreeMap<String, UnitExpr> {
    let mut nodes = Vec::new();
    collect_unit_nodes(&document.root, &mut nodes);
    let mut units = BTreeMap::new();
    for node in nodes {
        let Some(Value::Text(symbol)) = node.slots.get("symbol") else {
            continue;
        };
        let symbol = normalize(symbol);
        if symbol.is_empty() {
            continue;
        }
        let dimension = match node.slots.get("dimension") {
            Some(Value::Text(dimension)) => parse_dimension(dimension),
            _ => Some(Dimension::NONE),
        };
        let Some(dimension) = dimension else {
            continue;
        };
        let expr = UnitExpr::simple(dimension, 1.0, 0.0);
        units.insert(symbol.clone(), expr);
        if let Some(Value::Text(name)) = node.slots.get("name") {
            let name = name.trim();
            if !name.is_empty() {
                units.insert(name.to_string(), expr);
            }
        }
    }
    units
}

fn collect_unit_nodes<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    let module = node
        .type_value
        .split_once('.')
        .map(|(module, _)| module)
        .unwrap_or("");
    if matches!(module, "units" | "unitsml") && node.type_value.ends_with(".unit") {
        out.push(node);
    }
    for value in node.slots.values() {
        collect_unit_nodes_in_value(value, out);
    }
    for value in &node.content {
        collect_unit_nodes_in_value(value, out);
    }
}

fn collect_unit_nodes_in_value<'a>(value: &'a Value, out: &mut Vec<&'a Node>) {
    match value {
        Value::Node(node) => collect_unit_nodes(node, out),
        Value::List(items) => {
            for item in items {
                collect_unit_nodes_in_value(item, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_unit_nodes_in_value(item, out);
            }
        }
        _ => {}
    }
}

/// Parse a dimension name of a declared unit: `mass`, `length`, `time`,
/// `temperature`, `current`, `amount`, `luminous-intensity`, `dimensionless`.
pub fn parse_dimension(name: &str) -> Option<Dimension> {
    let normalized = name.trim().to_ascii_lowercase().replace(['_', ' '], "-");
    Some(match normalized.as_str() {
        "" | "1" | "dimensionless" | "none" | "ratio" => Dimension::NONE,
        "mass" => Dimension::mass(),
        "length" => Dimension::length(),
        "time" => Dimension::time(),
        "temperature" | "thermodynamic-temperature" => Dimension::temperature(),
        "current" | "electric-current" => Dimension::current(),
        "amount" | "amount-of-substance" => Dimension::amount(),
        "luminous-intensity" | "luminous" => Dimension::luminous_intensity(),
        _ => return None,
    })
}

/// A unit conversion error: an unknown unit or incompatible dimensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnitError {
    /// The unit symbol resolves to no unit of the units model.
    UnknownUnit(String),
    /// The two units have incompatible dimensions.
    Incompatible {
        /// The source unit expression.
        from: String,
        /// The target unit expression.
        to: String,
        /// The dimension of the source.
        from_dimension: String,
        /// The dimension of the target.
        to_dimension: String,
    },
}

/// Convert `number` (with an optional absolute `uncertainty`) from `from` to
/// `to` through the base unit of their shared dimension. The significant
/// figures of the input are not part of the arithmetic here; the caller
/// carries them.
pub fn convert(
    number: f64,
    uncertainty: Option<f64>,
    from: &str,
    to: &str,
    document: &Document,
) -> Result<(f64, Option<f64>), UnitError> {
    let source = parse_unit_in(from, document)
        .ok_or_else(|| UnitError::UnknownUnit(from.trim().to_string()))?;
    let target =
        parse_unit_in(to, document).ok_or_else(|| UnitError::UnknownUnit(to.trim().to_string()))?;
    if source.dimension != target.dimension {
        return Err(UnitError::Incompatible {
            from: from.trim().to_string(),
            to: to.trim().to_string(),
            from_dimension: source.dimension.describe(),
            to_dimension: target.dimension.describe(),
        });
    }
    if normalize(from) == normalize(to) {
        return Ok((number, uncertainty));
    }
    let base = number * source.factor + source.offset;
    let converted = (base - target.offset) / target.factor;
    let scale = source.factor / target.factor;
    Ok((converted, uncertainty.map(|value| value * scale)))
}

/// The dimension of a unit expression in the document's units model.
pub fn dimension_of(unit: &str, document: &Document) -> Option<Dimension> {
    parse_unit_in(unit, document).map(|expr| expr.dimension)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;

    fn empty_document() -> Document {
        parse("").expect("the empty document parses")
    }

    #[test]
    fn the_specification_units_have_dimensions() {
        let document = empty_document();
        let celsius = parse_unit_in("°C", &document).unwrap();
        assert_eq!(celsius.dimension, Dimension::temperature());
        let gravity = parse_unit_in("m/s²", &document).unwrap();
        assert_eq!(
            gravity.dimension,
            Dimension {
                length: 1,
                time: -2,
                ..Dimension::NONE
            }
        );
        assert_eq!(gravity.factor, 1.0);
        let ratio = parse_unit_in("mg/kg", &document).unwrap();
        assert!(ratio.dimension.is_none());
        assert!((ratio.factor - 1e-6).abs() < 1e-15);
        assert!(parse_unit_in("blorps", &document).is_none());
        assert_eq!(
            unknown_unit("blorps", &document),
            Some("blorps".to_string())
        );
        assert_eq!(unknown_unit("µg", &document), None);
    }

    #[test]
    fn unit_conversions_use_dimensions_and_affine_offsets() {
        let document = empty_document();
        let (kelvin, _) = convert(25.0, None, "°C", "K", &document).unwrap();
        assert!((kelvin - 298.15).abs() < 1e-9);
        let (degrees, _) = convert(298.15, None, "K", "°C", &document).unwrap();
        assert!((degrees - 25.0).abs() < 1e-9);
        let (centimetres, _) = convert(9.80665, None, "m/s²", "cm/s²", &document).unwrap();
        assert!((centimetres - 980.665).abs() < 1e-9);
        let (percent, _) = convert(100.0, None, "mg/kg", "%", &document).unwrap();
        assert!((percent - 0.01).abs() < 1e-12);
        let (grams, uncertainty) = convert(2.5, Some(0.1), "µg", "g", &document).unwrap();
        assert!((grams - 2.5e-6).abs() < 1e-15);
        assert!((uncertainty.unwrap() - 1e-7).abs() < 1e-15);
        assert!(matches!(
            convert(1.0, None, "m", "kg", &document),
            Err(UnitError::Incompatible { .. })
        ));
        assert!(matches!(
            convert(1.0, None, "blorps", "g", &document),
            Err(UnitError::UnknownUnit(_))
        ));
    }

    #[test]
    fn the_existing_units_stay_convertible() {
        let document = empty_document();
        let (grams, _) = convert(2500.0, None, "µg", "g", &document).unwrap();
        assert!((grams - 0.0025).abs() < 1e-15);
        let (metres, _) = convert(100.0, None, "cm", "m", &document).unwrap();
        assert!((metres - 1.0).abs() < 1e-15);
        let (kilograms, _) = convert(500.0, None, "g", "kg", &document).unwrap();
        assert!((kilograms - 0.5).abs() < 1e-15);
        assert!(parse_unit_in("L", &document).is_some());
        assert!(parse_unit_in("mL", &document).is_some());
    }

    #[test]
    fn a_declared_unit_is_known_and_has_its_dimension() {
        let document =
            parse("{\ntype: units.unit\nsymbol: blorp\nname: blorp\ndimension: mass\n}\n").unwrap();
        assert_eq!(unknown_unit("blorp", &document), None);
        assert_eq!(
            unknown_unit("blorp/s", &document),
            None,
            "a declared unit takes part in a compound unit"
        );
        assert_eq!(dimension_of("blorp", &document), Some(Dimension::mass()));
        assert_eq!(
            dimension_of("ml", &document),
            Some(Dimension::length().scaled(3))
        );
    }

    #[test]
    fn the_si_derived_units_and_prefixes_resolve() {
        let document = empty_document();
        let cases = [
            ("Hz", Dimension::time().scaled(-1)),
            (
                "N",
                Dimension {
                    mass: 1,
                    length: 1,
                    time: -2,
                    ..Dimension::NONE
                },
            ),
            (
                "Pa",
                Dimension {
                    mass: 1,
                    length: -1,
                    time: -2,
                    ..Dimension::NONE
                },
            ),
            (
                "J",
                Dimension {
                    mass: 1,
                    length: 2,
                    time: -2,
                    ..Dimension::NONE
                },
            ),
            (
                "W",
                Dimension {
                    mass: 1,
                    length: 2,
                    time: -3,
                    ..Dimension::NONE
                },
            ),
            (
                "C",
                Dimension {
                    current: 1,
                    time: 1,
                    ..Dimension::NONE
                },
            ),
            (
                "V",
                Dimension {
                    mass: 1,
                    length: 2,
                    time: -3,
                    current: -1,
                    ..Dimension::NONE
                },
            ),
            (
                "F",
                Dimension {
                    mass: -1,
                    length: -2,
                    time: 4,
                    current: 2,
                    ..Dimension::NONE
                },
            ),
            (
                "Ω",
                Dimension {
                    mass: 1,
                    length: 2,
                    time: -3,
                    current: -2,
                    ..Dimension::NONE
                },
            ),
            (
                "S",
                Dimension {
                    mass: -1,
                    length: -2,
                    time: 3,
                    current: 2,
                    ..Dimension::NONE
                },
            ),
            (
                "Wb",
                Dimension {
                    mass: 1,
                    length: 2,
                    time: -2,
                    current: -1,
                    ..Dimension::NONE
                },
            ),
            (
                "T",
                Dimension {
                    mass: 1,
                    time: -2,
                    current: -1,
                    ..Dimension::NONE
                },
            ),
            (
                "H",
                Dimension {
                    mass: 1,
                    length: 2,
                    time: -2,
                    current: -2,
                    ..Dimension::NONE
                },
            ),
            ("lm", Dimension::luminous_intensity()),
            (
                "lx",
                Dimension {
                    length: -2,
                    luminous_intensity: 1,
                    ..Dimension::NONE
                },
            ),
            ("Bq", Dimension::time().scaled(-1)),
            (
                "Gy",
                Dimension {
                    length: 2,
                    time: -2,
                    ..Dimension::NONE
                },
            ),
            (
                "Sv",
                Dimension {
                    length: 2,
                    time: -2,
                    ..Dimension::NONE
                },
            ),
            (
                "kat",
                Dimension {
                    amount: 1,
                    time: -1,
                    ..Dimension::NONE
                },
            ),
        ];
        for (symbol, dimension) in cases {
            assert_eq!(dimension_of(symbol, &document), Some(dimension), "{symbol}");
        }
        // SI prefixes on the derived units, including quetta and quecto.
        assert!((parse_unit_in("kPa", &document).unwrap().factor - 1e3).abs() < 1e-9);
        assert!((parse_unit_in("MHz", &document).unwrap().factor - 1e6).abs() < 1e3);
        assert!((parse_unit_in("QJ", &document).unwrap().factor - 1e30).abs() < 1e15);
        assert!((parse_unit_in("qHz", &document).unwrap().factor - 1e-30).abs() < 1e-45);
        assert!((parse_unit_in("Å", &document).unwrap().factor - 1e-10).abs() < 1e-25);
        assert!((parse_unit_in("bar", &document).unwrap().factor - 1e5).abs() < 1e-9);
        assert!((parse_unit_in("atm", &document).unwrap().factor - 101_325.0).abs() < 1e-9);
        assert!((parse_unit_in("eV", &document).unwrap().factor - 1.602_176_634e-19).abs() < 1e-34);
    }
}
