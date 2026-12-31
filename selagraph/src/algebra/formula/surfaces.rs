//! The remaining formula surfaces: UnicodeMath (`umath`), Office Math
//! (`omml`) and OpenMath (`openmath`) (Extension 6, *Formulas*; Extension 9,
//! *Mathematics*).
//!
//! Each surface is read into the same [`FormulaTree`] as ASCIIMath and LaTeX,
//! so a formula written in any two surfaces compares equal when its semantic
//! tree is equal. The same tree renders back to each surface.

use super::{render_asciimath, xml_escape, FormulaTree};

// ---- XML shared by OMML and OpenMath --------------------------------------

#[derive(Debug, Clone)]
struct XmlElement {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<XmlChild>,
}

#[derive(Debug, Clone)]
enum XmlChild {
    Element(XmlElement),
    Text(String),
}

impl XmlElement {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn child(&self, name: &str) -> Option<&XmlElement> {
        self.child_elements().find(|child| child.name == name)
    }

    fn child_elements(&self) -> impl Iterator<Item = &XmlElement> {
        self.children.iter().filter_map(|child| match child {
            XmlChild::Element(element) => Some(element),
            XmlChild::Text(_) => None,
        })
    }

    /// The text content of the element: every descendant text run, joined.
    fn text_content(&self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out
    }

    fn collect_text(&self, out: &mut String) {
        for child in &self.children {
            match child {
                XmlChild::Text(text) => out.push_str(text),
                XmlChild::Element(element) => element.collect_text(out),
            }
        }
    }
}

fn xml_unescape(text: &str) -> Result<String, String> {
    if !text.contains('&') {
        return Ok(text.to_string());
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        let after = &rest[position + 1..];
        let Some(semicolon) = after.find(';') else {
            return Err("an XML entity is not terminated by `;`".to_string());
        };
        let entity = &after[..semicolon];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            other => {
                let code = if let Some(hex) = other
                    .strip_prefix("#x")
                    .or_else(|| other.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Some(decimal) = other.strip_prefix('#') {
                    decimal.parse::<u32>().ok()
                } else {
                    None
                };
                let Some(character) = code.and_then(char::from_u32) else {
                    return Err(format!("unknown XML entity `&{other};`"));
                };
                out.push(character);
            }
        }
        rest = &after[semicolon + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn normalize_xml_name(name: &str) -> String {
    name.split(':')
        .next_back()
        .unwrap_or(name)
        .to_ascii_lowercase()
}

fn find_tag_end(rest: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (index, character) in rest.char_indices().skip(1) {
        match quote {
            Some(open) => {
                if character == open {
                    quote = None;
                }
            }
            None => match character {
                '"' | '\'' => quote = Some(character),
                '>' => return Some(index),
                _ => {}
            },
        }
    }
    None
}

fn parse_attributes(mut rest: &str) -> Result<Vec<(String, String)>, String> {
    let mut attrs = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let Some(equals) = rest.find('=') else {
            return Err("an XML attribute has no value".to_string());
        };
        let name = normalize_xml_name(rest[..equals].trim());
        if name.is_empty() {
            return Err("an XML attribute has no name".to_string());
        }
        let after = rest[equals + 1..].trim_start();
        let Some(quote) = after.chars().next() else {
            return Err(format!("the XML attribute `{name}` has no value"));
        };
        if quote != '"' && quote != '\'' {
            return Err(format!(
                "the XML attribute `{name}` is not quoted with `\"` or `'`"
            ));
        }
        let Some(end) = after[1..].find(quote) else {
            return Err(format!(
                "the XML attribute `{name}` has an unterminated value"
            ));
        };
        let value = xml_unescape(&after[1..1 + end])?;
        attrs.push((name, value));
        rest = &after[1 + end + 1..];
    }
    Ok(attrs)
}

fn parse_xml_root(text: &str) -> Result<XmlElement, String> {
    let mut stack: Vec<XmlElement> = Vec::new();
    let mut root: Option<XmlElement> = None;
    let mut index = 0usize;
    while index < text.len() {
        let rest = &text[index..];
        let Some(open) = rest.find('<') else {
            push_text(&mut stack, rest)?;
            break;
        };
        if open > 0 {
            push_text(&mut stack, &rest[..open])?;
            index += open;
        }
        let rest = &text[index..];
        if let Some(after) = rest.strip_prefix("<!--") {
            let Some(end) = after.find("-->") else {
                return Err("an XML comment is not closed".to_string());
            };
            index += 4 + end + 3;
            continue;
        }
        if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let Some(end) = after.find("]]>") else {
                return Err("an XML CDATA section is not closed".to_string());
            };
            push_text(&mut stack, &after[..end])?;
            index += 9 + end + 3;
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<!") {
            let Some(end) = rest.find('>') else {
                return Err("an XML declaration is not closed".to_string());
            };
            index += end + 1;
            continue;
        }
        let Some(end) = find_tag_end(rest) else {
            return Err("an open XML tag is not closed".to_string());
        };
        let inner = rest[1..end].trim();
        if let Some(closing) = inner.strip_prefix('/') {
            let name = normalize_xml_name(closing.trim());
            let Some(element) = stack.pop() else {
                return Err(format!("a closing XML tag `</{name}>` has no opening tag"));
            };
            if element.name != name {
                return Err(format!(
                    "mismatched XML closing tag `</{name}>` for `<{}>`",
                    element.name
                ));
            }
            finish_element(element, &mut stack, &mut root)?;
        } else {
            let self_closing = inner.ends_with('/');
            let content = inner.trim_end_matches('/').trim();
            let name_end = content
                .find(|character: char| character.is_whitespace())
                .unwrap_or(content.len());
            let name = normalize_xml_name(&content[..name_end]);
            if name.is_empty() {
                return Err("an empty XML tag".to_string());
            }
            let attrs = parse_attributes(&content[name_end..])?;
            let element = XmlElement {
                name,
                attrs,
                children: Vec::new(),
            };
            if self_closing {
                finish_element(element, &mut stack, &mut root)?;
            } else {
                stack.push(element);
            }
        }
        index += end + 1;
    }
    if let Some(unclosed) = stack.last() {
        return Err(format!(
            "the XML element `<{}>` is not closed",
            unclosed.name
        ));
    }
    root.ok_or_else(|| "the XML has no root element".to_string())
}

fn push_text(stack: &mut [XmlElement], text: &str) -> Result<(), String> {
    if let Some(top) = stack.last_mut() {
        top.children.push(XmlChild::Text(xml_unescape(text)?));
    } else if !text.trim().is_empty() {
        return Err("the XML has text outside its root element".to_string());
    }
    Ok(())
}

fn finish_element(
    element: XmlElement,
    stack: &mut [XmlElement],
    root: &mut Option<XmlElement>,
) -> Result<(), String> {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(XmlChild::Element(element));
    } else if root.is_none() {
        *root = Some(element);
    } else {
        return Err("the XML has more than one root element".to_string());
    }
    Ok(())
}

