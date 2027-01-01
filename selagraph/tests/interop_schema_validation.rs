//! Schema validation of the interoperability adapters
//! (selagraph/selagraph-rs#180).
//!
//! Every exported fixture is validated against the published structural
//! profile of its standard: the root element and namespace, the required
//! attributes and child elements, the namespace consistency of every element
//! and the well-formedness of the output. SHACL, OWL and LinkML outputs are
//! validated as Turtle graphs / YAML mappings with their required shapes.
//!
//! Where authoritative XSDs are available locally, the test also validates
//! the XML exports with `xmllint --schema`: set `SELAGRAPH_INTEROP_SCHEMA_DIR`
//! to a directory holding `niso-sts.xsd`, `jats.xsd`, `dita-topic.xsd`,
//! `dita-map.xsd`, `s1000d.xsd` and `xliff.xsd` (files that are absent are
//! skipped). The structural profile always runs, so the gate holds without
//! network access or external schema files.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use selagraph::data::xml::{self, Element};
use selagraph::interop::turtle::Graph;
use selagraph::interop::{convert, Surface};

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/interop")
        .join(name);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn export(name: &str, from: Surface, to: Surface) -> (String, Vec<selagraph::projections::Loss>) {
    let output = convert(&fixture(name), from, to)
        .unwrap_or_else(|diagnostics| panic!("{name} imports: {diagnostics:?}"));
    let projected = convert(&output.text, Surface::Sel, to)
        .unwrap_or_else(|diagnostics| panic!("{name} exports to {}: {diagnostics:?}", to.name()));
    (projected.text, projected.losses)
}

fn assert_all_elements_in_namespace(root: &Element, allowed: &[&str]) {
    fn walk(element: &Element, root_ns: &str, allowed: &[&str]) {
        if element.name.contains(':') {
            let prefix = element
                .name
                .split_once(':')
                .map(|(prefix, _)| prefix)
                .unwrap_or("");
            assert!(
                allowed.contains(&prefix),
                "the element `<{}>` uses a namespace prefix outside the profile",
                element.name
            );
        }
        let _ = root_ns;
        for child in &element.children {
            walk(child, root_ns, allowed);
        }
    }
    let root_ns = root.attribute("xmlns").unwrap_or("");
    walk(root, root_ns, allowed);
}

fn default_namespace(element: &Element) -> &str {
    element.attribute("xmlns").unwrap_or("")
}

