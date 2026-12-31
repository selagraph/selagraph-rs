//! The CML projection of `chem.substance` nodes (Extension 3; R4,
//! *Mathematics and units*: `chem.substance → cml`; Extension 9,
//! *Chemistry*).
//!
//! A `chem.substance` node's content (or its `formula`, `body` or
//! `expression` slot when it has no content) is its asciichem formula. The
//! projection reads the formula into its atoms and writes one CML
//! `<molecule>` per substance inside a CML `<cml>` document: the formula as
//! `<formula concise="…">`, the atoms in formula order as `<atomArray>`, and
//! the substance's `identity` (or `inchi`) slot as `<identifier
//! dictRef="inchi">`. A formula the reader cannot split into atoms is still
//! projected with its formula text and no atom array. The output is XML
//! escaped and deterministic.

use crate::core::{Document, Node, Value};

use super::{collect_nodes, is_substance_node, scalar_text, xml_attribute, xml_text};

/// The largest atom list a formula expands to; a larger count does not parse
/// and is carried as formula text only.
const MAX_ATOMS: usize = 10_000;

/// The deepest parenthesised group the formula reader unfolds.
const MAX_DEPTH: usize = 16;

/// Project a document's `chem.substance` nodes to Chemical Markup Language.
///
/// Every `chem.substance` node of the graph, in graph order, becomes one
/// `<molecule>` of the CML document; a document with no substance projects to
/// an empty `<cml>` element.
pub(crate) fn to_cml(document: &Document) -> String {
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    let mut out = String::from("<cml xmlns=\"http://www.xml-cml.org/schema\">\n");
    let mut next_atom = 0usize;
    for node in nodes {
        if is_substance_node(node) {
            write_molecule(&mut out, node, &mut next_atom);
        }
    }
    out.push_str("</cml>\n");
    out
}

fn write_molecule(out: &mut String, node: &Node, next_atom: &mut usize) {
    out.push_str("  <molecule");
    if let Some(id) = &node.id {
        out.push_str(&format!(" id=\"{}\"", xml_attribute(id)));
    }
    out.push_str(">\n");
    let formula = substance_formula(node);
    if !formula.is_empty() {
        out.push_str(&format!(
            "    <formula concise=\"{}\">{}</formula>\n",
            xml_attribute(&formula),
            xml_text(&formula)
        ));
        if let Some(atoms) = parse_formula(&formula) {
            if !atoms.is_empty() {
                out.push_str("    <atomArray>\n");
                for element in &atoms {
                    *next_atom += 1;
                    out.push_str(&format!(
                        "      <atom id=\"a{}\" elementType=\"{}\"/>\n",
                        *next_atom,
                        xml_attribute(element)
                    ));
                }
                out.push_str("    </atomArray>\n");
            }
        }
    }
    if let Some(identity) = node
        .slots
        .get("identity")
        .or_else(|| node.slots.get("inchi"))
        .and_then(scalar_text)
    {
        if !identity.is_empty() {
            out.push_str(&format!(
                "    <identifier dictRef=\"inchi\">{}</identifier>\n",
                xml_text(&identity)
            ));
        }
    }
    out.push_str("  </molecule>\n");
}

/// The formula text of a substance: its text content, or its `formula`,
/// `body`, `expression` or `source` slot.
fn substance_formula(node: &Node) -> String {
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
    for key in ["formula", "body", "expression", "source"] {
        if let Some(text) = node.slots.get(key).and_then(scalar_text) {
            if !text.is_empty() {
                return text;
            }
        }
    }
    String::new()
}

/// Read an asciichem formula into its atoms in formula order (`H2O` →
/// `H`, `H`, `O`). A parenthesised group carries its count, a dot-separated
/// component its leading multiplier (`CuSO4·5H2O`), and an unreadable formula
/// returns `None`.
fn parse_formula(text: &str) -> Option<Vec<String>> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.is_empty() {
        return None;
    }
    let mut atoms = Vec::new();
    for part in compact.split(['·', '.']) {
        if part.is_empty() {
            return None;
        }
        let digit_end = part
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(part.len());
        let (multiplier, rest) = if digit_end > 0 {
            (part[..digit_end].parse::<usize>().ok()?, &part[digit_end..])
        } else {
            (1, part)
        };
        if rest.is_empty() {
            return None;
        }
        let chars: Vec<char> = rest.chars().collect();
        let mut index = 0;
        let part_atoms = parse_sequence(&chars, &mut index, None, 0)?;
        if index != chars.len() || part_atoms.is_empty() {
            return None;
        }
        if part_atoms.len().saturating_mul(multiplier) > MAX_ATOMS
            || atoms.len() + part_atoms.len().saturating_mul(multiplier) > MAX_ATOMS
        {
            return None;
        }
        for _ in 0..multiplier {
            atoms.extend(part_atoms.iter().cloned());
        }
    }
    if atoms.is_empty() {
        None
    } else {
        Some(atoms)
    }
}