// ---- UnicodeMath -----------------------------------------------------------

fn greek_name(character: char) -> Option<&'static str> {
    Some(match character {
        'α' => "alpha",
        'β' => "beta",
        'γ' => "gamma",
        'δ' => "delta",
        'ε' | 'ϵ' => "epsilon",
        'ζ' => "zeta",
        'η' => "eta",
        'θ' | 'ϑ' => "theta",
        'ι' => "iota",
        'κ' => "kappa",
        'λ' => "lambda",
        'μ' | 'µ' => "mu",
        'ν' => "nu",
        'ξ' => "xi",
        'π' | 'ϖ' => "pi",
        'ρ' | 'ϱ' => "rho",
        'σ' | 'ς' => "sigma",
        'τ' => "tau",
        'υ' => "upsilon",
        'φ' | 'ϕ' => "phi",
        'χ' => "chi",
        'ψ' => "psi",
        'ω' => "omega",
        'Γ' => "Gamma",
        'Δ' => "Delta",
        'Θ' => "Theta",
        'Λ' => "Lambda",
        'Ξ' => "Xi",
        'Π' => "Pi",
        'Σ' => "Sigma",
        'Υ' => "Upsilon",
        'Φ' => "Phi",
        'Ψ' => "Psi",
        'Ω' | 'Ω' => "Omega",
        _ => return None,
    })
}

fn superscript_digit(character: char) -> Option<char> {
    Some(match character {
        '⁰' | '₀' => '0',
        '¹' | '₁' => '1',
        '²' | '₂' => '2',
        '³' | '₃' => '3',
        '⁴' | '₄' => '4',
        '⁵' | '₅' => '5',
        '⁶' | '₆' => '6',
        '⁷' | '₇' => '7',
        '⁸' | '₈' => '8',
        '⁹' | '₉' => '9',
        '⁻' | '₋' => '-',
        '⁺' | '₊' => '+',
        _ => return None,
    })
}

