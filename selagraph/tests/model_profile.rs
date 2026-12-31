//! End-to-end tests of the document-profile application semantics: the
//! declarations a `.selm` model profile carries beyond projections and regions
//! (role, content model, `fn`, `template`, `view`, `assert`, `surface`,
//! `config`, `meta` and `shorthand`) are applied to the documents that import
//! the model.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use selagraph::core::{Document, Value};
use selagraph::eval::templates::Templates;
use selagraph::{check, eval, inline, parser, projections, schema};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct TempModel {
    dir: PathBuf,
}

impl TempModel {
    fn new(model: &str) -> Self {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("selagraph-profile-{}-{unique}", std::process::id()));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the models directory is created");
        std::fs::write(models.join("m.selm"), model).expect("the model file is written");
        TempModel { dir }
    }

    fn base(&self) -> &Path {
        &self.dir
    }

    fn parse(&self, document: &str) -> Result<Document, Vec<selagraph::Diagnostic>> {
        parser::parse_with_base(document, Some(self.base()))
    }
}

impl Drop for TempModel {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

const MODEL: &str = r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  class Scope {
    attribute title, String
  }
  class Note {
    attribute text, String
  }
  class Other {
    attribute text, String
  }
  class Sample {
    attribute mass, Quantity
    attribute moisture, Quantity
  }
  class Entry {
    attribute mass, Quantity
  }
  class Formula {
    attribute surface, String
  }
  class Underline {
    attribute text, String
  }
}

region m.scope.title {
  title: {
    en: "Scope"
    fr: "Domaine d'application"
  }
}

profile m {
  class Scope {
    role: section
    content: {
      requires: [title, statement]
      allows: [note]
      title: region(m.scope.title)
    }
  }
  class Sample {
    role: block
  }
  class Underline {
    role: inline
  }

  fn m.fn.percent(mass: quantity) -> quantity {
    convert(mass * 100, to: "%")
  }
  fn m.fn.twice(n: number) -> number {
    n * 2
  }

  template m-entry(s: Sample) -> Entry {
    mass: s.mass
  }
  template m-note(s: Sample, label: string = "note") -> Note {
    text: label
  }

  view Sample {
    show: html
  }

  assert: "count(modules.loaded) > 0"

  surface asciimath {
    parse: asciimath-parse
    render: asciimath-render
  }

  config {
    section.refsig: { default: "Clause" }
    table.caption: { default: "Table" }
  }

  meta {
    language: string
    revdate: date
  }

  shorthand strong: "**"
  shorthand mark: "^^"
}
"#;

fn codes(diagnostics: &[selagraph::Diagnostic]) -> Vec<&str> {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect()
}

fn import() -> String {
    "use m from \"models/m.selm\"\n".to_string()
}

#[test]
fn a_role_fits_the_construct_and_a_mismatched_role_is_sg_type_008() {
    let model = TempModel::new(MODEL);
    let valid = format!("{}~~\ntype: m.scope\n\nA statement.\n", import());
    assert!(model.parse(&valid).is_ok());

    let heading_block_class = format!("{}~~\ntype: m.sample\n\nBody.\n", import());
    let error = model
        .parse(&heading_block_class)
        .expect_err("a block class cannot type a heading");
    assert!(codes(&error).contains(&"SG-Type-008"), "{error:?}");

    let block_section_class = format!(
        "{}~~\ntype: m.scope\n\nBody.\n\n{{\ntype: m.sample\nid: s1\nmass: 2.5 µg\n}}\n",
        import()
    );
    // The scope itself is valid; a block typed by a section class is not.
    let error = model
        .parse(&format!("{}{{\ntype: m.scope\n\nBody.\n}}\n", import()))
        .expect_err("a section class cannot type a block");
    assert!(codes(&error).contains(&"SG-Type-008"), "{error:?}");
    let _ = block_section_class;
}