fn xmllint_validate(label: &str, schema_file: &str, xml: &str) {
    let Some(dir) = std::env::var_os("SELAGRAPH_INTEROP_SCHEMA_DIR") else {
        return;
    };
    let schema = Path::new(&dir).join(schema_file);
    if !schema.is_file() {
        return;
    }
    let Ok(status) = Command::new("xmllint").arg("--version").output() else {
        return;
    };
    if !status.status.success() {
        return;
    }
    let unique = std::process::id();
    let path = std::env::temp_dir().join(format!("selagraph-interop-{unique}-{label}.xml"));
    fs::write(&path, xml).expect("the export is written");
    let output = Command::new("xmllint")
        .arg("--noout")
        .arg("--schema")
        .arg(&schema)
        .arg(&path)
        .output()
        .expect("xmllint runs");
    fs::remove_file(&path).ok();
    assert!(
        output.status.success(),
        "{label} does not validate against {}: {}",
        schema.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn niso_sts_export_matches_its_structural_profile() {
    let (xml, losses) = export("sample.niso-sts.xml", Surface::NisoSts, Surface::NisoSts);
    assert!(losses.is_empty(), "{losses:?}");
    let root = xml::parse(&xml).expect("well-formed XML");
    assert_eq!(root.local_name(), "standard");
    assert_eq!(
        default_namespace(&root),
        "http://www.niso.org/schemas/sts/1.2"
    );
    assert!(root.child("std-meta").is_some(), "std-meta is present");
    assert!(root.child("body").is_some(), "body is present");
    let body = root.child("body").expect("body");
    let sections = body
        .children
        .iter()
        .filter(|child| child.local_name() == "sec")
        .count();
    assert!(sections >= 1, "the body carries sections");
    let identifier = root
        .children
        .iter()
        .find_map(|child| {
            if child.local_name() == "std-meta" {
                child
                    .children
                    .iter()
                    .find(|entry| entry.local_name() == "identifier")
            } else {
                None
            }
        })
        .or_else(|| {
            root.children.iter().find_map(|child| {
                if child.local_name() == "std-meta" {
                    fn find(element: &Element) -> Option<&Element> {
                        if element.local_name() == "identifier" {
                            return Some(element);
                        }
                        element.children.iter().find_map(find)
                    }
                    child.children.iter().find_map(find)
                } else {
                    None
                }
            })
        });
    if let Some(identifier) = identifier {
        assert!(identifier.attribute("content-type").is_some());
    }
    assert_all_elements_in_namespace(&root, &["xlink", "mml", "m"]);
    xmllint_validate("niso-sts", "niso-sts.xsd", &xml);
}

#[test]
fn jats_export_matches_its_structural_profile() {
    let (xml, losses) = export("sample.jats.xml", Surface::Jats, Surface::Jats);
    assert!(losses.is_empty(), "{losses:?}");
    let root = xml::parse(&xml).expect("well-formed XML");
    assert_eq!(root.local_name(), "article");
    assert_eq!(
        default_namespace(&root),
        "http://jats.nlm.nih.gov/ns/archiving/1.4/"
    );
    assert_eq!(root.attribute("dtd-version"), Some("1.4"));
    assert!(root.child("front").is_some(), "front matter is present");
    assert!(root.child("body").is_some(), "body is present");
    assert!(
        root.child("front")
            .and_then(|front| front.child("article-meta"))
            .and_then(|meta| meta.child("title-group"))
            .and_then(|group| group.child("article-title"))
            .is_some(),
        "article-title is present"
    );
    assert_all_elements_in_namespace(&root, &["xlink", "mml", "m"]);
    xmllint_validate("jats", "jats.xsd", &xml);
}

#[test]
fn dita_exports_match_their_structural_profiles() {
    let (xml, losses) = export("sample.dita.xml", Surface::Dita, Surface::Dita);
    assert!(losses.is_empty(), "{losses:?}");
    let root = xml::parse(&xml).expect("well-formed XML");
    assert_eq!(root.local_name(), "topic");
    assert_eq!(
        default_namespace(&root),
        "urn:oasis:names:tc:dita:xsd:topic.xsd:1.3"
    );
    assert_eq!(
        root.attribute("DITAArchVersion"),
        Some("1.3"),
        "DITA 1.3 carries DITAArchVersion"
    );
    assert!(root.attribute("id").is_some(), "the topic carries an id");
    assert!(root.child("title").is_some());
    assert!(root.child("body").is_some());
    assert_all_elements_in_namespace(&root, &["ditaarch", "xlink"]);
    xmllint_validate("dita-topic", "dita-topic.xsd", &xml);

    let (map_xml, map_losses) = export("sample.dita-map.xml", Surface::Dita, Surface::Dita);
    assert!(map_losses.is_empty(), "{map_losses:?}");
    let map = xml::parse(&map_xml).expect("well-formed XML");
    assert_eq!(map.local_name(), "map");
    assert_eq!(
        default_namespace(&map),
        "urn:oasis:names:tc:dita:xsd:map.xsd:1.3"
    );
    assert!(map.child("title").is_some());
    xmllint_validate("dita-map", "dita-map.xsd", &map_xml);

    // DITA 2.0 preview: the 2.0 namespace, no DITAArchVersion attribute, and
    // the DITA 2.0 `quote` element instead of `lq`.
    let (v2_xml, v2_losses) = export("sample.dita-2.0.xml", Surface::Dita, Surface::Dita);
    assert!(v2_losses.is_empty(), "{v2_losses:?}");
    let v2 = xml::parse(&v2_xml).expect("well-formed XML");
    assert_eq!(v2.local_name(), "topic");
    assert_eq!(
        default_namespace(&v2),
        "urn:oasis:names:tc:dita:xsd:topic.xsd:2.0"
    );
    assert!(v2.attribute("DITAArchVersion").is_none());
    let body = v2.child("body").expect("body");
    let section = body.child("section").expect("section");
    assert!(
        section
            .children
            .iter()
            .any(|child| child.local_name() == "quote"),
        "DITA 2.0 uses the quote element"
    );
    assert!(
        !section
            .children
            .iter()
            .any(|child| child.local_name() == "lq"),
        "DITA 2.0 does not use lq"
    );
}

#[test]
fn s1000d_exports_match_their_structural_profile() {
    let (xml, losses) = export("sample.s1000d.xml", Surface::S1000d, Surface::S1000d);
    assert!(losses.is_empty(), "{losses:?}");
    let root = xml::parse(&xml).expect("well-formed XML");
    assert_eq!(root.local_name(), "dmodule");
    assert_eq!(
        default_namespace(&root),
        "http://www.s1000d.org/S1000D_6/xml_schema_flat"
    );
    let ident = root
        .child("identAndStatusSection")
        .expect("identAndStatusSection");
    fn find_descendant<'a>(element: &'a Element, name: &str) -> Option<&'a Element> {
        if element.local_name() == name {
            return Some(element);
        }
        element
            .children
            .iter()
            .find_map(|child| find_descendant(child, name))
    }
    let dm_code = find_descendant(ident, "dmCode").expect("dmCode");
    for attribute in [
        "modelIdentCode",
        "systemDiffCode",
        "systemCode",
        "subSystemCode",
        "subSubSystemCode",
        "assyCode",
        "disassyCode",
        "disassyCodeVariant",
        "infoCode",
        "infoCodeVariant",
        "itemLocationCode",
    ] {
        assert!(
            dm_code.attribute(attribute).is_some(),
            "dmCode carries {attribute}"
        );
    }
    let content = root.child("content").expect("content");
    assert!(
        content
            .children
            .iter()
            .any(|child| child.local_name() == "description"),
        "description is present"
    );
    xmllint_validate("s1000d-dmodule", "s1000d.xsd", &xml);

    let (brex_xml, brex_losses) = export("sample.brex.xml", Surface::S1000d, Surface::S1000d);
    assert!(brex_losses.is_empty(), "{brex_losses:?}");
    let brex = xml::parse(&brex_xml).expect("well-formed XML");
    assert_eq!(brex.local_name(), "brex");
    assert_eq!(
        default_namespace(&brex),
        "http://www.s1000d.org/S1000D_6/xml_schema_flat"
    );
    assert!(brex.child("identAndStatusSection").is_some());
    assert!(brex.child("content").is_some());
    assert!(brex_xml.contains("modelIdentCode=\"RICE\""), "{brex_xml}");
    xmllint_validate("s1000d-brex", "s1000d.xsd", &brex_xml);
}

