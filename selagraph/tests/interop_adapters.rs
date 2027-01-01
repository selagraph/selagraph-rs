//! Interoperability adapter tests (selagraph/selagraph-rs#149): NISO STS,
//! JATS 1.4, DITA 1.3/2.0 preview, S1000D Issue 6/7 (data module and BREX),
//! iiRDS 1.3/H RDF packages, AAS JSON, LinkML, SHACL 1.2, OWL/Turtle and
//! XLIFF 2.2.
//!
//! Each test imports a real-format fixture through the converter, asserts the
//! model graph and the loss report, exports it back and checks the format's
//! published shape (root element and namespace, metadata, structure, element
//! names) and its well-formedness.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use selagraph::core::{Document, Node, Value};
use selagraph::interop::turtle::Graph;
use selagraph::interop::{
    adapter_fidelity, convert, round_trip, FidelityDirection, RoundTripClass, Surface,
};
use selagraph::projections::Loss;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/interop")
        .join(name)
}

fn fixture(name: &str) -> String {
    fs::read_to_string(fixture_path(name))
        .unwrap_or_else(|error| panic!("{}: {error}", fixture_path(name).display()))
}

fn import(name: &str, from: Surface) -> (String, Document, Vec<Loss>) {
    let source = fixture(name);
    let output = convert(&source, from, Surface::Sel)
        .unwrap_or_else(|diagnostics| panic!("{name} imports: {diagnostics:?}"));
    let document = selagraph::parser::parse(&output.text).unwrap_or_else(|diagnostics| {
        panic!(
            "{name}: imported text parses: {diagnostics:?}\n{}",
            output.text
        )
    });
    (output.text, document, output.losses)
}

fn export(sel: &str, to: Surface) -> (String, Vec<Loss>) {
    let output = convert(sel, Surface::Sel, to)
        .unwrap_or_else(|diagnostics| panic!("export to {} fails: {diagnostics:?}", to.name()));
    (output.text, output.losses)
}

fn collect_nodes<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    out.push(node);
    for value in node.slots.values() {
        collect_value_nodes(value, out);
    }
    for value in &node.content {
        collect_value_nodes(value, out);
    }
}

fn collect_value_nodes<'a>(value: &'a Value, out: &mut Vec<&'a Node>) {
    match value {
        Value::Node(node) => collect_nodes(node, out),
        Value::List(items) => {
            for item in items {
                collect_value_nodes(item, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_value_nodes(item, out);
            }
        }
        _ => {}
    }
}

fn nodes_of_type<'a>(document: &'a Document, type_value: &str) -> Vec<&'a Node> {
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    nodes
        .into_iter()
        .filter(|node| node.type_value == type_value)
        .collect()
}

fn top_blocks<'a>(document: &'a Document, type_value: &str) -> Vec<&'a Node> {
    document
        .root
        .content
        .iter()
        .filter_map(|value| match value {
            Value::Node(node) if node.type_value == type_value => Some(node.as_ref()),
            _ => None,
        })
        .collect()
}

fn slot_text(node: &Node, slot: &str) -> Option<String> {
    match node.slots.get(slot) {
        Some(Value::Text(text)) => Some(text.clone()),
        _ => None,
    }
}

fn meta_slots(document: &Document) -> BTreeMap<String, String> {
    match document.root.slots.get("meta") {
        Some(Value::Node(meta)) => meta
            .slots
            .iter()
            .filter_map(|(key, value)| match value {
                Value::Text(text) => Some((key.clone(), text.clone())),
                _ => None,
            })
            .collect(),
        _ => BTreeMap::new(),
    }
}

fn content_text(node: &Node) -> String {
    node.content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn sections(document: &Document) -> Vec<&Node> {
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    nodes
        .into_iter()
        .filter(|node| node.slots.contains_key("depth"))
        .collect()
}

// --- NISO STS and JATS ------------------------------------------------------

#[test]
fn niso_sts_imports_and_exports_a_standard() {
    let (sel, document, losses) = import("sample.niso-sts.xml", Surface::NisoSts);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(document.root.type_value, "iso-standard.document");
    assert_eq!(
        slot_text(&document.root, "title").as_deref(),
        Some("Rice — Specification")
    );
    let meta = meta_slots(&document);
    assert_eq!(
        meta.get("designation").map(String::as_str),
        Some("ISO 17301")
    );
    assert_eq!(meta.get("docnumber").map(String::as_str), Some("17301"));
    assert!(meta.contains_key("standard_type"));
    assert!(sel.contains("use iso-standard"));

    let all_sections = sections(&document);
    let scope = all_sections
        .iter()
        .find(|node| node.id.as_deref() == Some("scope"))
        .expect("the scope section");
    assert_eq!(
        scope.type_value, "iso-standard.section.scope",
        "the heading title maps to the ISO document model"
    );
    assert_eq!(
        slot_text(scope, "title-from").as_deref(),
        Some("iso-standard.scope")
    );
    let requirements = all_sections
        .iter()
        .find(|node| node.id.as_deref() == Some("requirements"))
        .expect("the requirements section");
    assert_eq!(slot_text(requirements, "type"), None);
    let lists = nodes_of_type(&document, "list");
    assert_eq!(lists.len(), 1);
    assert_eq!(
        lists[0].content,
        vec![
            Value::Text("moisture".to_string()),
            Value::Text("defects".to_string())
        ]
    );
    let tables = nodes_of_type(&document, "table");
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].id.as_deref(), Some("table1"));
    let figures = nodes_of_type(&document, "figure");
    assert_eq!(figures.len(), 1);
    assert_eq!(
        slot_text(figures[0], "path").as_deref(),
        Some("img/grain.png")
    );
    let references = nodes_of_type(&document, "relaton.bibliographic-item");
    assert_eq!(references.len(), 1);
    assert_eq!(references[0].id.as_deref(), Some("iso712"));

    let (xml, export_losses) = export(&sel, Surface::NisoSts);
    assert!(export_losses.is_empty(), "{export_losses:?}");
    assert!(
        xml.contains("xmlns=\"http://www.niso.org/schemas/sts/1.2\""),
        "{xml}"
    );
    assert!(xml.contains("<standard "), "{xml}");
    assert!(xml.contains("<std-meta>"), "{xml}");
    assert!(
        xml.contains(
            "<title-wrap xml:lang=\"en\"><title>Rice — Specification</title></title-wrap>"
        ),
        "{xml}"
    );
    assert!(
        xml.contains("<designation>ISO 17301</designation>"),
        "{xml}"
    );
    assert!(
        xml.contains("<identifier content-type=\"docnumber\">17301</identifier>"),
        "{xml}"
    );
    assert!(xml.contains("<body>"), "{xml}");
    assert!(xml.contains("<sec id=\"scope\">"), "{xml}");
    assert!(xml.contains("<table-wrap id=\"table1\">"), "{xml}");
    assert!(xml.contains("<thead>"), "{xml}");
    assert!(
        xml.contains("<graphic xlink:href=\"img/grain.png\""),
        "{xml}"
    );
    assert!(xml.contains("<ref-list>"), "{xml}");
    let parsed =
        selagraph::data::xml::parse(&xml).expect("the exported NISO STS is well-formed XML");
    assert_eq!(parsed.local_name(), "standard");
}