fn is_superscript(character: char) -> bool {
    matches!(
        character,
        '⁰' | '¹' | '²' | '³' | '⁴' | '⁵' | '⁶' | '⁷' | '⁸' | '⁹' | '⁻' | '⁺'
    )
}

fn is_subscript(character: char) -> bool {
    matches!(
        character,
        '₀' | '₁' | '₂' | '₃' | '₄' | '₅' | '₆' | '₇' | '₈' | '₉' | '₋' | '₊'
    )
}

/// Rewrite Unicode mathematical symbols to the ASCIIMath tokens the shared
/// semantic parser reads: Greek letters become their names, superscripts and
/// subscripts their `^`/`_` forms, and Unicode operators their ASCII forms.
fn normalize_umath(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if is_superscript(character) {
            let mut digits = String::new();
            while index < chars.len() && is_superscript(chars[index]) {
                if let Some(digit) = superscript_digit(chars[index]) {
                    digits.push(digit);
                }
                index += 1;
            }
            out.push('^');
            out.push_str(&digits);
            continue;
        }
        if is_subscript(character) {
            let mut digits = String::new();
            while index < chars.len() && is_subscript(chars[index]) {
                if let Some(digit) = superscript_digit(chars[index]) {
                    digits.push(digit);
                }
                index += 1;
            }
            out.push('_');
            out.push_str(&digits);
            continue;
        }
        if let Some(name) = greek_name(character) {
            out.push_str(name);
            index += 1;
            continue;
        }
        let mapped = match character {
            '−' | '–' | '—' => "-",
            '×' | '·' | '⋅' | '∗' => "*",
            '÷' | '∕' | '⁄' => "/",
            '≤' | '≦' => "<=",
            '≥' | '≧' => ">=",
            '≠' | '≢' => "!=",
            '≈' | '≃' | '≅' => "=",
            '∞' => "oo",
            '′' => "'",
            other => {
                out.push(other);
                index += 1;
                continue;
            }
        };
        out.push_str(mapped);
        index += 1;
    }
    out
}

fn rewrite_roots(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] != '√' {
            out.push(chars[index]);
            index += 1;
            continue;
        }
        index += 1;
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if chars.get(index) == Some(&'(') {
            out.push_str("sqrt");
            continue;
        }
        let start = index;
        while index < chars.len() && (chars[index].is_alphanumeric() || chars[index] == '_') {
            index += 1;
        }
        if start == index {
            out.push('√');
            continue;
        }
        let token: String = chars[start..index].iter().collect();
        out.push_str(&format!("sqrt({token})"));
    }
    out
}

/// Parse a UnicodeMath formula into its semantic tree.
pub(super) fn parse_umath_tree(text: &str) -> Result<FormulaTree, String> {
    let normalized = normalize_umath(text);
    let rewritten = rewrite_roots(&normalized);
    super::parse_asciimath(&rewritten)
}

/// Render the tree as UnicodeMath.
pub(super) fn render_umath(tree: &FormulaTree) -> String {
    let ascii = render_asciimath(tree);
    let mut out = String::with_capacity(ascii.len());
    let mut index = 0usize;
    let chars: Vec<char> = ascii.chars().collect();
    while index < chars.len() {
        if chars[index] == 's'
            && chars.get(index..index + 4) == Some(&['s', 'q', 'r', 't'])
            && chars.get(index + 4) == Some(&'(')
        {
            out.push('√');
            index += 4;
            continue;
        }
        let character = chars[index];
        if character.is_ascii_alphabetic() {
            let start = index;
            while index < chars.len() && (chars[index].is_alphanumeric() || chars[index] == '_') {
                index += 1;
            }
            let word: String = chars[start..index].iter().collect();
            if let Some(symbol) = unicode_symbol(&word) {
                out.push_str(symbol);
            } else {
                out.push_str(&word);
            }
            continue;
        }
        out.push(match character {
            '*' => '·',
            _ => character,
        });
        index += 1;
    }
    out
}

fn unicode_symbol(word: &str) -> Option<&'static str> {
    Some(match word {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        _ => return None,
    })
}

// ---- Office Math Markup Language (OMML) -----------------------------------

fn omml_run(text: &str) -> String {
    format!("<m:r><m:t>{}</m:t></m:r>", xml_escape(text))
}

