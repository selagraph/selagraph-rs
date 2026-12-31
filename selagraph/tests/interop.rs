//! Surface interoperability tests (Selagraph Extension 2, *Surfaces and
//! data*): AsciiDoc, Markdown and Pandoc JSON import; AsciiDoc and Markdown
//! projection; round-trip classes and loss reports.

use std::fs;
use std::path::PathBuf;

use selagraph::core::{Document, Node, Value};
use selagraph::interop::{convert, import_to_document, read_sel, round_trip, Surface};

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn samples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../testsuite/samples")
}

fn text_slot(node: &Node, slot: &str) -> Option<String> {
    match node.slots.get(slot) {
        Some(Value::Text(text)) => Some(text.clone()),
        _ => None,
    }
}

fn collect_nodes<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    for value in &node.content {
        if let Value::Node(child) = value {
            out.push(child);
            collect_nodes(child, out);
        }
    }
}

fn sections(node: &Node) -> Vec<&Node> {
    let mut all = Vec::new();
    collect_nodes(node, &mut all);
    all.into_iter()
        .filter(|node| node.slots.contains_key("depth"))
        .collect()
}

fn nodes_of_type<'a>(node: &'a Node, type_value: &str) -> Vec<&'a Node> {
    let mut all = Vec::new();
    collect_nodes(node, &mut all);
    all.into_iter()
        .filter(|node| node.type_value == type_value)
        .collect()
}

fn text_content(node: &Node) -> Vec<String> {
    node.content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn asciidoc_structure_subset_imports_as_a_model_fill_in_and_checks() {
    let source = fixture("structure.adoc");
    let output = convert(&source, Surface::AsciiDoc, Surface::Sel).expect("the import converts");
    let document = selagraph::parser::parse(&output.text).unwrap_or_else(|diagnostics| {
        panic!("the imported text parses: {diagnostics:?}\n{}", output.text)
    });
    assert_eq!(document.root.type_value, "iso-standard.document");
    assert_eq!(
        text_slot(&document.root, "title").as_deref(),
        Some("Sample standard")
    );
    assert!(selagraph::check::check(&document).is_empty());
    selagraph::eval::evaluate(&document)
        .unwrap_or_else(|diagnostics| panic!("the imported document evaluates: {diagnostics:?}"));

    let all = sections(&document.root);
    let types: Vec<&str> = all.iter().map(|node| node.type_value.as_str()).collect();
    for expected in [
        "iso-standard.section.foreword",
        "iso-standard.section.introduction",
        "iso-standard.section.scope",
        "iso-standard.section.clause",
        "iso-standard.section.normref",
        "iso-standard.section.bibliography",
    ] {
        assert!(
            types.contains(&expected),
            "{expected} missing from {types:?}"
        );
    }
    let foreword = all
        .iter()
        .find(|node| node.type_value == "iso-standard.section.foreword")
        .expect("foreword");
    assert_eq!(
        text_slot(foreword, "title-from").as_deref(),
        Some("iso-standard.foreword")
    );
    assert_eq!(text_slot(foreword, "title").as_deref(), Some("Foreword"));
    let specifications = all
        .iter()
        .find(|node| text_slot(node, "title").as_deref() == Some("Specifications"))
        .expect("Specifications clause");
    assert_eq!(specifications.id.as_deref(), Some("clause4"));

    let tables = nodes_of_type(&document.root, "table");
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].id.as_deref(), Some("table1"));
    assert_eq!(
        text_slot(tables[0], "title").as_deref(),
        Some("Maximum permissible mass fraction of defects")
    );
    assert_eq!(
        tables[0].slots.get("header-rows"),
        Some(&Value::Number(1.0))
    );
    assert_eq!(tables[0].content.len(), 3);

    let code = nodes_of_type(&document.root, "code");
    assert_eq!(code.len(), 3);
    let ruby = code
        .iter()
        .find(|node| text_slot(node, "surface").as_deref() == Some("ruby"))
        .expect("the ruby listing");
    assert_eq!(
        text_content(ruby),
        vec!["puts \"Hello, world.\"".to_string()]
    );

    let examples = nodes_of_type(&document.root, "example");
    assert_eq!(examples.len(), 1);
    assert_eq!(
        text_slot(examples[0], "title").as_deref(),
        Some("Example of a typed block")
    );

    let admonitions = nodes_of_type(&document.root, "admonition");
    assert_eq!(admonitions.len(), 2);
    assert!(admonitions
        .iter()
        .all(|node| text_slot(node, "kind").as_deref() == Some("note")));

    let quotes = nodes_of_type(&document.root, "quote");
    assert_eq!(quotes.len(), 2);
    assert_eq!(text_slot(quotes[0], "author").as_deref(), Some("ISO"));
    assert_eq!(
        quotes[0].slots.get("source"),
        Some(&Value::Reference("iso7301".to_string()))
    );

    let bibliography = nodes_of_type(&document.root, "relaton.bibliographic-item");
    assert_eq!(bibliography.len(), 3);
    assert!(bibliography
        .iter()
        .any(|node| node.id.as_deref() == Some("iso712")));

    assert!(output
        .text
        .contains("{ type: link, target: \"https://www.iso.org\" | ISO }"));
    assert!(output.text.contains("{ type: footnote |"));
    assert!(output.text.contains("{ xref(#table1) }"));
}

