//! Accessibility conformance (selagraph/selagraph-rs#150).
//!
//! The engine produces accessible HTML (language and direction on every
//! element in scope, labelled landmarks, table captions and header cells,
//! alternative text on figures) and SVG. This module turns that into
//! automated conformance evidence:
//!
//! * [`check_html`] — automated WCAG 2.2 Level AA checks over a projected
//!   HTML document: language of the page and of parts (including `dir="rtl"`
//!   for right-to-left languages), a non-empty document title, a labelled
//!   main landmark, a labelled navigation landmark where one is present,
//!   heading order, alternative text on images, table captions and header
//!   cell scopes, unique identifiers, and the contrast ratio of the colours
//!   of an embedded theme stylesheet (4.5:1 for text, computed from the
//!   declared `#rrggbb` custom properties).
//! * [`check_svg`] — automated WCAG 2.2 Level AA checks over an SVG
//!   projection: an accessible name and description (`role="img"`,
//!   `aria-labelledby` to a non-empty `<title>` and `<desc>`), the document
//!   language (`lang` / `xml:lang`), and the contrast of every text fill
//!   against the background fill.
//! * [`check_pdf`] — structural PDF/UA-2 checks over a tagged PDF: PDF 2.0,
//!   `/MarkInfo << /Marked true >>`, marked-content operators with balances
//!   `BDC`/`EMC` and MCIDs, a `/StructTreeRoot` with structure elements and a
//!   `/ParentTree`, embedded fonts (Type 3 glyph procedures or `/FontFile*`
//!   programs, with `/ToUnicode` maps), `Table`/`TR`/`TH`/`TD` structure for
//!   tables, `/Alt` on `Figure` and `Formula` structure elements, pagination
//!   artifact subtypes, the document language, `/DisplayDocTitle true`, and
//!   the XMP `pdfuaid:part` 2 identification. The report records the measured
//!   gaps of the document (the external veraPDF PDF/UA-2 gate is not run
//!   in-process) in `measured_gaps`, alongside the roadmap in the
//!   documentation.
//! * [`check_epub`] — structural EPUB 3 accessibility checks over the `epub`
//!   projection: the `application/epub+zip` mimetype, the container and
//!   package documents, `schema:accessMode`, `schema:accessibilityFeature`
//!   and `schema:accessibilityHazard` metadata, the package language, and a
//!   navigation document with `epub:type="toc"`; the measured gaps record the
//!   external epubcheck/ACE gate.
//! * [`check_document`] — project a document to a target and check it.
//! * [`acr`] — the Accessibility Conformance Report (VPAT-style) artifact
//!   generated from reports.
//!
//! The checks are automated and deterministic; they do not claim to replace
//! a manual WCAG 2.2 AA or PDF/UA-2 evaluation. The command line exposes
//! them as `selagraph a11y <file> --target <t> [--format json|acr]`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value as Json};

use crate::core::{Diagnostic, Document};
use crate::VERSION;

/// One automated accessibility check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// The success criterion the check maps to (`1.1.1`, `1.3.1`, …; a
    /// `PDFUA-` prefixed identifier for a structural PDF/UA-2 check).
    pub criterion: String,
    /// The name of the success criterion or check.
    pub name: String,
    /// Whether the check passed.
    pub passed: bool,
    /// What the check observed.
    pub detail: String,
}

/// An accessibility report of one target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The standard the checks are made against (`WCAG 2.2 AA`,
    /// `PDF/UA-2 (structural)`, `EPUB 3 accessibility`).
    pub standard: String,
    /// The target the report covers (`html`, `svg`, `pdf`, `epub`).
    pub target: String,
    /// The checks, in order.
    pub checks: Vec<Check>,
    /// The measured gaps to full conformance, where the automated checks do
    /// not cover everything (PDF/UA-2).
    pub measured_gaps: Vec<String>,
}

impl Report {
    /// Whether every check passed.
    pub fn passed(&self) -> bool {
        self.checks.iter().all(|check| check.passed)
    }

    /// The checks that failed.
    pub fn failures(&self) -> Vec<&Check> {
        self.checks.iter().filter(|check| !check.passed).collect()
    }

    /// The JSON form of the report.
    pub fn to_json(&self) -> Json {
        json!({
            "standard": self.standard,
            "target": self.target,
            "passed": self.passed(),
            "checks": self.checks.iter().map(|check| json!({
                "criterion": check.criterion,
                "name": check.name,
                "passed": check.passed,
                "detail": check.detail,
            })).collect::<Vec<_>>(),
            "measured_gaps": self.measured_gaps,
        })
    }

    fn new(standard: &str, target: &str) -> Self {
        Report {
            standard: standard.to_string(),
            target: target.to_string(),
            checks: Vec::new(),
            measured_gaps: Vec::new(),
        }
    }

    fn check(&mut self, criterion: &str, name: &str, passed: bool, detail: impl Into<String>) {
        self.checks.push(Check {
            criterion: criterion.to_string(),
            name: name.to_string(),
            passed,
            detail: detail.into(),
        });
    }
}

// --- tag and attribute scanning ---------------------------------------------

/// Every opening tag named `name` (case-insensitive) in `text`, as the slice
/// from `<` through `>`.
fn opening_tags<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let mut tags = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        let start = index + 1;
        if start < bytes.len() && bytes[start] == b'/' {
            index += 1;
            continue;
        }
        let remaining = &text[start..];
        if remaining.len() >= name.len()
            && remaining.as_bytes()[..name.len()].eq_ignore_ascii_case(name.as_bytes())
            && remaining
                .as_bytes()
                .get(name.len())
                .is_none_or(|&byte| byte.is_ascii_whitespace() || byte == b'>' || byte == b'/')
        {
            if let Some(end) = remaining.find('>') {
                tags.push(&text[index..start + end + 1]);
            }
        }
        index += 1;
    }
    tags
}