fn omml_to_linear(element: &XmlElement) -> Result<String, String> {
    match element.name.as_str() {
        "r" | "t" => Ok(normalize_umath(&element.text_content())),
        "f" => {
            let numerator = element
                .child("num")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            let denominator = element
                .child("den")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            if numerator.trim().is_empty() || denominator.trim().is_empty() {
                return Err("an OMML fraction needs a numerator and a denominator".to_string());
            }
            Ok(format!("(({numerator})/({denominator}))"))
        }
        "ssup" => {
            let base = element
                .child("e")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            let superscript = element
                .child("sup")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            if base.trim().is_empty() || superscript.trim().is_empty() {
                return Err("an OMML superscript needs a base and a superscript".to_string());
            }
            Ok(format!("(({base})^({superscript}))"))
        }
        "ssub" => {
            let base = element
                .child("e")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            let subscript = element
                .child("sub")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            if base.trim().is_empty() || subscript.trim().is_empty() {
                return Err("an OMML subscript needs a base and a subscript".to_string());
            }
            Ok(subscript_linear(&base, &subscript))
        }
        "ssubsup" => {
            let base = element
                .child("e")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            let subscript = element
                .child("sub")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            let superscript = element
                .child("sup")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            if base.trim().is_empty()
                || subscript.trim().is_empty()
                || superscript.trim().is_empty()
            {
                return Err(
                    "an OMML subscript-superscript needs a base, a subscript and a superscript"
                        .to_string(),
                );
            }
            Ok(format!(
                "(({})^({superscript}))",
                subscript_linear(&base, &subscript)
            ))
        }
        "rad" => {
            let degree = element
                .child("deg")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            let radicand = element
                .child("e")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            if radicand.trim().is_empty() {
                return Err("an OMML radical needs a radicand".to_string());
            }
            if degree.trim().is_empty() {
                Ok(format!("sqrt({radicand})"))
            } else {
                Ok(format!("root({degree}, {radicand})"))
            }
        }
        "d" => {
            let mut parts = Vec::new();
            for child in element.child_elements() {
                if child.name.ends_with("pr") {
                    continue;
                }
                let linear = omml_to_linear(child)?;
                if !linear.trim().is_empty() {
                    parts.push(linear);
                }
            }
            Ok(format!("({})", parts.join(", ")))
        }
        "func" => {
            let name = element
                .child("fname")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            let argument = element
                .child("e")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            if name.trim().is_empty() {
                Ok(argument)
            } else {
                Ok(format!("{}({argument})", name.trim()))
            }
        }
        "nary" => {
            let character = element
                .child("narypr")
                .and_then(|properties| properties.child("chr"))
                .and_then(|chr| chr.attr("val"))
                .or_else(|| element.attr("chr"))
                .unwrap_or("∑");
            let name = match character {
                "∑" | "Σ" => "sum",
                "∏" | "Π" => "prod",
                "∫" => "int",
                _ => "nary",
            };
            let mut arguments = Vec::new();
            for name in ["sub", "sup"] {
                if let Some(part) = element.child(name) {
                    let linear = omml_to_linear(part)?;
                    if !linear.trim().is_empty() {
                        arguments.push(linear);
                    }
                }
            }
            if let Some(body) = element.child("e") {
                let linear = omml_to_linear(body)?;
                if !linear.trim().is_empty() {
                    arguments.push(linear);
                }
            }
            Ok(format!("{}({})", name, arguments.join(", ")))
        }
        "limlow" | "limupp" => {
            let base = element
                .child("e")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            let limit = element
                .child("lim")
                .map(omml_to_linear)
                .transpose()?
                .unwrap_or_default();
            if element.name == "limlow" {
                Ok(subscript_linear(&base, &limit))
            } else {
                Ok(format!("(({base})^({limit}))"))
            }
        }
        "m" => {
            let mut cells = Vec::new();
            for row in element.child_elements() {
                if row.name != "mr" {
                    continue;
                }
                for cell in row.child_elements() {
                    let linear = omml_to_linear(cell)?;
                    cells.push(linear);
                }
            }
            Ok(format!("matrix({})", cells.join(", ")))
        }
        "eqarr" => {
            let mut parts = Vec::new();
            for child in element.child_elements() {
                if child.name.ends_with("pr") {
                    continue;
                }
                let linear = omml_to_linear(child)?;
                if !linear.trim().is_empty() {
                    parts.push(linear);
                }
            }
            Ok(parts.join(", "))
        }
        "acc" | "bar" | "groupchr" | "box" | "borderbox" | "phant" => {
            if let Some(body) = element.child("e") {
                omml_to_linear(body)
            } else {
                let mut parts = Vec::new();
                for child in element.child_elements() {
                    if child.name.ends_with("pr") {
                        continue;
                    }
                    let linear = omml_to_linear(child)?;
                    if !linear.trim().is_empty() {
                        parts.push(linear);
                    }
                }
                Ok(parts.join(" "))
            }
        }
        "omath" | "omathpara" | "e" | "num" | "den" | "sup" | "sub" | "deg" | "fname" | "lim" => {
            let mut parts = Vec::new();
            for child in &element.children {
                match child {
                    XmlChild::Element(child) => {
                        let linear = omml_to_linear(child)?;
                        if !linear.trim().is_empty() {
                            parts.push(linear);
                        }
                    }
                    XmlChild::Text(text) => {
                        let text = normalize_umath(text);
                        if !text.trim().is_empty() {
                            parts.push(text);
                        }
                    }
                }
            }
            Ok(parts.join(" "))
        }
        name if name.ends_with("pr") => Ok(String::new()),
        _ => {
            let mut parts = Vec::new();
            for child in &element.children {
                match child {
                    XmlChild::Element(child) => {
                        let linear = omml_to_linear(child)?;
                        if !linear.trim().is_empty() {
                            parts.push(linear);
                        }
                    }
                    XmlChild::Text(text) => {
                        let text = normalize_umath(text);
                        if !text.trim().is_empty() {
                            parts.push(text);
                        }
                    }
                }
            }
            Ok(parts.join(" "))
        }
    }
}