#[test]
fn markdown_imports_and_checks() {
    let source = fixture("sample.md");
    let output = convert(&source, Surface::Markdown, Surface::Sel).expect("the import converts");
    let document = selagraph::parser::parse(&output.text)
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:?}\n{}", output.text));
    assert_eq!(
        text_slot(&document.root, "title").as_deref(),
        Some("Sample guide")
    );
    assert!(selagraph::check::check(&document).is_empty());
    selagraph::eval::evaluate(&document)
        .unwrap_or_else(|diagnostics| panic!("the imported document evaluates: {diagnostics:?}"));

    let all = sections(&document.root);
    let scope = all
        .iter()
        .find(|node| node.type_value == "iso-standard.section.scope")
        .expect("Scope section");
    assert_eq!(scope.id.as_deref(), Some("scope"));
    assert_eq!(text_slot(scope, "title").as_deref(), Some("Scope"));
    assert_eq!(
        text_slot(scope, "title-from").as_deref(),
        Some("iso-standard.scope")
    );

    let tables = nodes_of_type(&document.root, "table");
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].content.len(), 3);

    let code = nodes_of_type(&document.root, "code");
    assert_eq!(code.len(), 1);
    assert_eq!(code[0].id.as_deref(), Some("sample"));
    assert_eq!(text_slot(code[0], "title").as_deref(), Some("Sample code"));
    assert_eq!(text_slot(code[0], "surface").as_deref(), Some("ruby"));

    let admonitions = nodes_of_type(&document.root, "admonition");
    assert_eq!(admonitions.len(), 1);
    assert_eq!(text_slot(admonitions[0], "kind").as_deref(), Some("note"));

    let figures = nodes_of_type(&document.root, "figure");
    assert_eq!(figures.len(), 1);
    assert_eq!(
        text_slot(figures[0], "path").as_deref(),
        Some("img/grain.png")
    );
    assert_eq!(text_slot(figures[0], "alt").as_deref(), Some("Rice grain"));

    let raw = nodes_of_type(&document.root, "raw");
    assert_eq!(raw.len(), 1);
    assert_eq!(text_slot(raw[0], "target").as_deref(), Some("html"));

    assert!(output
        .text
        .contains("{ xref(#scope, locality: \"clause 1\") }"));
    assert!(output
        .text
        .contains("{ type: footnote | A note on the sample. }"));
    assert!(output
        .text
        .contains("{ type: math.formula, surface: asciimath | t_90 }"));
    assert!(output
        .text
        .contains("{ type: link, target: \"https://www.iso.org\" | ISO }"));
    // The lists are read as list items (their text is the graph's content).
    assert!(output.text.contains("- first item"));
    assert!(output.text.contains("1. first step"));
    assert!(output
        .losses
        .iter()
        .any(|loss| loss.reason.contains("GFM table")));
}

