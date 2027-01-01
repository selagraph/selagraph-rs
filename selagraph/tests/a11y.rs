//! Accessibility conformance and localization interchange
//! (selagraph/selagraph-rs#150): WCAG 2.2 AA checks for HTML/SVG, structural
//! PDF/UA-2 checks, EPUB 3 accessibility output, the ACR artifact, XLIFF 2.2
//! round trips, MF2 message output and the localization guide.

use selagraph::a11y::{self, PDF_UA_GAPS};
use selagraph::core::Document;
use selagraph::localization;
use selagraph::message;
use selagraph::projections::{project, TARGETS};

fn evaluate(source: &str) -> Document {
    let document = selagraph::parser::parse(source).expect("the document parses");
    selagraph::eval::evaluate(&document).expect("the document evaluates")
}

fn rich_document() -> Document {
    evaluate(
        "document {\n  output {\n    svg {\n      accessible: true\n    }\n  }\n}\n\n~~ Scope\n\
         type: iso-standard.section.scope\n\
         id: scope\n\
         locale: en\n\n\
         Rice is a grain.\n\n\
         {\ntype: figure\nid: fig-1\n\
         alt: \"A bag of rice\"\n\n\
         ! grain.png\n}\n\n\
         {\ntype: table\nid: tab-1\nheader-rows: 1\n\
         title: \"Measured values\"\n\n\
         | Sample | Moisture |\n| A | 14.2 % |\n}\n",
    )
}

fn localized_document() -> Document {
    selagraph::parser::parse(
        "locale: \"en\"\n\n~~\n\
         type: iso-standard.section.scope\n\
         id: scope\n\
         title: { en: \"Scope\", fr: \"Domaine d'application\" }\n\n\
         {\ntype: figure\nid: fig-1\n\
         alt: { en: \"A hulled grain\", fr: \"Un grain décortiqué\" }\n\
         title: { en: \"Grain\", fr: \"Grain décortiqué\" }\n\n\
         ! grain.png\n}\n\n\
         Body.\n",
    )
    .expect("the localized document parses")
}

#[test]
fn the_html_svg_pdf_and_epub_outputs_pass_the_automated_checks() {
    let document = rich_document();
    for target in ["html", "svg", "pdf", "epub"] {
        let report = a11y::check_document(&document, target)
            .unwrap_or_else(|diagnostics| panic!("{target}: {diagnostics:?}"));
        assert!(report.passed(), "{target} failed: {:?}", report.failures());
        let json = report.to_json();
        assert_eq!(json["target"], target);
        assert_eq!(json["passed"], true);
        assert!(json["checks"]
            .as_array()
            .is_some_and(|checks| !checks.is_empty()));
    }
    let pdf = a11y::check_document(&document, "pdf").expect("the pdf reports");
    assert_eq!(pdf.measured_gaps.len(), PDF_UA_GAPS.len());
    let epub = a11y::check_document(&document, "epub").expect("the epub reports");
    assert_eq!(epub.standard, "EPUB 3 accessibility (structural)");
}

#[test]
fn the_epub_target_is_an_accessible_epub3_package() {
    assert!(TARGETS.contains(&"epub"));
    let document = rich_document();
    let bytes = project(&document, "epub").expect("the document projects to epub");
    assert_eq!(&bytes[..4], &[0x50, 0x4b, 0x03, 0x04], "a ZIP archive");
    assert!(
        bytes
            .windows(20)
            .any(|window| window == b"application/epub+zip"),
        "the mimetype entry is present"
    );
    let text = String::from_utf8_lossy(&bytes);
    for needle in [
        "META-INF/container.xml",
        "EPUB/content.opf",
        "EPUB/nav.xhtml",
        "EPUB/content.xhtml",
        "epub:type=\"toc\"",
        "schema:accessMode",
        "schema:accessibilityFeature",
        "schema:accessibilityHazard",
        "schema:accessibilitySummary",
        "dc:language",
        "http://www.w3.org/1999/xhtml",
    ] {
        assert!(text.contains(needle), "the epub misses {needle}");
    }
    // Deterministic: the same document produces the same bytes.
    assert_eq!(project(&document, "epub").unwrap(), bytes);
}