#[test]
fn the_content_model_reports_a_missing_required_child_and_a_disallowed_child() {
    let model = TempModel::new(MODEL);
    let valid = format!(
        "{}~~\ntype: m.scope\n\nThe scope statement.\n\n{{\ntype: note\n\nA note.\n}}\n",
        import()
    );
    assert!(model.parse(&valid).is_ok());

    let missing = format!("{}~~\ntype: m.scope\n", import());
    let error = model
        .parse(&missing)
        .expect_err("the statement is required");
    assert!(codes(&error).contains(&"SG-Type-007"), "{error:?}");
    assert!(error
        .iter()
        .any(|diagnostic| diagnostic.slot.as_deref() == Some("statement")));

    let disallowed = format!(
        "{}~~\ntype: m.scope\n\nThe scope statement.\n\n{{\ntype: m.other\n\nAn other child.\n}}\n",
        import()
    );
    let error = model
        .parse(&disallowed)
        .expect_err("m.other is not allowed in the scope content");
    assert!(codes(&error).contains(&"SG-Type-006"), "{error:?}");
}

#[test]
fn the_title_region_supplies_a_missing_title_for_the_content_model() {
    let model = TempModel::new(MODEL);
    let document = model
        .parse(&format!("{}~~\ntype: m.scope\n\nA statement.\n", import()))
        .expect("the title region fills the required title");
    let section = document
        .root
        .content
        .iter()
        .find_map(|value| match value {
            Value::Node(node) if node.type_value == "m.scope" => Some(node),
            _ => None,
        })
        .expect("the scope is in the graph");
    assert_eq!(
        section.slots.get("title"),
        Some(&Value::Text("Scope".into()))
    );
}

#[test]
fn an_inline_role_accepts_its_construct_and_rejects_a_block_class() {
    let model = TempModel::new(MODEL);
    let valid = format!("{}The {{ type: m.underline | word }} remains.\n", import());
    let document = model.parse(&valid).expect("the inline construct parses");
    assert!(inline::inlines(&document)
        .iter()
        .any(|inline| inline.type_value == "m.underline"));

    let invalid = format!("{}The {{ type: m.sample | word }} remains.\n", import());
    let error = model
        .parse(&invalid)
        .expect_err("a block class cannot type an inline construct");
    assert!(codes(&error).contains(&"SG-Type-008"), "{error:?}");
}

#[test]
fn model_functions_are_callable_and_checked() {
    let model = TempModel::new(MODEL);
    let document = model.parse(&import()).expect("the model imports");
    let percent = eval::evaluate_expression(&document, "m.fn.percent(15 %)")
        .expect("the model function evaluates");
    assert_eq!(
        percent,
        Value::Quantity(selagraph::Quantity::new(1500.0, "%").with_significant_figures(2))
    );
    let twice = eval::evaluate_expression(&document, "m.fn.twice(4)")
        .expect("the number function evaluates");
    assert_eq!(twice, Value::Number(8.0));

    let wrong_type = model
        .parse(&format!("{}let x = m.fn.twice(\"x\")\n", import()))
        .expect("the document parses");
    let diagnostics = check::check(&wrong_type);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Type-011"),
        "{diagnostics:?}"
    );

    let wrong_arity = eval::evaluate_expression(&document, "m.fn.twice()")
        .expect_err("the missing argument is a diagnostic");
    assert_eq!(wrong_arity[0].code, "SG-Type-011");
}

#[test]
fn a_model_function_body_is_pure() {
    let model = TempModel::new(&MODEL.replace(
        "fn m.fn.twice(n: number) -> number {\n    n * 2\n  }",
        "fn m.fn.twice(n: number) -> number {\n    count(sections) * n\n  }",
    ));
    let document = model.parse(&import()).expect("the model imports");
    let error = eval::evaluate_expression(&document, "m.fn.twice(2)")
        .expect_err("a pure function cannot read the document");
    assert_eq!(error[0].code, "SG-Eval-005", "{error:?}");
}