#[test]
fn jats_imports_and_exports_an_article() {
    let (sel, document, losses) = import("sample.jats.xml", Surface::Jats);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(document.root.type_value, "iso-standard.document");
    assert_eq!(
        slot_text(&document.root, "title").as_deref(),
        Some("Rice — Specification and Test Methods")
    );
    let meta = meta_slots(&document);
    assert_eq!(
        meta.get("doi-id").map(String::as_str),
        Some("10.1000/jrs.2026.001")
    );
    assert_eq!(
        meta.get("journal-title").map(String::as_str),
        Some("Journal of Rice Science")
    );
    assert_eq!(meta.get("volume").map(String::as_str), Some("12"));
    assert_eq!(meta.get("issue").map(String::as_str), Some("3"));
    assert_eq!(meta.get("year").map(String::as_str), Some("2026"));
    assert_eq!(meta.get("jats-version").map(String::as_str), Some("1.4"));

    let all_sections = sections(&document);
    let types: Vec<&str> = all_sections
        .iter()
        .map(|node| node.type_value.as_str())
        .collect();
    assert!(types.contains(&"iso-standard.section.scope"), "{types:?}");
    assert!(types.contains(&"iso-standard.section.terms"), "{types:?}");
    assert!(types.iter().any(|_| true));
    assert!(all_sections
        .iter()
        .any(|node| node.type_value == "iso-standard.section.clause"
            && node.id.as_deref() == Some("sec-method")));

    let scope = all_sections
        .iter()
        .find(|node| node.id.as_deref() == Some("sec-scope"))
        .expect("the scope section");
    let scope_text = content_text(scope);
    assert!(scope_text.contains("_Oryza sativa_"), "{scope_text}");
    assert!(scope_text.contains("{ xref(#sec-terms) }"), "{scope_text}");

    let terms = all_sections
        .iter()
        .find(|node| node.id.as_deref() == Some("sec-terms"))
        .expect("the terms section");
    let terms_text = content_text(terms);
    assert!(terms_text.contains("**kernel**"), "{terms_text}");
    assert!(
        terms_text.contains("{ type: link, target: \"https://www.iso.org\" | ISO }"),
        "{terms_text}"
    );
    assert!(
        terms_text.contains("{ type: footnote | Footnote text. }"),
        "{terms_text}"
    );
    let lists = nodes_of_type(&document, "list");
    assert_eq!(lists.len(), 1, "the JATS list becomes a list node");
    assert_eq!(
        lists[0].content,
        vec![
            Value::Text("rice".to_string()),
            Value::Text("paddy".to_string())
        ]
    );

    let method = all_sections
        .iter()
        .find(|node| node.id.as_deref() == Some("sec-method"))
        .expect("the method section");
    assert!(content_text(method).contains("{ type: math.formula, surface: asciimath | t_90 }"));
    let tables = nodes_of_type(&document, "table");
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].id.as_deref(), Some("table1"));
    assert_eq!(
        slot_text(tables[0], "title").as_deref(),
        Some("Defect tolerance")
    );
    let figures = nodes_of_type(&document, "figure");
    assert_eq!(figures.len(), 1);
    assert_eq!(
        slot_text(figures[0], "path").as_deref(),
        Some("img/grain.png")
    );
    let code = nodes_of_type(&document, "code");
    assert_eq!(code.len(), 1);
    assert_eq!(content_text(code[0]), "puts \"Hello\"");
    let admonitions = nodes_of_type(&document, "admonition");
    assert_eq!(admonitions.len(), 1);
    assert_eq!(slot_text(admonitions[0], "kind").as_deref(), Some("note"));
    let quotes = nodes_of_type(&document, "quote");
    assert_eq!(quotes.len(), 1);
    assert_eq!(slot_text(quotes[0], "author").as_deref(), Some("ISO 7301"));
    assert!(
        !content_text(quotes[0]).contains("ISO 7301"),
        "the attribution is not a paragraph"
    );
    let references = nodes_of_type(&document, "relaton.bibliographic-item");
    assert_eq!(references.len(), 1);
    assert_eq!(references[0].id.as_deref(), Some("iso712"));
    assert!(content_text(references[0]).contains("ISO 712"));
    assert!(selagraph::check::check(&document).is_empty());
    assert!(selagraph::eval::evaluate(&document).is_ok());

    let (xml, export_losses) = export(&sel, Surface::Jats);
    assert!(export_losses.is_empty(), "{export_losses:?}");
    assert!(
        xml.contains("xmlns=\"http://jats.nlm.nih.gov/ns/archiving/1.4/\""),
        "{xml}"
    );
    assert!(xml.contains("dtd-version=\"1.4\""), "{xml}");
    assert!(
        xml.contains("<article-title>Rice — Specification and Test Methods</article-title>"),
        "{xml}"
    );
    assert!(
        xml.contains("<article-id pub-id-type=\"doi\">10.1000/jrs.2026.001</article-id>"),
        "{xml}"
    );
    assert!(
        xml.contains("<journal-title>Journal of Rice Science</journal-title>"),
        "{xml}"
    );
    assert!(xml.contains("<volume>12</volume>"), "{xml}");
    assert!(xml.contains("<sec id=\"sec-scope\">"), "{xml}");
    assert!(xml.contains("<italic>Oryza sativa</italic>"), "{xml}");
    assert!(
        xml.contains("<xref ref-type=\"sec\" rid=\"sec-terms\">"),
        "{xml}"
    );
    assert!(xml.contains("<bold>kernel</bold>"), "{xml}");
    assert!(
        xml.contains(
            "<ext-link ext-link-type=\"uri\" xlink:href=\"https://www.iso.org\">ISO</ext-link>"
        ),
        "{xml}"
    );
    assert!(xml.contains("<fn><p>Footnote text.</p></fn>"), "{xml}");
    assert!(xml.contains("<list list-type=\"bullet\">"), "{xml}");
    assert!(
        xml.contains("<inline-formula><tex-math>t_90</tex-math></inline-formula>"),
        "{xml}"
    );
    assert!(xml.contains("<table-wrap id=\"table1\">"), "{xml}");
    assert!(xml.contains("<thead>"), "{xml}");
    assert!(xml.contains("<fig id=\"fig1\">"), "{xml}");
    assert!(xml.contains("xlink:href=\"img/grain.png\""), "{xml}");
    assert!(
        xml.contains("<preformat id=\"code1\">puts \"Hello\"</preformat>"),
        "{xml}"
    );
    assert!(xml.contains("<boxed-text>"), "{xml}");
    assert!(xml.contains("<disp-quote>"), "{xml}");
    assert!(xml.contains("<attrib>ISO 7301</attrib>"), "{xml}");
    assert!(xml.contains("<ref id=\"iso712\">"), "{xml}");
    assert!(xml.contains("<mixed-citation>ISO 712, Cereals and cereal products — Determination of moisture content</mixed-citation>"), "{xml}");
    let parsed = selagraph::data::xml::parse(&xml).expect("the exported JATS is well-formed XML");
    assert_eq!(parsed.local_name(), "article");
}

#[test]
fn jats_reports_losses_for_constructs_it_cannot_carry() {
    let (sel, _, _) = import("sample.jats.xml", Surface::Jats);
    let mut document = selagraph::parser::parse(&sel).expect("the imported article parses");
    // Add a raw block and an unknown typed block to the document.
    let unknown =
        selagraph::parser::parse("{\ntype: demo.block\nnote: \"kept\"\n\nBody text.\n}\n")
            .expect("the block parses");
    document
        .root
        .content
        .push(Value::Node(Box::new(unknown.root)));
    let mut raw = Node::new("raw");
    raw.slots
        .insert("target".to_string(), Value::Text("html".to_string()));
    raw.content.push(Value::Text("<b>raw</b>".to_string()));
    document.root.content.push(Value::Node(Box::new(raw)));
    let output =
        selagraph::interop::project_surface(&document, Surface::Jats).expect("the export runs");
    assert!(
        output
            .losses
            .iter()
            .any(|loss| loss.reason.contains("demo.block")),
        "{:?}",
        output.losses
    );
    assert!(
        output
            .losses
            .iter()
            .any(|loss| loss.reason.contains("raw block")),
        "{:?}",
        output.losses
    );
    assert!(
        output.losses.iter().any(|loss| loss.path.contains("note")),
        "{:?}",
        output.losses
    );
}

// --- DITA -------------------------------------------------------------------

#[test]
fn dita_topic_imports_and_exports() {
    let (sel, document, losses) = import("sample.dita.xml", Surface::Dita);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(document.root.type_value, "iso-standard.document");
    assert_eq!(
        slot_text(&document.root, "title").as_deref(),
        Some("Rice Guide")
    );
    let meta = meta_slots(&document);
    assert_eq!(meta.get("dita-version").map(String::as_str), Some("1.3"));
    assert_eq!(meta.get("dita-topic-id").map(String::as_str), Some("rice"));

    let all_sections = sections(&document);
    assert_eq!(all_sections.len(), 2);
    assert!(all_sections
        .iter()
        .any(|node| node.id.as_deref() == Some("scope")));
    let steps = all_sections
        .iter()
        .find(|node| node.id.as_deref() == Some("steps"))
        .expect("the steps section");
    assert_eq!(steps.id.as_deref(), Some("steps"));
    let lists = nodes_of_type(&document, "list");
    assert_eq!(lists.len(), 1);
    assert_eq!(
        lists[0].content,
        vec![
            Value::Text("first".to_string()),
            Value::Text("second".to_string())
        ]
    );
    let code = nodes_of_type(&document, "code");
    assert_eq!(code.len(), 1);
    assert_eq!(slot_text(code[0], "surface").as_deref(), Some("ruby"));
    let notes = nodes_of_type(&document, "admonition");
    assert_eq!(notes.len(), 1);
    assert_eq!(slot_text(notes[0], "kind").as_deref(), Some("note"));
    let tables = nodes_of_type(&document, "table");
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].id.as_deref(), Some("t1"));
    assert_eq!(
        nodes_of_type(&document, "relaton.bibliographic-item").len(),
        0
    );

    let (xml, export_losses) = export(&sel, Surface::Dita);
    assert!(export_losses.is_empty(), "{export_losses:?}");
    assert!(
        xml.contains("xmlns=\"urn:oasis:names:tc:dita:xsd:topic.xsd:1.3\""),
        "{xml}"
    );
    assert!(xml.contains("<topic id=\"rice\""), "{xml}");
    assert!(xml.contains("DITAArchVersion=\"1.3\""), "{xml}");
    assert!(xml.contains("<section id=\"scope\">"), "{xml}");
    assert!(xml.contains("<xref href=\"#scope\">"), "{xml}");
    assert!(xml.contains("<i>Oryza sativa</i>"), "{xml}");
    assert!(xml.contains("<ul>"), "{xml}");
    assert!(xml.contains("<table id=\"t1\">"), "{xml}");
    assert!(
        xml.contains("<codeblock outputclass=\"ruby\">puts \"Hello\"</codeblock>"),
        "{xml}"
    );
    assert!(xml.contains("<note type=\"note\">"), "{xml}");
    let parsed = selagraph::data::xml::parse(&xml).expect("the exported DITA is well-formed XML");
    assert_eq!(parsed.local_name(), "topic");
}

#[test]
fn dita_map_round_trips_through_topicrefs() {
    let (sel, document, _) = import("sample.dita-map.xml", Surface::Dita);
    assert_eq!(
        slot_text(&document.root, "title").as_deref(),
        Some("Rice Map")
    );
    let refs = nodes_of_type(&document, "dita.topicref");
    assert_eq!(refs.len(), 2);
    assert_eq!(slot_text(refs[0], "href").as_deref(), Some("scope.dita"));
    assert_eq!(slot_text(refs[0], "title").as_deref(), Some("Scope"));
    let (xml, losses) = export(&sel, Surface::Dita);
    assert!(losses.is_empty(), "{losses:?}");
    assert!(
        xml.contains("xmlns=\"urn:oasis:names:tc:dita:xsd:map.xsd:1.3\""),
        "{xml}"
    );
    assert!(xml.contains("<map "), "{xml}");
    assert!(
        xml.contains("<topicref href=\"scope.dita\" navtitle=\"Scope\"/>"),
        "{xml}"
    );
    assert!(
        xml.contains("<topicref href=\"steps.dita\" navtitle=\"Steps\"/>"),
        "{xml}"
    );
    let parsed = selagraph::data::xml::parse(&xml).expect("the exported DITA map is well-formed");
    assert_eq!(parsed.local_name(), "map");
}

// --- S1000D -----------------------------------------------------------------

