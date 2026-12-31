//! Formula projections: the projection targets over the Extension 6 formula
//! model (Extension 3, *The projection contract*; R4, *Mathematics and
//! units*; Extension 6, *Formulas*).
//!
//! A `math.formula` node declares a `surface` (AsciiMath by default) and its
//! text content is the formula. The formula model (`crate::algebra::Formula`)
//! reads the surface into its semantic tree and renders the tree to MathML,
//! LaTeX, OMML and OpenMath; this module delegates the `mathml`, `latex`,
//! `omml` and `openmath` projection targets to that one model so the semantic
//! formula and its projections never disagree. Text of a chained projection is
//! escaped for the target's syntax here.

use crate::algebra::Formula;

/// Render a formula written in `surface` to `target` (`mathml`, `latex`,
/// `omml` or `openmath`). `None` when the surface cannot read the text or the
/// target is not a formula target.
pub(crate) fn render(surface: &str, source: &str, target: &str) -> Option<String> {
    if source.trim().is_empty() {
        return Some(String::new());
    }
    Formula::parse(surface, source).ok()?.render_to(target)
}

/// Escape a text run for XML/MathML content.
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
    fn the_formula_model_renders_the_subscript_formula() {
        let mathml = render("asciimath", "t_90", "mathml").expect("the formula renders");
        assert!(
            mathml.starts_with("<math xmlns=\"http://www.w3.org/1998/Math/MathML\">"),
            "{mathml}"
        );
        assert!(mathml.contains("<mi>t_90</mi>"), "{mathml}");
        assert_eq!(
            render("asciimath", "t_90", "latex").as_deref(),
            Some("t_{90}")
        );
    }

    #[test]
    fn the_formula_model_renders_the_specification_equation() {
        let mathml = render("asciimath", "t_90 = (0.5 (x - mu)^2) / sigma", "mathml")
            .expect("the formula renders");
        assert!(mathml.contains("<mi>t_90</mi>"), "{mathml}");
        assert!(mathml.contains("<mo>=</mo>"), "{mathml}");
        assert!(mathml.contains("<mfrac>"), "{mathml}");
        assert!(mathml.contains("<msup>"), "{mathml}");
        assert!(mathml.contains("<mi>mu</mi>"), "{mathml}");
        assert!(mathml.contains("<mi>sigma</mi>"), "{mathml}");
        let latex = render("asciimath", "t_90 = (0.5 (x - mu)^2) / sigma", "latex")
            .expect("the formula renders");
        assert!(latex.contains("t_{90} = "), "{latex}");
        assert!(latex.contains("\\frac{"), "{latex}");
        assert!(latex.contains("\\mu"), "{latex}");
        assert!(latex.contains("\\sigma"), "{latex}");
        assert!(latex.contains("^{2}"), "{latex}");
    }

    #[test]
    fn formula_projection_reads_the_declared_surface() {
        let latexmath = render("latexmath", "\\frac{a}{b}", "mathml")
            .expect("the latexmath surface renders to MathML");
        assert!(latexmath.contains("<mfrac>"), "{latexmath}");
        assert!(render("nosuchsurface", "x", "mathml").is_none());
    }

    #[test]
    fn formula_projection_escapes_its_own_syntax() {
        let mathml = render("asciimath", "a < b", "mathml").expect("the formula renders");
        assert!(mathml.contains("&lt;"), "{mathml}");
        let latex = escape_latex_text("a & b");
        assert_eq!(latex, "a \\& b");
        assert_eq!(escape_markup("<a&b>"), "&lt;a&amp;b&gt;");
    }

    #[test]
    fn formula_projection_is_deterministic() {
        let source = "t_90 = (0.5 (x - mu)^2) / sigma";
        assert_eq!(
            render("asciimath", source, "mathml"),
            render("asciimath", source, "mathml")
        );
        assert_eq!(
            render("asciimath", source, "latex"),
            render("asciimath", source, "latex")
        );
    }

    #[test]
    fn the_formula_model_renders_omml_and_openmath() {
        let omml = render("asciimath", "t_90", "omml").expect("the formula renders");
        assert!(omml.starts_with("<m:oMath xmlns:m="), "{omml}");
        assert!(omml.contains("<m:t>t_90</m:t>"), "{omml}");
        let openmath = render("asciimath", "t_90", "openmath").expect("the formula renders");
        assert!(
            openmath.starts_with("<OMOBJ xmlns=\"http://www.openmath.org/OpenMath\">"),
            "{openmath}"
        );
        assert!(openmath.contains("<OMV name=\"t_90\"/>"), "{openmath}");
    }
}