#[test]
fn pandoc_json_imports_and_checks() {
    let source = fixture("sample.pandoc.json");
    let output = convert(&source, Surface::PandocJson, Surface::Sel).expect("the import converts");
    let document = selagraph::parser::parse(&output.text)
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:?}\n{}", output.text));
    assert_eq!(
        text_slot(&document.root, "title").as_deref(),
        Some("Sample pandoc document")
    );
    assert!(selagraph::check::check(&document).is_empty());
    selagraph::eval::evaluate(&document)
        .unwrap_or_else(|diagnostics| panic!("the imported document evaluates: {diagnostics:?}"));
    let all = sections(&document.root);
    assert!(all
        .iter()
        .any(|node| node.type_value == "iso-standard.section.scope"));
    let code = nodes_of_type(&document.root, "code");
    assert_eq!(code.len(), 1);
    assert_eq!(code[0].id.as_deref(), Some("sample"));
    assert_eq!(text_slot(code[0], "surface").as_deref(), Some("ruby"));
    let quotes = nodes_of_type(&document.root, "quote");
    assert_eq!(quotes.len(), 1);
    let tables = nodes_of_type(&document.root, "table");
    assert_eq!(tables.len(), 1);
    assert!(output.text.contains("- one"));
    assert!(output.text.contains("- two"));
    assert!(output
        .text
        .contains("{ type: link, target: \"https://www.iso.org\" | ISO }"));
}

#[test]
fn the_samples_round_trip_with_a_loss_report_naming_every_difference() {
    let dir = samples_dir();
    let entries = fs::read_dir(&dir).unwrap_or_else(|error| {
        panic!(
            "{}: {error} — is the testsuite submodule checked out?",
            dir.display()
        )
    });
    let mut count = 0usize;
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path
            .extension()
            .map(|extension| extension != "sel")
            .unwrap_or(true)
        {
            continue;
        }
        count += 1;
        let source = fs::read_to_string(&path).expect("the sample reads");
        let document = selagraph::parser::parse_with_base(&source, Some(&dir))
            .unwrap_or_else(|diagnostics| panic!("{}: {diagnostics:?}", path.display()));
        for surface in [Surface::AsciiDoc, Surface::Markdown] {
            let report = round_trip(&document, surface)
                .unwrap_or_else(|diagnostics| panic!("{}: {diagnostics:?}", path.display()));
            assert!(
                !report.text.is_empty(),
                "{}: an empty {} projection",
                path.display(),
                surface.name()
            );
            for difference in &report.differences {
                assert!(
                    report.losses.iter().any(|loss| loss.path == *difference),
                    "{}: the {} loss report does not name the difference `{difference}`",
                    path.display(),
                    surface.name()
                );
            }
        }
    }
    assert_eq!(
        count, 22,
        "the sample corpus (21 syntax-v2 samples and the reference document rice.sel) has 22 documents"
    );
}

fn assert_sections_losslessly_preserved(original: &Document, back: &Document, surface: Surface) {
    let left = sections(&original.root);
    let right = sections(&back.root);
    for node in &left {
        let depth = match node.slots.get("depth") {
            Some(Value::Number(number)) => *number,
            _ => panic!("a section has a depth"),
        };
        let title = text_slot(node, "title").unwrap_or_default();
        let found = right.iter().any(|candidate| {
            candidate.slots.get("depth") == Some(&Value::Number(depth))
                && text_slot(candidate, "title").as_deref() == Some(title.as_str())
        });
        assert!(
            found,
            "the section `{title}` (depth {depth}) is missing after the {} round trip",
            surface.name()
        );
    }
}