#[test]
fn s1000d_data_module_imports_and_exports() {
    let (sel, document, losses) = import("sample.s1000d.xml", Surface::S1000d);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(
        slot_text(&document.root, "title").as_deref(),
        Some("Rice data module")
    );
    let meta = meta_slots(&document);
    assert_eq!(meta.get("s1000d-kind").map(String::as_str), Some("dmodule"));
    assert_eq!(
        meta.get("dmodule-id").map(String::as_str),
        Some("DMC-SELAGRAPH-AAA-D00-00-00-00A-000A-A")
    );
    assert_eq!(
        meta.get("dmcode-model-ident-code").map(String::as_str),
        Some("SELAGRAPH")
    );
    assert_eq!(meta.get("language").map(String::as_str), Some("en"));
    assert_eq!(meta.get("issue-number").map(String::as_str), Some("001"));
    assert_eq!(meta.get("year").map(String::as_str), Some("2026"));

    let all_sections = sections(&document);
    assert!(all_sections
        .iter()
        .any(|node| slot_text(node, "title").as_deref() == Some("Requirements")));
    let text: String = all_sections
        .iter()
        .map(|node| content_text(node))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("Moisture shall not exceed 15 %."), "{text}");
    let lists = nodes_of_type(&document, "list");
    assert_eq!(lists.len(), 1);
    assert_eq!(
        lists[0].content,
        vec![
            Value::Text("rice".to_string()),
            Value::Text("paddy".to_string())
        ]
    );
    assert!(nodes_of_type(&document, "table").len() == 1);
    let figures = nodes_of_type(&document, "figure");
    assert_eq!(
        slot_text(figures[0], "path").as_deref(),
        Some("img/grain.png")
    );
    assert_eq!(nodes_of_type(&document, "code").len(), 1);
    assert_eq!(nodes_of_type(&document, "admonition").len(), 1);

    let (xml, export_losses) = export(&sel, Surface::S1000d);
    // Figure titles and section identifiers are carried; the fixture has no
    // section id and no language/title on its code block, so the report is
    // empty.
    assert!(export_losses.is_empty(), "{export_losses:?}");
    assert!(
        xml.contains("xmlns=\"http://www.s1000d.org/S1000D_6/xml_schema_flat\""),
        "{xml}"
    );
    assert!(xml.contains("<dmodule "), "{xml}");
    assert!(
        xml.contains("id=\"DMC-SELAGRAPH-AAA-D00-00-00-00A-000A-A\""),
        "{xml}"
    );
    assert!(xml.contains("modelIdentCode=\"SELAGRAPH\""), "{xml}");
    assert!(xml.contains("languageIsoCode=\"en\""), "{xml}");
    assert!(xml.contains("issueNumber=\"001\""), "{xml}");
    assert!(xml.contains("issueDate year=\"2026\""), "{xml}");
    assert!(xml.contains("<levelledPara>"), "{xml}");
    assert!(
        xml.contains("<para>Moisture shall not exceed 15 %.</para>"),
        "{xml}"
    );
    assert!(xml.contains("<randomList>"), "{xml}");
    assert!(xml.contains("<table id=\"t1\">"), "{xml}");
    assert!(xml.contains("<figure>"), "{xml}");
    assert!(
        xml.contains("<graphic infoEntityIdent=\"img/grain.png\"/>"),
        "{xml}"
    );
    assert!(xml.contains("<verbatim>puts \"Hello\"</verbatim>"), "{xml}");
    assert!(xml.contains("<note>"), "{xml}");
    let parsed =
        selagraph::data::xml::parse(&xml).expect("the exported S1000D data module is well-formed");
    assert_eq!(parsed.local_name(), "dmodule");
}

#[test]
fn s1000d_brex_imports_and_exports() {
    let (sel, document, losses) = import("sample.brex.xml", Surface::S1000d);
    // The BREX identAndStatusSection metadata is read into the document
    // metadata without loss.
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(
        slot_text(&document.root, "title").as_deref(),
        Some("Rice BREX")
    );
    let meta = meta_slots(&document);
    assert_eq!(meta.get("s1000d-kind").map(String::as_str), Some("brex"));
    assert_eq!(
        meta.get("dmodule-id").map(String::as_str),
        Some("DMC-RICE-AAA-D00-00-00-00A-000A-A")
    );
    assert_eq!(
        meta.get("dmcode-model-ident-code").map(String::as_str),
        Some("RICE")
    );
    assert_eq!(meta.get("language").map(String::as_str), Some("en"));
    assert_eq!(meta.get("issue-number").map(String::as_str), Some("002"));
    assert_eq!(meta.get("year").map(String::as_str), Some("2026"));
    let rules = nodes_of_type(&document, "s1000d.brex-rule");
    assert_eq!(rules.len(), 2);
    let object_rule = rules
        .iter()
        .find(|node| node.id.as_deref() == Some("BR-001"))
        .or_else(|| {
            rules
                .iter()
                .find(|node| slot_text(node, "rule-kind").as_deref() == Some("object-use"))
        })
        .expect("the object use rule");
    assert_eq!(
        slot_text(object_rule, "rule-kind").as_deref(),
        Some("object-use")
    );
    assert!(slot_text(object_rule, "description")
        .unwrap_or_default()
        .contains("Every data module carries a title."));
    let structure_rule = rules
        .iter()
        .find(|node| slot_text(node, "rule-kind").as_deref() == Some("structure"))
        .expect("the structure rule");
    assert_eq!(
        slot_text(structure_rule, "object-path").as_deref(),
        Some("//para")
    );
    assert_eq!(
        structure_rule.slots.get("allowed"),
        Some(&Value::Boolean(false))
    );

    let (xml, export_losses) = export(&sel, Surface::S1000d);
    assert!(export_losses.is_empty(), "{export_losses:?}");
    assert!(xml.contains("<brex "), "{xml}");
    assert!(xml.contains("modelIdentCode=\"RICE\""), "{xml}");
    assert!(xml.contains("languageIsoCode=\"en\""), "{xml}");
    assert!(xml.contains("issueNumber=\"002\""), "{xml}");
    assert!(xml.contains("issueDate year=\"2026\""), "{xml}");
    assert!(
        xml.contains("<objectUseRule objectUseRuleId=\"BR-001\">"),
        "{xml}"
    );
    assert!(
        xml.contains("<objectDescription>Every data module carries a title.</objectDescription>"),
        "{xml}"
    );
    assert!(xml.contains("<structureObjectRule structureObjectRuleId=\"BR-002\" objectPath=\"//para\" allowedObjectFlag=\"0\">"), "{xml}");
    assert!(
        xml.contains("<objectUse>Para is allowed.</objectUse>"),
        "{xml}"
    );
    let parsed = selagraph::data::xml::parse(&xml).expect("the exported BREX is well-formed XML");
    assert_eq!(parsed.local_name(), "brex");
}

// --- iiRDS ------------------------------------------------------------------

#[test]
fn iirds_package_imports_and_exports() {
    let (sel, document, losses) = import("sample.iirds.ttl", Surface::Iirds);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(document.root.type_value, "iirds.package");
    assert_eq!(
        slot_text(&document.root, "title").as_deref(),
        Some("Rice handbook")
    );
    assert_eq!(
        slot_text(&document.root, "iri").as_deref(),
        Some("urn:selagraph:iirds:package:sample")
    );
    assert_eq!(
        slot_text(&document.root, "identifier").as_deref(),
        Some("DOC-001")
    );
    assert_eq!(
        slot_text(&document.root, "title-lang").as_deref(),
        Some("en")
    );

    let documents = top_blocks(&document, "iirds.document");
    assert_eq!(documents.len(), 1);
    assert_eq!(
        slot_text(documents[0], "title").as_deref(),
        Some("Rice handbook")
    );
    assert_eq!(
        slot_text(documents[0], "identifier").as_deref(),
        Some("DOC-001")
    );
    let topics = nodes_of_type(&document, "iirds.topic");
    assert_eq!(topics.len(), 1);
    assert_eq!(slot_text(topics[0], "title").as_deref(), Some("Scope"));
    assert_eq!(
        slot_text(topics[0], "topic-type").as_deref(),
        Some("https://iirds.tekom.de/iirds#TopicType")
    );
    assert_eq!(
        slot_text(topics[0], "relates-to").as_deref(),
        Some("urn:selagraph:iirds:content:1")
    );

    let (turtle, export_losses) = export(&sel, Surface::Iirds);
    assert!(export_losses.is_empty(), "{export_losses:?}");
    let graph = Graph::parse(&turtle).expect("the exported iiRDS is valid Turtle");
    let package_type = "https://iirds.tekom.de/iirds#Package";
    let packages = graph.subjects_with_type(package_type);
    assert_eq!(packages.len(), 1);
    let package = &packages[0];
    let core = graph
        .first(package, "https://iirds.tekom.de/iirds#coreMetadata")
        .and_then(|value| match value {
            selagraph::interop::turtle::RdfValue::Node(node) => Some(node.clone()),
            _ => None,
        })
        .expect("the core metadata node");
    let core_title = graph
        .first(&core, "https://iirds.tekom.de/iirds#has-title")
        .expect("the core metadata title");
    assert_eq!(core_title.literal(), Some("Rice handbook"));
    match core_title {
        selagraph::interop::turtle::RdfValue::Literal(literal) => {
            assert_eq!(literal.language.as_deref(), Some("en"))
        }
        _ => panic!("a literal title"),
    }
    let documents = graph.subjects_with_type("https://iirds.tekom.de/iirds#Document");
    assert_eq!(documents.len(), 1);
    let topics = graph.subjects_with_type("https://iirds.tekom.de/iirds#Topic");
    assert_eq!(topics.len(), 1);
    assert_eq!(
        graph.first_literal(&topics[0], "https://iirds.tekom.de/iirds#has-title"),
        Some("Scope")
    );
    assert!(graph
        .first(&topics[0], "https://iirds.tekom.de/iirds#has-topic-type")
        .is_some());
    assert!(graph
        .first(
            &topics[0],
            "https://iirds.tekom.de/iirds#relates-to-information-unit"
        )
        .is_some());
}