/// The value of the attribute `name` of an opening tag, unquoted and with the
/// basic entities decoded.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let needle = name.as_bytes();
    let mut index = 1usize;
    while index + needle.len() + 1 < bytes.len() {
        if !bytes[index].is_ascii_whitespace() {
            index += 1;
            continue;
        }
        let mut at = index;
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if at + needle.len() < bytes.len()
            && bytes[at..at + needle.len()].eq_ignore_ascii_case(needle)
            && matches!(bytes.get(at + needle.len()), Some(b'='))
        {
            let mut value_at = at + needle.len() + 1;
            while value_at < bytes.len() && bytes[value_at].is_ascii_whitespace() {
                value_at += 1;
            }
            let quote = *bytes.get(value_at)?;
            if quote != b'"' && quote != b'\'' {
                continue;
            }
            value_at += 1;
            let value_end = tag[value_at..].find(quote as char)? + value_at;
            return Some(decode_entities(&tag[value_at..value_end]));
        }
        index = at;
    }
    None
}

fn decode_entities(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// The text content of the first `<name …>…</name>` element in `text`.
fn element_body<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}");
    let lower = text.to_ascii_lowercase();
    let open_lower = open.to_ascii_lowercase();
    let mut search = 0usize;
    while let Some(offset) = lower[search..].find(&open_lower) {
        let at = search + offset;
        let after = &lower[at + open_lower.len()..];
        if !after.chars().next().is_none_or(|character| {
            character.is_whitespace() || character == '>' || character == '/'
        }) {
            search = at + open_lower.len();
            continue;
        }
        let tag_end = lower[at..].find('>')? + at;
        let close = format!("</{}>", name.to_ascii_lowercase());
        let body_start = tag_end + 1;
        let body_end = lower[body_start..].find(&close)? + body_start;
        return Some(&text[body_start..body_end]);
    }
    None
}

