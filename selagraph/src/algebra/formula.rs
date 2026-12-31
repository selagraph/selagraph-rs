//! Formulas: semantic formula trees and their surfaces (Core I, *Formulas*;
//! Extension 6, *Formulas*; Extension 9, *Mathematics*).
//!
//! A formula is a semantic formula tree, not a string. It is written in a
//! formula surface (the `asciimath` and `latexmath` surfaces are read here;
//! `mathml` is read for its common elements; `umath`, `omml` and `openmath`
//! preserve their text as an opaque tree) and preserves the authored text
//! alongside the tree. Two formulas are equal when their semantic trees are
//! equal, so the same formula read from two surfaces is equal. A formula
//! renders to ASCIIMath, LaTeX, MathML, OMML, OpenMath and SVG.

/// A node of a semantic formula tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormulaTree {
    /// A symbol (`x`, `sigma`, `t_90`).
    Atom(String),
    /// A number literal (`0.5`, `2`).
    Number(String),
    /// A binary operation (`+`, `-`, `*`, `/`, `^`, `=`).
    Binary {
        /// The operator.
        op: String,
        /// The left operand.
        left: Box<FormulaTree>,
        /// The right operand.
        right: Box<FormulaTree>,
    },
    /// A unary operation (`-`).
    Unary {
        /// The operator.
        op: String,
        /// The operand.
        operand: Box<FormulaTree>,
    },
    /// A function call (`sqrt(x)`).
    Call {
        /// The function name.
        name: String,
        /// The arguments.
        args: Vec<FormulaTree>,
    },
    /// A formula of a surface whose tree is preserved as written.
    Opaque {
        /// The surface the text is written in.
        surface: String,
        /// The text as written.
        text: String,
    },
}

/// A formula value: its surface, its authored text and its semantic tree.
#[derive(Debug, Clone)]
pub struct Formula {
    /// The surface the formula was written in (`asciimath`, `latexmath`,
    /// `mathml`, `umath`, `omml`, `openmath`).
    pub surface: String,
    /// The formula text as written.
    pub text: String,
    /// The semantic tree read from the surface.
    pub tree: FormulaTree,
}

impl PartialEq for Formula {
    fn eq(&self, other: &Self) -> bool {
        self.tree == other.tree
    }
}

impl Eq for Formula {}

/// A formula that cannot be read from its surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormulaError {
    /// The surface name is not one of the formula surfaces.
    UnsupportedSurface(String),
    /// The surface cannot parse its text.
    Parse {
        /// The surface name.
        surface: String,
        /// Why the text does not parse.
        message: String,
    },
}

/// The surfaces the formula model declares.
pub const FORMULA_SURFACES: &[&str] = &[
    "asciimath",
    "latexmath",
    "umath",
    "mathml",
    "omml",
    "openmath",
];

/// Whether `surface` is one of the formula surfaces.
pub fn is_known_surface(surface: &str) -> bool {
    let normalized = surface.trim().to_ascii_lowercase();
    FORMULA_SURFACES.contains(&normalized.as_str()) || normalized == "latex"
}

impl Formula {
    /// Read a formula of `surface` from `text` into its semantic tree.
    pub fn parse(surface: &str, text: &str) -> Result<Formula, FormulaError> {
        let raw_surface = surface.trim();
        let normalized = raw_surface.to_ascii_lowercase();
        let tree = match normalized.as_str() {
            "asciimath" => parse_asciimath(text).map_err(|message| FormulaError::Parse {
                surface: "asciimath".to_string(),
                message,
            })?,
            "latexmath" | "latex" => parse_latex(text).map_err(|message| FormulaError::Parse {
                surface: "latexmath".to_string(),
                message,
            })?,
            "mathml" => parse_mathml(text).map_err(|message| FormulaError::Parse {
                surface: "mathml".to_string(),
                message,
            })?,
            "umath" | "omml" | "openmath" => FormulaTree::Opaque {
                surface: normalized,
                text: text.to_string(),
            },
            _ => {
                return Err(FormulaError::UnsupportedSurface(raw_surface.to_string()));
            }
        };
        Ok(Formula {
            surface: raw_surface.to_string(),
            text: text.to_string(),
            tree,
        })
    }

    /// The formula text as written (Extension 6, *Formulas*: the formula text
    /// is preserved alongside the instance).
    pub fn render(&self) -> String {
        self.text.clone()
    }

    /// Render the formula to a projection target: `mathml`, `svg`, `latex`,
    /// `latexmath`, `asciimath`, `omml`, `openmath` or `text`.
    pub fn render_to(&self, target: &str) -> Option<String> {
        Some(match target.trim().to_ascii_lowercase().as_str() {
            "mathml" => self.to_mathml(),
            "svg" => self.to_svg(),
            "latex" | "latexmath" => self.to_latex(),
            "asciimath" => self.to_asciimath(),
            "omml" => self.to_omml(),
            "openmath" => self.to_openmath(),
            "text" => self.text.clone(),
            _ => return None,
        })
    }

    /// Render the tree as ASCIIMath.
    pub fn to_asciimath(&self) -> String {
        render_asciimath(&self.tree)
    }

    /// Render the tree as LaTeX.
    pub fn to_latex(&self) -> String {
        render_latex(&self.tree)
    }

    /// Render the tree as MathML.
    pub fn to_mathml(&self) -> String {
        format!(
            "<math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mrow>{}</mrow></math>",
            render_mathml(&self.tree)
        )
    }