fn subscript_linear(base: &str, subscript: &str) -> String {
    let base = base.trim();
    let subscript = subscript.trim();
    let word = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|character| character.is_alphanumeric() || character == '_')
    };
    if word(base) && word(subscript) {
        format!("{base}_{subscript}")
    } else {
        format!("sub({base}, {subscript})")
    }
}

/// Parse an OMML formula into its semantic tree.
pub(super) fn parse_omml_tree(text: &str) -> Result<FormulaTree, String> {
    let root = parse_xml_root(text)?;
    if root.name != "omath" && root.name != "omathpara" {
        return Err("an OMML formula begins with `<m:oMath>` or `<m:oMathPara>`".to_string());
    }
    let body = if root.name == "omathpara" {
        root.child("omath")
            .cloned()
            .ok_or_else(|| "an OMML paragraph holds no `<m:oMath>`".to_string())?
    } else {
        root
    };
    let linear = omml_to_linear(&body)?;
    if linear.trim().is_empty() {
        return Err("the formula is empty".to_string());
    }
    super::parse_asciimath(&linear)
}

/// Render the tree as OMML.
pub(super) fn render_omml(tree: &FormulaTree) -> String {
    format!(
        "<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\">{}</m:oMath>",
        render_omml_node(tree)
    )
}

fn render_omml_node(tree: &FormulaTree) -> String {
    match tree {
        FormulaTree::Atom(atom) => omml_run(atom),
        FormulaTree::Number(number) => omml_run(number),
        FormulaTree::Unary { op, operand } => {
            format!("{}{}", omml_run(op), render_omml_node(operand))
        }
        FormulaTree::Binary { op, left, right } => match op.as_str() {
            "/" => format!(
                "<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>",
                render_omml_node(left),
                render_omml_node(right)
            ),
            "^" => format!(
                "<m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>",
                render_omml_node(left),
                render_omml_node(right)
            ),
            _ => format!(
                "{}{}{}",
                render_omml_node(left),
                omml_run(op),
                render_omml_node(right)
            ),
        },
        FormulaTree::Call { name, args } => {
            if name == "sqrt" {
                if let [argument] = args.as_slice() {
                    return format!(
                        "<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e>{}</m:e></m:rad>",
                        render_omml_node(argument)
                    );
                }
            }
            let mut delimited = String::new();
            for argument in args {
                delimited.push_str(&format!("<m:e>{}</m:e>", render_omml_node(argument)));
            }
            format!("{}<m:d>{}</m:d>", omml_run(name), delimited)
        }
        FormulaTree::Opaque { text, .. } => omml_run(text),
    }
}