#[test]
fn the_svg_projection_carries_a_name_description_and_language() {
    let document = rich_document();
    let svg = String::from_utf8(project(&document, "svg").expect("svg projects")).unwrap();
    assert!(svg.contains("role=\"img\""), "{svg}");
    assert!(
        svg.contains("aria-labelledby=\"svg-title svg-desc\""),
        "{svg}"
    );
    assert!(svg.contains("lang=\"en\""), "{svg}");
    assert!(svg.contains("xml:lang=\"en\""), "{svg}");
    assert!(
        svg.contains("<title id=\"svg-title\">Scope</title>"),
        "{svg}"
    );
    assert!(svg.contains("<desc id=\"svg-desc\">"), "{svg}");
    // The accessibility checks agree with the projection.
    let report = a11y::check_svg(&svg);
    assert!(report.passed(), "{:?}", report.failures());
}

#[test]
fn the_acr_artifact_reports_wcag_criteria_and_pdf_ua_gaps() {
    let document = rich_document();
    let reports: Vec<_> = ["html", "svg", "pdf", "epub"]
        .iter()
        .map(|target| a11y::check_document(&document, target).expect("the target reports"))
        .collect();
    let acr = a11y::acr(&reports, Some("Rice — Specification"));
    for needle in [
        "# Accessibility Conformance Report",
        "**Document:** Rice — Specification",
        "WCAG 2.2 Level AA",
        "| 1.1.1 | Non-text Content | A | Supports |",
        "| 3.1.1 | Language of Page | A | Supports |",
        "## PDF/UA-2",
        "### Measured gaps",
        "embed",
    ] {
        assert!(acr.contains(needle), "the ACR misses {needle}:\n{acr}");
    }
    // A failing check moves the criterion to Partially supports / Does not support.
    let broken =
        a11y::check_html("<html><body><p>No language, no title, no main.</p></body></html>");
    let acr = a11y::acr(&[broken], None);
    assert!(acr.contains("Does not support"), "{acr}");
}

#[test]
fn the_html_contrast_check_fails_a_low_contrast_stylesheet() {
    let html = "<!DOCTYPE html><html lang=\"en\"><head><title>T</title><style>:root { --bg: #ffffff; --fg: #dddddd; --muted: #cccccc; --accent: #eeeeee; }</style></head><body><main aria-label=\"T\"></main></body></html>";
    let report = a11y::check_html(html);
    assert!(
        report
            .failures()
            .iter()
            .any(|check| check.criterion == "1.4.3"),
        "{:?}",
        report.failures()
    );
}

#[test]
fn xliff_export_has_stable_unit_and_segment_ids_and_round_trips() {
    let document = localized_document();
    let first = localization::export_xliff(&document);
    assert!(first.contains("version=\"2.2\""), "{first}");
    assert!(
        first.contains("xmlns=\"urn:oasis:names:tc:xliff:document:2.2\""),
        "{first}"
    );
    assert!(first.contains("srcLang=\"en\""), "{first}");
    // Every localized entry is a unit with a path note and a segment.
    let units = localization::translation_units(&document);
    assert!(units.len() >= 6, "{units:?}");
    for unit in &units {
        assert!(
            first.contains(&format!("<unit id=\"{}\">", unit.id)),
            "the unit {} is exported: {first}",
            unit.id
        );
        assert!(
            first.contains(&format!("<segment id=\"{}\">", unit.segment_id())),
            "the segment of {} is exported",
            unit.id
        );
        assert!(first.contains(&format!("<note>path={}</note>", xml_escape(&unit.path))));
        assert!(first.contains(&format!("<note>locale={}</note>", unit.locale)));
    }
    let ids: Vec<&str> = units.iter().map(|unit| unit.id.as_str()).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "unit ids are unique: {ids:?}");

    // Export -> import -> export is byte-identical: the identifiers are stable.
    let outcome = localization::import_xliff(&document, &first).expect("the xliff imports");
    assert!(outcome.unresolved.is_empty(), "{:?}", outcome.unresolved);
    assert_eq!(outcome.applied, units.len());
    assert_eq!(localization::export_xliff(&outcome.document), first);
    // And the same document exports the same identifiers every time.
    assert_eq!(localization::export_xliff(&document), first);
    assert!(localization::round_trip_xliff(&document).expect("the round trip runs"));
}