    /// Render the tree as SVG.
    pub fn to_svg(&self) -> String {
        let text = render_asciimath(&self.tree);
        let width = (text.chars().count() * 12).max(24);
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"24\" role=\"img\"><text x=\"0\" y=\"18\" font-family=\"serif\" font-size=\"18\">{}</text></svg>",
            xml_escape(&text)
        )
    }

    /// Render the tree as Office Math Markup Language (OMML,
    /// `m:oMath`). A formula authored in the `omml` surface is preserved as
    /// written.
    pub fn to_omml(&self) -> String {
        if let FormulaTree::Opaque { surface, text } = &self.tree {
            if surface == "omml" {
                return text.clone();
            }
        }
        format!(
            "<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\">{}</m:oMath>",
            render_omml(&self.tree)
        )
    }

    /// Render the tree as OpenMath XML (`OMOBJ`). A formula authored in the
    /// `openmath` surface is preserved as written.
    pub fn to_openmath(&self) -> String {
        if let FormulaTree::Opaque { surface, text } = &self.tree {
            if surface == "openmath" {
                return text.clone();
            }
        }
        format!(
            "<OMOBJ xmlns=\"http://www.openmath.org/OpenMath\">{}</OMOBJ>",
            render_openmath(&self.tree)
        )
    }
}

/// Escape text for XML/HTML content.
fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

// ---- ASCIIMath ----

#[derive(Debug, Clone, PartialEq, Eq)]
enum AsciiTok {
    Atom(String),
    Number(String),
    Op(String),
    LParen,
    RParen,
    Comma,
}

fn tokenize_asciimath(text: &str) -> Result<Vec<AsciiTok>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if character.is_whitespace() {
            index += 1;
            continue;
        }
        if character.is_ascii_digit()
            || (character == '.'
                && chars
                    .get(index + 1)
                    .is_some_and(|next| next.is_ascii_digit()))
        {
            let start = index;
            while index < chars.len() && chars[index].is_ascii_digit() {
                index += 1;
            }
            if index < chars.len() && chars[index] == '.' {
                index += 1;
                let fraction_start = index;
                while index < chars.len() && chars[index].is_ascii_digit() {
                    index += 1;
                }
                if fraction_start == index {
                    return Err("a decimal point needs digits after it".to_string());
                }
            }
            if index < chars.len() && matches!(chars[index], 'e' | 'E') {
                let exponent_start = index;
                index += 1;
                if index < chars.len() && matches!(chars[index], '+' | '-') {
                    index += 1;
                }
                let digits_start = index;
                while index < chars.len() && chars[index].is_ascii_digit() {
                    index += 1;
                }
                if digits_start == index {
                    index = exponent_start;
                }
            }
            let number: String = chars[start..index].iter().collect();
            tokens.push(AsciiTok::Number(number));
            continue;
        }
        if character.is_alphabetic() || character == '_' {
            let start = index;
            while index < chars.len() && (chars[index].is_alphanumeric() || chars[index] == '_') {
                index += 1;
            }
            let atom: String = chars[start..index].iter().collect();
            tokens.push(AsciiTok::Atom(atom));
            continue;
        }
        if character == '"' {
            index += 1;
            let mut text = String::new();
            let mut closed = false;
            while index < chars.len() {
                if chars[index] == '"' {
                    closed = true;
                    index += 1;
                    break;
                }
                text.push(chars[index]);
                index += 1;
            }
            if !closed {
                return Err("unterminated string in a formula".to_string());
            }
            tokens.push(AsciiTok::Atom(text));
            continue;
        }
        match character {
            '(' | '{' | '[' => {
                tokens.push(AsciiTok::LParen);
                index += 1;
            }
            ')' | '}' | ']' => {
                tokens.push(AsciiTok::RParen);
                index += 1;
            }
            ',' => {
                tokens.push(AsciiTok::Comma);
                index += 1;
            }
            '<' | '>' | '=' | '!' => {
                let mut op = character.to_string();
                if matches!(chars.get(index + 1), Some('=')) {
                    op.push('=');
                    index += 1;
                }
                tokens.push(AsciiTok::Op(op));
                index += 1;
            }
            '+' | '-' | '*' | '/' | '^' => {
                tokens.push(AsciiTok::Op(character.to_string()));
                index += 1;
            }
            other => {
                return Err(format!(
                    "unexpected character `{other}` in an ASCIIMath formula"
                ));
            }
        }
    }
    Ok(tokens)
}

struct AsciiParser {
    tokens: Vec<AsciiTok>,
    position: usize,
}

impl AsciiParser {
    fn peek(&self) -> Option<&AsciiTok> {
        self.tokens.get(self.position)
    }

    fn bump(&mut self) -> Option<AsciiTok> {
        let token = self.peek().cloned();
        if token.is_some() {
            self.position += 1;
        }
        token
    }

    fn at_op(&self, op: &str) -> bool {
        matches!(self.peek(), Some(AsciiTok::Op(found)) if found == op)
    }