#[test]
fn xliff_exports_match_their_structural_profile() {
    for (fixture_name, label) in [
        ("sample.xliff", "xliff"),
        ("sample-rich.xliff", "xliff-rich"),
    ] {
        let (xml, losses) = export(fixture_name, Surface::Xliff, Surface::Xliff);
        assert!(losses.is_empty(), "{losses:?}");
        let root = xml::parse(&xml).expect("well-formed XML");
        assert_eq!(root.local_name(), "xliff");
        assert_eq!(
            default_namespace(&root),
            "urn:oasis:names:tc:xliff:document:2.0"
        );
        assert!(root
            .attribute("version")
            .is_some_and(|version| version.starts_with("2.")));
        assert!(root.attribute("srcLang").is_some());
        for file in root
            .children
            .iter()
            .filter(|child| child.local_name() == "file")
        {
            assert!(file.attribute("id").is_some(), "a file carries an id");
            for unit in file
                .children
                .iter()
                .filter(|child| child.local_name() == "unit")
            {
                assert!(unit.attribute("id").is_some(), "a unit carries an id");
                for segment in unit
                    .children
                    .iter()
                    .filter(|child| child.local_name() == "segment")
                {
                    assert!(segment
                        .children
                        .iter()
                        .any(|child| child.local_name() == "source"));
                }
            }
        }
        xmllint_validate(label, "xliff.xsd", &xml);
    }
}

#[test]
fn semantic_exports_match_their_structural_profiles() {
    let (shacl, shacl_losses) = export("sample.shacl.ttl", Surface::Shacl, Surface::Shacl);
    assert!(shacl_losses.is_empty(), "{shacl_losses:?}");
    let graph = Graph::parse(&shacl).expect("valid Turtle");
    assert!(!graph
        .subjects_with_type("http://www.w3.org/ns/shacl#NodeShape")
        .is_empty());

    let (owl, owl_losses) = export("sample.owl.ttl", Surface::Owl, Surface::Owl);
    assert!(owl_losses.is_empty(), "{owl_losses:?}");
    let graph = Graph::parse(&owl).expect("valid Turtle");
    assert_eq!(
        graph
            .subjects_with_type("http://www.w3.org/2002/07/owl#Ontology")
            .len(),
        1
    );

    let (linkml, linkml_losses) = export("rice.linkml.yaml", Surface::LinkMl, Surface::LinkMl);
    assert!(linkml_losses.is_empty(), "{linkml_losses:?}");
    let schema: serde_json::Value = serde_yaml_ng::from_str(&linkml).expect("valid LinkML YAML");
    assert!(schema["id"].is_string());
    assert!(schema["classes"].is_object());
    assert!(schema["slots"].is_object());
}