#[test]
fn the_rice_slice_round_trips_through_markdown_with_a_loss_report() {
    let source = fixture("rice-slice.sel");
    let (document, diagnostics) = read_sel(&source, None).expect("the slice parses");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let report = round_trip(&document, Surface::Markdown).expect("the round trip runs");
    assert!(
        !report.differences.is_empty(),
        "the lossy constructs (table metadata, bibliography) are reported"
    );
    for difference in &report.differences {
        assert!(
            report.losses.iter().any(|loss| loss.path == *difference),
            "the loss report does not name the difference `{difference}`"
        );
    }
    let (back, _) =
        import_to_document(&report.text, Surface::Markdown).expect("the text reads back");
    assert_sections_losslessly_preserved(&document, &back, Surface::Markdown);

    // The scope section, its id and its delegated title survive the round trip.
    let left_sections = sections(&document.root);
    let right_sections = sections(&back.root);
    let scope = left_sections
        .iter()
        .find(|node| text_slot(node, "title").as_deref() == Some("Scope"))
        .expect("Scope section");
    let back_scope = right_sections
        .iter()
        .find(|node| text_slot(node, "title").as_deref() == Some("Scope"))
        .expect("Scope section after the round trip");
    assert_eq!(back_scope.id, scope.id);
    assert_eq!(back_scope.type_value, scope.type_value);
    assert_eq!(
        text_slot(back_scope, "title-from"),
        text_slot(scope, "title-from")
    );

    // The clause's paragraph (with an xref, a footnote and a formula) is equal.
    let clause = left_sections
        .iter()
        .find(|node| text_slot(node, "title").as_deref() == Some("Specifications"))
        .expect("Specifications clause");
    let back_clause = right_sections
        .iter()
        .find(|node| text_slot(node, "title").as_deref() == Some("Specifications"))
        .expect("Specifications clause after the round trip");
    let paragraph = text_content(clause)
        .into_iter()
        .find(|text| text.contains("xref(#iso712)"))
        .expect("the clause paragraph with the xref");
    assert!(
        text_content(back_clause).contains(&paragraph),
        "the clause paragraph changed:\n{paragraph}\n{:?}",
        text_content(back_clause)
    );

    // The admonition (GitHub alert) and the code block (fence attributes) are equal.
    let left_admonition = nodes_of_type(&document.root, "admonition")
        .into_iter()
        .next()
        .expect("an admonition");
    let right_admonition = nodes_of_type(&back.root, "admonition")
        .into_iter()
        .next()
        .expect("an admonition after the round trip");
    assert_eq!(left_admonition.slots, right_admonition.slots);
    assert_eq!(left_admonition.content, right_admonition.content);

    let left_code = nodes_of_type(&document.root, "code")
        .into_iter()
        .next()
        .expect("a code block");
    let right_code = nodes_of_type(&back.root, "code")
        .into_iter()
        .next()
        .expect("a code block after the round trip");
    assert_eq!(left_code.id, right_code.id);
    assert_eq!(left_code.slots, right_code.slots);
    assert_eq!(left_code.content, right_code.content);

    // The figure carries its path, alternative text and title.
    let left_figure = nodes_of_type(&document.root, "figure")
        .into_iter()
        .next()
        .expect("a figure");
    let right_figure = nodes_of_type(&back.root, "figure")
        .into_iter()
        .next()
        .expect("a figure after the round trip");
    assert_eq!(left_figure.slots, right_figure.slots);
}

#[test]
fn the_rice_slice_round_trips_through_asciidoc_with_a_loss_report() {
    let source = fixture("rice-slice.sel");
    let (document, _) = read_sel(&source, None).expect("the slice parses");
    let report = round_trip(&document, Surface::AsciiDoc).expect("the round trip runs");
    for difference in &report.differences {
        assert!(
            report.losses.iter().any(|loss| loss.path == *difference),
            "the loss report does not name the difference `{difference}`"
        );
    }
    let (back, _) =
        import_to_document(&report.text, Surface::AsciiDoc).expect("the text reads back");
    assert_sections_losslessly_preserved(&document, &back, Surface::AsciiDoc);
    // The AsciiDoc surface carries the code block's surface and content.
    let code = nodes_of_type(&back.root, "code");
    assert_eq!(code.len(), 1);
    assert_eq!(text_slot(code[0], "surface").as_deref(), Some("ruby"));
    assert_eq!(
        text_content(code[0]),
        vec!["puts \"Hello, world.\"".to_string()]
    );
    // The admonition is carried as `[NOTE]`.
    assert!(report.text.contains("[NOTE]"));
    assert!(report.text.contains("footnote:["));
    assert!(report.text.contains("stem:[t_90]"));
}

