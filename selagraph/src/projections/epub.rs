//! The accessible `epub` projection (selagraph/selagraph-rs#150): an EPUB 3
//! publication with accessibility metadata.
//!
//! The package is a deterministic ZIP archive (stored entries, fixed 1980
//! timestamp) of:
//!
//! * `mimetype` — `application/epub+zip`, first and uncompressed;
//! * `META-INF/container.xml` — pointing at `EPUB/content.opf`;
//! * `EPUB/content.opf` — the package document with the document title,
//!   language, identifier (derived from the graph hash), `dcterms:modified`
//!   and the EPUB Accessibility 1.1 schema metadata: `schema:accessMode`
//!   (`textual`, plus `visual` where the document carries a figure),
//!   `schema:accessModeSufficient`, `schema:accessibilityFeature`
//!   (`structuralNavigation`, `tableOfContents`, `readingOrder`, and
//!   `alternativeText` where a figure is present),
//!   `schema:accessibilityHazard` `none` and `schema:accessibilitySummary`;
//! * `EPUB/nav.xhtml` — the navigation document with
//!   `epub:type="toc"`, built from the document's numbered table of contents;
//! * `EPUB/content.xhtml` — the XHTML content document, the semantic HTML of
//!   the HTML projection (headings, sections, captioned tables with scoped
//!   header cells, figures with alternative text, labelled landmarks,
//!   language and direction in scope) made XML-well-formed.
//!
//! The package is reproducible: the same graph and options produce the same
//! bytes.

use super::numbering;
use super::{document_title, html_escape, to_html_with_options, toc_tree, HtmlOptions, TocNode};
use crate::core::Document;
use crate::VERSION;