#[test]
fn xliff_import_applies_edited_targets_and_adds_a_locale() {
    let document = localized_document();
    let exported = localization::export_xliff(&document);
    let edited = exported.replace(
        "<target state=\"initial\">Domaine d&apos;application</target>",
        "<target state=\"initial\">Champ d&apos;application</target>",
    );
    assert_ne!(edited, exported);
    let outcome = localization::import_xliff(&document, &edited).expect("the edited xliff imports");
    assert!(outcome.unresolved.is_empty());
    let reexported = localization::export_xliff(&outcome.document);
    assert!(
        reexported.contains(">Champ d&apos;application</target>"),
        "{reexported}"
    );
    // The unit and segment ids of the original export survive the edit.
    for unit in localization::translation_units(&document) {
        assert!(
            reexported.contains(&format!("<unit id=\"{}\">", unit.id)),
            "the unit id {} is stable: {reexported}",
            unit.id
        );
        assert!(reexported.contains(&unit.segment_id()));
    }
}

#[test]
fn xliff_import_turns_a_translated_plain_text_value_into_a_localized_map() {
    let document = selagraph::parser::parse(
        "~~ Scope\n\
         type: demo.section\n\
         id: s\n\n\
         Body.\n",
    )
    .expect("the document parses");
    let exported = localization::export_xliff(&document);
    assert!(exported.contains(">Body.</source>"), "{exported}");
    // Mark the units as French translations and edit the Body. target.
    let edited = exported.replace("<note>locale=en</note>", "<note>locale=fr</note>");
    let edited = edited.replace(
        "<target state=\"initial\">Body.</target>",
        "<target state=\"initial\">Corps.</target>",
    );
    assert_ne!(edited, exported);
    let outcome = localization::import_xliff(&document, &edited).expect("the xliff imports");
    let reexported = localization::export_xliff(&outcome.document);
    assert!(
        reexported.contains(">Corps.</target>") || reexported.contains(">Corps.</source>"),
        "the French translation is in the document: {reexported}"
    );
    assert!(
        reexported.contains("locale=fr") && reexported.contains("locale=en"),
        "the original text stays as English and the translation is French: {reexported}"
    );
}

#[test]
fn xliff_import_reports_units_whose_path_is_unknown() {
    let document = localized_document();
    let exported = localization::export_xliff(&document);
    let edited = exported.replacen(
        "<note>path=document/content[0].title</note>",
        "<note>path=document.ghost</note>",
        1,
    );
    let outcome = localization::import_xliff(&document, &edited).expect("the xliff imports");
    assert!(!outcome.unresolved.is_empty(), "{outcome:?}");
}

#[test]
fn xliff_malformed_input_is_an_error() {
    let document = localized_document();
    assert!(localization::import_xliff(&document, "not xml").is_err());
    let wrong_version = exported_with_version(&document, "1.2");
    let error =
        localization::import_xliff(&document, &wrong_version).expect_err("version 1.2 fails");
    assert!(
        error.to_string().contains("unsupported XLIFF version"),
        "{error}"
    );
}

fn exported_with_version(document: &Document, version: &str) -> String {
    localization::export_xliff(document)
        .replace("version=\"2.2\"", &format!("version=\"{version}\""))
}

