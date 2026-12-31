//! Formula projections: AsciiMath to MathML and LaTeX (Extension 3,
//! *The projection contract*; R4, *Mathematics and units*).
//!
//! A `math.formula` node declares a `surface` (AsciiMath by default) and its
//! text content is the formula. [`to_mathml`] renders a formula to a MathML
//! `<math>` element and [`to_latex`] renders the same formula to LaTeX. The
//! supported surface is the AsciiMath expression subset the specifications
//! use: identifiers, numbers, the arithmetic and relation operators,
//! parentheses, subscripts (`t_90`), superscripts (`x^2`) and fractions
//! (`a / b`). Greek letter names (`mu`, `sigma`, …) render as their Greek
//! symbols in MathML and as the LaTeX command (`\mu`, `\sigma`) in LaTeX.
//!
//! Every text the renderer writes is escaped for its own syntax: MathML
//! text is XML-escaped (`&`, `<`, `>`, `"`) and LaTeX special characters are
//! backslash-escaped. The output is deterministic.

/// Render a formula source text to a MathML `<math>` element.
pub(crate) fn to_mathml(source: &str) -> String {
    let node = parse(source);
    format!(
        "<math xmlns=\"http://www.w3.org/1998/Math/MathML\">{}</math>",
        mathml_node(&node)
    )
}

/// Render a formula source text to LaTeX.
pub(crate) fn to_latex(source: &str) -> String {
    let node = parse(source);
    latex_node(&node)
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Ident(String),
    Number(String),
    Operator(String),
    Row(Vec<Node>),
    Frac(Box<Node>, Box<Node>),
    Sub(Box<Node>, Box<Node>),
    Sup(Box<Node>, Box<Node>),
    SubSup(Box<Node>, Box<Node>, Box<Node>),
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(String),
    Ident(String),
    Op(String),
}

fn tokenize(source: &str) -> Vec<Token> {
    let chars: Vec<char> = source.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if character.is_whitespace() {
            index += 1;
            continue;
        }
        if character.is_ascii_digit() || character == '.' {
            let start = index;
            let mut saw_digit = character.is_ascii_digit();
            while index < chars.len() && (chars[index].is_ascii_digit() || chars[index] == '.') {
                saw_digit |= chars[index].is_ascii_digit();
                index += 1;
            }
            let text: String = chars[start..index].iter().collect();
            if saw_digit {
                tokens.push(Token::Number(text));
            } else {
                tokens.push(Token::Op(text));
            }
            continue;
        }
        if character.is_ascii_alphabetic() {
            let start = index;
            while index < chars.len() && chars[index].is_ascii_alphabetic() {
                index += 1;
            }
            tokens.push(Token::Ident(chars[start..index].iter().collect()));
            continue;
        }
        if index + 1 < chars.len() {
            let pair: String = chars[index..index + 2].iter().collect();
            if matches!(
                pair.as_str(),
                "<=" | ">=" | "!=" | "==" | "->" | "=>" | ":=" | "~~"
            ) {
                tokens.push(Token::Op(pair));
                index += 2;
                continue;
            }
        }
        tokens.push(Token::Op(character.to_string()));
        index += 1;
    }
    tokens
}

fn parse(source: &str) -> Node {
    let mut parser = Parser {
        tokens: tokenize(source),
        position: 0,
    };
    parser.parse_sequence(None)
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.position).cloned();
        if token.is_some() {
            self.position += 1;
        }
        token
    }

    fn parse_sequence(&mut self, closing: Option<&str>) -> Node {
        let mut items = Vec::new();
        while let Some(token) = self.peek().cloned() {
            if closing.is_some()
                && matches!(&token, Token::Op(operator) if closing == Some(operator.as_str()))
            {
                break;
            }
            match &token {
                Token::Op(operator) if operator == "/" => {
                    self.position += 1;
                    let left = items
                        .pop()
                        .unwrap_or_else(|| Node::Operator("/".to_string()));
                    let right = if self.at_sequence_end(closing) {
                        Node::Operator("/".to_string())
                    } else {
                        self.parse_term()
                    };
                    items.push(Node::Frac(Box::new(left), Box::new(right)));
                }
                Token::Op(operator) if is_infix(operator) => {
                    self.position += 1;
                    items.push(Node::Operator(operator.clone()));
                }
                _ => {
                    let term = self.parse_term();
                    items.push(term);
                }
            }
        }
        if items.len() == 1 {
            items.pop().expect("one item")
        } else {
            Node::Row(items)
        }
    }

    fn at_sequence_end(&self, closing: Option<&str>) -> bool {
        match self.peek() {
            None => true,
            Some(Token::Op(operator)) => closing == Some(operator.as_str()),
            _ => false,
        }
    }

    fn parse_term(&mut self) -> Node {
        let mut node = self.parse_primary();
        loop {
            match self.peek() {
                Some(Token::Op(operator)) if operator == "_" => {
                    self.position += 1;
                    let sub = self.parse_script();
                    node = match node {
                        Node::Sup(base, sup) => Node::SubSup(base, Box::new(sub), sup),
                        other => Node::Sub(Box::new(other), Box::new(sub)),
                    };
                }
                Some(Token::Op(operator)) if operator == "^" => {
                    self.position += 1;
                    let sup = self.parse_script();
                    node = match node {
                        Node::Sub(base, sub) => Node::SubSup(base, sub, Box::new(sup)),
                        other => Node::Sup(Box::new(other), Box::new(sup)),
                    };
                }
                _ => break,
            }
        }
        node
    }

    fn parse_script(&mut self) -> Node {
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Node {
        match self.next() {
            Some(Token::Number(text)) => Node::Number(text),
            Some(Token::Ident(name)) => Node::Ident(name),
            Some(Token::Op(operator)) if matches!(operator.as_str(), "(" | "[" | "{") => {
                let closing = match operator.as_str() {
                    "(" => ")",
                    "[" => "]",
                    _ => "}",
                };
                let inner = self.parse_sequence(Some(closing));
                if matches!(self.peek(), Some(Token::Op(op)) if op == closing) {
                    self.position += 1;
                }
                let mut items = vec![Node::Operator(operator)];
                match inner {
                    Node::Row(mut inner_items) => items.append(&mut inner_items),
                    other => items.push(other),
                }
                items.push(Node::Operator(closing.to_string()));
                Node::Row(items)
            }
            Some(Token::Op(operator)) => Node::Operator(operator),
            None => Node::Operator(String::new()),
        }
    }
}

