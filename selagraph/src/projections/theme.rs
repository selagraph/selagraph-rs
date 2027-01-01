//! Built-in stylesheets for the HTML projection (selagraph/selagraph#72).
//!
//! A [`Theme`] selects the stylesheet [`crate::projections::to_html_with_options`]
//! embeds in the document's `<head>`:
//!
//! * `default` — no stylesheet: the structural HTML the plain projection has
//!   always produced;
//! * `light` — the built-in light palette, with a `prefers-color-scheme: dark`
//!   binding so a reader whose system prefers dark gets the dark palette;
//! * `dark` — the built-in dark palette, forced with `color-scheme: dark` and
//!   also bound to `prefers-color-scheme: dark`;
//! * `print` — the light palette with print-friendly page rules.
//!
//! Every styled theme carries the same structural rules — typography for
//! headings, bordered tables, code blocks, admonitions, figures and formula
//! numbers, cross-references, the table of contents, and the `tok-*` syntax
//! highlighting classes — and is responsive at narrow widths. Colours are CSS
//! custom properties with contrast-safe values in both palettes; the output is
//! a fixed string, so the projection stays deterministic.

/// The theme of the HTML projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    /// The structural output with no embedded stylesheet.
    #[default]
    Default,
    /// The built-in light stylesheet.
    Light,
    /// The built-in dark stylesheet.
    Dark,
    /// The built-in print stylesheet.
    Print,
}

impl Theme {
    /// The theme a name selects: `default`, `light`, `dark` or `print` (case
    /// and surrounding whitespace ignored).
    pub fn from_name(name: &str) -> Option<Theme> {
        match name.trim().to_ascii_lowercase().as_str() {
            "default" => Some(Theme::Default),
            "light" => Some(Theme::Light),
            "dark" => Some(Theme::Dark),
            "print" => Some(Theme::Print),
            _ => None,
        }
    }

    /// The name of the theme, as the `theme:` option and `--theme` spell it.
    pub fn name(self) -> &'static str {
        match self {
            Theme::Default => "default",
            Theme::Light => "light",
            Theme::Dark => "dark",
            Theme::Print => "print",
        }
    }

    /// The stylesheet the theme embeds, or `None` for [`Theme::Default`],
    /// which keeps the structural output.
    pub fn css(self) -> Option<String> {
        match self {
            Theme::Default => None,
            Theme::Light => Some(format!(
                "{}\n@media (prefers-color-scheme: dark) {{\n  :root {{ color-scheme: dark; {DARK_VARS} }}\n}}\n{RULES}{PRINT_RULES}",
                palette(LIGHT_VARS, "light")
            )),
            Theme::Dark => Some(format!(
                "{}\n@media (prefers-color-scheme: dark) {{\n  :root {{ color-scheme: dark; {DARK_VARS} }}\n}}\n{RULES}{PRINT_RULES}",
                palette(DARK_VARS, "dark")
            )),
            Theme::Print => Some(format!(
                "{}\n{RULES}{PRINT_RULES}",
                palette(LIGHT_VARS, "light")
            )),
        }
    }
}

fn palette(vars: &str, scheme: &str) -> String {
    format!(":root {{ color-scheme: {scheme}; {vars} }}")
}

const LIGHT_VARS: &str = "--bg: #ffffff; --fg: #1f2328; --muted: #59636e; --border: #d1d9e0; --code-bg: #f6f8fa; --accent: #0969da; --note-bg: #ddf4ff; --warn-bg: #fff8c5; --warn-border: #d4a72c; --tok-keyword: #cf222e; --tok-string: #0a3069; --tok-number: #0550ae; --tok-comment: #5c6670; --tok-literal: #0550ae; --tok-operator: #8250df; --tok-punctuation: #57606a; --tok-key: #953800; --tok-name: #1f2328;";

const DARK_VARS: &str = "--bg: #0d1117; --fg: #e6edf3; --muted: #9198a1; --border: #3d444d; --code-bg: #161b22; --accent: #8ab4f8; --note-bg: #12283d; --warn-bg: #3a2f0b; --warn-border: #d4a72c; --tok-keyword: #ff7b72; --tok-string: #a5d6ff; --tok-number: #79c0ff; --tok-comment: #8b949e; --tok-literal: #79c0ff; --tok-operator: #d2a8ff; --tok-punctuation: #c9d1d9; --tok-key: #ffa657; --tok-name: #e6edf3;";