#[test]
fn the_rice_document_round_trips_through_markdown_when_present() {
    let Some(path) = std::env::var_os("SELAGRAPH_RICE_SEL") else {
        return;
    };
    let path = PathBuf::from(path);
    let source = fs::read_to_string(&path).expect("the rice document reads");
    let (document, _) = read_sel(&source, path.parent()).expect("rice.sel parses");
    let report = round_trip(&document, Surface::Markdown).expect("the round trip runs");
    for difference in &report.differences {
        assert!(
            report.losses.iter().any(|loss| loss.path == *difference),
            "the loss report does not name the difference `{difference}`"
        );
    }
    let (back, _) =
        import_to_document(&report.text, Surface::Markdown).expect("the markdown reads back");
    assert_sections_losslessly_preserved(&document, &back, Surface::Markdown);
    // Every section heading survives in order with its title and depth, and
    // every plain paragraph (no inline constructs) survives in its section.
    let left = sections(&document.root);
    let right = sections(&back.root);
    assert_eq!(
        left.len(),
        right.len(),
        "the Markdown round trip changed the number of sections"
    );
    let mut checked = 0usize;
    for (node, candidate) in left.iter().zip(right.iter()) {
        assert_eq!(node.slots.get("depth"), candidate.slots.get("depth"));
        let title = text_slot(node, "title").unwrap_or_default();
        assert_eq!(text_slot(candidate, "title"), Some(title.clone()));
        let back_texts = text_content(candidate);
        for text in text_content(node) {
            if text.contains('{') || text.contains('`') || text.contains("**") || text.contains('_')
            {
                continue;
            }
            assert!(
                back_texts.contains(&text),
                "the paragraph `{text}` is missing from `{title}` after the Markdown round trip"
            );
            checked += 1;
        }
    }
    assert!(
        checked > 20,
        "the rice document has plain paragraphs ({checked})"
    );
    // The code block survives with its identifier, title and surface.
    let left_code = nodes_of_type(&document.root, "code");
    let right_code = nodes_of_type(&back.root, "code");
    assert_eq!(left_code.len(), right_code.len());
    for node in &left_code {
        let title = text_slot(node, "title").unwrap_or_default();
        let found = right_code.iter().any(|candidate| {
            candidate.id == node.id
                && text_slot(candidate, "title") == Some(title.clone())
                && text_slot(candidate, "surface") == text_slot(node, "surface")
                && content_string(candidate) == content_string(node)
        });
        assert!(found, "the code block `{title}` changed");
    }
    // The admonitions survive as alerts with the same kind and content.
    let left_admonitions = nodes_of_type(&document.root, "admonition");
    let right_admonitions = nodes_of_type(&back.root, "admonition");
    assert_eq!(left_admonitions.len(), right_admonitions.len());
    for (left, right) in left_admonitions.iter().zip(right_admonitions.iter()) {
        assert_eq!(left.slots, right.slots);
        assert_eq!(left.content, right.content);
    }
}

fn content_string(node: &Node) -> String {
    text_content(node).join("\n")
}

#[test]
fn a_lossless_markdown_document_round_trips_losslessly() {
    let source = "# Sample\n\n## Scope {#scope}\n\nA paragraph.\n\n```ruby\nputs 1\n```\n";
    let (document, _) = import_to_document(source, Surface::Markdown).expect("the import reads");
    let report = round_trip(&document, Surface::Markdown).expect("the round trip runs");
    assert!(report.differences.is_empty(), "{:?}", report.differences);
    assert!(report.losses.is_empty(), "{:?}", report.losses);
    assert_eq!(
        report.class,
        selagraph::interop::RoundTripClass::Lossless,
        "headings, paragraphs and code are the declared lossless Markdown constructs"
    );
}

#[test]
fn markdown_declares_its_lossy_and_normalized_constructs() {
    let source = "####### Deep heading\n\n<div class=\"x\">raw</div>\n";
    let output = convert(source, Surface::Markdown, Surface::Sel).expect("the import converts");
    assert!(
        output
            .losses
            .iter()
            .any(|loss| loss.reason.contains("beyond six")),
        "{:?}",
        output.losses
    );
    let document = selagraph::parser::parse(&output.text).expect("the imported text parses");
    let sections = sections(&document.root);
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].slots.get("depth"), Some(&Value::Number(6.0)));
    let raw = nodes_of_type(&document.root, "raw");
    assert_eq!(raw.len(), 1);
    assert_eq!(text_slot(raw[0], "target").as_deref(), Some("html"));
    assert_eq!(
        text_content(raw[0]),
        vec!["<div class=\"x\">raw</div>".to_string()]
    );
}