fn is_infix(operator: &str) -> bool {
    matches!(
        operator,
        "=" | "+"
            | "-"
            | "*"
            | "<"
            | ">"
            | "<="
            | ">="
            | "!="
            | "=="
            | "->"
            | "=>"
            | ":="
            | "~~"
            | ","
            | ":"
            | "|"
            | "&"
    )
}

/// The Greek letter a name spells: its Unicode symbol and its LaTeX command.
fn greek(name: &str) -> Option<(&'static str, &'static str)> {
    let entry = match name {
        "alpha" => ("α", "\\alpha"),
        "beta" => ("β", "\\beta"),
        "gamma" => ("γ", "\\gamma"),
        "delta" => ("δ", "\\delta"),
        "epsilon" => ("ε", "\\epsilon"),
        "zeta" => ("ζ", "\\zeta"),
        "eta" => ("η", "\\eta"),
        "theta" => ("θ", "\\theta"),
        "iota" => ("ι", "\\iota"),
        "kappa" => ("κ", "\\kappa"),
        "lambda" => ("λ", "\\lambda"),
        "mu" => ("μ", "\\mu"),
        "nu" => ("ν", "\\nu"),
        "xi" => ("ξ", "\\xi"),
        "omicron" => ("ο", "\\omicron"),
        "pi" => ("π", "\\pi"),
        "rho" => ("ρ", "\\rho"),
        "sigma" => ("σ", "\\sigma"),
        "tau" => ("τ", "\\tau"),
        "upsilon" => ("υ", "\\upsilon"),
        "phi" => ("φ", "\\phi"),
        "chi" => ("χ", "\\chi"),
        "psi" => ("ψ", "\\psi"),
        "omega" => ("ω", "\\omega"),
        "Gamma" => ("Γ", "\\Gamma"),
        "Delta" => ("Δ", "\\Delta"),
        "Theta" => ("Θ", "\\Theta"),
        "Lambda" => ("Λ", "\\Lambda"),
        "Xi" => ("Ξ", "\\Xi"),
        "Pi" => ("Π", "\\Pi"),
        "Sigma" => ("Σ", "\\Sigma"),
        "Phi" => ("Φ", "\\Phi"),
        "Psi" => ("Ψ", "\\Psi"),
        "Omega" => ("Ω", "\\Omega"),
        _ => return None,
    };
    Some(entry)
}

fn mathml_node(node: &Node) -> String {
    match node {
        Node::Ident(name) => {
            if let Some((symbol, _)) = greek(name) {
                format!("<mi>{symbol}</mi>")
            } else {
                format!("<mi>{}</mi>", escape_markup(name))
            }
        }
        Node::Number(number) => format!("<mn>{}</mn>", escape_markup(number)),
        Node::Operator(operator) => format!("<mo>{}</mo>", escape_markup(operator)),
        Node::Row(items) => {
            if items.is_empty() {
                "<mrow></mrow>".to_string()
            } else if items.len() == 1 {
                mathml_node(&items[0])
            } else {
                let children: String = items.iter().map(mathml_node).collect();
                format!("<mrow>{children}</mrow>")
            }
        }
        Node::Frac(numerator, denominator) => format!(
            "<mfrac>{}{}</mfrac>",
            mathml_node(numerator),
            mathml_node(denominator)
        ),
        Node::Sub(base, sub) => format!("<msub>{}{}</msub>", mathml_node(base), mathml_node(sub)),
        Node::Sup(base, sup) => format!("<msup>{}{}</msup>", mathml_node(base), mathml_node(sup)),
        Node::SubSup(base, sub, sup) => format!(
            "<msubsup>{}{}{}</msubsup>",
            mathml_node(base),
            mathml_node(sub),
            mathml_node(sup)
        ),
    }
}