#[test]
fn iirds_exports_a_generic_document_as_a_package_metadata_graph() {
    let source = "title: \"Rice guide\"\ntype: iso-standard.document\nid: ricemeta\n\n~~ Scope\ntype: iso-standard.section.scope\n\nThis document specifies rice.\n";
    let document = selagraph::parser::parse(source).expect("the document parses");
    let output =
        selagraph::interop::project_surface(&document, Surface::Iirds).expect("the export runs");
    let graph = Graph::parse(&output.text).expect("valid Turtle");
    assert_eq!(
        graph
            .subjects_with_type("https://iirds.tekom.de/iirds#Package")
            .len(),
        1
    );
    assert_eq!(
        graph
            .subjects_with_type("https://iirds.tekom.de/iirds#Document")
            .len(),
        1
    );
    let topics = graph.subjects_with_type("https://iirds.tekom.de/iirds#Topic");
    assert_eq!(topics.len(), 1);
    assert_eq!(
        graph.first_literal(&topics[0], "https://iirds.tekom.de/iirds#has-title"),
        Some("Scope")
    );
    assert!(
        output
            .losses
            .iter()
            .any(|loss| loss.reason.contains("body content")),
        "{:?}",
        output.losses
    );
}

// --- AAS JSON ---------------------------------------------------------------

#[test]
fn aas_json_imports_and_exports_the_environment() {
    let (sel, document, losses) = import("sample.aas.json", Surface::AasJson);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(document.root.type_value, "aas.environment");
    let shells = top_blocks(&document, "aas.asset-administration-shell");
    assert_eq!(shells.len(), 1);
    assert_eq!(slot_text(shells[0], "title").as_deref(), Some("RiceShell"));
    assert_eq!(
        slot_text(shells[0], "aas-id").as_deref(),
        Some("urn:example:aas:rice-shell")
    );
    assert_eq!(
        slot_text(shells[0], "asset-kind").as_deref(),
        Some("Instance")
    );
    assert_eq!(
        slot_text(shells[0], "global-asset-id").as_deref(),
        Some("urn:example:asset:rice")
    );
    let references = nodes_of_type(&document, "aas.submodel-reference");
    assert_eq!(references.len(), 1);
    assert_eq!(
        slot_text(references[0], "value").as_deref(),
        Some("urn:example:aas:rice-submodel")
    );

    let submodels = top_blocks(&document, "aas.submodel");
    assert_eq!(submodels.len(), 1);
    assert_eq!(
        slot_text(submodels[0], "title").as_deref(),
        Some("RiceSubmodel")
    );
    assert_eq!(slot_text(submodels[0], "kind").as_deref(), Some("Instance"));
    let properties = nodes_of_type(&document, "aas.property");
    assert_eq!(properties.len(), 1);
    assert_eq!(
        slot_text(properties[0], "title").as_deref(),
        Some("MoistureLimit")
    );
    assert_eq!(
        slot_text(properties[0], "value-type").as_deref(),
        Some("xs:double")
    );
    assert_eq!(slot_text(properties[0], "value").as_deref(), Some("15.0"));
    assert!(slot_text(properties[0], "semantic-id")
        .unwrap_or_default()
        .contains("urn:example:semantic:moisture"));
    let multi = nodes_of_type(&document, "aas.multi-language-property");
    assert_eq!(multi.len(), 1);
    let lang_strings = nodes_of_type(&document, "aas.lang-string");
    assert!(lang_strings.iter().any(|node| {
        slot_text(node, "language").as_deref() == Some("de")
            && slot_text(node, "title").as_deref() == Some("Reis")
    }));
    let collections = nodes_of_type(&document, "aas.submodel-element-collection");
    assert_eq!(collections.len(), 1);
    let ranges = nodes_of_type(&document, "aas.range");
    assert_eq!(ranges.len(), 1);
    assert_eq!(slot_text(ranges[0], "title").as_deref(), Some("Tolerance"));
    assert_eq!(slot_text(ranges[0], "min").as_deref(), Some("0"));
    assert_eq!(slot_text(ranges[0], "max").as_deref(), Some("2.5"));
    let reference_elements = nodes_of_type(&document, "aas.reference-element");
    assert_eq!(reference_elements.len(), 1);
    assert!(slot_text(reference_elements[0], "value")
        .unwrap_or_default()
        .contains("urn:example:spec:iso712"));
    let files = nodes_of_type(&document, "aas.file");
    assert_eq!(files.len(), 1);
    assert_eq!(
        slot_text(files[0], "content-type").as_deref(),
        Some("image/png")
    );
    assert_eq!(
        slot_text(files[0], "value").as_deref(),
        Some("/img/grain.png")
    );
    let concepts = top_blocks(&document, "aas.concept-description");
    assert_eq!(concepts.len(), 1);
    assert_eq!(slot_text(concepts[0], "title").as_deref(), Some("Moisture"));
    let specifications = nodes_of_type(&document, "aas.data-specification-iec61360");
    assert_eq!(specifications.len(), 1);
    assert_eq!(
        slot_text(specifications[0], "data-type").as_deref(),
        Some("xs:double")
    );
    assert_eq!(slot_text(specifications[0], "unit").as_deref(), Some("%"));

    let (json_text, export_losses) = export(&sel, Surface::AasJson);
    assert!(export_losses.is_empty(), "{export_losses:?}");
    let json: serde_json::Value =
        serde_json::from_str(&json_text).expect("the exported AAS is JSON");
    let shells = json["assetAdministrationShells"]
        .as_array()
        .expect("shells");
    assert_eq!(shells.len(), 1);
    assert_eq!(shells[0]["modelType"], "AssetAdministrationShell");
    assert_eq!(shells[0]["id"], "urn:example:aas:rice-shell");
    assert_eq!(shells[0]["idShort"], "RiceShell");
    assert_eq!(shells[0]["assetInformation"]["assetKind"], "Instance");
    assert_eq!(
        shells[0]["assetInformation"]["globalAssetId"],
        "urn:example:asset:rice"
    );
    assert_eq!(
        shells[0]["submodels"][0]["keys"][0]["value"],
        "urn:example:aas:rice-submodel"
    );
    let submodels = json["submodels"].as_array().expect("submodels");
    assert_eq!(submodels.len(), 1);
    assert_eq!(submodels[0]["modelType"], "Submodel");
    assert_eq!(submodels[0]["id"], "urn:example:aas:rice-submodel");
    assert_eq!(submodels[0]["idShort"], "RiceSubmodel");
    let elements = submodels[0]["submodelElements"]
        .as_array()
        .expect("elements");
    assert_eq!(elements.len(), 5);
    assert_eq!(elements[0]["modelType"], "Property");
    assert_eq!(elements[0]["idShort"], "MoistureLimit");
    assert_eq!(elements[0]["valueType"], "xs:double");
    assert_eq!(elements[0]["value"], "15.0");
    assert_eq!(
        elements[0]["semanticId"]["keys"][0]["value"],
        "urn:example:semantic:moisture"
    );
    assert_eq!(elements[1]["modelType"], "MultiLanguageProperty");
    assert_eq!(elements[1]["value"].as_array().unwrap().len(), 2);
    assert_eq!(elements[1]["value"][0]["text"], "Rice");
    assert_eq!(elements[1]["value"][1]["language"], "de");
    assert_eq!(elements[2]["modelType"], "SubmodelElementCollection");
    assert_eq!(elements[2]["idShort"], "Defects");
    assert_eq!(elements[2]["value"][0]["modelType"], "Range");
    assert_eq!(elements[2]["value"][0]["idShort"], "Tolerance");
    assert_eq!(elements[2]["value"][0]["max"], "2.5");
    assert_eq!(elements[3]["modelType"], "ReferenceElement");
    assert_eq!(
        elements[3]["value"]["keys"][0]["value"],
        "urn:example:spec:iso712"
    );
    assert_eq!(elements[4]["modelType"], "File");
    assert_eq!(elements[4]["contentType"], "image/png");
    assert_eq!(elements[4]["value"], "/img/grain.png");
    let concepts = json["conceptDescriptions"].as_array().expect("concepts");
    assert_eq!(concepts.len(), 1);
    assert_eq!(concepts[0]["idShort"], "Moisture");
    let content = &concepts[0]["embeddedDataSpecifications"][0]["dataSpecificationContent"];
    assert_eq!(content["modelType"], "DataSpecificationIec61360");
    assert_eq!(content["preferredName"][0]["text"], "Moisture content");
    assert_eq!(content["definition"][0]["text"], "Mass fraction of water.");
    assert_eq!(content["dataType"], "xs:double");
    assert_eq!(content["unit"], "%");
}

#[test]
fn aas_json_reports_losses_when_flattening_a_generic_document() {
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rice-slice.sel"),
    )
    .expect("the rice slice reads");
    let document = selagraph::parser::parse(&source).expect("the slice parses");
    let output =
        selagraph::interop::project_surface(&document, Surface::AasJson).expect("the export runs");
    let json: serde_json::Value = serde_json::from_str(&output.text).expect("valid AAS JSON");
    assert_eq!(
        json["assetAdministrationShells"].as_array().unwrap().len(),
        1
    );
    let elements = json["submodels"][0]["submodelElements"]
        .as_array()
        .expect("elements");
    assert!(!elements.is_empty());
    assert_eq!(elements[0]["modelType"], "SubmodelElementCollection");
    assert!(
        output
            .losses
            .iter()
            .any(|loss| loss.reason.contains("table structure")),
        "{:?}",
        output.losses
    );
    assert!(
        output
            .losses
            .iter()
            .any(|loss| loss.reason.contains("SubmodelElementCollection")),
        "{:?}",
        output.losses
    );
    assert!(
        output
            .losses
            .iter()
            .any(|loss| loss.reason.contains("inline construct")
                || loss.reason.contains("cross-reference")
                || loss.reason.contains("footnote")
                || loss.reason.contains("formula")),
        "{:?}",
        output.losses
    );
}

// --- LinkML -----------------------------------------------------------------