#[test]
fn asciidoc_roles_are_lossy_and_name_the_role_and_text() {
    let source = "== Scope\n\nA [.lead]#formatted# word.\n";
    let output = convert(source, Surface::AsciiDoc, Surface::Sel).expect("the import converts");
    assert!(
        output.losses.iter().any(|loss| {
            loss.reason.contains("inline formatting role")
                && loss.reason.contains("lead")
                && loss.reason.contains("formatted")
        }),
        "{:?}",
        output.losses
    );
    assert!(output.text.contains("A formatted word."));
}

#[test]
fn rst_imports_and_checks() {
    let source = "\
Sample guide
============

.. _scope:

Scope
-----

This document specifies **minimum requirements** and *test methods* for ``rice``.

* first item
* second item

#. first step
#. second step

See :ref:`scope`, `ISO <https://www.iso.org>`_ and [1]_.

.. [1] A note on the sample.

.. code-block:: ruby
   :caption: Sample code

   puts \"Hello, world.\"

.. note::

   The sample is drawn from the consignment.

.. list-table:: Maximum permissible mass fraction
   :header-rows: 1

   * - Defect
     - Maximum
   * - Extraneous matter
     - 1,0

Figure below.

.. figure:: img/grain.png
   :alt: Rice grain

   Rice grain
";
    let output = convert(source, Surface::Rst, Surface::Sel).expect("the import converts");
    let document = selagraph::parser::parse(&output.text)
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:?}\n{}", output.text));
    assert_eq!(document.root.type_value, "iso-standard.document");
    assert_eq!(
        text_slot(&document.root, "title").as_deref(),
        Some("Sample guide")
    );
    assert!(selagraph::check::check(&document).is_empty());
    selagraph::eval::evaluate(&document)
        .unwrap_or_else(|diagnostics| panic!("the imported document evaluates: {diagnostics:?}"));

    let all = sections(&document.root);
    let scope = all
        .iter()
        .find(|node| node.type_value == "iso-standard.section.scope")
        .expect("Scope section");
    assert_eq!(scope.id.as_deref(), Some("scope"));
    assert_eq!(
        text_slot(scope, "title-from").as_deref(),
        Some("iso-standard.scope")
    );

    let tables = nodes_of_type(&document.root, "table");
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].content.len(), 2);
    assert_eq!(
        text_slot(tables[0], "title").as_deref(),
        Some("Maximum permissible mass fraction")
    );

    let code = nodes_of_type(&document.root, "code");
    assert_eq!(code.len(), 1);
    assert_eq!(text_slot(code[0], "title").as_deref(), Some("Sample code"));
    assert_eq!(text_slot(code[0], "surface").as_deref(), Some("ruby"));
    assert_eq!(
        text_content(code[0]),
        vec!["puts \"Hello, world.\"".to_string()]
    );

    let admonitions = nodes_of_type(&document.root, "admonition");
    assert_eq!(admonitions.len(), 1);
    assert_eq!(text_slot(admonitions[0], "kind").as_deref(), Some("note"));

    let figures = nodes_of_type(&document.root, "figure");
    assert_eq!(figures.len(), 1);
    assert_eq!(
        text_slot(figures[0], "path").as_deref(),
        Some("img/grain.png")
    );
    assert_eq!(text_slot(figures[0], "alt").as_deref(), Some("Rice grain"));

    assert!(output.text.contains("{ xref(#scope) }"));
    assert!(output
        .text
        .contains("{ type: link, target: \"https://www.iso.org\" | ISO }"));
    assert!(output
        .text
        .contains("{ type: footnote | A note on the sample. }"));
    assert!(output.text.contains("- first item"));
    assert!(output.text.contains("1. first step"));
}

#[test]
fn rst_declares_its_lossy_interpreted_roles() {
    let source = "Scope\n=====\n\nSee :custom:`text` here.\n";
    let output = convert(source, Surface::Rst, Surface::Sel).expect("the import converts");
    assert!(
        output.losses.iter().any(|loss| {
            loss.reason.contains("interpreted text role")
                && loss.reason.contains("custom")
                && loss.reason.contains("text")
        }),
        "{:?}",
        output.losses
    );
    assert!(output.text.contains("See text here."), "{}", output.text);
    let classes = selagraph::interop::round_trip_classes();
    assert!(classes.iter().any(|entry| entry.surface == Surface::Rst
        && entry.class == selagraph::interop::RoundTripClass::Lossless));
    assert!(classes.iter().any(|entry| entry.surface == Surface::Rst
        && entry.class == selagraph::interop::RoundTripClass::Lossy
        && entry.construct.contains("interpreted text roles")));
}