// ---- OpenMath --------------------------------------------------------------

fn openmath_apply_symbol(
    cd: &str,
    name: &str,
    args: Vec<FormulaTree>,
) -> Result<FormulaTree, String> {
    let binary = |operator: &str| -> Result<FormulaTree, String> {
        match args.as_slice() {
            [left, right] => Ok(FormulaTree::Binary {
                op: operator.to_string(),
                left: Box::new(left.clone()),
                right: Box::new(right.clone()),
            }),
            _ => Err(format!(
                "the OpenMath symbol `{cd}.{name}` needs two arguments"
            )),
        }
    };
    let folded = |operator: &str| -> Result<FormulaTree, String> {
        let Some((first, rest)) = args.split_first() else {
            return Err(format!("the OpenMath symbol `{cd}.{name}` needs arguments"));
        };
        let mut tree = first.clone();
        for argument in rest {
            tree = FormulaTree::Binary {
                op: operator.to_string(),
                left: Box::new(tree),
                right: Box::new(argument.clone()),
            };
        }
        Ok(tree)
    };
    match (cd, name) {
        ("arith1", "plus") => folded("+"),
        ("arith1", "times") => folded("*"),
        ("arith1", "minus") => {
            if args.len() == 1 {
                Ok(FormulaTree::Unary {
                    op: "-".to_string(),
                    operand: Box::new(args[0].clone()),
                })
            } else {
                binary("-")
            }
        }
        ("arith1", "unary_minus") => match args.as_slice() {
            [operand] => Ok(FormulaTree::Unary {
                op: "-".to_string(),
                operand: Box::new(operand.clone()),
            }),
            _ => Err("the OpenMath symbol `arith1.unary_minus` needs one argument".to_string()),
        },
        ("arith1", "divide") => binary("/"),
        ("arith1", "power") => binary("^"),
        ("arith1", "root") => match args.as_slice() {
            [radicand, FormulaTree::Number(degree)] if degree == "2" => Ok(FormulaTree::Call {
                name: "sqrt".to_string(),
                args: vec![radicand.clone()],
            }),
            [radicand, degree] => Ok(FormulaTree::Call {
                name: "root".to_string(),
                args: vec![radicand.clone(), degree.clone()],
            }),
            _ => Err("the OpenMath symbol `arith1.root` needs a radicand and a degree".to_string()),
        },
        ("arith1", "sqrt") => match args.as_slice() {
            [radicand] => Ok(FormulaTree::Call {
                name: "sqrt".to_string(),
                args: vec![radicand.clone()],
            }),
            _ => Err("the OpenMath symbol `arith1.sqrt` needs one argument".to_string()),
        },
        ("relation1", "eq") => binary("="),
        ("relation1", "neq") => binary("!="),
        ("relation1", "lt") => binary("<"),
        ("relation1", "gt") => binary(">"),
        ("relation1", "leq") => binary("<="),
        ("relation1", "geq") => binary(">="),
        ("nums1", "rational") => binary("/"),
        ("nums1", "pi") if args.is_empty() => Ok(FormulaTree::Atom("pi".to_string())),
        (_, name) if args.is_empty() => Ok(FormulaTree::Atom(name.to_string())),
        (_, name) => Ok(FormulaTree::Call {
            name: name.to_string(),
            args,
        }),
    }
}