/// Project a document to an accessible EPUB 3 package (see the module
/// documentation).
pub(crate) fn to_epub(document: &Document, options: HtmlOptions) -> Vec<u8> {
    let locale = crate::parser::document_locale(&document.root);
    let title = document_title(&document.root, &locale);
    let html = to_html_with_options(document, options);
    let xhtml = html_to_xhtml(&html, &locale);
    let nav = nav_xhtml(document, &locale, &title);
    let opf = package_opf(document, &locale, &title, &html);
    let container = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n  <rootfiles>\n    <rootfile full-path=\"EPUB/content.opf\" media-type=\"application/oebps-package+xml\"/>\n  </rootfiles>\n</container>\n";
    let entries: Vec<(&str, Vec<u8>)> = vec![
        ("mimetype", b"application/epub+zip".to_vec()),
        ("META-INF/container.xml", container.as_bytes().to_vec()),
        ("EPUB/content.opf", opf.into_bytes()),
        ("EPUB/nav.xhtml", nav.into_bytes()),
        ("EPUB/content.xhtml", xhtml.into_bytes()),
    ];
    zip_store(&entries)
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn xml_attribute(text: &str) -> String {
    xml_escape(text)
}

/// Make the HTML projection XHTML-well-formed: an XML declaration, the XHTML
/// namespace on the root element, `xml:lang` beside `lang`, and every void
/// element (`meta`, `img`) self-closed.
fn html_to_xhtml(html: &str, locale: &str) -> String {
    let mut out = html.replacen(
        "<!DOCTYPE html>\n",
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n",
        1,
    );
    if out.starts_with("<!DOCTYPE html>") {
        out.insert_str(0, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    }
    // Add the XHTML namespace (and xml:lang) to the <html> element.
    if let Some(start) = out.find("<html") {
        if let Some(end) = out[start..].find('>') {
            let tag_end = start + end;
            let tag = out[start..=tag_end].to_string();
            if !tag.contains("xmlns=\"http://www.w3.org/1999/xhtml\"") {
                let mut replacement = tag.clone();
                if let Some(position) = replacement.find('>') {
                    replacement.insert_str(position, " xmlns=\"http://www.w3.org/1999/xhtml\"");
                }
                if let Some(lang) = attribute_value(&tag, "lang") {
                    if !replacement.contains("xml:lang=") {
                        if let Some(position) = replacement.find('>') {
                            replacement.insert_str(
                                position,
                                &format!(" xml:lang=\"{}\"", xml_attribute(&lang)),
                            );
                        }
                    }
                }
                out.replace_range(start..=tag_end, &replacement);
            }
        }
    }
    let _ = locale;
    self_close_void_elements(&out)
}

fn attribute_value(tag: &str, name: &str) -> Option<String> {
    let needle = format!(" {name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(tag[start..end].to_string())
}

/// Self-close the void elements the HTML projection emits (`meta`, `img`)
/// so the document is XML-well-formed.
fn self_close_void_elements(html: &str) -> String {
    let mut out = String::with_capacity(html.len() + 16);
    let mut rest = html;
    loop {
        let mut next: Option<(usize, usize, &'static str)> = None;
        for name in ["meta", "img"] {
            let open = format!("<{name}");
            if let Some(at) = rest.find(&open) {
                let after = &rest[at + open.len()..];
                let boundary = after
                    .chars()
                    .next()
                    .is_some_and(|character| character.is_whitespace() || character == '>');
                if !boundary {
                    continue;
                }
                match next {
                    Some((best, _, _)) if best <= at => {}
                    _ => {
                        if let Some(close_offset) = after.find('>') {
                            next = Some((at, at + open.len() + close_offset, name));
                        }
                    }
                }
            }
        }
        let Some((start, end, name)) = next else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let tag = &rest[start..=end];
        let trimmed = tag.trim_end_matches('>');
        if trimmed.ends_with('/') {
            out.push_str(tag);
        } else {
            out.push_str(&format!("{trimmed} />"));
        }
        let _ = name;
        rest = &rest[end + 1..];
    }
    out
}

fn nav_list(nodes: &[TocNode<'_>], pad: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!("{pad}<ol>\n"));
    for node in nodes {
        let label = html_escape(&node.entry.label);
        let href = match &node.entry.id {
            Some(id) => format!("content.xhtml#{}", xml_attribute(id)),
            None => "content.xhtml".to_string(),
        };
        if node.children.is_empty() {
            out.push_str(&format!("{pad}  <li><a href=\"{href}\">{label}</a></li>\n"));
        } else {
            out.push_str(&format!("{pad}  <li><a href=\"{href}\">{label}</a>\n"));
            out.push_str(&nav_list(&node.children, &format!("{pad}    ")));
            out.push_str(&format!("{pad}  </li>\n"));
        }
    }
    out.push_str(&format!("{pad}</ol>\n"));
    out
}

fn nav_xhtml(document: &Document, locale: &str, title: &str) -> String {
    let presentation = numbering::presentation(document, "html");
    let numbering = numbering::Numbering::compute(&document.root, presentation.numbering);
    let tree = toc_tree(numbering.toc());
    let list = if tree.is_empty() {
        format!(
            "  <ol>\n    <li><a href=\"content.xhtml\">{}</a></li>\n  </ol>\n",
            html_escape(title)
        )
    } else {
        nav_list(&tree, "  ")
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{lang}\" xml:lang=\"{lang}\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>{title}</title>\n</head>\n<body>\n<nav epub:type=\"toc\" id=\"toc\" aria-label=\"Table of contents\">\n<h1>{title}</h1>\n{list}</nav>\n</body>\n</html>\n",
        lang = xml_attribute(locale),
        title = html_escape(title),
    )
}

fn package_opf(document: &Document, locale: &str, title: &str, html: &str) -> String {
    let identifier = format!(
        "urn:selagraph:document:sha3-256:{}",
        crate::provenance::source_hash(document)
    );
    let has_figure = html.contains("<img ");
    let mut accessibility = String::new();
    accessibility.push_str("    <meta property=\"schema:accessMode\">textual</meta>\n");
    if has_figure {
        accessibility.push_str("    <meta property=\"schema:accessMode\">visual</meta>\n");
    }
    accessibility.push_str("    <meta property=\"schema:accessModeSufficient\">textual</meta>\n");
    for feature in ["structuralNavigation", "tableOfContents", "readingOrder"] {
        accessibility.push_str(&format!(
            "    <meta property=\"schema:accessibilityFeature\">{feature}</meta>\n"
        ));
    }
    if has_figure {
        accessibility.push_str(
            "    <meta property=\"schema:accessibilityFeature\">alternativeText</meta>\n",
        );
    }
    accessibility.push_str("    <meta property=\"schema:accessibilityHazard\">none</meta>\n");
    let summary = format!(
        "This EPUB 3 publication was produced by Selagraph {} from a model graph. It uses semantic headings, a navigation document, language tagging, tables with captions and scoped header cells, and alternative text for figures.",
        VERSION
    );
    accessibility.push_str(&format!(
        "    <meta property=\"schema:accessibilitySummary\">{}</meta>\n",
        xml_escape(&summary)
    ));
    accessibility.push_str("    <meta property=\"rendition:layout\">reflowable</meta>\n");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"pub-id\" xml:lang=\"{lang}\">\n  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n    <dc:identifier id=\"pub-id\">{identifier}</dc:identifier>\n    <dc:title>{title}</dc:title>\n    <dc:language>{lang}</dc:language>\n    <meta property=\"dcterms:modified\">1970-01-01T00:00:00Z</meta>\n{accessibility}  </metadata>\n  <manifest>\n    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n    <item id=\"content\" href=\"content.xhtml\" media-type=\"application/xhtml+xml\"/>\n  </manifest>\n  <spine>\n    <itemref idref=\"content\"/>\n  </spine>\n</package>\n",
        lang = xml_attribute(locale),
        identifier = xml_escape(&identifier),
        title = html_escape(title),
    )
}

// --- deterministic stored ZIP writer -----------------------------------------

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = if crc & 1 != 0 { 0xEDB8_8320 } else { 0 };
            crc = (crc >> 1) ^ mask;
        }
    }
    !crc
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// The DOS time and date of the fixed (1980-01-01 00:00:00) entry timestamp.
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = 0x0021;

fn zip_store(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    let mut records: Vec<(String, u32, u32, u32)> = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let checksum = crc32(data);
        let size = data.len() as u32;
        // Local file header.
        push_u32(&mut out, 0x0403_4b50);
        push_u16(&mut out, 20);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, DOS_TIME);
        push_u16(&mut out, DOS_DATE);
        push_u32(&mut out, checksum);
        push_u32(&mut out, size);
        push_u32(&mut out, size);
        push_u16(&mut out, name.len() as u16);
        push_u16(&mut out, 0);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        records.push((name.to_string(), checksum, size, offset));
    }
    let central_offset = out.len() as u32;
    for (name, checksum, size, offset) in &records {
        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20);
        push_u16(&mut central, 20);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, DOS_TIME);
        push_u16(&mut central, DOS_DATE);
        push_u32(&mut central, *checksum);
        push_u32(&mut central, *size);
        push_u32(&mut central, *size);
        push_u16(&mut central, name.len() as u16);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, *offset);
        central.extend_from_slice(name.as_bytes());
    }
    let central_size = central.len() as u32;
    let count = records.len() as u16;
    out.extend_from_slice(&central);
    push_u32(&mut out, 0x0605_4b50);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, count);
    push_u16(&mut out, count);
    push_u32(&mut out, central_size);
    push_u32(&mut out, central_offset);
    push_u16(&mut out, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_the_reference_vector() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn the_zip_has_stored_entries_and_the_end_record() {
        let zip = zip_store(&[
            ("mimetype", b"application/epub+zip".to_vec()),
            ("a.txt", b"hello".to_vec()),
        ]);
        assert_eq!(&zip[..4], &[0x50, 0x4b, 0x03, 0x04]);
        assert!(zip
            .windows(b"application/epub+zip".len())
            .any(|window| window == b"application/epub+zip"));
        // The end-of-central-directory record is the last 22 bytes.
        let end = &zip[zip.len() - 22..];
        assert_eq!(&end[..4], &[0x50, 0x4b, 0x05, 0x06]);
        assert_eq!(u16::from_le_bytes([end[10], end[11]]), 2);
    }
}