#[test]
fn a_malformed_rst_text_is_sg_surface_001() {
    let source = "A heading\n---\n\nBody.\n";
    let errors = convert(source, Surface::Rst, Surface::Sel).expect_err("the underline is short");
    assert_eq!(errors[0].code, "SG-Surface-001", "{errors:?}");
    assert!(errors[0].message.contains("underline"), "{:?}", errors[0]);
    assert!(errors[0].span.is_some());
}

#[test]
fn a_lossless_rst_document_round_trips_losslessly() {
    let source = "\
Sample
======

.. _scope:

Scope
-----

A paragraph.

.. code-block:: ruby

   puts 1

.. note::

   Take care.
";
    let (document, _) = import_to_document(source, Surface::Rst).expect("the import reads");
    let report = round_trip(&document, Surface::Rst).expect("the round trip runs");
    assert!(report.differences.is_empty(), "{:?}", report.differences);
    assert!(report.losses.is_empty(), "{:?}", report.losses);
    assert_eq!(
        report.class,
        selagraph::interop::RoundTripClass::Lossless,
        "directives with a model construct are the declared lossless RST class:\n{}",
        report.text
    );
}

#[test]
fn the_rice_slice_round_trips_through_rst_with_a_loss_report() {
    let source = fixture("rice-slice.sel");
    let (document, _) = read_sel(&source, None).expect("the slice parses");
    let report = round_trip(&document, Surface::Rst).expect("the round trip runs");
    for difference in &report.differences {
        assert!(
            report.losses.iter().any(|loss| loss.path == *difference),
            "the loss report does not name the difference `{difference}`"
        );
    }
    let (back, _) = import_to_document(&report.text, Surface::Rst).expect("the text reads back");
    assert_sections_losslessly_preserved(&document, &back, Surface::Rst);
}

#[test]
fn cham_imports_and_checks() {
    let source = "~~ 論語\ntype: cham.piece\nid: xue-er\n\n子曰{1}學{/1}而時習之，不亦說乎。\n\n{1|pron|學而|xué ér}\n{1|meaning|學習}\n";
    let output = convert(source, Surface::Cham, Surface::Sel).expect("the import converts");
    assert!(output.text.starts_with("use cham"), "{}", output.text);
    let document = selagraph::parser::parse(&output.text)
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:?}\n{}", output.text));
    assert!(selagraph::check::check(&document).is_empty());
    selagraph::eval::evaluate(&document)
        .unwrap_or_else(|diagnostics| panic!("the imported document evaluates: {diagnostics:?}"));
    let pieces = nodes_of_type(&document.root, "cham.piece");
    assert_eq!(pieces.len(), 1);
    assert_eq!(pieces[0].id.as_deref(), Some("xue-er"));
    let markers = selagraph::annotation::markers(&document);
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].text, "學");
    let annotations = selagraph::annotation::annotations(&document);
    assert_eq!(annotations.len(), 2);
    assert_eq!(annotations[0].kind, "pron");
}

#[test]
fn a_malformed_cham_text_is_sg_surface_001() {
    let unclosed = "子曰{1}學而時習之\n";
    let errors =
        convert(unclosed, Surface::Cham, Surface::Sel).expect_err("the marker is unclosed");
    assert_eq!(errors[0].code, "SG-Surface-001", "{errors:?}");
    let malformed = "子曰{1|}學\n";
    let errors =
        convert(malformed, Surface::Cham, Surface::Sel).expect_err("the entry is malformed");
    assert_eq!(errors[0].code, "SG-Surface-001", "{errors:?}");
}