#[test]
fn mf2_output_renders_plural_select_patterns_and_diagnostics() {
    let plural = message::parse(r#"message(plural(1) { one: "1 clause", other: "{n} clauses" })"#)
        .expect("the plural parses");
    let mf2 = localization::mf2_message(&plural);
    assert!(mf2.contains(".local $count = {1 :number}"), "{mf2}");
    assert!(mf2.contains(".match $count"), "{mf2}");
    assert!(mf2.contains("when one { 1 clause }"), "{mf2}");
    assert!(mf2.contains("when * { {$count} clauses }"), "{mf2}");

    let select =
        message::parse(r#"message(select(obligation) { normative: "shall", other: "may" })"#)
            .expect("the select parses");
    let mf2 = localization::mf2_message(&select);
    assert!(mf2.contains(".input {$obligation :string}"), "{mf2}");
    assert!(mf2.contains("when normative { shall }"), "{mf2}");
    assert!(mf2.contains("when * { may }"), "{mf2}");

    let document = localized_document();
    let bundle = localization::mf2_for_locale(&document, "fr");
    assert!(
        bundle.contains("# Selagraph MF2 bundle — locale fr"),
        "{bundle}"
    );
    assert!(bundle.contains("Domaine d'application"), "{bundle}");
    assert!(bundle.contains("# document/content[0].title"), "{bundle}");
    assert!(
        !bundle.contains("Scope"),
        "only the fr entries are in the fr bundle: {bundle}"
    );

    let diagnostics = localization::mf2_diagnostic_bundle("fr");
    assert!(diagnostics.contains("# SG-Type-002"), "{diagnostics}");
    assert!(diagnostics.contains("{$detail}"), "{diagnostics}");
    // An unknown locale falls back to the English catalogue through
    // `locales::catalog`.
    assert!(localization::mf2_diagnostic_bundle("xx").contains("# SG-Type-002"));
}

#[test]
fn the_localization_guide_is_generated_from_the_engine() {
    let guide = localization::localization_guide();
    for needle in [
        "# Selagraph localization guide",
        "| `en` | left-to-right |",
        "| `ja` | left-to-right |",
        "| `fr` | left-to-right |",
        "XLIFF 2.2",
        "MessageFormat 2",
        "dir=\"rtl\"",
        "document.title.en",
    ] {
        assert!(
            guide.contains(needle),
            "the guide misses {needle}:\n{guide}"
        );
    }
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn structures_document() -> Document {
    evaluate(
        "document {\n  output { numbering: true }\n}\n\n~~ Scope\n\
         type: iso-standard.section.scope\nid: scope\n\n\
         Rice is a grain.\n\n\
         {\ntype: table\nid: tab-1\nheader-rows: 1\ntitle: \"Measured values\"\n\n\
         | Sample | Moisture |\n| A | 14.2 % |\n}\n\n\
         {\ntype: figure\nid: fig-1\ntitle: Grain\nalt: \"A bag of rice\"\n\n! grain.png\n}\n\n\
         { type: math.formula, id: eq-1 | t_90 = x }\n",
    )
}

#[test]
fn the_pdf_projection_embeds_fonts_and_emits_table_figure_and_formula_structure() {
    let document = structures_document();
    let bytes = project(&document, "pdf").expect("the document projects to pdf");
    let text = String::from_utf8_lossy(&bytes);
    // Embedded Type 3 fonts: every font dictionary has glyph procedures and a
    // ToUnicode map; no non-embedded BaseFont is emitted.
    assert!(text.contains("/Subtype /Type3"), "{text}");
    assert!(text.contains("/CharProcs <<"), "{text}");
    assert!(text.contains("/ToUnicode"), "{text}");
    assert!(text.contains("/Begincodespacerange") || text.contains("begincodespacerange"));
    assert!(!text.contains("/Subtype /Type1"), "{text}");
    // Table structure: Table -> TR -> TH/TD, with the header cell tagged TH
    // and the data cell tagged TD in the content stream.
    for needle in [
        "/S /Table",
        "/S /TR",
        "/S /TH",
        "/S /TD",
        "/TH << /MCID",
        "/TD << /MCID",
    ] {
        assert!(text.contains(needle), "the pdf misses {needle}");
    }
    // Figure and formula structure elements carry their alternative text.
    assert!(text.contains("/S /Figure"), "{text}");
    assert!(text.contains("/S /Formula"), "{text}");
    assert!(text.contains("/Alt (A bag of rice)"), "{text}");
    assert!(text.contains("/Alt (t_90 = x)"), "{text}");
    // Pagination artifacts carry their subtype.
    assert!(
        text.contains("/Artifact << /Type /Pagination /Subtype /Header >> BDC"),
        "{text}"
    );
    assert!(
        text.contains("/Artifact << /Type /Pagination /Subtype /Footer >> BDC"),
        "{text}"
    );

    let report = a11y::check_pdf(&bytes);
    assert!(report.passed(), "{:?}", report.failures());
    for criterion in ["PDFUA-7", "PDFUA-8", "PDFUA-9", "PDFUA-10"] {
        assert!(
            report
                .checks
                .iter()
                .any(|check| check.criterion == criterion),
            "the PDF report misses {criterion}"
        );
    }
    assert_eq!(report.measured_gaps.len(), PDF_UA_GAPS.len());
}

#[test]
fn xliff_splits_segments_and_preserves_inline_markup_across_a_round_trip() {
    let source = "~~ Scope\n\
         type: demo.section\n\
         id: s\n\
         title: { en: \"Scope. First sentence? Second!\" }\n\n\
         First sentence. Second sentence with { xref(#tab-1) } and { type: footnote | A note. } end.\n";
    let document = selagraph::parser::parse(source).expect("the document parses");
    let units = localization::translation_units(&document);
    let unit = units
        .iter()
        .find(|unit| unit.text.contains("First sentence."))
        .expect("the body is a translation unit");
    let segments = unit.segments();
    assert!(segments.len() >= 2, "{segments:?}");
    assert_eq!(segments.concat().as_str(), unit.text);
    assert_eq!(unit.segment_ids().len(), segments.len());
    assert_eq!(unit.segment_ids()[0], unit.segment_id());

    let exported = localization::export_xliff(&document);
    assert!(
        exported.contains(">First sentence. </source>"),
        "{exported}"
    );
    assert!(
        exported.contains(&format!("<segment id=\"{}s2\">", format!("{}.", unit.id))),
        "{exported}"
    );
    assert!(exported.contains("<note>segments="), "{exported}");
    assert!(exported.contains("<note>inline="), "{exported}");
    // An inline construct round-trips its head/body/brace as ph placeholders.
    assert!(
        exported.contains("dataRef=\"{ type: footnote |\""),
        "{exported}"
    );
    assert!(exported.contains("dataRef=\"}\""), "{exported}");
    assert!(exported.contains("A note."), "{exported}");
    // An interpolation is an opaque placeholder.
    assert!(
        exported.contains("dataRef=\"{ xref(#tab-1) }\""),
        "{exported}"
    );

    // Export -> import -> export is byte-identical and the text survives.
    let outcome = localization::import_xliff(&document, &exported).expect("the xliff imports");
    assert!(outcome.unresolved.is_empty(), "{:?}", outcome.unresolved);
    let reexported = localization::export_xliff(&outcome.document);
    assert_eq!(reexported, exported);
    let body = outcome
        .document
        .root
        .content
        .iter()
        .filter_map(|value| match value {
            selagraph::core::Value::Node(node) => {
                node.content.iter().find_map(|value| match value {
                    selagraph::core::Value::Text(text) => Some(text.clone()),
                    _ => None,
                })
            }
            _ => None,
        })
        .find(|text| text.contains("First sentence."))
        .expect("the body content is still a text value");
    assert!(body.contains("{ xref(#tab-1) }"), "{body}");
    assert!(body.contains("{ type: footnote | A note. }"), "{body}");
    assert!(body.contains("First sentence."), "{body}");
    assert!(body.contains("Second sentence"), "{body}");

    // Editing only a segment's target keeps the segment boundaries and the
    // inline placeholders.
    let edited = exported
        .lines()
        .map(|line| {
            if line.trim_start().starts_with("<target") && line.contains("A note.") {
                line.replacen("A note.", "Une note.", 1)
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    assert_ne!(edited, exported);
    let outcome = localization::import_xliff(&document, &edited).expect("the edited xliff imports");
    let reexported = localization::export_xliff(&outcome.document);
    assert!(reexported.contains("Une note."), "{reexported}");
    assert!(
        reexported.contains("dataRef=\"{ type: footnote |\""),
        "{reexported}"
    );
}

#[test]
fn mf2_escapes_inline_markup_and_the_guide_documents_it() {
    let document = selagraph::parser::parse(
        "~~ Scope\n\
         type: demo.section\n\
         id: s\n\
         title: { en: \"Read { type: footnote | A note. } now\" }\n\n\
         Body.\n",
    )
    .expect("the document parses");
    let bundle = localization::mf2_for_locale(&document, "en");
    assert!(
        bundle.contains("\\{ type: footnote | A note. \\}"),
        "{bundle}"
    );
    let guide = localization::localization_guide();
    for needle in ["segments=", "inline=", "dataRef", "inline markup", "ph id="] {
        assert!(
            guide.contains(needle),
            "the guide misses {needle}:\n{guide}"
        );
    }
}