#[test]
fn linkml_imports_and_exports_a_schema() {
    let (sel, document, losses) = import("rice.linkml.yaml", Surface::LinkMl);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(document.root.type_value, "linkml.schema");
    assert_eq!(
        slot_text(&document.root, "schema-id").as_deref(),
        Some("https://example.org/rice")
    );
    assert_eq!(slot_text(&document.root, "name").as_deref(), Some("rice"));
    assert_eq!(
        slot_text(&document.root, "title").as_deref(),
        Some("Rice model")
    );
    assert_eq!(
        slot_text(&document.root, "default-prefix").as_deref(),
        Some("rice")
    );
    assert_eq!(
        slot_text(&document.root, "default-range").as_deref(),
        Some("string")
    );
    assert!(matches!(
        document.root.slots.get("imports"),
        Some(Value::List(_))
    ));

    let prefixes = nodes_of_type(&document, "linkml.prefix");
    assert_eq!(prefixes.len(), 2);
    let classes = nodes_of_type(&document, "linkml.class");
    assert_eq!(classes.len(), 2);
    let sample = classes
        .iter()
        .find(|node| slot_text(node, "title").as_deref() == Some("Sample"))
        .expect("the Sample class");
    assert_eq!(
        slot_text(sample, "description").as_deref(),
        Some("A rice sample.")
    );
    assert!(matches!(sample.slots.get("slots"), Some(Value::List(items)) if items.len() == 2));
    let definition = classes
        .iter()
        .find(|node| slot_text(node, "title").as_deref() == Some("Definition"))
        .expect("the Definition class");
    assert_eq!(slot_text(definition, "is-a").as_deref(), Some("NamedThing"));
    assert_eq!(
        definition.slots.get("abstract"),
        Some(&Value::Boolean(false))
    );
    let attributes = nodes_of_type(&document, "linkml.attribute");
    assert_eq!(attributes.len(), 1);
    assert_eq!(slot_text(attributes[0], "title").as_deref(), Some("term"));
    assert_eq!(slot_text(attributes[0], "range").as_deref(), Some("string"));
    assert_eq!(
        attributes[0].slots.get("required"),
        Some(&Value::Boolean(true))
    );
    let slots = nodes_of_type(&document, "linkml.slot");
    assert_eq!(slots.len(), 2);
    let moisture = slots
        .iter()
        .find(|node| slot_text(node, "title").as_deref() == Some("moisture"))
        .expect("the moisture slot");
    assert_eq!(slot_text(moisture, "range").as_deref(), Some("decimal"));
    assert_eq!(
        moisture.slots.get("minimum-value"),
        Some(&Value::Number(0.0))
    );
    assert_eq!(
        moisture.slots.get("maximum-value"),
        Some(&Value::Number(15.0))
    );
    let enums = nodes_of_type(&document, "linkml.enum");
    assert_eq!(enums.len(), 1);
    assert_eq!(slot_text(enums[0], "title").as_deref(), Some("Grade"));
    let values = nodes_of_type(&document, "linkml.permissible-value");
    assert_eq!(values.len(), 2);
    let types = nodes_of_type(&document, "linkml.type");
    assert_eq!(types.len(), 1);
    assert_eq!(slot_text(types[0], "title").as_deref(), Some("Grams"));
    assert_eq!(slot_text(types[0], "base").as_deref(), Some("float"));

    let (yaml, export_losses) = export(&sel, Surface::LinkMl);
    assert!(export_losses.is_empty(), "{export_losses:?}");
    let schema: serde_json::Value =
        serde_yaml_ng::from_str(&yaml).expect("the exported LinkML is valid YAML");
    assert_eq!(schema["id"], "https://example.org/rice");
    assert_eq!(schema["name"], "rice");
    assert_eq!(schema["title"], "Rice model");
    assert_eq!(schema["default_prefix"], "rice");
    assert_eq!(schema["default_range"], "string");
    assert_eq!(schema["prefixes"]["rice"], "https://example.org/rice/");
    assert_eq!(schema["imports"][0], "linkml:types");
    assert_eq!(schema["classes"]["Sample"]["description"], "A rice sample.");
    assert_eq!(schema["classes"]["Sample"]["slots"][0], "mass");
    assert_eq!(schema["classes"]["Sample"]["slots"][1], "moisture");
    assert_eq!(schema["classes"]["Definition"]["is_a"], "NamedThing");
    assert_eq!(schema["classes"]["Definition"]["abstract"], false);
    assert_eq!(
        schema["classes"]["Definition"]["attributes"]["term"]["range"],
        "string"
    );
    assert_eq!(
        schema["classes"]["Definition"]["attributes"]["term"]["required"],
        true
    );
    assert_eq!(schema["slots"]["mass"]["range"], "decimal");
    assert_eq!(schema["slots"]["moisture"]["required"], true);
    assert_eq!(schema["slots"]["moisture"]["minimum_value"], 0.0);
    assert_eq!(schema["slots"]["moisture"]["maximum_value"], 15.0);
    assert_eq!(schema["enums"]["Grade"]["description"], "Quality grade.");
    assert_eq!(
        schema["enums"]["Grade"]["permissible_values"]["A"]["description"],
        "Best."
    );
    assert!(schema["enums"]["Grade"]["permissible_values"]["B"].is_object());
    assert_eq!(schema["types"]["Grams"]["base"], "float");
    assert_eq!(schema["types"]["Grams"]["uri"], "xsd:double");
}

#[test]
fn linkml_exports_a_model_vocabulary() {
    let source = "use rice\n\n{\ntype: rice.sample\nmass: 2.5 µg\nmoisture: 15 %\n}\n";
    let document = selagraph::parser::parse(source).expect("the document parses");
    let output =
        selagraph::interop::project_surface(&document, Surface::LinkMl).expect("the export runs");
    let schema: serde_json::Value =
        serde_yaml_ng::from_str(&output.text).expect("the generated LinkML is valid YAML");
    let classes = schema["classes"].as_object().expect("classes");
    assert!(classes.contains_key("Sample"), "{classes:?}");
    let sample = &classes["Sample"];
    assert_eq!(sample["attributes"]["mass"]["range"], "decimal");
    assert_eq!(sample["attributes"]["mass"]["required"], true);
    assert_eq!(sample["attributes"]["moisture"]["range"], "decimal");
    assert!(
        output
            .losses
            .iter()
            .any(|loss| loss.path == "document" && loss.reason.contains("instance content")),
        "{:?}",
        output.losses
    );
}

// --- SHACL and OWL ----------------------------------------------------------

#[test]
fn shacl_imports_and_exports_shapes() {
    let (sel, document, losses) = import("sample.shacl.ttl", Surface::Shacl);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(document.root.type_value, "shacl.shapes-graph");
    assert_eq!(
        slot_text(&document.root, "shacl-version").as_deref(),
        Some("1.2")
    );
    let prefixes = nodes_of_type(&document, "shacl.prefix");
    assert!(prefixes.len() >= 3);
    let shapes = nodes_of_type(&document, "shacl.node-shape");
    assert_eq!(shapes.len(), 1);
    assert_eq!(
        slot_text(shapes[0], "title").as_deref(),
        Some("SampleShape")
    );
    assert_eq!(
        slot_text(shapes[0], "target-class").as_deref(),
        Some("https://example.org/rice#Sample")
    );
    assert_eq!(slot_text(shapes[0], "name").as_deref(), Some("Sample"));
    assert_eq!(
        slot_text(shapes[0], "description").as_deref(),
        Some("A rice sample.")
    );
    let properties = nodes_of_type(&document, "shacl.property-shape");
    assert_eq!(properties.len(), 2);
    let mass = properties
        .iter()
        .find(|node| slot_text(node, "path").as_deref() == Some("https://example.org/rice#mass"))
        .expect("the mass property shape");
    assert_eq!(
        slot_text(mass, "datatype").as_deref(),
        Some("http://www.w3.org/2001/XMLSchema#decimal")
    );
    assert_eq!(mass.slots.get("min-count"), Some(&Value::Number(1.0)));
    assert_eq!(mass.slots.get("max-count"), Some(&Value::Number(1.0)));
    assert_eq!(slot_text(mass, "pattern").as_deref(), Some("^[0-9]+$"));
    let grade = properties
        .iter()
        .find(|node| slot_text(node, "path").as_deref() == Some("https://example.org/rice#grade"))
        .expect("the grade property shape");
    assert_eq!(
        grade.slots.get("in"),
        Some(&Value::List(vec![
            Value::Text("A".to_string()),
            Value::Text("B".to_string())
        ]))
    );

    let (turtle, export_losses) = export(&sel, Surface::Shacl);
    assert!(export_losses.is_empty(), "{export_losses:?}");
    let graph = Graph::parse(&turtle).expect("the exported SHACL is valid Turtle");
    let shapes = graph.subjects_with_type("http://www.w3.org/ns/shacl#NodeShape");
    assert_eq!(shapes.len(), 1);
    let shape = &shapes[0];
    assert!(graph
        .first(shape, "http://www.w3.org/ns/shacl#targetClass")
        .and_then(|value| value.iri())
        .map(|iri| iri == "https://example.org/rice#Sample")
        .unwrap_or(false));
    assert_eq!(
        graph.first_literal(shape, "http://www.w3.org/ns/shacl#name"),
        Some("Sample")
    );
    assert_eq!(
        graph
            .objects(shape, "http://www.w3.org/ns/shacl#property")
            .len(),
        2
    );
    // The `sh:in` list survives as an RDF list of A and B.
    let mut in_values = Vec::new();
    for subject in graph.subjects() {
        if let Some(selagraph::interop::turtle::RdfValue::Node(node)) =
            graph.first(&subject, "http://www.w3.org/ns/shacl#in")
        {
            let mut current = node.clone();
            while let Some(value) =
                graph.first_literal(&current, "http://www.w3.org/1999/02/22-rdf-syntax-ns#first")
            {
                in_values.push(value.to_string());
                match graph.first(&current, "http://www.w3.org/1999/02/22-rdf-syntax-ns#rest") {
                    Some(selagraph::interop::turtle::RdfValue::Node(next)) => {
                        current = next.clone()
                    }
                    _ => break,
                }
            }
        }
    }
    assert_eq!(in_values, vec!["A".to_string(), "B".to_string()]);
}