#[test]
fn model_templates_construct_nodes_and_take_defaults() {
    let model = TempModel::new(MODEL);
    let document = model
        .parse(&format!(
            "{}{{\ntype: m.sample\nid: s1\nmass: 2.5 µg\n}}\n",
            import()
        ))
        .expect("the document parses");
    let entry =
        eval::evaluate_expression(&document, "m-entry(#s1)").expect("the model template evaluates");
    let Value::Node(entry) = entry else {
        panic!("expected a node, got {entry:?}");
    };
    assert_eq!(entry.type_value, "m.entry");
    assert_eq!(
        entry.slots.get("mass"),
        Some(&Value::Text("2.5 µg".into())),
        "{entry:?}"
    );

    let note = eval::evaluate_expression(&document, "m-note(#s1)")
        .expect("the model template default evaluates");
    let Value::Node(note) = note else {
        panic!("expected a node, got {note:?}");
    };
    assert_eq!(note.type_value, "m.note");
    assert_eq!(note.slots.get("text"), Some(&Value::Text("note".into())));
    assert!(
        check::check(&document).is_empty(),
        "{:?}",
        check::check(&document)
    );
}

#[test]
fn model_views_are_the_default_view_of_their_type() {
    let model = TempModel::new(MODEL);
    let document = model.parse(&import()).expect("the model imports");
    let templates = Templates::from_document(&document);
    let view = templates
        .view("m.sample")
        .expect("the model view is registered");
    assert_eq!(view.show, "html");
    // The model view applies when projecting to another target.
    let with_sample = model
        .parse(&format!(
            "{}{{\ntype: m.sample\nid: s1\nmass: 2.5 µg\n}}\n\n{{\ntype: m.sample\nid: s2\nmass: 3 µg\n}}\n",
            import()
        ))
        .expect("the document parses");
    let projected = projections::project(&with_sample, "text")
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .expect("the text projection succeeds");
    assert!(
        projected.contains("<!DOCTYPE html>") || projected.contains("<html"),
        "{projected}"
    );
}

#[test]
fn model_assertions_hold_in_their_importing_documents() {
    let model = TempModel::new(MODEL);
    let document = model
        .parse(&format!("{}~~\ntype: m.scope\n\nA statement.\n", import()))
        .expect("the document parses");
    assert!(eval::evaluate(&document).is_ok());

    let failing = TempModel::new(&MODEL.replace(
        "assert: \"count(modules.loaded) > 0\"",
        "assert: \"count(sections) == 0\"",
    ));
    let document = failing
        .parse(&format!("{}~~\ntype: m.scope\n\nA statement.\n", import()))
        .expect("the document parses");
    let error = eval::evaluate(&document).expect_err("the model assertion fails");
    assert_eq!(error[0].code, "SG-Eval-002", "{error:?}");
}

#[test]
fn surface_declarations_resolve_on_model_nodes() {
    let model = TempModel::new(MODEL);
    let valid = format!(
        "{}{{\ntype: m.formula\nsurface: asciimath\n\nx = 1\n}}\n",
        import()
    );
    assert!(model.parse(&valid).is_ok());
    let invalid = format!(
        "{}{{\ntype: m.formula\nsurface: latex\n\nx = 1\n}}\n",
        import()
    );
    let error = model
        .parse(&invalid)
        .expect_err("latex is not a surface the model declares");
    assert!(codes(&error).contains(&"SG-Unresolved-008"), "{error:?}");
}

#[test]
fn module_configuration_validates_and_resolves_defaults() {
    let model = TempModel::new(MODEL);
    let document = model
        .parse(&format!("{}m {{\n  section.refsig: Clause\n}}\n", import()))
        .expect("the declared configuration option parses");
    let resolved = document.vocabulary.resolve_module_config(&document, "m");
    assert_eq!(
        resolved.get("section.refsig"),
        Some(&Value::Text("Clause".into()))
    );
    assert_eq!(
        resolved.get("table.caption"),
        Some(&Value::Text("Table".into()))
    );

    let unknown = model
        .parse(&format!("{}m {{\n  bogus.option: x\n}}\n", import()))
        .expect_err("an option the module does not declare is a diagnostic");
    assert!(
        codes(&unknown).contains(&"SG-Unresolved-012"),
        "{unknown:?}"
    );
}