fn openmath_element(element: &XmlElement) -> Result<FormulaTree, String> {
    match element.name.as_str() {
        "omobj" => {
            let mut children = element.child_elements();
            let Some(child) = children.next() else {
                return Err("an OpenMath object is empty".to_string());
            };
            openmath_element(child)
        }
        "omi" | "omf" => {
            let text = element.text_content();
            let number = text.trim();
            if number.is_empty() {
                return Err(format!("an OpenMath `<{}>` holds no number", element.name));
            }
            Ok(FormulaTree::Number(number.to_string()))
        }
        "omstr" => Ok(FormulaTree::Atom(element.text_content())),
        "omv" => Ok(FormulaTree::Atom(
            element.attr("name").unwrap_or("").to_string(),
        )),
        "oms" => Ok(FormulaTree::Atom(
            element.attr("name").unwrap_or("").to_string(),
        )),
        "oma" => {
            let children: Vec<&XmlElement> = element.child_elements().collect();
            let Some((operator, arguments)) = children.split_first() else {
                return Err("an OpenMath application is empty".to_string());
            };
            let args = arguments
                .iter()
                .map(|argument| openmath_element(argument))
                .collect::<Result<Vec<_>, _>>()?;
            if operator.name == "oms" {
                openmath_apply_symbol(
                    operator.attr("cd").unwrap_or(""),
                    operator.attr("name").unwrap_or(""),
                    args,
                )
            } else {
                let tree = openmath_element(operator)?;
                let name = match tree {
                    FormulaTree::Atom(name) => name,
                    other => render_asciimath(&other),
                };
                Ok(FormulaTree::Call { name, args })
            }
        }
        "ombind" | "omattr" => {
            let Some(last) = element.child_elements().last() else {
                return Err(format!("an OpenMath `<{}>` is empty", element.name));
            };
            openmath_element(last)
        }
        "ome" => Ok(FormulaTree::Atom(
            element.attr("name").unwrap_or("").to_string(),
        )),
        "omr" => Ok(FormulaTree::Atom(
            element.attr("href").unwrap_or("").to_string(),
        )),
        "omforeign" => Ok(FormulaTree::Atom(element.text_content())),
        other => Err(format!("unsupported OpenMath element `<{other}>`")),
    }
}

/// Parse an OpenMath formula into its semantic tree.
pub(super) fn parse_openmath_tree(text: &str) -> Result<FormulaTree, String> {
    let root = parse_xml_root(text)?;
    if root.name != "omobj" {
        return Err("an OpenMath formula begins with `<OMOBJ>`".to_string());
    }
    openmath_element(&root)
}

/// Render the tree as OpenMath.
pub(super) fn render_openmath(tree: &FormulaTree) -> String {
    format!(
        "<OMOBJ xmlns=\"http://www.openmath.org/OpenMath\">{}</OMOBJ>",
        render_openmath_node(tree)
    )
}

fn openmath_operator(operator: &str) -> Option<(&'static str, &'static str)> {
    Some(match operator {
        "+" => ("arith1", "plus"),
        "-" => ("arith1", "minus"),
        "*" => ("arith1", "times"),
        "/" => ("arith1", "divide"),
        "^" => ("arith1", "power"),
        "=" => ("relation1", "eq"),
        "!=" => ("relation1", "neq"),
        "<" => ("relation1", "lt"),
        ">" => ("relation1", "gt"),
        "<=" => ("relation1", "leq"),
        ">=" => ("relation1", "geq"),
        _ => return None,
    })
}

fn render_openmath_node(tree: &FormulaTree) -> String {
    match tree {
        FormulaTree::Atom(atom) => format!("<OMV name=\"{}\"/>", xml_escape(atom)),
        FormulaTree::Number(number) => {
            if number.contains('.') || number.contains('e') || number.contains('E') {
                format!("<OMF>{}</OMF>", xml_escape(number))
            } else {
                format!("<OMI>{}</OMI>", xml_escape(number))
            }
        }
        FormulaTree::Unary { op, operand } => {
            let (cd, name) = openmath_operator(op).unwrap_or(("arith1", "unary_minus"));
            format!(
                "<OMA><OMS cd=\"{cd}\" name=\"{name}\"/>{}</OMA>",
                render_openmath_node(operand)
            )
        }
        FormulaTree::Binary { op, left, right } => {
            let (cd, name) = openmath_operator(op).unwrap_or(("arith1", "plus"));
            format!(
                "<OMA><OMS cd=\"{cd}\" name=\"{name}\"/>{}{}</OMA>",
                render_openmath_node(left),
                render_openmath_node(right)
            )
        }
        FormulaTree::Call { name, args } => {
            if name == "sqrt" {
                if let [argument] = args.as_slice() {
                    return format!(
                        "<OMA><OMS cd=\"arith1\" name=\"root\"/>{}{}</OMA>",
                        render_openmath_node(argument),
                        "<OMI>2</OMI>"
                    );
                }
            }
            let cd = match name.as_str() {
                "sin" | "cos" | "tan" | "exp" | "ln" | "log" => "transc1",
                "abs" => "arith1",
                _ => "function",
            };
            let rendered: String = args.iter().map(render_openmath_node).collect();
            format!(
                "<OMA><OMS cd=\"{cd}\" name=\"{}\"/>{rendered}</OMA>",
                xml_escape(name)
            )
        }
        FormulaTree::Opaque { text, .. } => format!("<OMSTR>{}</OMSTR>", xml_escape(text)),
    }
}