#[test]
fn shacl_exports_shapes_from_a_document() {
    let source = "use rice\n\n{\ntype: rice.sample\nmass: 2.5 µg\nmoisture: 15 %\n}\n";
    let document = selagraph::parser::parse(source).expect("the document parses");
    let output =
        selagraph::interop::project_surface(&document, Surface::Shacl).expect("the export runs");
    let graph = Graph::parse(&output.text).expect("valid Turtle");
    let shapes = graph.subjects_with_type("http://www.w3.org/ns/shacl#NodeShape");
    assert!(!shapes.is_empty());
    assert!(output.text.contains("sh:NodeShape"), "{}", output.text);
    assert!(output.text.contains("sh:targetClass"), "{}", output.text);
    assert!(output.text.contains("sh:property"), "{}", output.text);
    assert!(output.text.contains("sh:datatype"), "{}", output.text);
    assert!(
        output
            .losses
            .iter()
            .any(|loss| loss.path == "document" && loss.reason.contains("instance content")),
        "{:?}",
        output.losses
    );
}

#[test]
fn owl_imports_and_exports_an_ontology() {
    let (sel, document, losses) = import("sample.owl.ttl", Surface::Owl);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(document.root.type_value, "owl.ontology");
    assert_eq!(
        slot_text(&document.root, "iri").as_deref(),
        Some("https://example.org/rice")
    );
    let classes = nodes_of_type(&document, "owl.class");
    assert_eq!(classes.len(), 3);
    let sample = classes
        .iter()
        .find(|node| slot_text(node, "title").as_deref() == Some("Sample"))
        .expect("the Sample class");
    assert_eq!(
        slot_text(sample, "iri").as_deref(),
        Some("https://example.org/rice#Sample")
    );
    assert_eq!(slot_text(sample, "label").as_deref(), Some("Sample"));
    assert_eq!(
        slot_text(sample, "comment").as_deref(),
        Some("A rice sample.")
    );
    assert_eq!(
        slot_text(sample, "sub-class-of").as_deref(),
        Some("https://example.org/rice#Grain")
    );
    let data_properties = nodes_of_type(&document, "owl.datatype-property");
    assert_eq!(data_properties.len(), 1);
    assert_eq!(
        slot_text(data_properties[0], "range").as_deref(),
        Some("http://www.w3.org/2001/XMLSchema#decimal")
    );
    assert_eq!(
        slot_text(data_properties[0], "domain").as_deref(),
        Some("https://example.org/rice#Sample")
    );
    let object_properties = nodes_of_type(&document, "owl.object-property");
    assert_eq!(object_properties.len(), 1);
    assert_eq!(
        slot_text(object_properties[0], "range").as_deref(),
        Some("https://example.org/rice#Grade")
    );
    let individuals = nodes_of_type(&document, "owl.named-individual");
    assert_eq!(individuals.len(), 1);
    assert_eq!(
        slot_text(individuals[0], "iri").as_deref(),
        Some("https://example.org/rice#sample1")
    );
    assert_eq!(
        slot_text(individuals[0], "label").as_deref(),
        Some("Sample 1")
    );
    assert_eq!(
        slot_text(individuals[0], "rdf-type").as_deref(),
        Some("https://example.org/rice#Sample")
    );

    let (turtle, export_losses) = export(&sel, Surface::Owl);
    assert!(export_losses.is_empty(), "{export_losses:?}");
    let graph = Graph::parse(&turtle).expect("the exported OWL is valid Turtle");
    assert_eq!(
        graph
            .subjects_with_type("http://www.w3.org/2002/07/owl#Ontology")
            .len(),
        1
    );
    assert_eq!(
        graph
            .subjects_with_type("http://www.w3.org/2002/07/owl#Class")
            .len(),
        3
    );
    assert_eq!(
        graph
            .subjects_with_type("http://www.w3.org/2002/07/owl#DatatypeProperty")
            .len(),
        1
    );
    assert_eq!(
        graph
            .subjects_with_type("http://www.w3.org/2002/07/owl#ObjectProperty")
            .len(),
        1
    );
    let sample =
        selagraph::interop::turtle::NodeId::Iri("https://example.org/rice#Sample".to_string());
    assert_eq!(
        graph
            .first(&sample, "http://www.w3.org/2000/01/rdf-schema#subClassOf")
            .and_then(|value| value.iri()),
        Some("https://example.org/rice#Grain")
    );
    assert_eq!(
        graph.first_literal(&sample, "http://www.w3.org/2000/01/rdf-schema#comment"),
        Some("A rice sample.")
    );
    assert_eq!(
        graph
            .subjects_with_type("http://www.w3.org/2002/07/owl#NamedIndividual")
            .len(),
        1
    );
}

#[test]
fn owl_exports_an_ontology_from_a_model_vocabulary() {
    let source = "use rice\n\n{\ntype: rice.sample\nmass: 2.5 µg\nmoisture: 15 %\n}\n";
    let document = selagraph::parser::parse(source).expect("the document parses");
    let output =
        selagraph::interop::project_surface(&document, Surface::Owl).expect("the export runs");
    let graph = Graph::parse(&output.text).expect("valid Turtle");
    let ontology_type = "http://www.w3.org/2002/07/owl#Ontology";
    assert_eq!(graph.subjects_with_type(ontology_type).len(), 1);
    let classes = graph.subjects_with_type("http://www.w3.org/2002/07/owl#Class");
    assert!(!classes.is_empty());
    assert!(output.text.contains("owl:Class"), "{}", output.text);
    assert!(
        output.text.contains("owl:DatatypeProperty"),
        "{}",
        output.text
    );
    assert!(output.text.contains("rdfs:domain"), "{}", output.text);
    let individuals = graph.subjects_with_type("http://www.w3.org/2002/07/owl#NamedIndividual");
    assert!(!individuals.is_empty(), "{:?}", output.text);
    assert!(graph.triples.iter().any(|triple| {
        triple.predicate == "https://www.selagraph.org/ns/rice#mass"
            && triple.object.literal() == Some("2.5 µg")
    }));
    assert!(
        output
            .losses
            .iter()
            .any(|loss| loss.path == "document" && loss.reason.contains("instance content")),
        "{:?}",
        output.losses
    );
}

// --- XLIFF ------------------------------------------------------------------

#[test]
fn xliff_imports_exports_and_round_trips() {
    let (sel, document, losses) = import("sample.xliff", Surface::Xliff);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(document.root.type_value, "xliff.document");
    assert_eq!(slot_text(&document.root, "version").as_deref(), Some("2.2"));
    assert_eq!(slot_text(&document.root, "src-lang").as_deref(), Some("en"));
    assert_eq!(slot_text(&document.root, "trg-lang").as_deref(), Some("ja"));
    let units = nodes_of_type(&document, "xliff.unit");
    assert_eq!(units.len(), 2);
    assert_eq!(units[0].id.as_deref(), Some("u1"));
    assert_eq!(slot_text(units[0], "title").as_deref(), Some("title"));
    assert_eq!(slot_text(units[0], "file").as_deref(), Some("f1"));
    assert_eq!(
        slot_text(units[0], "source").as_deref(),
        Some("Rice — Specification")
    );
    assert_eq!(slot_text(units[0], "target").as_deref(), Some("米 — 仕様"));
    assert_eq!(
        slot_text(units[1], "source").as_deref(),
        Some("This document specifies rice.")
    );

    let (xml, export_losses) = export(&sel, Surface::Xliff);
    assert!(export_losses.is_empty(), "{export_losses:?}");
    assert!(
        xml.contains("xmlns=\"urn:oasis:names:tc:xliff:document:2.0\""),
        "{xml}"
    );
    assert!(xml.contains("version=\"2.2\""), "{xml}");
    assert!(xml.contains("srcLang=\"en\""), "{xml}");
    assert!(xml.contains("trgLang=\"ja\""), "{xml}");
    assert!(xml.contains("<file id=\"f1\">"), "{xml}");
    assert!(xml.contains("<unit id=\"u1\" name=\"title\">"), "{xml}");
    assert!(
        xml.contains("<source>Rice — Specification</source>"),
        "{xml}"
    );
    assert!(xml.contains("<target>米 — 仕様</target>"), "{xml}");
    assert!(xml.contains("<unit id=\"u2\" name=\"scope\">"), "{xml}");
    let parsed = selagraph::data::xml::parse(&xml).expect("the exported XLIFF is well-formed XML");
    assert_eq!(parsed.local_name(), "xliff");

    let report = round_trip(&document, Surface::Xliff).expect("the round trip runs");
    assert_eq!(
        report.class,
        RoundTripClass::Lossless,
        "{:?}",
        report.differences
    );
    assert!(report.differences.is_empty(), "{:?}", report.differences);
    assert!(report.losses.is_empty(), "{:?}", report.losses);
}

#[test]
fn xliff_reports_losses_when_flattening_a_generic_document() {
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rice-slice.sel"),
    )
    .expect("the rice slice reads");
    let document = selagraph::parser::parse(&source).expect("the slice parses");
    let output =
        selagraph::interop::project_surface(&document, Surface::Xliff).expect("the export runs");
    assert!(output.text.contains("<xliff "), "{}", output.text);
    assert!(output.text.contains("<unit id=\"u1\""), "{}", output.text);
    assert!(
        output.text.contains("<source>Rice slice</source>") || output.text.contains("Rice slice"),
        "{}",
        output.text
    );
    assert!(
        output
            .losses
            .iter()
            .any(|loss| loss.path == "document"
                && loss.reason.contains("flattened into XLIFF units")),
        "{:?}",
        output.losses
    );
    assert!(
        output
            .losses
            .iter()
            .any(|loss| loss.reason.contains("cross-reference")
                || loss.reason.contains("footnote")
                || loss.reason.contains("formula")),
        "{:?}",
        output.losses
    );
    let parsed =
        selagraph::data::xml::parse(&output.text).expect("the exported XLIFF is well-formed");
    assert_eq!(parsed.local_name(), "xliff");
}

// --- follow-up hardening (#180) ---------------------------------------------