#[test]
fn metadata_nodes_are_checked_against_the_profile_meta_vocabulary() {
    let model = TempModel::new(MODEL);
    let valid = format!(
        "{}meta {{\n  language: en\n  revdate: 2026-12-27\n}}\n",
        import()
    );
    assert!(model.parse(&valid).is_ok());

    let wrong_type = format!("{}meta {{\n  language: 42\n}}\n", import());
    let error = model
        .parse(&wrong_type)
        .expect_err("language is a string slot");
    assert!(codes(&error).contains(&"SG-Type-001"), "{error:?}");

    let unknown = format!("{}meta {{\n  nosuch: value\n}}\n", import());
    let error = model
        .parse(&unknown)
        .expect_err("nosuch is not a metadata slot");
    assert!(codes(&error).contains(&"SG-Unresolved-002"), "{error:?}");
}

#[test]
fn model_and_shared_shorthands_expand_to_inline_constructs() {
    let model = TempModel::new(MODEL);
    let document = model
        .parse(&format!(
            "{}This is **strong**, ^^marked^^ and _emphasised_.\n",
            import()
        ))
        .expect("the document parses");
    let inlines = inline::inlines(&document);
    assert_eq!(
        inlines
            .iter()
            .map(|inline| (inline.type_value.as_str(), inline.content.as_deref()))
            .collect::<Vec<_>>(),
        vec![
            ("strong", Some("strong")),
            ("mark", Some("marked")),
            ("emphasis", Some("emphasised")),
        ]
    );
}

#[test]
fn model_describe_reports_the_profile_class_role_and_content() {
    let model = TempModel::new(MODEL);
    let document = model.parse(&import()).expect("the model imports");
    let description = schema::describe(&document.vocabulary, "m.scope");
    assert_eq!(description["role"], "section");
    assert_eq!(description["content"]["requires"][1], "statement");
    assert_eq!(description["content"]["allows"][0], "note");
    assert_eq!(description["content"]["title"], "m.scope.title");
}

#[test]
fn an_unknown_model_function_is_sg_unresolved_010() {
    let model = TempModel::new(MODEL);
    let document = model.parse(&import()).expect("the model imports");
    let error = eval::evaluate_expression(&document, "m.fn.nosuch(1)")
        .expect_err("the function is not declared by the model");
    assert_eq!(error[0].code, "SG-Unresolved-010", "{error:?}");
    let checked = model
        .parse(&format!("{}let x = m.fn.nosuch(1)\n", import()))
        .expect("the document parses");
    let diagnostics = check::check(&checked);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Unresolved-010"),
        "{diagnostics:?}"
    );
}

#[test]
fn a_surface_declaration_without_parse_or_render_is_sg_model_004() {
    let broken = TempModel::new(&MODEL.replace(
        "  surface asciimath {\n    parse: asciimath-parse\n    render: asciimath-render\n  }",
        "  surface asciimath {\n    parse: asciimath-parse\n  }",
    ));
    let error = broken
        .parse(&import())
        .expect_err("a surface without a render operation is malformed");
    assert!(codes(&error).contains(&"SG-Model-004"), "{error:?}");
}

#[test]
fn a_module_metadata_node_is_checked_against_that_module() {
    let model = TempModel::new(MODEL);
    let valid = format!("{}m.meta {{\n  language: en\n}}\n", import());
    assert!(model.parse(&valid).is_ok());
    let unknown = format!("{}m.meta {{\n  nosuch: value\n}}\n", import());
    let error = model
        .parse(&unknown)
        .expect_err("nosuch is not a metadata slot of m");
    assert!(codes(&error).contains(&"SG-Unresolved-002"), "{error:?}");
}