const RULES: &str = r#"
body { max-width: 46rem; margin: 0 auto; padding: 2rem 1.25rem; background: var(--bg); color: var(--fg); font-family: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif; line-height: 1.6; }
h1, h2, h3, h4, h5, h6 { line-height: 1.25; margin: 1.5em 0 0.5em; }
h1 { font-size: 1.9rem; }
h2 { font-size: 1.5rem; }
h3 { font-size: 1.25rem; }
a { color: var(--accent); }
.xref { text-decoration: none; }
.xref:hover { text-decoration: underline; }
table { border-collapse: collapse; width: 100%; margin: 1.25rem 0; }
th, td { border: 1px solid var(--border); padding: 0.4rem 0.6rem; text-align: left; vertical-align: top; }
thead th { background: var(--code-bg); }
caption { caption-side: top; text-align: left; font-weight: 600; margin-bottom: 0.4rem; }
pre { background: var(--code-bg); border: 1px solid var(--border); border-radius: 6px; padding: 0.75rem 1rem; overflow-x: auto; font-size: 0.9em; line-height: 1.45; }
code { font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; }
:not(pre) > code { background: var(--code-bg); padding: 0.1em 0.3em; border-radius: 4px; }
.admonition { border-left: 4px solid var(--accent); background: var(--note-bg); padding: 0.5rem 1rem; margin: 1rem 0; }
.admonition.warning, .admonition.caution { border-left-color: var(--warn-border); background: var(--warn-bg); }
.admonition .title { font-weight: 600; margin-top: 0; }
figure { margin: 1.5rem 0; text-align: center; }
figure img { max-width: 100%; height: auto; }
figcaption { color: var(--muted); font-size: 0.9em; margin-top: 0.4rem; }
.formula { margin: 1rem 0; }
.formula-number { color: var(--muted); margin-right: 0.4rem; }
.toc { margin: 0 0 2rem; padding: 0.75rem 1rem; border: 1px solid var(--border); border-radius: 6px; }
.toc-title { font-weight: 600; margin: 0 0 0.5rem; }
.toc ol { list-style: none; padding-left: 1.25rem; margin: 0.25rem 0; }
.toc > ol { padding-left: 0; }
.footnotes, footer { margin-top: 2rem; padding-top: 0.75rem; border-top: 1px solid var(--border); font-size: 0.9em; color: var(--muted); }
dl.slots { color: var(--muted); }
.tok-keyword { color: var(--tok-keyword); font-weight: 600; }
.tok-string { color: var(--tok-string); }
.tok-number { color: var(--tok-number); }
.tok-comment { color: var(--tok-comment); font-style: italic; }
.tok-literal { color: var(--tok-literal); }
.tok-operator { color: var(--tok-operator); }
.tok-punctuation { color: var(--tok-punctuation); }
.tok-key { color: var(--tok-key); }
.tok-name { color: var(--tok-name); }
@media (max-width: 40rem) {
  body { padding: 1rem; }
  table { display: block; overflow-x: auto; }
}
"#;

const PRINT_RULES: &str = r#"
@media print {
  body { max-width: none; margin: 0; padding: 0; background: #ffffff; color: #000000; }
  a { color: inherit; text-decoration: none; }
  pre, table, figure, .admonition { break-inside: avoid; }
  .toc { break-after: page; }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_names_round_trip() {
        for theme in [Theme::Default, Theme::Light, Theme::Dark, Theme::Print] {
            assert_eq!(Theme::from_name(theme.name()), Some(theme));
        }
        assert_eq!(Theme::from_name(" DARK "), Some(Theme::Dark));
        assert_eq!(Theme::from_name("solarized"), None);
    }

    #[test]
    fn the_default_theme_has_no_stylesheet_and_the_others_do() {
        assert!(Theme::Default.css().is_none());
        for theme in [Theme::Light, Theme::Dark, Theme::Print] {
            let css = theme.css().expect("a styled theme has a stylesheet");
            assert!(css.contains("table { border-collapse: collapse"), "{css}");
            assert!(css.contains(".tok-keyword"), "{css}");
            assert!(css.contains("@media print"), "{css}");
            assert!(css.contains(".admonition"), "{css}");
        }
    }

    #[test]
    fn the_themes_have_distinct_stylesheets() {
        let light = Theme::Light.css().unwrap();
        let dark = Theme::Dark.css().unwrap();
        let print = Theme::Print.css().unwrap();
        assert_ne!(light, dark);
        assert_ne!(light, print);
        assert_ne!(dark, print);
        assert!(light.contains("prefers-color-scheme: dark"));
        assert!(dark.contains("prefers-color-scheme: dark"));
        assert!(dark.contains("color-scheme: dark"));
        assert!(print.contains("@media print"));
    }
}