fn parse_sequence(
    chars: &[char],
    index: &mut usize,
    close: Option<char>,
    depth: usize,
) -> Option<Vec<String>> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut atoms = Vec::new();
    while *index < chars.len() {
        let character = chars[*index];
        if Some(character) == close {
            *index += 1;
            return Some(atoms);
        }
        if matches!(character, ')' | ']') {
            return None;
        }
        if character == '(' || character == '[' {
            *index += 1;
            let closing = if character == '(' { ')' } else { ']' };
            let inner = parse_sequence(chars, index, Some(closing), depth + 1)?;
            let count = parse_count(chars, index)?;
            if inner.len().saturating_mul(count) > MAX_ATOMS
                || atoms.len() + inner.len().saturating_mul(count) > MAX_ATOMS
            {
                return None;
            }
            for _ in 0..count {
                atoms.extend(inner.iter().cloned());
            }
            continue;
        }
        if character.is_ascii_uppercase() {
            let mut symbol = character.to_string();
            *index += 1;
            if *index < chars.len() && chars[*index].is_ascii_lowercase() {
                symbol.push(chars[*index]);
                *index += 1;
            }
            let count = parse_count(chars, index)?;
            if atoms.len() + count > MAX_ATOMS {
                return None;
            }
            for _ in 0..count {
                atoms.push(symbol.clone());
            }
            continue;
        }
        return None;
    }
    if close.is_some() {
        return None;
    }
    Some(atoms)
}

fn parse_count(chars: &[char], index: &mut usize) -> Option<usize> {
    let start = *index;
    let mut value: usize = 0;
    while *index < chars.len() && chars[*index].is_ascii_digit() {
        let digit = chars[*index].to_digit(10)? as usize;
        value = value.checked_mul(10)?.checked_add(digit)?;
        if value > MAX_ATOMS {
            return None;
        }
        *index += 1;
    }
    if *index == start {
        Some(1)
    } else {
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn substance_document(source: &str) -> Document {
        crate::parser::parse(source).expect("the document parses")
    }

    #[test]
    fn a_substance_projects_to_cml_with_formula_atoms_and_identity() {
        let document = substance_document(
            "{\ntype: chem.substance\nid: water\nidentity: \"InChI=1S/H2O/h1H2\"\n\nH2O\n}\n",
        );
        let cml = to_cml(&document);
        assert!(
            cml.starts_with("<cml xmlns=\"http://www.xml-cml.org/schema\">\n"),
            "{cml}"
        );
        assert!(cml.contains("  <molecule id=\"water\">"), "{cml}");
        assert!(
            cml.contains("    <formula concise=\"H2O\">H2O</formula>"),
            "{cml}"
        );
        assert!(
            cml.contains("      <atom id=\"a1\" elementType=\"H\"/>"),
            "{cml}"
        );
        assert!(
            cml.contains("      <atom id=\"a2\" elementType=\"H\"/>"),
            "{cml}"
        );
        assert!(
            cml.contains("      <atom id=\"a3\" elementType=\"O\"/>"),
            "{cml}"
        );
        assert!(
            cml.contains("    <identifier dictRef=\"inchi\">InChI=1S/H2O/h1H2</identifier>"),
            "{cml}"
        );
        assert_eq!(to_cml(&document), cml, "CML is deterministic");
        assert_eq!(
            crate::projections::project(&document, "cml").unwrap(),
            cml.into_bytes()
        );
    }

    #[test]
    fn cml_reads_counts_groups_and_hydrates() {
        assert_eq!(
            parse_formula("Ca(OH)2"),
            Some(vec![
                "Ca".to_string(),
                "O".to_string(),
                "H".to_string(),
                "O".to_string(),
                "H".to_string(),
            ])
        );
        assert_eq!(
            parse_formula("CuSO4·5H2O"),
            Some(vec![
                "Cu".to_string(),
                "S".to_string(),
                "O".to_string(),
                "O".to_string(),
                "O".to_string(),
                "O".to_string(),
                "H".to_string(),
                "H".to_string(),
                "O".to_string(),
                "H".to_string(),
                "H".to_string(),
                "O".to_string(),
                "H".to_string(),
                "H".to_string(),
                "O".to_string(),
                "H".to_string(),
                "H".to_string(),
                "O".to_string(),
                "H".to_string(),
                "H".to_string(),
                "O".to_string(),
            ])
        );
        assert_eq!(parse_formula("two words"), None);
        assert_eq!(parse_formula("H2("), None);
    }

    #[test]
    fn an_unreadable_formula_is_carried_as_text_without_atoms() {
        let document = substance_document("{\ntype: chem.substance\n\nnot a formula\n}\n");
        let cml = to_cml(&document);
        assert!(
            cml.contains("<formula concise=\"not a formula\">not a formula</formula>"),
            "{cml}"
        );
        assert!(!cml.contains("<atomArray>"), "{cml}");
    }

    #[test]
    fn cml_escapes_the_formula_and_identity() {
        let document =
            substance_document("{\ntype: chem.substance\nidentity: \"InChI=1S/X<Y&Z\"\n\nH2O\n}\n");
        let cml = to_cml(&document);
        assert!(cml.contains("InChI=1S/X&lt;Y&amp;Z"), "{cml}");
    }

    #[test]
    fn a_document_without_a_substance_has_an_empty_cml_document() {
        let document = substance_document("~~ Scope\n\nBody.\n");
        assert_eq!(
            to_cml(&document),
            "<cml xmlns=\"http://www.xml-cml.org/schema\">\n</cml>\n"
        );
    }
}