#[cfg(test)]
mod tests {
    use crate::algebra::Formula;

    #[test]
    fn umath_reads_unicode_symbols_and_superscripts() {
        let unicode = Formula::parse("umath", "t₉₀ = (0.5 (x − μ)²) / σ").unwrap();
        let ascii = Formula::parse("asciimath", "t_90 = (0.5 (x - mu)^2) / sigma").unwrap();
        assert_eq!(unicode, ascii);
        let root = Formula::parse("umath", "√(x + 1)").unwrap();
        let ascii_root = Formula::parse("asciimath", "sqrt(x + 1)").unwrap();
        assert_eq!(root, ascii_root);
        assert!(root.to_umath().starts_with('√'));
        assert_eq!(
            Formula::parse("umath", &root.to_umath()).unwrap(),
            root,
            "UnicodeMath rendering round-trips"
        );
    }

    #[test]
    fn omml_reads_the_common_elements() {
        let fraction = Formula::parse(
            "omml",
            "<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\"><m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:oMath>",
        )
        .unwrap();
        assert_eq!(fraction, Formula::parse("asciimath", "a / b").unwrap());
        let power = Formula::parse(
            "omml",
            "<m:oMath><m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:oMath>",
        )
        .unwrap();
        assert_eq!(power, Formula::parse("asciimath", "x^2").unwrap());
        let radical = Formula::parse(
            "omml",
            "<m:oMath><m:rad><m:deg/><m:e><m:r><m:t>x</m:t></m:r></m:e></m:rad></m:oMath>",
        )
        .unwrap();
        assert_eq!(radical, Formula::parse("asciimath", "sqrt(x)").unwrap());
        assert_eq!(
            Formula::parse("omml", &fraction.to_omml()).unwrap(),
            fraction,
            "OMML rendering round-trips"
        );
        assert!(fraction.to_omml().starts_with("<m:oMath"));
    }

    #[test]
    fn openmath_reads_the_application_grammar() {
        let plus = Formula::parse(
            "openmath",
            "<OMOBJ xmlns=\"http://www.openmath.org/OpenMath\"><OMA><OMS cd=\"arith1\" name=\"plus\"/><OMI>1</OMI><OMI>2</OMI></OMA></OMOBJ>",
        )
        .unwrap();
        assert_eq!(plus, Formula::parse("asciimath", "1 + 2").unwrap());
        let divide = Formula::parse(
            "openmath",
            "<OMOBJ><OMA><OMS cd=\"arith1\" name=\"divide\"/><OMV name=\"a\"/><OMV name=\"b\"/></OMA></OMOBJ>",
        )
        .unwrap();
        assert_eq!(divide, Formula::parse("asciimath", "a / b").unwrap());
        let root = Formula::parse(
            "openmath",
            "<OMOBJ><OMA><OMS cd=\"arith1\" name=\"root\"/><OMV name=\"x\"/><OMI>2</OMI></OMA></OMOBJ>",
        )
        .unwrap();
        assert_eq!(root, Formula::parse("asciimath", "sqrt(x)").unwrap());
        assert_eq!(
            Formula::parse("openmath", &divide.to_openmath()).unwrap(),
            divide,
            "OpenMath rendering round-trips"
        );
        assert!(divide.to_openmath().starts_with("<OMOBJ"));
    }

    #[test]
    fn the_surfaces_are_equal_when_the_semantic_tree_is_equal() {
        let ascii = Formula::parse("asciimath", "a / b").unwrap();
        let umath = Formula::parse("umath", "a/b").unwrap();
        let omml = Formula::parse(
            "omml",
            "<m:oMath><m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:oMath>",
        )
        .unwrap();
        let openmath = Formula::parse(
            "openmath",
            "<OMOBJ><OMA><OMS cd=\"arith1\" name=\"divide\"/><OMV name=\"a\"/><OMV name=\"b\"/></OMA></OMOBJ>",
        )
        .unwrap();
        assert_eq!(ascii, umath);
        assert_eq!(ascii, omml);
        assert_eq!(ascii, openmath);
    }

    #[test]
    fn malformed_markup_is_a_parse_error() {
        assert!(Formula::parse("omml", "<m:oMath><m:f>").is_err());
        assert!(Formula::parse("openmath", "<OMOBJ><OMA></OMA></OMOBJ>").is_err());
        assert!(Formula::parse("umath", "(x + 1").is_err());
    }
}