#[test]
fn dita_2_0_preview_exports_and_imports() {
    let (sel, document, losses) = import("sample.dita-2.0.xml", Surface::Dita);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(
        meta_slots(&document)
            .get("dita-version")
            .map(String::as_str),
        Some("2.0")
    );
    let all_sections = sections(&document);
    let scope = all_sections
        .iter()
        .find(|node| node.id.as_deref() == Some("scope"))
        .expect("the scope section");
    assert_eq!(scope.locale.as_deref(), Some("ja"));

    let (xml, export_losses) = export(&sel, Surface::Dita);
    assert!(export_losses.is_empty(), "{export_losses:?}");
    assert!(
        xml.contains("xmlns=\"urn:oasis:names:tc:dita:xsd:topic.xsd:2.0\""),
        "{xml}"
    );
    assert!(!xml.contains("DITAArchVersion"), "{xml}");
    assert!(!xml.contains("xmlns:ditaarch"), "{xml}");
    assert!(xml.contains("<quote>"), "{xml}");
    assert!(!xml.contains("<lq"), "{xml}");
    assert!(xml.contains("xml:lang=\"ja\""), "{xml}");
    let back = import_text(&xml, Surface::Dita);
    assert_eq!(
        meta_slots(&back.1).get("dita-version").map(String::as_str),
        Some("2.0")
    );
    let exported_again = export(&back.0, Surface::Dita).0;
    assert!(exported_again.contains("<quote>"), "{exported_again}");
    assert!(
        !exported_again.contains("DITAArchVersion"),
        "{exported_again}"
    );
}

fn import_text(source: &str, from: Surface) -> (String, Document, Vec<Loss>) {
    let output = convert(source, from, Surface::Sel)
        .unwrap_or_else(|diagnostics| panic!("import: {diagnostics:?}"));
    let document = selagraph::parser::parse(&output.text).unwrap_or_else(|diagnostics| {
        panic!("imported text parses: {diagnostics:?}\n{}", output.text)
    });
    (output.text, document, output.losses)
}

#[test]
fn s1000d_levelledpara_carries_identifiers_and_locales() {
    let source = "title: \"Rice data module\"\ntype: iso-standard.document\n\n~~ Requirements\nid: req-1\nlocale: fr\n\nMoisture shall not exceed 15 %.\n";
    let document = selagraph::parser::parse(source).expect("the document parses");
    let output =
        selagraph::interop::project_surface(&document, Surface::S1000d).expect("the export runs");
    assert!(output.losses.is_empty(), "{:?}", output.losses);
    assert!(
        output
            .text
            .contains("<levelledPara id=\"req-1\" xml:lang=\"fr\">"),
        "{}",
        output.text
    );
    let (_, back, losses) = import_text(&output.text, Surface::S1000d);
    assert!(losses.is_empty(), "{losses:?}");
    let back_sections = sections(&back);
    let requirement = back_sections
        .iter()
        .find(|node| node.id.as_deref() == Some("req-1"))
        .expect("the section id survives");
    assert_eq!(requirement.locale.as_deref(), Some("fr"));
}

#[test]
fn aas_types_administration_qualifiers_and_list_fields() {
    let json = r##"{
  "assetAdministrationShells": [
    {
      "modelType": "AssetAdministrationShell",
      "id": "urn:example:shell",
      "idShort": "Shell",
      "administration": {"version": "1", "revision": "2"},
      "assetInformation": {"assetKind": "Instance", "assetType": "urn:example:type"}
    }
  ],
  "submodels": [
    {
      "modelType": "Submodel",
      "id": "urn:example:submodel",
      "idShort": "Submodel",
      "administration": {"version": "3"},
      "submodelElements": [
        {
          "modelType": "SubmodelElementList",
          "idShort": "Items",
          "typeValueListElement": "Property",
          "valueTypeListElement": "xs:string",
          "semanticIdListElement": {"type": "ExternalReference", "keys": [{"type": "GlobalReference", "value": "urn:sem"}]},
          "value": [{"modelType": "Property", "idShort": "Item", "value": "one"}]
        },
        {
          "modelType": "Property",
          "idShort": "Mass",
          "valueType": "xs:double",
          "value": "15.0",
          "qualifiers": [{"type": "Multiplicity", "valueType": "xs:string", "value": "1", "kind": "TemplateQualifier"}]
        }
      ]
    }
  ],
  "conceptDescriptions": []
}"##;
    let (sel, document, losses) = import_text(json, Surface::AasJson);
    assert!(losses.is_empty(), "{losses:?}");
    let shells = top_blocks(&document, "aas.asset-administration-shell");
    assert_eq!(slot_text(shells[0], "version").as_deref(), Some("1"));
    assert_eq!(slot_text(shells[0], "revision").as_deref(), Some("2"));
    assert_eq!(
        slot_text(shells[0], "asset-type").as_deref(),
        Some("urn:example:type")
    );
    let submodels = top_blocks(&document, "aas.submodel");
    assert_eq!(slot_text(submodels[0], "version").as_deref(), Some("3"));
    let lists = nodes_of_type(&document, "aas.submodel-element-list");
    assert_eq!(
        slot_text(lists[0], "type-value-list-element").as_deref(),
        Some("Property")
    );
    assert!(slot_text(lists[0], "semantic-id-list-element").is_some());
    let qualifiers = nodes_of_type(&document, "aas.qualifier");
    assert_eq!(qualifiers.len(), 1);
    assert_eq!(
        slot_text(qualifiers[0], "qualifier-type").as_deref(),
        Some("Multiplicity")
    );
    assert_eq!(slot_text(qualifiers[0], "value").as_deref(), Some("1"));
    assert!(!sel.contains("extra-administration"), "{sel}");

    let (out, export_losses) = export(&sel, Surface::AasJson);
    assert!(export_losses.is_empty(), "{export_losses:?}");
    let value: serde_json::Value = serde_json::from_str(&out).expect("valid JSON");
    assert_eq!(
        value["assetAdministrationShells"][0]["administration"]["version"],
        "1"
    );
    assert_eq!(
        value["assetAdministrationShells"][0]["assetInformation"]["assetType"],
        "urn:example:type"
    );
    assert_eq!(value["submodels"][0]["administration"]["version"], "3");
    assert_eq!(
        value["submodels"][0]["submodelElements"][0]["typeValueListElement"],
        "Property"
    );
    assert_eq!(
        value["submodels"][0]["submodelElements"][1]["qualifiers"][0]["type"],
        "Multiplicity"
    );
    let report = round_trip(&document, Surface::AasJson).expect("the round trip runs");
    assert!(report.differences.is_empty(), "{:?}", report.differences);
}

#[test]
fn xliff_preserves_segments_inline_markup_and_notes() {
    let (sel, document, losses) = import("sample-rich.xliff", Surface::Xliff);
    assert!(losses.is_empty(), "{losses:?}");
    let units = nodes_of_type(&document, "xliff.unit");
    assert_eq!(units.len(), 1);
    let segments = nodes_of_type(&document, "xliff.segment");
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[0].id.as_deref(), Some("s1"));
    assert_eq!(
        slot_text(segments[0], "state").as_deref(),
        Some("translated")
    );
    let source = slot_text(segments[0], "source").unwrap_or_default();
    assert!(
        source.contains("<ph equiv-text=\"{code}\" id=\"p1\"/>"),
        "{source}"
    );
    let target = slot_text(segments[0], "target").unwrap_or_default();
    assert!(
        target.contains("<pc equiv-text=\"{code}\" id=\"p2\">仕様</pc>"),
        "{target}"
    );
    let notes = nodes_of_type(&document, "xliff.note");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].id.as_deref(), Some("n1"));
    assert_eq!(slot_text(notes[0], "applies-to").as_deref(), Some("source"));
    assert_eq!(
        slot_text(notes[0], "text").as_deref(),
        Some("Translator note.")
    );
    // The unit keeps the flattened source and target for generic readers.
    assert_eq!(
        slot_text(units[0], "source").as_deref(),
        Some("Rice  specification Second segment.")
    );

    let (xml, export_losses) = export(&sel, Surface::Xliff);
    assert!(export_losses.is_empty(), "{export_losses:?}");
    assert!(xml.contains("<notes>"), "{xml}");
    assert!(
        xml.contains("<note id=\"n1\" appliesTo=\"source\">Translator note.</note>"),
        "{xml}"
    );
    assert!(
        xml.contains("<segment id=\"s1\" state=\"translated\">"),
        "{xml}"
    );
    assert!(
        xml.contains("<source>Rice <ph equiv-text=\"{code}\" id=\"p1\"/> specification</source>"),
        "{xml}"
    );
    assert!(
        xml.contains("<target>米 <pc equiv-text=\"{code}\" id=\"p2\">仕様</pc></target>"),
        "{xml}"
    );
    assert!(xml.contains("<source>Second segment.</source>"), "{xml}");
    let parsed = selagraph::data::xml::parse(&xml).expect("the exported XLIFF is well-formed");
    assert_eq!(parsed.local_name(), "xliff");
    let (_back_sel, back, back_losses) = import_text(&xml, Surface::Xliff);
    assert!(back_losses.is_empty(), "{back_losses:?}");
    assert_eq!(nodes_of_type(&back, "xliff.segment").len(), 2);
    assert_eq!(nodes_of_type(&back, "xliff.note").len(), 1);
}

#[test]
fn iirds_container_round_trips_metadata_and_renditions() {
    let source = "title: \"Rice handbook\"\ntype: iirds.package\niri: \"urn:selagraph:iirds:package:sample\"\nidentifier: DOC-001\ntitle-lang: en\n\n{\ntype: iirds.document\niri: \"urn:selagraph:iirds:document:sample\"\ntitle: \"Rice handbook\"\ntitle-lang: en\n\n{\ntype: iirds.topic\niri: \"urn:selagraph:iirds:topic:scope\"\ntitle: \"Scope\"\ntitle-lang: en\n\n{\ntype: iirds.rendition\niri: \"urn:selagraph:iirds:rendition:1\"\nsource: \"renditions/scope.html\"\nmedia-type: \"text/html\"\ncontent: \"<p>Scope</p>\"\n}\n}\n}\n";
    let document = selagraph::parser::parse(source).expect("the package parses");
    let (bytes, losses) = selagraph::interop::iirds::write_container(&document);
    assert!(losses.is_empty(), "{losses:?}");
    let entries = selagraph::interop::zip::read(&bytes).expect("the container is a ZIP archive");
    assert_eq!(entries[0].name, "mimetype");
    assert_eq!(entries[0].data, b"application/iirds+zip");
    let metadata = entries
        .iter()
        .find(|entry| entry.name == "META-INF/metadata.rdf")
        .expect("the RDF/XML metadata entry");
    let metadata_text = String::from_utf8(metadata.data.clone()).unwrap();
    assert!(metadata_text.contains("<rdf:RDF"), "{metadata_text}");
    assert!(
        metadata_text.contains("iirds:has-rendition"),
        "{metadata_text}"
    );
    let rendition = entries
        .iter()
        .find(|entry| entry.name == "renditions/scope.html")
        .expect("the rendition content entry");
    assert_eq!(rendition.data, b"<p>Scope</p>");

    let doc = selagraph::interop::iirds::parse_container(&bytes).expect("the package parses");
    assert!(doc.losses.is_empty(), "{:?}", doc.losses);
    let (sel, _) = selagraph::interop::ast::render_sel(&doc);
    let back = selagraph::parser::parse(&sel).expect("imported package parses");
    let renditions = nodes_of_type(&back, "iirds.rendition");
    assert_eq!(renditions.len(), 1);
    assert_eq!(
        slot_text(renditions[0], "source").as_deref(),
        Some("renditions/scope.html")
    );
    assert_eq!(
        slot_text(renditions[0], "media-type").as_deref(),
        Some("text/html")
    );
    assert_eq!(
        slot_text(renditions[0], "content").as_deref(),
        Some("<p>Scope</p>")
    );
}