#[test]
fn a_cham_document_round_trips_through_its_surface() {
    let source = "use cham\n\n~~ 論語\ntype: cham.piece\nid: xue-er\n\n子曰{1}學{/1}而時習之，不亦說乎。\n\n{1|pron|學而|xué ér}\n{1|meaning|學習}\n";
    let (document, _) = import_to_document(source, Surface::Cham).expect("the import reads");
    let report = round_trip(&document, Surface::Cham).expect("the round trip runs");
    assert!(
        report.differences.is_empty(),
        "{:?}\n{}",
        report.differences,
        report.text
    );
    assert!(report.losses.is_empty(), "{:?}", report.losses);
}

#[test]
fn surfaces_are_detected_by_file_extension() {
    use std::path::Path;
    assert_eq!(Surface::from_extension("sel"), Some(Surface::Sel));
    assert_eq!(Surface::from_extension(".adoc"), Some(Surface::AsciiDoc));
    assert_eq!(Surface::from_extension("md"), Some(Surface::Markdown));
    assert_eq!(Surface::from_extension("RST"), Some(Surface::Rst));
    assert_eq!(Surface::from_extension("cham"), Some(Surface::Cham));
    assert_eq!(Surface::from_extension("txt"), None);
    assert_eq!(
        Surface::from_path(Path::new("guide.rst")),
        Some(Surface::Rst)
    );
    assert_eq!(
        Surface::from_path(Path::new("analects.cham")),
        Some(Surface::Cham)
    );
    assert_eq!(Surface::parse_name("restructuredtext"), Some(Surface::Rst));
}

#[test]
fn asciidoc_and_restructuredtext_includes_convert_to_native_includes() {
    let asciidoc = "= Guide\n\ninclude::chapter.adoc[]\n";
    let output = convert(asciidoc, Surface::AsciiDoc, Surface::Sel).expect("the import converts");
    assert!(
        output.text.contains("include \"chapter.adoc\""),
        "{}",
        output.text
    );

    let rst = "Sample\n======\n\n.. include:: chapter.rst\n";
    let output = convert(rst, Surface::Rst, Surface::Sel).expect("the import converts");
    assert!(
        output.text.contains("include \"chapter.rst\""),
        "{}",
        output.text
    );
}

#[test]
fn native_includes_project_to_asciidoc_and_restructuredtext() {
    let source = "~~ Scope\ntype: iso-standard.section.scope\n\ninclude \"chapter.adoc\"\n";
    let (document, _) = read_sel(source, None).expect("the document reads");
    let asciidoc =
        selagraph::interop::project_surface(&document, Surface::AsciiDoc).expect("projects");
    assert!(
        asciidoc.text.contains("include::chapter.adoc[]"),
        "{}",
        asciidoc.text
    );
    let rst = selagraph::interop::project_surface(&document, Surface::Rst).expect("projects");
    assert!(
        rst.text.contains(".. include:: chapter.adoc"),
        "{}",
        rst.text
    );
}

#[test]
fn a_malformed_restructuredtext_directive_is_sg_surface_001() {
    let errors = convert(".. image::\n", Surface::Rst, Surface::Sel)
        .expect_err("the image directive names no path");
    assert_eq!(errors[0].code, "SG-Surface-001", "{errors:?}");
    assert!(errors[0].span.is_some());
}

#[test]
fn cham_hierarchy_blocks_import_and_validate_their_markers() {
    let source = "{\ntype: cham.book\nid: analects\ntitle: 論語\n\n{\ntype: cham.piece\nid: xue-er\ntitle: 學而\n\n{\ntype: cham.part\nid: xue-er-1\n\n子曰{1}學{/1}而時習之。\n}\n}\n}\n";
    let output = convert(source, Surface::Cham, Surface::Sel).expect("the import converts");
    let document = selagraph::parser::parse(&output.text)
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:?}\n{}", output.text));
    assert!(selagraph::check::check(&document).is_empty());
    assert_eq!(nodes_of_type(&document.root, "cham.book").len(), 1);
    assert_eq!(nodes_of_type(&document.root, "cham.piece").len(), 1);
    assert_eq!(nodes_of_type(&document.root, "cham.part").len(), 1);
    let markers = selagraph::annotation::markers(&document);
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].text, "學");

    let malformed = "{\ntype: cham.book\n\n子曰{1|}學\n}\n";
    let errors = convert(malformed, Surface::Cham, Surface::Sel)
        .expect_err("the entry inside the block is malformed");
    assert_eq!(errors[0].code, "SG-Surface-001", "{errors:?}");
}