fn stripped_text(markup: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for character in markup.chars() {
        match character {
            '<' => in_tag = true,
            '>' => in_tag = false,
            other if !in_tag => out.push(other),
            _ => {}
        }
    }
    decode_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

// --- colour contrast ---------------------------------------------------------

/// Parse a `#rrggbb` colour into its channels.
pub fn parse_hex_color(text: &str) -> Option<(u8, u8, u8)> {
    let hex = text.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.chars().all(|character| character.is_ascii_hexdigit()) {
        return None;
    }
    let red = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let green = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let blue = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((red, green, blue))
}

fn linear_channel(channel: u8) -> f64 {
    let value = f64::from(channel) / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// The WCAG relative luminance of an sRGB colour.
pub fn relative_luminance((red, green, blue): (u8, u8, u8)) -> f64 {
    0.2126 * linear_channel(red) + 0.7152 * linear_channel(green) + 0.0722 * linear_channel(blue)
}

/// The WCAG contrast ratio of two colours (1.0 to 21.0).
pub fn contrast_ratio(first: (u8, u8, u8), second: (u8, u8, u8)) -> f64 {
    let a = relative_luminance(first);
    let b = relative_luminance(second);
    let (light, dark) = if a >= b { (a, b) } else { (b, a) };
    (light + 0.05) / (dark + 0.05)
}

/// The custom-property palettes of an embedded stylesheet: each `{ … }` block
/// declaring `--bg` and `--fg` is one palette (the light palette, the dark
/// palette inside a media query, …), mapped from variable name to colour.
fn css_palettes(css: &str) -> Vec<BTreeMap<String, String>> {
    let mut palettes = Vec::new();
    let mut rest = css;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        let body = &rest[open + 1..open + close];
        let mut variables = BTreeMap::new();
        for declaration in body.split(';') {
            let Some((name, value)) = declaration.split_once(':') else {
                continue;
            };
            let name = name.trim();
            if name.starts_with("--") {
                let value = value.split_whitespace().next().unwrap_or("");
                if parse_hex_color(value).is_some() {
                    variables.insert(name.to_string(), value.to_string());
                }
            }
        }
        if variables.contains_key("--bg") && variables.contains_key("--fg") {
            palettes.push(variables);
        }
        rest = &rest[open + close + 1..];
    }
    palettes
}

fn check_theme_contrast(report: &mut Report, html: &str) {
    let css: String = {
        let mut collected = String::new();
        let lower = html.to_ascii_lowercase();
        let mut search = 0usize;
        while let Some(at) = lower[search..].find("<style") {
            let start = search + at;
            let Some(open_end) = lower[start..].find('>') else {
                break;
            };
            let body_start = start + open_end + 1;
            let Some(close) = lower[body_start..].find("</style>") else {
                break;
            };
            collected.push_str(&html[body_start..body_start + close]);
            search = body_start + close;
        }
        collected
    };
    if css.trim().is_empty() {
        report.check(
            "1.4.3",
            "Contrast (Minimum)",
            true,
            "no embedded stylesheet: the user agent's default colours apply",
        );
        return;
    }
    let palettes = css_palettes(&css);
    if palettes.is_empty() {
        report.check(
            "1.4.3",
            "Contrast (Minimum)",
            true,
            "the embedded stylesheet declares no colour palette",
        );
        return;
    }
    let mut failures = Vec::new();
    let mut checked = 0usize;
    for (index, palette) in palettes.iter().enumerate() {
        let Some(background) = palette.get("--bg").and_then(|value| parse_hex_color(value)) else {
            continue;
        };
        let pairs: Vec<(String, String, String)> = vec![
            (
                "--fg".to_string(),
                "--bg".to_string(),
                "body text".to_string(),
            ),
            (
                "--muted".to_string(),
                "--bg".to_string(),
                "muted text".to_string(),
            ),
            (
                "--accent".to_string(),
                "--bg".to_string(),
                "link text".to_string(),
            ),
            (
                "--fg".to_string(),
                "--code-bg".to_string(),
                "text on code background".to_string(),
            ),
        ];
        for (foreground_name, background_name, label) in pairs {
            let (Some(foreground), Some(background_value)) = (
                palette
                    .get(&foreground_name)
                    .and_then(|value| parse_hex_color(value)),
                palette
                    .get(&background_name)
                    .and_then(|value| parse_hex_color(value)),
            ) else {
                continue;
            };
            checked += 1;
            let ratio = contrast_ratio(foreground, background_value);
            if ratio < 4.5 {
                failures.push(format!(
                    "palette {index} {label} ({foreground_name} on {background_name}) is {ratio:.2}:1"
                ));
            }
        }
        for (name, value) in palette {
            if !name.starts_with("--tok-") {
                continue;
            }
            let Some(foreground) = parse_hex_color(value) else {
                continue;
            };
            let Some(code_background) = palette
                .get("--code-bg")
                .and_then(|value| parse_hex_color(value))
                .or(Some(background))
            else {
                continue;
            };
            checked += 1;
            let ratio = contrast_ratio(foreground, code_background);
            if ratio < 4.5 {
                failures.push(format!(
                    "palette {index} syntax token {name} on --code-bg is {ratio:.2}:1"
                ));
            }
        }
    }
    if checked == 0 {
        report.check(
            "1.4.3",
            "Contrast (Minimum)",
            true,
            "the embedded stylesheet declares no contrast-checked colour pair",
        );
    } else {
        report.check(
            "1.4.3",
            "Contrast (Minimum)",
            failures.is_empty(),
            if failures.is_empty() {
                format!("{checked} colour pairs meet the 4.5:1 text contrast ratio")
            } else {
                failures.join("; ")
            },
        );
    }
}

fn primary_language(tag: &str) -> String {
    tag.trim()
        .replace('_', "-")
        .split('-')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

// --- HTML --------------------------------------------------------------------

/// Check a projected HTML document against the automated WCAG 2.2 Level AA
/// checks.
pub fn check_html(html: &str) -> Report {
    let mut report = Report::new("WCAG 2.2 AA", "html");

    // 3.1.1 Language of Page.
    let html_tag = opening_tags(html, "html").into_iter().next();
    let document_language = html_tag.as_ref().and_then(|tag| attribute(tag, "lang"));
    let language_ok = document_language
        .as_deref()
        .is_some_and(|language| !language.trim().is_empty());
    report.check(
        "3.1.1",
        "Language of Page",
        language_ok,
        match &document_language {
            Some(language) => format!("<html lang=\"{language}\">"),
            None => "the <html> element declares no lang attribute".to_string(),
        },
    );

    // 2.4.2 Page Titled.
    let title = element_body(html, "title").map(stripped_text);
    let title_ok = title.as_deref().is_some_and(|title| !title.is_empty());
    report.check(
        "2.4.2",
        "Page Titled",
        title_ok,
        match &title {
            Some(title) if !title.is_empty() => format!("<title>{title}</title>"),
            _ => "the document has no non-empty <title>".to_string(),
        },
    );

    // 2.4.1 Bypass Blocks and 1.3.1 landmarks: a labelled <main>.
    let main_tag = opening_tags(html, "main").into_iter().next();
    let main_label = main_tag
        .as_ref()
        .and_then(|tag| attribute(tag, "aria-label"))
        .or_else(|| {
            main_tag
                .as_ref()
                .filter(|tag| attribute(tag, "role").as_deref() == Some("main"))
                .map(|_| String::from("role=main"))
        });
    report.check(
        "2.4.1",
        "Bypass Blocks",
        main_tag.is_some(),
        if main_tag.is_some() {
            "a <main> landmark is present"
        } else {
            "the document has no <main> landmark"
        },
    );
    report.check(
        "1.3.1",
        "Info and Relationships",
        main_label
            .as_deref()
            .is_some_and(|label| !label.trim().is_empty()),
        match &main_label {
            Some(label) => format!("the <main> landmark is labelled: {label}"),
            None => "the <main> landmark has no accessible name".to_string(),
        },
    );

    // 2.4.6 Headings and Labels: heading order and non-empty headings.
    let mut heading_problems = Vec::new();
    let mut previous_level = 0usize;
    let mut heading_count = 0usize;
    // Scan headings in document order.
    let mut index = 0usize;
    let bytes = html.as_bytes();
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        let rest = &html[index + 1..];
        let mut name = String::new();
        for character in rest.chars() {
            if character.is_ascii_alphanumeric() {
                name.push(character.to_ascii_lowercase());
            } else {
                break;
            }
        }
        if name.len() == 2 && name.starts_with('h') {
            if let Some(level) = name[1..]
                .parse::<usize>()
                .ok()
                .filter(|level| (1..=6).contains(level))
            {
                heading_count += 1;
                if previous_level > 0 && level > previous_level + 1 {
                    heading_problems.push(format!(
                        "heading level jumps from h{previous_level} to h{level}"
                    ));
                }
                if previous_level == 0 && level > 1 && heading_count == 1 {
                    // A first heading below h1 is a skipped level for a page.
                    heading_problems.push(format!("the first heading is h{level}, not h1"));
                }
                previous_level = level;
                if let Some(body) = element_body(&html[index..], &name) {
                    if stripped_text(body).is_empty() {
                        heading_problems.push(format!("an <{name}> element is empty"));
                    }
                }
            }
        }
        index += 1;
    }
    report.check(
        "2.4.6",
        "Headings and Labels",
        heading_problems.is_empty(),
        if heading_problems.is_empty() {
            format!("{heading_count} heading(s) are ordered and labelled")
        } else {
            heading_problems.join("; ")
        },
    );

    // 1.1.1 Non-text Content: every image has an alt attribute.
    let images = opening_tags(html, "img");
    let missing_alt: Vec<String> = images
        .iter()
        .filter(|tag| attribute(tag, "alt").is_none())
        .map(|tag| tag.to_string())
        .collect();
    report.check(
        "1.1.1",
        "Non-text Content",
        missing_alt.is_empty(),
        if images.is_empty() {
            "no <img> elements".to_string()
        } else if missing_alt.is_empty() {
            format!("all {} image(s) carry an alt attribute", images.len())
        } else {
            format!("{} image(s) have no alt attribute", missing_alt.len())
        },
    );

    // 1.3.1 Tables: aria-label or caption, and header cell scopes.
    let tables = opening_tags(html, "table");
    let mut table_problems = Vec::new();
    for tag in &tables {
        let table_start = html.find(*tag).unwrap_or(0);
        let table_end = html[table_start..]
            .find("</table>")
            .map(|offset| table_start + offset)
            .unwrap_or(html.len());
        let block = &html[table_start..table_end];
        let labelled = attribute(tag, "aria-label").is_some_and(|label| !label.trim().is_empty())
            || opening_tags(block, "caption").iter().any(|_| true);
        if !labelled {
            table_problems.push("a <table> has neither a caption nor an aria-label".to_string());
        }
    }
    for header in opening_tags(html, "th") {
        if attribute(header, "scope").is_none() {
            table_problems.push("a <th> element has no scope attribute".to_string());
        }
    }
    report.check(
        "1.3.1",
        "Info and Relationships",
        table_problems.is_empty(),
        if tables.is_empty() {
            "no tables".to_string()
        } else if table_problems.is_empty() {
            format!(
                "{} table(s) are captioned with scoped header cells",
                tables.len()
            )
        } else {
            let mut unique = table_problems.clone();
            unique.sort();
            unique.dedup();
            unique.join("; ")
        },
    );

    // 4.1.2 Name, Role, Value: the navigation landmark is labelled.
    let nav_tags = opening_tags(html, "nav");
    let unlabelled_navs = nav_tags
        .iter()
        .filter(|tag| {
            attribute(tag, "aria-label")
                .map(|label| label.trim().is_empty())
                .unwrap_or(true)
        })
        .count();
    report.check(
        "4.1.2",
        "Name, Role, Value",
        unlabelled_navs == 0,
        if nav_tags.is_empty() {
            "no navigation landmark".to_string()
        } else if unlabelled_navs == 0 {
            format!("all {} navigation landmark(s) are labelled", nav_tags.len())
        } else {
            format!("{unlabelled_navs} navigation landmark(s) lack an aria-label")
        },
    );

    // 3.1.2 Language of Parts: every lang attribute is non-empty and an RTL
    // language carries dir="rtl".
    let mut language_problems = Vec::new();
    for tag in opening_tags(html, "html")
        .into_iter()
        .chain(opening_tags(html, "body"))
        .chain(opening_tags(html, "main"))
        .chain(opening_tags(html, "article"))
        .chain(opening_tags(html, "section"))
        .chain(opening_tags(html, "p"))
        .chain(opening_tags(html, "h1"))
        .chain(opening_tags(html, "h2"))
        .chain(opening_tags(html, "h3"))
        .chain(opening_tags(html, "h4"))
        .chain(opening_tags(html, "h5"))
        .chain(opening_tags(html, "h6"))
        .chain(opening_tags(html, "li"))
        .chain(opening_tags(html, "td"))
        .chain(opening_tags(html, "th"))
        .chain(opening_tags(html, "caption"))
        .chain(opening_tags(html, "figcaption"))
        .chain(opening_tags(html, "dt"))
        .chain(opening_tags(html, "dd"))
        .chain(opening_tags(html, "span"))
        .chain(opening_tags(html, "a"))
    {
        if let Some(language) = attribute(tag, "lang") {
            if language.trim().is_empty() {
                language_problems.push("an element declares an empty lang attribute".to_string());
                continue;
            }
            if crate::locales::is_rtl(&primary_language(&language))
                && attribute(tag, "dir").as_deref() != Some("rtl")
            {
                language_problems.push(format!("a {language} element lacks dir=\"rtl\""));
            }
        }
    }
    language_problems.sort();
    language_problems.dedup();
    report.check(
        "3.1.2",
        "Language of Parts",
        language_problems.is_empty(),
        if language_problems.is_empty() {
            "every language change is marked and right-to-left text carries dir=\"rtl\"".to_string()
        } else {
            language_problems.join("; ")
        },
    );

    // 4.1.1 Parsing: identifiers are unique.
    let mut identifiers: BTreeSet<String> = BTreeSet::new();
    let mut duplicates: BTreeSet<String> = BTreeSet::new();
    let mut scan = 0usize;
    while let Some(offset) = html[scan..].find(" id=\"") {
        let start = scan + offset + 5;
        let Some(end) = html[start..].find('"') else {
            break;
        };
        let id = html[start..start + end].to_string();
        if !identifiers.insert(id.clone()) {
            duplicates.insert(id);
        }
        scan = start + end;
    }
    report.check(
        "4.1.1",
        "Parsing",
        duplicates.is_empty(),
        if duplicates.is_empty() {
            format!("{} identifier(s) are unique", identifiers.len())
        } else {
            format!(
                "duplicate id attribute(s): {}",
                duplicates.into_iter().collect::<Vec<_>>().join(", ")
            )
        },
    );

    // 1.4.3 Contrast (Minimum) of an embedded theme stylesheet.
    check_theme_contrast(&mut report, html);

    report
}

// --- SVG ---------------------------------------------------------------------

/// Check a projected SVG document against the automated WCAG 2.2 Level AA
/// checks.
pub fn check_svg(svg: &str) -> Report {
    let mut report = Report::new("WCAG 2.2 AA", "svg");
    let root = opening_tags(svg, "svg").into_iter().next();
    let role = root.as_ref().and_then(|tag| attribute(tag, "role"));
    let title = element_body(svg, "title")
        .map(stripped_text)
        .filter(|title| !title.is_empty());
    let desc = element_body(svg, "desc")
        .map(stripped_text)
        .filter(|desc| !desc.is_empty());
    let labelledby = root
        .as_ref()
        .and_then(|tag| attribute(tag, "aria-labelledby"));
    let referenced_ok = match &labelledby {
        Some(reference) => reference
            .split_whitespace()
            .all(|id| svg.contains(&format!("id=\"{id}\""))),
        None => false,
    };
    let name_ok = title.is_some() && role.as_deref() == Some("img") && referenced_ok;
    report.check(
        "1.1.1",
        "Non-text Content",
        name_ok,
        if name_ok {
            format!(
                "role=\"img\", labelled by {} with <title>{}</title>",
                labelledby.as_deref().unwrap_or(""),
                title.as_deref().unwrap_or("")
            )
        } else {
            let mut reasons = Vec::new();
            if title.is_none() {
                reasons.push("no non-empty <title>".to_string());
            }
            if role.as_deref() != Some("img") {
                reasons.push("the root <svg> has no role=\"img\"".to_string());
            }
            if !referenced_ok {
                reasons.push("aria-labelledby does not reference the document title".to_string());
            }
            reasons.join("; ")
        },
    );
    report.check(
        "1.3.1",
        "Info and Relationships",
        desc.is_some(),
        match &desc {
            Some(desc) => format!("<desc>{desc}</desc>"),
            None => "the SVG carries no non-empty <desc>".to_string(),
        },
    );
    let language = root
        .as_ref()
        .and_then(|tag| attribute(tag, "lang").or_else(|| attribute(tag, "xml:lang")));
    let language_ok = language
        .as_deref()
        .is_some_and(|language| !language.trim().is_empty());
    report.check(
        "3.1.1",
        "Language of Page",
        language_ok,
        match &language {
            Some(language) => format!("the root <svg> declares lang=\"{language}\""),
            None => "the root <svg> declares no lang / xml:lang attribute".to_string(),
        },
    );
    let background = opening_tags(svg, "rect")
        .iter()
        .find_map(|tag| attribute(tag, "fill"))
        .and_then(|fill| parse_hex_color(&fill));
    let mut failures = Vec::new();
    let mut checked = 0usize;
    for tag in opening_tags(svg, "text") {
        let Some(fill) = attribute(tag, "fill").and_then(|fill| parse_hex_color(&fill)) else {
            continue;
        };
        let Some(background) = background else {
            continue;
        };
        checked += 1;
        let ratio = contrast_ratio(fill, background);
        if ratio < 4.5 {
            failures.push(format!("text fill is {ratio:.2}:1 against the background"));
        }
    }
    report.check(
        "1.4.3",
        "Contrast (Minimum)",
        failures.is_empty(),
        if checked == 0 {
            "no text fill/background colour pair to check".to_string()
        } else if failures.is_empty() {
            format!("{checked} text run(s) meet the 4.5:1 contrast ratio")
        } else {
            failures.join("; ")
        },
    );
    report
}

// --- PDF/UA-2 -----------------------------------------------------------------

/// The baseline measured gap of the PDF report: the in-process checks are
/// structural and the full PDF/UA-2 validation runs in the external gate
/// (`scripts/a11y-gate.py` with pinned veraPDF 1.30.4 and its `ua2` profile).
/// Further gaps are measured per document from its PDF (unembedded fonts,
/// tables without `Table`/`TR`/`TH`/`TD`, figures or formulas without
/// `/Alt`, artifacts without pagination subtypes).
pub const PDF_UA_GAPS: &[&str] = &[
    "Full PDF/UA-2 validation with veraPDF (pinned 1.30.4, PDF/UA-2 profile) runs in the external CI gate (scripts/a11y-gate.py), not in-process; this report checks the embedded fonts, table structure and figure/formula alternative text structurally.",
];

/// The baseline measured gap of the EPUB report: full EPUB 3 and WCAG
/// validation runs in the external gate (`scripts/a11y-gate.py` with pinned
/// epubcheck 5.4.0 and DAISY ACE when installed).
pub const EPUB_GAPS: &[&str] = &[
    "Full EPUB 3 and WCAG validation with epubcheck (pinned 5.4.0) and DAISY ACE runs in the external CI gate (scripts/a11y-gate.py), not in-process; this report is structural.",
];

/// Check a projected PDF document against the structural PDF/UA-2 checks.
///
/// The full PDF/UA-2 profile needs veraPDF; the checks here cover the
/// projection's structure (embedded fonts, table structure, figure/formula
/// alternative text, pagination artifacts) and record the measured gaps of
/// this document in `measured_gaps`.
pub fn check_pdf(pdf: &[u8]) -> Report {
    let mut report = Report::new("PDF/UA-2 (structural)", "pdf");
    let text = String::from_utf8_lossy(pdf);
    let mut gaps: Vec<String> = PDF_UA_GAPS.iter().map(|gap| gap.to_string()).collect();
    report.check(
        "PDFUA-1",
        "PDF version",
        text.starts_with("%PDF-2.0"),
        if text.starts_with("%PDF-2.0") {
            "the file is PDF 2.0".to_string()
        } else {
            "the file does not start with %PDF-2.0".to_string()
        },
    );
    let marked = text.contains("/MarkInfo << /Marked true >>");
    let bdc = text.matches(" BDC").count();
    let bmc = text.matches(" BMC").count();
    let sequences = bdc + bmc;
    let emc = text.matches("EMC").count();
    let mcids = text.matches("/MCID ").count();
    report.check(
        "PDFUA-2",
        "Tagged PDF: marked content",
        marked && sequences > 0 && sequences == emc && mcids > 0,
        format!(
            "MarkInfo marked={marked}, {sequences} marked-content sequence(s) ({bdc} BDC, {bmc} BMC, {mcids} MCID references), {emc} EMC"
        ),
    );
    let structure = text.contains("/StructTreeRoot") && text.contains("/Type /StructElem");
    report.check(
        "PDFUA-3",
        "Tagged PDF: structure tree",
        structure && text.contains("/ParentTree"),
        if structure {
            "StructTreeRoot, StructElem and ParentTree are present".to_string()
        } else {
            "the structure tree is missing".to_string()
        },
    );
    report.check(
        "PDFUA-4",
        "Natural language",
        text.contains("/Lang ("),
        if text.contains("/Lang (") {
            "the catalog declares /Lang".to_string()
        } else {
            "the catalog declares no /Lang".to_string()
        },
    );
    report.check(
        "PDFUA-5",
        "Document title display",
        text.contains("/DisplayDocTitle true"),
        if text.contains("/DisplayDocTitle true") {
            "the viewer preferences set DisplayDocTitle true".to_string()
        } else {
            "DisplayDocTitle true is not set".to_string()
        },
    );
    let xmp_ua2 = text.contains("pdfuaid:part") && text.contains("<pdfuaid:part>2</pdfuaid:part>");
    report.check(
        "PDFUA-6",
        "PDF/UA-2 identification",
        xmp_ua2,
        if xmp_ua2 {
            "the XMP metadata declares pdfuaid:part 2".to_string()
        } else {
            "the XMP metadata does not declare pdfuaid:part 2".to_string()
        },
    );

    // PDFUA-7 Embedded fonts: every font dictionary is an embedded Type 3
    // font (its glyph procedures are in the PDF, with a /ToUnicode CMap) or
    // carries an embedded /FontFile program.
    let font_dicts = text.matches("/Type /Font").count();
    let type3 = text.matches("/Subtype /Type3").count();
    let font_files = text.matches("/FontFile").count()
        + text.matches("/FontFile2").count()
        + text.matches("/FontFile3").count();
    let embedded = type3 + font_files;
    let tounicode = text.matches("/ToUnicode").count();
    let fonts_ok = font_dicts == 0 || (embedded >= font_dicts && tounicode >= type3);
    report.check(
        "PDFUA-7",
        "Embedded fonts",
        fonts_ok,
        if font_dicts == 0 {
            "no fonts are used".to_string()
        } else {
            format!(
                "{embedded} of {font_dicts} font(s) are embedded ({type3} Type 3 glyph program(s), {font_files} font file(s)), {tounicode} ToUnicode map(s)"
            )
        },
    );
    if font_dicts > 0 && embedded < font_dicts {
        gaps.push(format!(
            "{} of {font_dicts} font(s) are not embedded",
            font_dicts - embedded
        ));
    }
    if type3 > tounicode {
        gaps.push(format!(
            "{} Type 3 font(s) have no /ToUnicode map",
            type3 - tounicode
        ));
    }

    // PDFUA-8 Table structure: table rows are Table/TR/TH/TD structure
    // elements with the header cells marked TH and the data cells TD.
    let tables = text.matches("/S /Table").count();
    let rows = text.matches("/S /TR").count();
    let headers = text.matches("/S /TH").count();
    let data_cells = text.matches("/S /TD").count();
    let cell_marks = text.matches("/TH << /MCID").count() + text.matches("/TD << /MCID").count();
    let has_tables = cell_marks > 0 || tables > 0;
    let tables_ok = !has_tables || (tables > 0 && rows > 0 && headers + data_cells > 0);
    report.check(
        "PDFUA-8",
        "Table structure",
        tables_ok,
        if !has_tables {
            "no table cells".to_string()
        } else {
            format!(
                "{tables} Table, {rows} TR, {headers} TH and {data_cells} TD structure element(s) for {cell_marks} cell marked-content sequence(s)"
            )
        },
    );
    if has_tables && !tables_ok {
        gaps.push(format!(
            "table structure is incomplete: {tables} Table, {rows} TR, {headers} TH, {data_cells} TD for {cell_marks} cell marked-content sequence(s)"
        ));
    }

    // PDFUA-9 Figure and formula alternative text: every Figure and
    // Formula structure element carries a non-empty /Alt.
    let figures = text.matches("/S /Figure").count();
    let formulas = text.matches("/S /Formula").count();
    let alts = text
        .matches("/Alt (")
        .count()
        .saturating_sub(text.matches("/Alt ()").count());
    let required_alts = figures + formulas;
    let alts_ok = alts >= required_alts;
    report.check(
        "PDFUA-9",
        "Figure and formula alternative text",
        alts_ok,
        if required_alts == 0 {
            "no figure or formula structure elements".to_string()
        } else {
            format!("{alts} non-empty alternative text(s) for {required_alts} Figure/Formula structure element(s)")
        },
    );
    if !alts_ok {
        gaps.push(format!(
            "{} Figure/Formula structure element(s) lack alternative text",
            required_alts - alts
        ));
    }

    // PDFUA-10 Pagination artifacts: running heads and page numbers are
    // pagination artifacts, not untagged content.
    let artifact_sequences = text.matches("/Artifact <<").count();
    let pagination = text.matches("/Type /Pagination").count();
    let bare_artifacts = text.matches("/Artifact BMC").count();
    let artifacts_ok =
        (artifact_sequences == 0 || pagination >= artifact_sequences) && bare_artifacts == 0;
    report.check(
        "PDFUA-10",
        "Pagination artifacts",
        artifacts_ok,
        if artifact_sequences == 0 && bare_artifacts == 0 {
            "no artifacts".to_string()
        } else {
            format!(
                "{artifact_sequences} pagination artifact(s) ({pagination} typed), {bare_artifacts} untyped artifact(s)"
            )
        },
    );
    if !artifacts_ok {
        gaps.push(format!(
            "{bare_artifacts} artifact sequence(s) have no pagination subtype"
        ));
    }
    report.measured_gaps = gaps;
    report
}

// --- EPUB --------------------------------------------------------------------

/// Check an EPUB 3 package produced by the `epub` projection against the
/// automated EPUB accessibility checks.
pub fn check_epub(epub: &[u8]) -> Report {
    let mut report = Report::new("EPUB 3 accessibility (structural)", "epub");
    let text = String::from_utf8_lossy(epub);
    report.check(
        "EPUB-1",
        "EPUB container",
        text.contains("application/epub+zip")
            && text.contains("META-INF/container.xml")
            && text.contains("content.opf"),
        "the package carries the EPUB mimetype, container and package document",
    );
    let language = text.contains("<dc:language>");
    report.check(
        "EPUB-2",
        "Language",
        language,
        if language {
            "the package declares dc:language".to_string()
        } else {
            "the package declares no dc:language".to_string()
        },
    );
    let access_mode = text.contains("schema:accessMode");
    let features = text.contains("schema:accessibilityFeature");
    let hazard = text.contains("schema:accessibilityHazard");
    let summary = text.contains("schema:accessibilitySummary");
    report.check(
        "EPUB-3",
        "Accessibility metadata",
        access_mode && features && hazard && summary,
        format!(
            "schema:accessMode={access_mode}, schema:accessibilityFeature={features}, schema:accessibilityHazard={hazard}, schema:accessibilitySummary={summary}"
        ),
    );
    let nav = text.contains("epub:type=\"toc\"");
    report.check(
        "EPUB-4",
        "Navigation document",
        nav,
        if nav {
            "the navigation document carries epub:type=\"toc\"".to_string()
        } else {
            "the navigation document carries no epub:type=\"toc\"".to_string()
        },
    );
    let xhtml = text.contains("<html xmlns=\"http://www.w3.org/1999/xhtml\"")
        && text.contains("EPUB/content.xhtml")
        && text.contains("<spine>");
    report.check(
        "EPUB-5",
        "Package structure",
        xhtml,
        if xhtml {
            "the XHTML content document, package spine and namespace are present".to_string()
        } else {
            "the package structure is missing an XHTML document, the spine or the namespace"
                .to_string()
        },
    );
    report.measured_gaps = EPUB_GAPS.iter().map(|gap| gap.to_string()).collect();
    report
}

// --- document reports and the ACR --------------------------------------------

/// Project a document to `target` and run the automated accessibility report
/// of that target: `html` and `svg` against WCAG 2.2 AA, `pdf` against the
/// structural PDF/UA-2 checks, `epub` against the EPUB accessibility checks.
pub fn check_document(document: &Document, target: &str) -> Result<Report, Vec<Diagnostic>> {
    let bytes = crate::projections::project(document, target)?;
    Ok(match target {
        "html" => check_html(&String::from_utf8_lossy(&bytes)),
        "svg" => check_svg(&String::from_utf8_lossy(&bytes)),
        "pdf" => check_pdf(&bytes),
        "epub" => check_epub(&bytes),
        other => {
            let mut report = Report::new("WCAG 2.2 AA", other);
            report.check(
                "a11y-target",
                "Accessibility target",
                false,
                format!("the target `{other}` has no automated accessibility checks"),
            );
            report
        }
    })
}

/// The WCAG 2.2 Level AA success criteria the automated checks cover, with
/// their names, in criterion order.
pub const WCAG_CRITERIA: &[(&str, &str, &str)] = &[
    ("1.1.1", "Non-text Content", "A"),
    ("1.3.1", "Info and Relationships", "A"),
    ("1.4.3", "Contrast (Minimum)", "AA"),
    ("2.4.1", "Bypass Blocks", "A"),
    ("2.4.2", "Page Titled", "A"),
    ("2.4.6", "Headings and Labels", "AA"),
    ("3.1.1", "Language of Page", "A"),
    ("3.1.2", "Language of Parts", "AA"),
    ("4.1.1", "Parsing", "A"),
    ("4.1.2", "Name, Role, Value", "A"),
];

/// Generate the Accessibility Conformance Report (VPAT-style ACR) artifact
/// from the reports of a document's targets.
///
/// The report is Markdown: a summary per target, the WCAG 2.2 Level AA
/// conformance table derived from the automated checks (`Supports` where every
/// check of a criterion passed, `Partially supports` where one failed,
/// `Not evaluated` where no automated check covers the criterion), the
/// structural PDF/UA-2 checks and their measured gaps, and the conformance
/// statement.
pub fn acr(reports: &[Report], document_title: Option<&str>) -> String {
    let mut out = String::new();
    out.push_str("# Accessibility Conformance Report\n\n");
    if let Some(title) = document_title {
        out.push_str(&format!("- **Document:** {title}\n"));
    }
    out.push_str(&format!("- **Generated by:** selagraph {VERSION}\n"));
    out.push_str("- **Standard:** WCAG 2.2 Level AA (HTML, SVG); PDF/UA-2 structural; EPUB 3 accessibility\n");
    out.push_str(
        "- **Scope:** automated checks only; manual evaluation is still required for full conformance\n\n",
    );
    out.push_str("## Summary\n\n");
    out.push_str("| Target | Standard | Checks passed | Checks failed | Measured gaps |\n|---|---|---|---|---|\n");
    for report in reports {
        let passed = report.checks.iter().filter(|check| check.passed).count();
        let failed = report.checks.len() - passed;
        out.push_str(&format!(
            "| {} | {} | {passed} | {failed} | {} |\n",
            report.target,
            report.standard,
            report.measured_gaps.len()
        ));
    }
    out.push_str("\n## WCAG 2.2 Level AA\n\n");
    out.push_str("| Criterion | Name | Level | Conformance | Evidence |\n|---|---|---|---|---|\n");
    for (criterion, name, level) in WCAG_CRITERIA {
        let mut total = 0usize;
        let mut passed = 0usize;
        let mut evidence = Vec::new();
        for report in reports {
            for check in &report.checks {
                if check.criterion == *criterion {
                    total += 1;
                    if check.passed {
                        passed += 1;
                    }
                    evidence.push(format!("{}: {}", report.target, check.detail));
                }
            }
        }
        let conformance = if total == 0 {
            "Not evaluated".to_string()
        } else if passed == total {
            "Supports".to_string()
        } else if passed > 0 {
            "Partially supports".to_string()
        } else {
            "Does not support".to_string()
        };
        let evidence = if evidence.is_empty() {
            "no automated check; manual review required".to_string()
        } else {
            evidence.join("; ").replace('|', "\\|")
        };
        out.push_str(&format!(
            "| {criterion} | {name} | {level} | {conformance} | {evidence} |\n"
        ));
    }
    out.push_str("\n## PDF/UA-2\n\n");
    for report in reports {
        if report.target != "pdf" {
            continue;
        }
        out.push_str("| Check | Result | Evidence |\n|---|---|---|\n");
        for check in &report.checks {
            out.push_str(&format!(
                "| {} ({}) | {} | {} |\n",
                check.name,
                check.criterion,
                if check.passed { "Pass" } else { "Fail" },
                check.detail.replace('|', "\\|")
            ));
        }
    }
    let measured_gaps: Vec<(&Report, &String)> = reports
        .iter()
        .flat_map(|report| report.measured_gaps.iter().map(move |gap| (report, gap)))
        .collect();
    if !measured_gaps.is_empty() {
        out.push_str("\n### Measured gaps\n\n");
        for (report, gap) in measured_gaps {
            out.push_str(&format!("- **{}**: {gap}\n", report.target));
        }
        out.push_str(
            "\nExternal validation: `scripts/a11y-gate.py` runs the pinned veraPDF (1.30.4, `ua2` profile) and epubcheck (5.4.0) validators over generated documents in CI; see `docs/accessibility.md`.\n",
        );
    }
    out
}

/// A convenience structure for the CLI: the report of a document for the
/// accessibility-bearing targets `html`, `svg`, `pdf` and `epub`.
pub fn check_all(document: &Document) -> Vec<Report> {
    ["html", "svg", "pdf", "epub"]
        .into_iter()
        .filter_map(|target| check_document(document, target).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_ratio_matches_wcag_reference_values() {
        assert!((contrast_ratio((0, 0, 0), (255, 255, 255)) - 21.0).abs() < 0.01);
        assert!((contrast_ratio((255, 255, 255), (255, 255, 255)) - 1.0).abs() < 0.01);
        assert_eq!(parse_hex_color("#ffffff"), Some((255, 255, 255)));
        assert_eq!(parse_hex_color("#nothex"), None);
    }

    #[test]
    fn html_checks_report_missing_language_and_title() {
        let report = check_html("<html><body><p>Hello</p></body></html>");
        assert!(!report.passed());
        assert!(report
            .failures()
            .iter()
            .any(|check| check.criterion == "3.1.1"));
        assert!(report
            .failures()
            .iter()
            .any(|check| check.criterion == "2.4.2"));
        assert!(report
            .failures()
            .iter()
            .any(|check| check.criterion == "2.4.1"));
    }

    #[test]
    fn a_clean_html_document_passes_the_automated_checks() {
        let html = "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Scope</title>\n</head>\n<body>\n<main aria-label=\"Scope\" lang=\"en\">\n<nav class=\"toc\" aria-label=\"Table of contents\">\n<a href=\"#scope\" lang=\"en\">1 Scope</a>\n</nav>\n<section data-type=\"scope\" id=\"scope\" lang=\"en\">\n<h1 lang=\"en\">Scope</h1>\n<p lang=\"en\">Body.</p>\n<table lang=\"en\" aria-label=\"Measured values\"><caption lang=\"en\">Measured values</caption><tr><th scope=\"col\" lang=\"en\">A</th></tr><tr><td lang=\"en\">1</td></tr></table>\n<figure lang=\"en\"><img src=\"a.png\" alt=\"Grain\" lang=\"en\"><figcaption lang=\"en\">Grain</figcaption></figure>\n</section>\n</main>\n</body>\n</html>\n";
        let report = check_html(html);
        assert!(report.passed(), "{:?}", report.failures());
        let json = report.to_json();
        assert_eq!(json["target"], "html");
        assert_eq!(json["passed"], true);
    }

    #[test]
    fn rtl_languages_require_direction() {
        let html = "<html lang=\"ar\" dir=\"rtl\"><head><title>س</title></head><body><main aria-label=\"س\" lang=\"ar\" dir=\"rtl\"><p lang=\"ar\" dir=\"rtl\">نص</p></main></body></html>";
        let report = check_html(html);
        assert!(report.passed(), "{:?}", report.failures());
        let broken = html.replace(
            " dir=\"rtl\"><p lang=\"ar\" dir=\"rtl\">",
            "><p lang=\"ar\" dir=\"rtl\">",
        );
        let report = check_html(&broken);
        assert!(report
            .failures()
            .iter()
            .any(|check| check.criterion == "3.1.2"));
    }

    #[test]
    fn the_light_theme_passes_the_contrast_check() {
        let css = crate::projections::Theme::Light
            .css()
            .expect("the light theme has CSS");
        let html = format!(
            "<html lang=\"en\"><head><title>T</title><style>\n{css}</style></head><body><main aria-label=\"T\"></main></body></html>"
        );
        let report = check_html(&html);
        assert!(
            report
                .checks
                .iter()
                .find(|check| check.criterion == "1.4.3")
                .is_some_and(|check| check.passed),
            "{:?}",
            report.failures()
        );
    }

    #[test]
    fn svg_checks_shape_a_failure_and_a_clean_svg_passes() {
        let bare = "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect fill=\"#ffffff\"/><text fill=\"#000000\">x</text></svg>";
        let report = check_svg(bare);
        assert!(!report.passed());
        assert!(report
            .failures()
            .iter()
            .any(|check| check.criterion == "1.1.1"));
        let clean = "<svg xmlns=\"http://www.w3.org/2000/svg\" role=\"img\" aria-labelledby=\"t d\" lang=\"en\"><title id=\"t\">Scope</title><desc id=\"d\">A scope section.</desc><rect fill=\"#ffffff\"/><text fill=\"#000000\">x</text></svg>";
        let report = check_svg(clean);
        assert!(report.passed(), "{:?}", report.failures());
    }

    #[test]
    fn pdf_structural_checks_fail_an_untagged_pdf() {
        let report = check_pdf(b"%PDF-1.4\n");
        assert!(!report.passed());
        assert_eq!(report.measured_gaps.len(), PDF_UA_GAPS.len());
    }
}