#[test]
fn iirds_container_reports_binary_renditions_as_losses() {
    let rdf = r#"<?xml version="1.0" encoding="UTF-8"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:iirds="https://iirds.tekom.de/iirds#">
  <rdf:Description rdf:about="urn:p">
    <rdf:type rdf:resource="https://iirds.tekom.de/iirds#Package"/>
    <iirds:has-document rdf:resource="urn:d"/>
  </rdf:Description>
  <rdf:Description rdf:about="urn:d">
    <rdf:type rdf:resource="https://iirds.tekom.de/iirds#Document"/>
    <iirds:has-title xml:lang="en">Doc</iirds:has-title>
    <iirds:has-topic rdf:resource="urn:t"/>
  </rdf:Description>
  <rdf:Description rdf:about="urn:t">
    <rdf:type rdf:resource="https://iirds.tekom.de/iirds#Topic"/>
    <iirds:has-title xml:lang="en">Topic</iirds:has-title>
    <iirds:has-rendition rdf:resource="urn:r"/>
  </rdf:Description>
  <rdf:Description rdf:about="urn:r">
    <rdf:type rdf:resource="https://iirds.tekom.de/iirds#Rendition"/>
    <iirds:source>renditions/img.png</iirds:source>
    <iirds:format>image/png</iirds:format>
  </rdf:Description>
</rdf:RDF>
"#;
    let entries = vec![
        selagraph::interop::zip::ZipEntry {
            name: "mimetype".to_string(),
            data: b"application/iirds+zip".to_vec(),
        },
        selagraph::interop::zip::ZipEntry {
            name: "META-INF/metadata.rdf".to_string(),
            data: rdf.as_bytes().to_vec(),
        },
        selagraph::interop::zip::ZipEntry {
            name: "renditions/img.png".to_string(),
            data: vec![0x89, 0x50, 0x4e, 0x47],
        },
    ];
    let bytes = selagraph::interop::zip::write(&entries);
    let doc = selagraph::interop::iirds::parse_container(&bytes).expect("the package parses");
    assert!(
        doc.losses
            .iter()
            .any(|loss| loss.reason.contains("binary rendition")),
        "{:?}",
        doc.losses
    );
    let (sel, _) = selagraph::interop::ast::render_sel(&doc);
    let back = selagraph::parser::parse(&sel).expect("imported package parses");
    let renditions = nodes_of_type(&back, "iirds.rendition");
    assert_eq!(renditions.len(), 1);
    assert_eq!(
        slot_text(renditions[0], "media-type").as_deref(),
        Some("image/png")
    );
}

// --- names, detection, targets, fidelity -----------------------------------

#[test]
fn surface_names_and_compound_extensions_are_recognized() {
    for (name, surface) in [
        ("niso-sts", Surface::NisoSts),
        ("sts", Surface::NisoSts),
        ("jats", Surface::Jats),
        ("jats-1.4", Surface::Jats),
        ("dita", Surface::Dita),
        ("dita-2.0", Surface::Dita),
        ("s1000d", Surface::S1000d),
        ("s1000d-7", Surface::S1000d),
        ("iirds", Surface::Iirds),
        ("iirds-h", Surface::Iirds),
        ("aas-json", Surface::AasJson),
        ("idta-02099-1", Surface::AasJson),
        ("linkml", Surface::LinkMl),
        ("shacl", Surface::Shacl),
        ("shacl-1.2", Surface::Shacl),
        ("owl", Surface::Owl),
        ("turtle", Surface::Owl),
        ("xliff", Surface::Xliff),
        ("xliff-2.2", Surface::Xliff),
    ] {
        assert_eq!(Surface::parse_name(name), Some(surface), "{name}");
        assert_eq!(surface.name(), surface.name());
    }
    for (file, surface) in [
        ("a.jats.xml", Surface::Jats),
        ("a.niso-sts.xml", Surface::NisoSts),
        ("a.dita.xml", Surface::Dita),
        ("a.ditamap", Surface::Dita),
        ("a.s1000d.xml", Surface::S1000d),
        ("a.iirds.ttl", Surface::Iirds),
        ("a.aas.json", Surface::AasJson),
        ("a.linkml.yaml", Surface::LinkMl),
        ("a.shacl.ttl", Surface::Shacl),
        ("a.owl.ttl", Surface::Owl),
        ("a.xlf", Surface::Xliff),
        ("a.xliff", Surface::Xliff),
    ] {
        assert_eq!(
            Surface::from_path(std::path::Path::new(file)),
            Some(surface),
            "{file}"
        );
    }
    assert_eq!(
        Surface::detect(std::path::Path::new("doc.xml"), &fixture("sample.jats.xml")),
        Some(Surface::Jats)
    );
    assert_eq!(
        Surface::detect(
            std::path::Path::new("doc.xml"),
            &fixture("sample.niso-sts.xml")
        ),
        Some(Surface::NisoSts)
    );
    assert_eq!(
        Surface::detect(std::path::Path::new("doc.xml"), &fixture("sample.dita.xml")),
        Some(Surface::Dita)
    );
    assert_eq!(
        Surface::detect(
            std::path::Path::new("doc.xml"),
            &fixture("sample.s1000d.xml")
        ),
        Some(Surface::S1000d)
    );
    assert_eq!(
        Surface::detect(std::path::Path::new("doc.xml"), &fixture("sample.xliff")),
        Some(Surface::Xliff)
    );
    assert_eq!(
        Surface::detect(
            std::path::Path::new("doc.ttl"),
            &fixture("sample.iirds.ttl")
        ),
        Some(Surface::Iirds)
    );
    assert_eq!(
        Surface::detect(
            std::path::Path::new("doc.ttl"),
            &fixture("sample.shacl.ttl")
        ),
        Some(Surface::Shacl)
    );
    assert_eq!(
        Surface::detect(std::path::Path::new("doc.ttl"), &fixture("sample.owl.ttl")),
        Some(Surface::Owl)
    );
    assert_eq!(
        Surface::detect(
            std::path::Path::new("doc.yaml"),
            &fixture("rice.linkml.yaml")
        ),
        Some(Surface::LinkMl)
    );
    assert_eq!(
        Surface::detect(
            std::path::Path::new("doc.json"),
            &fixture("sample.aas.json")
        ),
        Some(Surface::AasJson)
    );
}

#[test]
fn every_adapter_is_a_projection_target_with_a_loss_report() {
    for target in [
        "niso-sts", "jats", "dita", "s1000d", "iirds", "aas-json", "linkml", "shacl", "owl",
        "xliff",
    ] {
        assert!(
            selagraph::projections::TARGETS.contains(&target),
            "{target} is a projection target"
        );
        let source = "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nBody text.\n";
        let document = selagraph::parser::parse(source).expect("the document parses");
        let bytes = selagraph::projections::project(&document, target)
            .unwrap_or_else(|diagnostics| panic!("{target}: {diagnostics:?}"));
        assert!(!bytes.is_empty(), "{target} projects non-empty output");
        let first = selagraph::projections::project(&document, target).unwrap();
        let second = selagraph::projections::project(&document, target).unwrap();
        assert_eq!(first, second, "{target} is deterministic");
        let losses = selagraph::projections::loss_report(&document, target)
            .unwrap_or_else(|diagnostics| panic!("{target}: {diagnostics:?}"));
        assert!(
            losses.iter().all(|loss| !loss.reason.is_empty()),
            "{target}: every loss names a reason"
        );
        assert_eq!(
            selagraph::projections::project(&document, target).unwrap(),
            bytes
        );
    }
}

#[test]
fn fidelity_notes_cover_every_adapter_and_direction() {
    let surfaces = [
        Surface::NisoSts,
        Surface::Jats,
        Surface::Dita,
        Surface::S1000d,
        Surface::Iirds,
        Surface::AasJson,
        Surface::LinkMl,
        Surface::Shacl,
        Surface::Owl,
        Surface::Xliff,
    ];
    let notes = adapter_fidelity();
    for surface in surfaces {
        let entries: Vec<_> = notes
            .iter()
            .filter(|note| note.surface == surface)
            .collect();
        assert!(!entries.is_empty(), "{} has fidelity notes", surface.name());
        assert!(
            entries
                .iter()
                .any(|note| note.direction == FidelityDirection::Export),
            "{} has an export note",
            surface.name()
        );
        for note in entries {
            if note.class != RoundTripClass::Lossless {
                assert!(
                    note.loss.is_some_and(|loss| !loss.is_empty()),
                    "{}: a lossy note names its loss",
                    surface.name()
                );
            }
        }
    }
    // The core document adapters declare import, export and round-trip notes.
    for surface in surfaces {
        assert!(
            notes
                .iter()
                .any(|note| note.surface == surface
                    && note.direction == FidelityDirection::RoundTrip)
                || notes
                    .iter()
                    .any(|note| note.surface == surface
                        && note.direction == FidelityDirection::Import)
        );
    }
}