    fn eat_op(&mut self, op: &str) -> bool {
        if self.at_op(op) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn parse_relation(&mut self) -> Result<FormulaTree, String> {
        let mut left = self.parse_additive()?;
        while let Some(AsciiTok::Op(op)) = self.peek() {
            if !matches!(op.as_str(), "=" | "<" | ">" | "<=" | ">=" | "!=") {
                break;
            }
            let op = op.clone();
            self.position += 1;
            let right = self.parse_additive()?;
            left = FormulaTree::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<FormulaTree, String> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let operator = if self.eat_op("+") {
                Some("+")
            } else if self.eat_op("-") {
                Some("-")
            } else {
                None
            };
            let Some(operator) = operator else {
                break;
            };
            let right = self.parse_multiplicative()?;
            left = FormulaTree::Binary {
                op: operator.to_string(),
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn starts_factor(&self) -> bool {
        matches!(
            self.peek(),
            Some(AsciiTok::Atom(_) | AsciiTok::Number(_) | AsciiTok::LParen)
        )
    }

    fn parse_multiplicative(&mut self) -> Result<FormulaTree, String> {
        let mut left = self.parse_unary()?;
        loop {
            let operator = if self.eat_op("*") {
                Some("*")
            } else if self.eat_op("/") {
                Some("/")
            } else if self.starts_factor() {
                Some("*")
            } else {
                None
            };
            let Some(operator) = operator else {
                break;
            };
            let right = self.parse_unary()?;
            left = FormulaTree::Binary {
                op: operator.to_string(),
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<FormulaTree, String> {
        if self.eat_op("-") {
            let operand = self.parse_unary()?;
            return Ok(FormulaTree::Unary {
                op: "-".to_string(),
                operand: Box::new(operand),
            });
        }
        if self.eat_op("+") {
            return self.parse_unary();
        }
        self.parse_power()
    }

    fn parse_power(&mut self) -> Result<FormulaTree, String> {
        let mut left = self.parse_primary()?;
        if self.eat_op("^") {
            let right = self.parse_unary()?;
            left = FormulaTree::Binary {
                op: "^".to_string(),
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_primary(&mut self) -> Result<FormulaTree, String> {
        match self.bump() {
            Some(AsciiTok::Atom(atom)) => {
                if matches!(self.peek(), Some(AsciiTok::LParen)) {
                    self.position += 1;
                    let mut args = Vec::new();
                    if self.peek() == Some(&AsciiTok::RParen) {
                        self.position += 1;
                    } else {
                        loop {
                            args.push(self.parse_relation()?);
                            match self.peek() {
                                Some(AsciiTok::Comma) => {
                                    self.position += 1;
                                }
                                Some(AsciiTok::RParen) => {
                                    self.position += 1;
                                    break;
                                }
                                _ => return Err("a function call needs `)`".to_string()),
                            }
                        }
                    }
                    Ok(FormulaTree::Call { name: atom, args })
                } else {
                    Ok(FormulaTree::Atom(atom))
                }
            }
            Some(AsciiTok::Number(number)) => Ok(FormulaTree::Number(number)),
            Some(AsciiTok::LParen) => {
                let inner = self.parse_relation()?;
                match self.bump() {
                    Some(AsciiTok::RParen) => Ok(inner),
                    _ => Err("missing `)` in a formula".to_string()),
                }
            }
            Some(other) => Err(format!(
                "unexpected token {other:?} in an ASCIIMath formula"
            )),
            None => Err("the formula ends before an operand".to_string()),
        }
    }
}

/// Parse an ASCIIMath formula into its semantic tree.
pub fn parse_asciimath(text: &str) -> Result<FormulaTree, String> {
    let tokens = tokenize_asciimath(text)?;
    if tokens.is_empty() {
        return Err("the formula is empty".to_string());
    }
    let mut parser = AsciiParser {
        tokens,
        position: 0,
    };
    let tree = parser.parse_relation()?;
    if let Some(token) = parser.peek() {
        return Err(format!("unexpected token {token:?} after the formula"));
    }
    Ok(tree)
}

// ---- LaTeX ----

#[derive(Debug, Clone, PartialEq, Eq)]
enum LatexTok {
    Atom(String),
    Number(String),
    Op(String),
    LParen,
    RParen,
    LBrace,
    RBrace,
    Comma,
    Frac,
    Sqrt,
}

fn tokenize_latex(text: &str) -> Result<Vec<LatexTok>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if character.is_whitespace() {
            index += 1;
            continue;
        }
        if character == '\\' {
            index += 1;
            let start = index;
            while index < chars.len() && chars[index].is_ascii_alphabetic() {
                index += 1;
            }
            let command: String = chars[start..index].iter().collect();
            if command.is_empty() {
                if index < chars.len() {
                    let escaped = chars[index];
                    index += 1;
                    tokens.push(LatexTok::Op(escaped.to_string()));
                } else {
                    return Err("a trailing backslash in a LaTeX formula".to_string());
                }
                continue;
            }
            match command.as_str() {
                "frac" => tokens.push(LatexTok::Frac),
                "sqrt" => tokens.push(LatexTok::Sqrt),
                "cdot" | "times" => tokens.push(LatexTok::Op("*".to_string())),
                "div" => tokens.push(LatexTok::Op("/".to_string())),
                "left" | "right" => {}
                "text" => {
                    let value = read_braced_text(&chars, &mut index)?;
                    tokens.push(LatexTok::Atom(value));
                }
                "mathrm" | "mathit" | "mathbf" | "mathsf" | "mathtt" | "mathcal" => {}
                "mu" => tokens.push(LatexTok::Atom("mu".to_string())),
                "sigma" => tokens.push(LatexTok::Atom("sigma".to_string())),
                "alpha" => tokens.push(LatexTok::Atom("alpha".to_string())),
                "beta" => tokens.push(LatexTok::Atom("beta".to_string())),
                "gamma" => tokens.push(LatexTok::Atom("gamma".to_string())),
                "delta" => tokens.push(LatexTok::Atom("delta".to_string())),
                "epsilon" | "varepsilon" => tokens.push(LatexTok::Atom("epsilon".to_string())),
                "zeta" => tokens.push(LatexTok::Atom("zeta".to_string())),
                "eta" => tokens.push(LatexTok::Atom("eta".to_string())),
                "theta" | "vartheta" => tokens.push(LatexTok::Atom("theta".to_string())),
                "iota" => tokens.push(LatexTok::Atom("iota".to_string())),
                "kappa" => tokens.push(LatexTok::Atom("kappa".to_string())),
                "lambda" => tokens.push(LatexTok::Atom("lambda".to_string())),
                "nu" => tokens.push(LatexTok::Atom("nu".to_string())),
                "xi" => tokens.push(LatexTok::Atom("xi".to_string())),
                "pi" => tokens.push(LatexTok::Atom("pi".to_string())),
                "rho" => tokens.push(LatexTok::Atom("rho".to_string())),
                "tau" => tokens.push(LatexTok::Atom("tau".to_string())),
                "upsilon" => tokens.push(LatexTok::Atom("upsilon".to_string())),
                "phi" | "varphi" => tokens.push(LatexTok::Atom("phi".to_string())),
                "chi" => tokens.push(LatexTok::Atom("chi".to_string())),
                "psi" => tokens.push(LatexTok::Atom("psi".to_string())),
                "omega" => tokens.push(LatexTok::Atom("omega".to_string())),
                other => tokens.push(LatexTok::Atom(other.to_string())),
            }
            continue;
        }
        if character.is_ascii_digit()
            || (character == '.'
                && chars
                    .get(index + 1)
                    .is_some_and(|next| next.is_ascii_digit()))
        {
            let start = index;
            while index < chars.len() && chars[index].is_ascii_digit() {
                index += 1;
            }
            if index < chars.len() && chars[index] == '.' {
                index += 1;
                while index < chars.len() && chars[index].is_ascii_digit() {
                    index += 1;
                }
            }
            let number: String = chars[start..index].iter().collect();
            tokens.push(LatexTok::Number(number));
            continue;
        }
        if character.is_alphabetic() {
            let start = index;
            while index < chars.len() && chars[index].is_alphabetic() {
                index += 1;
            }
            let mut atom: String = chars[start..index].iter().collect();
            if index < chars.len() && chars[index] == '_' {
                index += 1;
                if index < chars.len() && chars[index] == '{' {
                    let sub = read_braced_text(&chars, &mut index)?;
                    atom.push('_');
                    atom.push_str(&sub);
                } else {
                    let sub_start = index;
                    while index < chars.len()
                        && (chars[index].is_alphanumeric() || chars[index] == '_')
                    {
                        index += 1;
                    }
                    if sub_start == index {
                        return Err("a subscript needs a value".to_string());
                    }
                    let sub: String = chars[sub_start..index].iter().collect();
                    atom.push('_');
                    atom.push_str(&sub);
                }
            }
            tokens.push(LatexTok::Atom(atom));
            continue;
        }
        match character {
            '(' => tokens.push(LatexTok::LParen),
            ')' => tokens.push(LatexTok::RParen),
            '{' => tokens.push(LatexTok::LBrace),
            '}' => tokens.push(LatexTok::RBrace),
            ',' => tokens.push(LatexTok::Comma),
            '+' | '-' | '*' | '/' | '^' | '=' | '<' | '>' | '!' => {
                let mut op = character.to_string();
                if matches!(chars.get(index + 1), Some('=')) {
                    op.push('=');
                    index += 1;
                }
                tokens.push(LatexTok::Op(op));
            }
            '&' => {}
            other => {
                return Err(format!("unexpected character `{other}` in a LaTeX formula"));
            }
        }
        index += 1;
    }
    Ok(tokens)
}

fn read_braced_text(chars: &[char], index: &mut usize) -> Result<String, String> {
    while *index < chars.len() && chars[*index].is_whitespace() {
        *index += 1;
    }
    if chars.get(*index) != Some(&'{') {
        return Err("expected `{` in a LaTeX formula".to_string());
    }
    *index += 1;
    let mut depth = 1usize;
    let mut out = String::new();
    while *index < chars.len() {
        match chars[*index] {
            '{' => {
                depth += 1;
                out.push('{');
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    *index += 1;
                    return Ok(out);
                }
                out.push('}');
            }
            other => out.push(other),
        }
        *index += 1;
    }
    Err("unterminated `{` in a LaTeX formula".to_string())
}

struct LatexParser {
    tokens: Vec<LatexTok>,
    position: usize,
}

impl LatexParser {
    fn peek(&self) -> Option<&LatexTok> {
        self.tokens.get(self.position)
    }

    fn bump(&mut self) -> Option<LatexTok> {
        let token = self.peek().cloned();
        if token.is_some() {
            self.position += 1;
        }
        token
    }

    fn at_op(&self, op: &str) -> bool {
        matches!(self.peek(), Some(LatexTok::Op(found)) if found == op)
    }

    fn eat_op(&mut self, op: &str) -> bool {
        if self.at_op(op) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn parse_relation(&mut self) -> Result<FormulaTree, String> {
        let mut left = self.parse_additive()?;
        while let Some(LatexTok::Op(op)) = self.peek() {
            if !matches!(op.as_str(), "=" | "<" | ">" | "<=" | ">=" | "!=") {
                break;
            }
            let op = op.clone();
            self.position += 1;
            let right = self.parse_additive()?;
            left = FormulaTree::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<FormulaTree, String> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let operator = if self.eat_op("+") {
                Some("+")
            } else if self.eat_op("-") {
                Some("-")
            } else {
                None
            };
            let Some(operator) = operator else {
                break;
            };
            let right = self.parse_multiplicative()?;
            left = FormulaTree::Binary {
                op: operator.to_string(),
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn starts_factor(&self) -> bool {
        matches!(
            self.peek(),
            Some(
                LatexTok::Atom(_)
                    | LatexTok::Number(_)
                    | LatexTok::LParen
                    | LatexTok::LBrace
                    | LatexTok::Frac
                    | LatexTok::Sqrt
            )
        )
    }

    fn parse_multiplicative(&mut self) -> Result<FormulaTree, String> {
        let mut left = self.parse_unary()?;
        loop {
            let operator = if self.eat_op("*") {
                Some("*")
            } else if self.eat_op("/") {
                Some("/")
            } else if self.starts_factor() {
                Some("*")
            } else {
                None
            };
            let Some(operator) = operator else {
                break;
            };
            let right = self.parse_unary()?;
            left = FormulaTree::Binary {
                op: operator.to_string(),
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<FormulaTree, String> {
        if self.eat_op("-") {
            let operand = self.parse_unary()?;
            return Ok(FormulaTree::Unary {
                op: "-".to_string(),
                operand: Box::new(operand),
            });
        }
        if self.eat_op("+") {
            return self.parse_unary();
        }
        self.parse_power()
    }

    fn parse_power(&mut self) -> Result<FormulaTree, String> {
        let mut left = self.parse_primary()?;
        if self.eat_op("^") {
            let right = self.parse_unary()?;
            left = FormulaTree::Binary {
                op: "^".to_string(),
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_argument(&mut self) -> Result<FormulaTree, String> {
        match self.peek() {
            Some(LatexTok::LBrace) => {
                self.position += 1;
                let inner = self.parse_relation()?;
                match self.bump() {
                    Some(LatexTok::RBrace) => Ok(inner),
                    _ => Err("missing `}` in a LaTeX formula".to_string()),
                }
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<FormulaTree, String> {
        match self.bump() {
            Some(LatexTok::Atom(atom)) => Ok(FormulaTree::Atom(atom)),
            Some(LatexTok::Number(number)) => Ok(FormulaTree::Number(number)),
            Some(LatexTok::Frac) => {
                let numerator = self.parse_argument()?;
                let denominator = self.parse_argument()?;
                Ok(FormulaTree::Binary {
                    op: "/".to_string(),
                    left: Box::new(numerator),
                    right: Box::new(denominator),
                })
            }
            Some(LatexTok::Sqrt) => {
                let value = self.parse_argument()?;
                Ok(FormulaTree::Call {
                    name: "sqrt".to_string(),
                    args: vec![value],
                })
            }
            Some(LatexTok::LParen) => {
                let inner = self.parse_relation()?;
                match self.bump() {
                    Some(LatexTok::RParen) => Ok(inner),
                    _ => Err("missing `)` in a LaTeX formula".to_string()),
                }
            }
            Some(LatexTok::LBrace) => {
                let inner = self.parse_relation()?;
                match self.bump() {
                    Some(LatexTok::RBrace) => Ok(inner),
                    _ => Err("missing `}` in a LaTeX formula".to_string()),
                }
            }
            Some(other) => Err(format!("unexpected token {other:?} in a LaTeX formula")),
            None => Err("the formula ends before an operand".to_string()),
        }
    }
}

/// Parse a LaTeX formula into its semantic tree.
pub fn parse_latex(text: &str) -> Result<FormulaTree, String> {
    let tokens = tokenize_latex(text)?;
    if tokens.is_empty() {
        return Err("the formula is empty".to_string());
    }
    let mut parser = LatexParser {
        tokens,
        position: 0,
    };
    let tree = parser.parse_relation()?;
    if let Some(token) = parser.peek() {
        return Err(format!("unexpected token {token:?} after the formula"));
    }
    Ok(tree)
}

// ---- MathML ----

#[derive(Debug, Clone, PartialEq, Eq)]
enum XmlTok {
    Open(String),
    Close(String),
    Text(String),
}

fn tokenize_mathml(text: &str) -> Result<Vec<XmlTok>, String> {
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < text.len() {
        let rest = &text[index..];
        if let Some(start) = rest.find('<') {
            if start > 0 {
                tokens.push(XmlTok::Text(rest[..start].to_string()));
                index += start;
            }
        } else {
            let trailing = rest.trim();
            if !trailing.is_empty() {
                tokens.push(XmlTok::Text(trailing.to_string()));
            }
            break;
        }
        let rest = &text[index..];
        let Some(end) = rest.find('>') else {
            return Err("an open MathML tag is not closed".to_string());
        };
        let inner = rest[1..end].trim();
        let inner = inner.strip_suffix('/').unwrap_or(inner).trim();
        if inner.starts_with('!') || inner.starts_with('?') {
            index += end + 1;
            continue;
        }
        let self_closing = rest[1..end].trim_end().ends_with('/');
        let (closing, name_part) = match inner.strip_prefix('/') {
            Some(name) => (true, name),
            None => (false, inner),
        };
        let name = name_part
            .split_whitespace()
            .next()
            .unwrap_or("")
            .split('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if name.is_empty() {
            return Err("an empty MathML tag".to_string());
        }
        if closing {
            tokens.push(XmlTok::Close(name));
        } else if self_closing {
            tokens.push(XmlTok::Open(name.clone()));
            tokens.push(XmlTok::Close(name));
        } else {
            tokens.push(XmlTok::Open(name));
        }
        index += end + 1;
    }
    Ok(tokens)
}

fn mathml_children(tokens: &[XmlTok], position: &mut usize) -> Result<Vec<String>, String> {
    let mut children = Vec::new();
    while *position < tokens.len() {
        match &tokens[*position] {
            XmlTok::Close(_) => break,
            XmlTok::Open(_) => children.push(mathml_element(tokens, position)?),
            XmlTok::Text(text) => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    children.push(trimmed.to_string());
                }
                *position += 1;
            }
        }
    }
    Ok(children)
}

fn mathml_text(tokens: &[XmlTok], position: &mut usize, name: &str) -> Result<String, String> {
    let mut out = String::new();
    while *position < tokens.len() {
        match &tokens[*position] {
            XmlTok::Close(found) => {
                if found == name {
                    *position += 1;
                    return Ok(out);
                }
                return Err(format!("mismatched MathML closing tag `{found}`"));
            }
            XmlTok::Text(text) => {
                out.push_str(text);
                *position += 1;
            }
            XmlTok::Open(_) => {
                out.push_str(&mathml_element(tokens, position)?);
            }
        }
    }
    Err(format!("unclosed MathML element `{name}`"))
}

fn mathml_element(tokens: &[XmlTok], position: &mut usize) -> Result<String, String> {
    let XmlTok::Open(name) = &tokens[*position] else {
        return Err("expected a MathML element".to_string());
    };
    let name = name.clone();
    *position += 1;
    match name.as_str() {
        "math" | "mrow" | "mstyle" | "mpadded" | "menclose" | "semantics" => {
            let children = mathml_children(tokens, position)?;
            close_element(tokens, position, &name)?;
            Ok(children.join(" "))
        }
        "mfrac" | "msup" | "msub" | "msubsup" | "mroot" => {
            let children = mathml_children(tokens, position)?;
            close_element(tokens, position, &name)?;
            match (name.as_str(), children.as_slice()) {
                ("mfrac", [numerator, denominator, ..]) => {
                    Ok(format!("(({numerator})/({denominator}))"))
                }
                ("msup", [base, exponent, ..]) => Ok(format!("(({base})^({exponent}))")),
                ("msub", [base, subscript, ..]) => Ok(format!("{base}_{subscript}")),
                ("msubsup", [base, subscript, exponent, ..]) => {
                    Ok(format!("(({base})_{subscript})^({exponent})"))
                }
                ("mroot", [radicand, ..]) => Ok(radicand.clone()),
                _ => Ok(children.join(" ")),
            }
        }
        _ => mathml_text(tokens, position, &name),
    }
}

fn close_element(tokens: &[XmlTok], position: &mut usize, name: &str) -> Result<(), String> {
    match tokens.get(*position) {
        Some(XmlTok::Close(found)) if found == name => {
            *position += 1;
            Ok(())
        }
        _ => Err(format!("unclosed MathML element `{name}`")),
    }
}

/// Parse a MathML formula: the common elements are read into the semantic
/// tree and the text is read as ASCIIMath.
pub fn parse_mathml(text: &str) -> Result<FormulaTree, String> {
    let tokens = tokenize_mathml(text)?;
    let mut position = 0usize;
    let converted = if matches!(tokens.first(), Some(XmlTok::Open(name)) if name == "math") {
        mathml_element(&tokens, &mut position)?
    } else {
        return Err("a MathML formula begins with `<math>`".to_string());
    };
    if position != tokens.len() {
        return Err("unexpected content after the MathML formula".to_string());
    }
    parse_asciimath(&converted)
}

// ---- rendering ----

fn precedence(op: &str) -> u8 {
    match op {
        "=" | "<" | ">" | "<=" | ">=" | "!=" => 1,
        "+" | "-" => 2,
        "*" | "/" => 3,
        "^" => 4,
        _ => 5,
    }
}

fn render_asciimath(tree: &FormulaTree) -> String {
    match tree {
        FormulaTree::Atom(atom) => atom.clone(),
        FormulaTree::Number(number) => number.clone(),
        FormulaTree::Unary { op, operand } => {
            format!("{op}{}", render_asciimath_child(operand, 5))
        }
        FormulaTree::Binary { op, left, right } => {
            let prec = precedence(op);
            let left_text = render_asciimath_child(left, prec);
            let right_prec = if op == "^" { prec } else { prec + 1 };
            let right_text = render_asciimath_child(right, right_prec);
            format!("{left_text} {op} {right_text}")
        }
        FormulaTree::Call { name, args } => format!(
            "{name}({})",
            args.iter()
                .map(render_asciimath)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        FormulaTree::Opaque { text, .. } => text.clone(),
    }
}

fn render_asciimath_child(tree: &FormulaTree, parent_precedence: u8) -> String {
    match tree {
        FormulaTree::Binary { op, .. } if precedence(op) < parent_precedence => {
            format!("({})", render_asciimath(tree))
        }
        FormulaTree::Unary { .. } if parent_precedence >= 5 => {
            format!("({})", render_asciimath(tree))
        }
        _ => render_asciimath(tree),
    }
}

fn latex_atom(atom: &str) -> String {
    if let Some((base, subscript)) = atom.split_once('_') {
        return format!("{}_{{{subscript}}}", latex_atom(base));
    }
    match atom {
        "alpha" | "beta" | "gamma" | "delta" | "epsilon" | "zeta" | "eta" | "theta" | "iota"
        | "kappa" | "lambda" | "mu" | "nu" | "xi" | "pi" | "rho" | "sigma" | "tau" | "upsilon"
        | "phi" | "chi" | "psi" | "omega" => format!("\\{atom}"),
        other => other.to_string(),
    }
}

fn render_latex(tree: &FormulaTree) -> String {
    match tree {
        FormulaTree::Atom(atom) => latex_atom(atom),
        FormulaTree::Number(number) => number.clone(),
        FormulaTree::Unary { op, operand } => format!("{op}{}", render_latex(operand)),
        FormulaTree::Binary { op, left, right } => match op.as_str() {
            "/" => format!(
                "\\frac{{{}}}{{{}}}",
                render_latex(left),
                render_latex(right)
            ),
            "*" => format!("{} \\cdot {}", render_latex(left), render_latex(right)),
            "^" => format!("{}^{{{}}}", render_latex(left), render_latex(right)),
            _ => format!("{} {op} {}", render_latex(left), render_latex(right)),
        },
        FormulaTree::Call { name, args } => {
            if name == "sqrt" {
                if let [arg] = args.as_slice() {
                    return format!("\\sqrt{{{}}}", render_latex(arg));
                }
            }
            format!(
                "\\mathrm{{{}}}({})",
                name,
                args.iter().map(render_latex).collect::<Vec<_>>().join(", ")
            )
        }
        FormulaTree::Opaque { text, .. } => text.clone(),
    }
}

fn render_mathml(tree: &FormulaTree) -> String {
    match tree {
        FormulaTree::Atom(atom) => format!("<mi>{}</mi>", xml_escape(atom)),
        FormulaTree::Number(number) => format!("<mn>{}</mn>", xml_escape(number)),
        FormulaTree::Unary { op, operand } => format!(
            "<mrow><mo>{}</mo>{}</mrow>",
            xml_escape(op),
            render_mathml(operand)
        ),
        FormulaTree::Binary { op, left, right } => match op.as_str() {
            "/" => format!(
                "<mfrac>{}{}</mfrac>",
                render_mathml(left),
                render_mathml(right)
            ),
            "^" => format!(
                "<msup>{}{}</msup>",
                render_mathml(left),
                render_mathml(right)
            ),
            _ => format!(
                "<mrow>{}<mo>{}</mo>{}</mrow>",
                render_mathml(left),
                xml_escape(op),
                render_mathml(right)
            ),
        },
        FormulaTree::Call { name, args } => {
            if name == "sqrt" {
                if let [arg] = args.as_slice() {
                    return format!("<msqrt>{}</msqrt>", render_mathml(arg));
                }
            }
            let rendered: String = args.iter().map(render_mathml).collect();
            format!(
                "<mrow><mi>{}</mi><mo>(</mo>{}<mo>)</mo></mrow>",
                xml_escape(name),
                rendered
            )
        }
        FormulaTree::Opaque { text, .. } => format!("<mtext>{}</mtext>", xml_escape(text)),
    }
}

// ---- OMML ----

/// An OMML run: the `<m:r><m:t>…</m:t></m:r>` element that carries text in
/// Office Math.
fn omml_run(text: &str) -> String {
    format!("<m:r><m:t>{}</m:t></m:r>", xml_escape(text))
}

/// Render a formula tree as the children of an OMML `m:oMath` element.
fn render_omml(tree: &FormulaTree) -> String {
    match tree {
        FormulaTree::Atom(atom) => omml_run(atom),
        FormulaTree::Number(number) => omml_run(number),
        FormulaTree::Unary { op, operand } => {
            format!("{}{}", omml_run(op), render_omml(operand))
        }
        FormulaTree::Binary { op, left, right } => match op.as_str() {
            "/" => format!(
                "<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>",
                render_omml(left),
                render_omml(right)
            ),
            "^" => format!(
                "<m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>",
                render_omml(left),
                render_omml(right)
            ),
            _ => format!(
                "{}{}{}",
                render_omml(left),
                omml_run(op),
                render_omml(right)
            ),
        },
        FormulaTree::Call { name, args } => {
            if name == "sqrt" {
                if let [arg] = args.as_slice() {
                    return format!(
                        "<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e>{}</m:e></m:rad>",
                        render_omml(arg)
                    );
                }
            }
            let rendered: String = args
                .iter()
                .map(render_omml)
                .collect::<Vec<_>>()
                .join(&omml_run(","));
            format!(
                "<m:func><m:fName>{}</m:fName><m:e><m:d><m:dPr><m:begChr m:val=\"(\"/><m:endChr m:val=\")\"/></m:dPr><m:e>{rendered}</m:e></m:d></m:e></m:func>",
                omml_run(name)
            )
        }
        FormulaTree::Opaque { text, .. } => omml_run(text),
    }
}

// ---- OpenMath ----

/// An OpenMath symbol element (`<OMS cd="…" name="…"/>`).
fn openmath_symbol(cd: &str, name: &str) -> String {
    format!(
        "<OMS cd=\"{}\" name=\"{}\"/>",
        xml_escape(cd),
        xml_escape(name)
    )
}

/// The OpenMath content dictionary and symbol of an operator.
fn openmath_operator(op: &str) -> (&'static str, String) {
    match op {
        "+" => ("arith1", "plus".to_string()),
        "-" => ("arith1", "minus".to_string()),
        "*" => ("arith1", "times".to_string()),
        "/" => ("arith1", "divide".to_string()),
        "^" => ("arith1", "power".to_string()),
        "=" => ("relation1", "eq".to_string()),
        "!=" => ("relation1", "neq".to_string()),
        "<" => ("relation1", "lt".to_string()),
        ">" => ("relation1", "gt".to_string()),
        "<=" => ("relation1", "leq".to_string()),
        ">=" => ("relation1", "geq".to_string()),
        other => ("selagraph", other.to_string()),
    }
}

/// The OpenMath content dictionary and symbol of a function name.
fn openmath_function(name: &str) -> (&'static str, String) {
    match name {
        "abs" | "floor" | "ceiling" | "gcd" => ("arith1", name.to_string()),
        "sin" | "cos" | "tan" | "log" | "ln" | "exp" => ("transc1", name.to_string()),
        other => ("selagraph", other.to_string()),
    }
}

/// Render a formula tree as the children of an OpenMath `OMOBJ` element.
fn render_openmath(tree: &FormulaTree) -> String {
    match tree {
        FormulaTree::Atom(atom) => format!("<OMV name=\"{}\"/>", xml_escape(atom)),
        FormulaTree::Number(number) => format!("<OMI>{}</OMI>", xml_escape(number)),
        FormulaTree::Unary { op, operand } => {
            let (cd, symbol) = if op == "-" {
                ("arith1", "unary_minus".to_string())
            } else {
                ("selagraph", format!("unary_{op}"))
            };
            format!(
                "<OMA>{}{}</OMA>",
                openmath_symbol(cd, &symbol),
                render_openmath(operand)
            )
        }
        FormulaTree::Binary { op, left, right } => {
            let (cd, symbol) = openmath_operator(op);
            format!(
                "<OMA>{}{}{}</OMA>",
                openmath_symbol(cd, &symbol),
                render_openmath(left),
                render_openmath(right)
            )
        }
        FormulaTree::Call { name, args } => {
            if name == "sqrt" {
                if let [arg] = args.as_slice() {
                    return format!(
                        "<OMA>{}<OMI>2</OMI>{}</OMA>",
                        openmath_symbol("arith1", "root"),
                        render_openmath(arg)
                    );
                }
            }
            let (cd, symbol) = openmath_function(name);
            let rendered: String = args.iter().map(render_openmath).collect();
            format!("<OMA>{}{}</OMA>", openmath_symbol(cd, &symbol), rendered)
        }
        FormulaTree::Opaque { text, .. } => format!("<OMSTR>{}</OMSTR>", xml_escape(text)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asciimath_reads_the_specification_formula() {
        let formula = Formula::parse("asciimath", "t_90 = (0.5 (x - mu)^2) / sigma").unwrap();
        assert_eq!(formula.surface, "asciimath");
        assert_eq!(formula.text, "t_90 = (0.5 (x - mu)^2) / sigma");
        assert!(formula.to_mathml().starts_with("<math"));
        assert!(formula.to_mathml().contains("<mfrac>"));
        assert!(formula.to_latex().contains("\\frac"));
        assert!(formula.to_latex().contains("\\mu"));
        assert!(formula.to_svg().contains("<svg"));
        assert_eq!(formula.render(), "t_90 = (0.5 (x - mu)^2) / sigma");
        assert_eq!(
            Formula::parse("asciimath", "t_90").unwrap().to_asciimath(),
            "t_90"
        );
    }

    #[test]
    fn the_same_formula_from_two_surfaces_is_equal() {
        let ascii = Formula::parse("asciimath", "a / b").unwrap();
        let latex = Formula::parse("latexmath", "\\frac{a}{b}").unwrap();
        assert_eq!(ascii, latex);
        let power = Formula::parse("asciimath", "(x - mu)^2").unwrap();
        let latex_power = Formula::parse("latexmath", "(x - \\mu)^{2}").unwrap();
        assert_eq!(power, latex_power);
    }

    #[test]
    fn mathml_reads_into_the_semantic_tree() {
        let mathml =
            Formula::parse("mathml", "<math><mfrac><mi>a</mi><mi>b</mi></mfrac></math>").unwrap();
        let ascii = Formula::parse("asciimath", "a / b").unwrap();
        assert_eq!(mathml, ascii);
        assert!(mathml.to_mathml().contains("<mfrac>"));
    }

    #[test]
    fn a_formula_of_an_unknown_surface_is_an_error() {
        assert!(matches!(
            Formula::parse("nosuch", "x"),
            Err(FormulaError::UnsupportedSurface(_))
        ));
    }

    #[test]
    fn an_unbalanced_formula_is_a_parse_error() {
        assert!(matches!(
            Formula::parse("asciimath", "(x + 1"),
            Err(FormulaError::Parse { .. })
        ));
        assert!(matches!(
            Formula::parse("latexmath", "\\frac{a}{b"),
            Err(FormulaError::Parse { .. })
        ));
    }

    #[test]
    fn an_opaque_surface_preserves_its_text() {
        let formula = Formula::parse("openmath", "<OMOBJ/>").unwrap();
        assert_eq!(formula.render(), "<OMOBJ/>");
        assert_eq!(formula.to_asciimath(), "<OMOBJ/>");
    }

    #[test]
    fn a_formula_renders_to_omml_and_openmath() {
        let formula = Formula::parse("asciimath", "t_90 = (0.5 (x - mu)^2) / sigma").unwrap();
        let omml = formula.to_omml();
        assert!(
            omml.starts_with(
                "<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\">"
            ),
            "{omml}"
        );
        assert!(omml.ends_with("</m:oMath>"), "{omml}");
        assert!(omml.contains("<m:t>t_90</m:t>"), "{omml}");
        assert!(omml.contains("<m:t>=</m:t>"), "{omml}");
        assert!(omml.contains("<m:f><m:num>"), "{omml}");
        assert!(omml.contains("<m:sSup>"), "{omml}");
        assert!(omml.contains("<m:t>mu</m:t>"), "{omml}");
        assert!(omml.contains("<m:t>sigma</m:t>"), "{omml}");
        assert_eq!(formula.render_to("omml").as_deref(), Some(omml.as_str()));

        let openmath = formula.to_openmath();
        assert!(
            openmath.starts_with("<OMOBJ xmlns=\"http://www.openmath.org/OpenMath\">"),
            "{openmath}"
        );
        assert!(openmath.ends_with("</OMOBJ>"), "{openmath}");
        assert!(openmath.contains("<OMV name=\"t_90\"/>"), "{openmath}");
        assert!(
            openmath.contains("<OMS cd=\"arith1\" name=\"divide\"/>"),
            "{openmath}"
        );
        assert!(
            openmath.contains("<OMS cd=\"arith1\" name=\"power\"/>"),
            "{openmath}"
        );
        assert!(
            openmath.contains("<OMS cd=\"relation1\" name=\"eq\"/>"),
            "{openmath}"
        );
        assert!(openmath.contains("<OMI>0.5</OMI>"), "{openmath}");
        assert!(openmath.contains("<OMV name=\"sigma\"/>"), "{openmath}");
        assert_eq!(
            formula.render_to("openmath").as_deref(),
            Some(openmath.as_str())
        );
    }

    #[test]
    fn omml_and_openmath_escape_their_own_syntax_and_preserve_opaque_text() {
        let sqrt = Formula::parse("asciimath", "sqrt(x)").unwrap();
        assert!(sqrt.to_omml().contains("<m:rad>"), "{}", sqrt.to_omml());
        assert!(
            sqrt.to_openmath()
                .contains("<OMS cd=\"arith1\" name=\"root\"/>"),
            "{}",
            sqrt.to_openmath()
        );

        let opaque_omml = Formula::parse("omml", "<m:oMath><m:r/></m:oMath>").unwrap();
        assert_eq!(opaque_omml.to_omml(), "<m:oMath><m:r/></m:oMath>");
        let opaque_openmath = Formula::parse("openmath", "<OMOBJ/>").unwrap();
        assert_eq!(opaque_openmath.to_openmath(), "<OMOBJ/>");

        let umath = Formula::parse("umath", "x < y").unwrap();
        assert!(umath.to_omml().contains("x &lt; y"), "{}", umath.to_omml());
        assert!(
            umath.to_openmath().contains("<OMSTR>x &lt; y</OMSTR>"),
            "{}",
            umath.to_openmath()
        );
    }
}