fn latex_node(node: &Node) -> String {
    match node {
        Node::Ident(name) => {
            if let Some((_, command)) = greek(name) {
                command.to_string()
            } else {
                escape_latex(name)
            }
        }
        Node::Number(number) => number.clone(),
        Node::Operator(operator) => match operator.as_str() {
            "*" => "\\cdot".to_string(),
            "<=" => "\\le".to_string(),
            ">=" => "\\ge".to_string(),
            "!=" => "\\ne".to_string(),
            "->" => "\\to".to_string(),
            "=>" => "\\Rightarrow".to_string(),
            other => escape_latex(other),
        },
        Node::Row(items) => latex_row(items),
        Node::Frac(numerator, denominator) => format!(
            "\\frac{{{}}}{{{}}}",
            latex_node(numerator),
            latex_node(denominator)
        ),
        Node::Sub(base, sub) => format!("{}_{{{}}}", latex_node(base), latex_node(sub)),
        Node::Sup(base, sup) => format!("{}^{{{}}}", latex_node(base), latex_node(sup)),
        Node::SubSup(base, sub, sup) => format!(
            "{}_{{{}}}^{{{}}}",
            latex_node(base),
            latex_node(sub),
            latex_node(sup)
        ),
    }
}

fn latex_row(items: &[Node]) -> String {
    let mut out = String::new();
    for item in items {
        let piece = latex_node(item);
        if piece.is_empty() {
            continue;
        }
        let no_space_before = piece.starts_with(')')
            || piece.starts_with(']')
            || piece.starts_with(',')
            || piece.starts_with('^')
            || piece.starts_with('_');
        let no_space_after = matches!(out.chars().last(), Some('(' | '[' | '{'));
        if !out.is_empty() && !no_space_before && !no_space_after {
            out.push(' ');
        }
        out.push_str(&piece);
    }
    out
}

pub(crate) fn escape_markup(text: &str) -> String {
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

/// Escape a text run for a LaTeX projection.
pub(crate) fn escape_latex_text(text: &str) -> String {
    escape_latex(text)
}

fn escape_latex(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '#' | '$' | '%' | '&' | '_' | '{' | '}' | '~' | '^' | '\\' => {
                out.push('\\');
                out.push(character);
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subscript_formula_projects_to_mathml_and_latex() {
        assert_eq!(
            to_mathml("t_90"),
            "<math xmlns=\"http://www.w3.org/1998/Math/MathML\"><msub><mi>t</mi><mn>90</mn></msub></math>"
        );
        assert_eq!(to_latex("t_90"), "t_{90}");
    }

    #[test]
    fn an_equation_with_a_fraction_projects_to_mathml() {
        let mathml = to_mathml("t_90 = (0.5 (x - mu)^2) / sigma");
        assert!(mathml.starts_with("<math xmlns=\"http://www.w3.org/1998/Math/MathML\">"));
        assert!(
            mathml.contains("<msub><mi>t</mi><mn>90</mn></msub>"),
            "{mathml}"
        );
        assert!(mathml.contains("<mo>=</mo>"), "{mathml}");
        assert!(mathml.contains("<mfrac>"), "{mathml}");
        assert!(mathml.contains("<mi>μ</mi>"), "{mathml}");
        assert!(mathml.contains("<mi>σ</mi>"), "{mathml}");
        assert!(mathml.contains("<msup>"), "{mathml}");
        assert!(mathml.ends_with("</math>"));
    }

    #[test]
    fn an_equation_with_a_fraction_projects_to_latex() {
        let latex = to_latex("t_90 = (0.5 (x - mu)^2) / sigma");
        assert_eq!(latex, "t_{90} = \\frac{(0.5 (x - \\mu)^{2})}{\\sigma}");
    }

    #[test]
    fn formula_projection_escapes_its_own_syntax() {
        let mathml = to_mathml("a < b & c");
        assert!(mathml.contains("&lt;"), "{mathml}");
        assert!(mathml.contains("&amp;"), "{mathml}");
        let latex = to_latex("a < b");
        assert!(latex.contains('<'), "{latex}");
    }

    #[test]
    fn formula_projection_is_deterministic() {
        let source = "t_90 = (0.5 (x - mu)^2) / sigma";
        assert_eq!(to_mathml(source), to_mathml(source));
        assert_eq!(to_latex(source), to_latex(source));
    }
}
