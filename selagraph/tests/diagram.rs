//! Diagram surfaces (Extension 2, *Mermaid and PlantUML*; Extension 9,
//! *Diagrams*) and the R4 visual/domain projection targets.

use std::path::PathBuf;

use selagraph::algebra::diagram::Diagram;
use selagraph::core::{Document, Value};
use selagraph::projections::{loss_report, matrix, project, unsupported_target_reason};

fn document(source: &str) -> Document {
    selagraph::parser::parse(source).expect("the document parses")
}

const MERMAID_SEQUENCE: &str = "{\ntype: diagram\nsurface: mermaid\nkind: sequence\n\nsequenceDiagram\n  participant A as Author\n  participant M as Model\n  A->>M: declare\n  M-->>A: resolve\n}\n";

const PLANTUML_SEQUENCE: &str = "{\ntype: diagram\nsurface: plantuml\nkind: sequence\n\n@startuml\nparticipant \"Author\" as A\nparticipant \"Model\" as M\nA -> M: declare\nM --> A: resolve\n@enduml\n}\n";

const MERMAID_CLASS: &str = "{\ntype: diagram\nsurface: mermaid\nkind: class\n\nclassDiagram\n  class Concept\n  class Designation\n  Concept \"1\" -- \"*\" Designation\n}\n";

const PLANTUML_CLASS: &str = "{\ntype: diagram\nsurface: plantuml\nkind: class\n\n@startuml\nclass Concept\nclass Designation\nConcept \"1\" -- \"*\" Designation\n@enduml\n}\n";

#[test]
fn a_mermaid_sequence_diagram_reads_into_the_diagram_model() {
    let diagram = Diagram::parse("mermaid", &source_text(MERMAID_SEQUENCE))
        .expect("the Mermaid diagram parses");
    assert_eq!(diagram.kind, "sequence");
    let ids: Vec<&str> = diagram.nodes.iter().map(|node| node.id.as_str()).collect();
    assert_eq!(ids, vec!["A", "M"]);
    assert_eq!(diagram.nodes[0].label, "Author");
    assert_eq!(diagram.nodes[1].label, "Model");
    assert_eq!(diagram.edges.len(), 2);
    assert_eq!(
        (
            diagram.edges[0].from.as_str(),
            diagram.edges[0].to.as_str(),
            diagram.edges[0].label.as_deref(),
            diagram.edges[0].dashed
        ),
        ("A", "M", Some("declare"), false)
    );
    assert_eq!(
        (
            diagram.edges[1].from.as_str(),
            diagram.edges[1].to.as_str(),
            diagram.edges[1].label.as_deref(),
            diagram.edges[1].dashed
        ),
        ("M", "A", Some("resolve"), true)
    );
}

#[test]
fn a_plantuml_class_diagram_reads_into_the_diagram_model() {
    let diagram = Diagram::parse("plantuml", &source_text(PLANTUML_CLASS))
        .expect("the PlantUML diagram parses");
    assert_eq!(diagram.kind, "class");
    let ids: Vec<&str> = diagram.nodes.iter().map(|node| node.id.as_str()).collect();
    assert_eq!(ids, vec!["Concept", "Designation"]);
    assert_eq!(diagram.edges.len(), 1);
    let edge = &diagram.edges[0];
    assert_eq!(edge.from, "Concept");
    assert_eq!(edge.to, "Designation");
    assert_eq!(edge.from_multiplicity.as_deref(), Some("1"));
    assert_eq!(edge.to_multiplicity.as_deref(), Some("*"));
    assert_eq!(edge.relation, "association");
    assert!(!edge.dashed);
}

#[test]
fn the_same_diagram_read_from_mermaid_and_plantuml_is_equal() {
    let sequence_mermaid = Diagram::parse("mermaid", &source_text(MERMAID_SEQUENCE)).unwrap();
    let sequence_plantuml = Diagram::parse("plantuml", &source_text(PLANTUML_SEQUENCE)).unwrap();
    assert_eq!(sequence_mermaid, sequence_plantuml);

    let class_mermaid = Diagram::parse("mermaid", &source_text(MERMAID_CLASS)).unwrap();
    let class_plantuml = Diagram::parse("plantuml", &source_text(PLANTUML_CLASS)).unwrap();
    assert_eq!(class_mermaid, class_plantuml);
}

#[test]
fn the_diagram_model_renders_back_to_both_surfaces() {
    let diagram = Diagram::parse("mermaid", &source_text(MERMAID_SEQUENCE)).unwrap();
    let plantuml = diagram.render("plantuml").expect("renders PlantUML");
    assert!(plantuml.starts_with("@startuml\n"), "{plantuml}");
    assert!(
        plantuml.contains("participant \"Author\" as A"),
        "{plantuml}"
    );
    assert!(plantuml.contains("A -> M: declare"), "{plantuml}");
    assert!(plantuml.contains("M --> A: resolve"), "{plantuml}");
    assert!(plantuml.trim_end().ends_with("@enduml"));
    assert_eq!(
        Diagram::parse("plantuml", &plantuml).expect("the rendered PlantUML parses"),
        diagram
    );
    let mermaid = diagram.render("mermaid").expect("renders Mermaid");
    assert!(mermaid.starts_with("sequenceDiagram\n"), "{mermaid}");
    assert_eq!(
        Diagram::parse("mermaid", &mermaid).expect("the rendered Mermaid parses"),
        diagram
    );

    let class = Diagram::parse("plantuml", &source_text(PLANTUML_CLASS)).unwrap();
    let mermaid = class.render("mermaid").expect("renders Mermaid");
    assert!(mermaid.starts_with("classDiagram\n"), "{mermaid}");
    assert!(
        mermaid.contains("Concept \"1\" -- \"*\" Designation"),
        "{mermaid}"
    );
    assert_eq!(
        Diagram::parse("mermaid", &mermaid).expect("the rendered Mermaid parses"),
        class
    );
}

#[test]
fn a_diagram_renders_to_svg() {
    let diagram = Diagram::parse("mermaid", &source_text(MERMAID_SEQUENCE)).unwrap();
    let svg = diagram.to_svg();
    assert!(
        svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""),
        "{svg}"
    );
    assert!(svg.contains("Author"), "{svg}");
    assert!(svg.contains("declare"), "{svg}");
    assert!(svg.trim_end().ends_with("</svg>"));
    assert_eq!(svg, diagram.to_svg(), "the SVG is deterministic");

    let class = Diagram::parse("plantuml", &source_text(PLANTUML_CLASS)).unwrap();
    let svg = class.to_svg();
    assert!(svg.contains(">Concept<"), "{svg}");
    assert!(svg.contains("<line "), "{svg}");
}

#[test]
fn a_malformed_diagram_surface_is_sg_surface_001() {
    for (surface, source) in [
        ("mermaid", "sequenceDiagram\n  A->>M: declare\nalt broken\n"),
        ("mermaid", "notADiagram\n  A\n"),
        ("plantuml", "@startuml\nclass Broken\n"),
        ("plantuml", "class Broken\n@enduml\n"),
    ] {
        let text = format!("{{\ntype: diagram\nsurface: {surface}\nkind: sequence\n\n{source}}}\n");
        let error = selagraph::parser::parse(&text)
            .expect_err("the malformed diagram surface is diagnosed");
        assert!(
            error
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Surface-001"),
            "{surface}: {error:?}"
        );
    }
}

fn source_text(source: &str) -> String {
    // The diagram block content is the text after the first blank line,
    // before the closing brace.
    let body = source
        .split_once("\n\n")
        .map(|(_, rest)| rest)
        .unwrap_or(source);
    body.trim_end().trim_end_matches('}').trim().to_string()
}

#[test]
fn a_diagram_document_projects_to_mermaid_plantuml_and_svg() {
    let document = document(MERMAID_SEQUENCE);
    let mermaid =
        String::from_utf8(project(&document, "mermaid").expect("mermaid projects")).expect("UTF-8");
    assert!(mermaid.contains("sequenceDiagram"), "{mermaid}");
    assert!(mermaid.contains("A->>M: declare"), "{mermaid}");
    let plantuml = String::from_utf8(project(&document, "plantuml").expect("plantuml projects"))
        .expect("UTF-8");
    assert!(plantuml.contains("@startuml"), "{plantuml}");
    assert!(plantuml.contains("A -> M: declare"), "{plantuml}");
    assert_eq!(
        String::from_utf8(project(&document, "svg").expect("svg projects")).unwrap(),
        selagraph::projections::to_svg(&document),
        "the document svg target renders the graph"
    );
    let losses = loss_report(&document, "mermaid").expect("a loss report");
    assert!(losses.iter().any(|loss| loss.reason.contains("diagram")));
}

#[test]
fn a_plantuml_diagram_document_converts_to_mermaid_through_the_model() {
    let document = document(PLANTUML_CLASS);
    let mermaid =
        String::from_utf8(project(&document, "mermaid").expect("mermaid projects")).expect("UTF-8");
    assert!(mermaid.contains("classDiagram"), "{mermaid}");
    assert!(
        mermaid.contains("Concept \"1\" -- \"*\" Designation"),
        "{mermaid}"
    );
    assert!(
        !mermaid.contains("@startuml"),
        "the PlantUML wrapper is not carried into Mermaid: {mermaid}"
    );
}

#[test]
fn the_samples_diagram_loads_the_diagram_module_and_projects() {
    let samples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../testsuite/samples");
    let path = samples.join("diagram.sel");
    if !path.is_file() {
        return;
    }
    let source = std::fs::read_to_string(&path).expect("the sample reads");
    let document = selagraph::parser::parse_with_base(&source, Some(&samples))
        .unwrap_or_else(|diagnostics| panic!("{}: {diagnostics:?}", path.display()));
    assert!(
        document.vocabulary.has_module("diagram"),
        "`use diagram` loads the built-in diagram module"
    );
    let mermaid =
        String::from_utf8(project(&document, "mermaid").expect("mermaid projects")).expect("UTF-8");
    assert!(mermaid.contains("sequenceDiagram"), "{mermaid}");
    assert!(mermaid.contains("A->>M: declare"), "{mermaid}");
    let plantuml = String::from_utf8(project(&document, "plantuml").expect("plantuml projects"))
        .expect("UTF-8");
    assert!(plantuml.contains("@startuml"), "{plantuml}");
}

#[test]
fn a_gml_feature_projects_to_gml() {
    let document = document(
        "use gml\n\n{\ntype: gml.feature\nid: feature-1\nname: rice-field\ngeometry {\n  kind: point\n  coordinates: \"2.5 4.5\"\n}\n}\n",
    );
    let gml = String::from_utf8(project(&document, "gml").expect("gml projects")).unwrap();
    assert!(
        gml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<gml:FeatureCollection"),
        "{gml}"
    );
    assert!(gml.contains("gml:featureMember"), "{gml}");
    assert!(gml.contains("gml:id=\"feature-1\""), "{gml}");
    assert!(gml.contains("<gml:name>rice-field</gml:name>"), "{gml}");
    assert!(
        gml.contains("<gml:coordinates>2.5 4.5</gml:coordinates>"),
        "{gml}"
    );
    let losses = loss_report(&document, "gml").expect("a loss report");
    assert!(losses
        .iter()
        .any(|loss| loss.path == "document" && loss.reason.contains("gml.feature")));
}

#[test]
fn the_r4_visual_targets_are_served_or_documented_unsupported() {
    for target in ["mermaid", "plantuml", "gml", "ps", "png"] {
        assert!(
            selagraph::projections::TARGETS.contains(&target),
            "{target} is a served target"
        );
        assert!(unsupported_target_reason(target).is_none());
    }
    for target in ["cgm", "emf", "wmf", "apng", "mng", "jng"] {
        assert!(
            !selagraph::projections::TARGETS.contains(&target),
            "{target} is not served"
        );
        let reason = unsupported_target_reason(target).expect("a documented reason");
        assert!(reason.contains("not implemented"), "{reason}");
        assert!(reason.contains("R4 visual-target amendment"), "{reason}");
        let document = document("~~ Scope\n\nBody.\n");
        let error = project(&document, target).expect_err("the unsupported target is a diagnostic");
        assert_eq!(error[0].code, "SG-Unresolved-006");
        assert!(error[0].message.contains(target), "{:?}", error[0]);
        assert!(error[0].message.contains("not supported"), "{:?}", error[0]);
    }
}

#[test]
fn a_diagram_document_projects_to_png_and_ps() {
    let document = document(MERMAID_SEQUENCE);
    let png = project(&document, "png").expect("png projects");
    assert_eq!(
        &png[..8],
        &[137, 80, 78, 71, 13, 10, 26, 10],
        "PNG signature"
    );
    assert_eq!(&png[12..16], b"IHDR");
    let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
    assert_eq!(width, 800);
    assert!(height > 48, "the sequence diagram has a positive height");
    assert_eq!(png, project(&document, "png").unwrap(), "deterministic");
    let diagram = Diagram::parse("mermaid", &source_text(MERMAID_SEQUENCE)).unwrap();
    assert_eq!(png, diagram.to_png());

    let ps = String::from_utf8(project(&document, "ps").expect("ps projects")).unwrap();
    assert!(ps.starts_with("%!PS-Adobe-3.0\n"), "{ps}");
    assert!(ps.contains("%%BoundingBox: 0 0 800 "), "{ps}");
    assert!(ps.contains("(Author)"), "{ps}");
    assert!(ps.contains("(declare)"), "{ps}");
    assert!(ps.contains("showpage"), "{ps}");
    assert!(ps.trim_end().ends_with("%%EOF"), "{ps}");
    let diagram_ps = Diagram::parse("mermaid", &source_text(MERMAID_SEQUENCE)).unwrap();
    assert_eq!(ps, diagram_ps.to_ps());

    // A document with no diagram still produces a valid, empty visual output.
    let empty = document("~~ Scope\n\nBody.\n");
    let blank = project(&empty, "png").expect("blank png projects");
    assert_eq!(&blank[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
    let blank_ps = String::from_utf8(project(&empty, "ps").unwrap()).unwrap();
    assert!(blank_ps.starts_with("%!PS-Adobe-3.0\n"), "{blank_ps}");
    assert!(blank_ps.contains("showpage"), "{blank_ps}");
}

#[test]
fn the_document_svg_embeds_the_diagram_model_svg() {
    let document = document(MERMAID_SEQUENCE);
    let svg = String::from_utf8(project(&document, "svg").expect("svg projects")).unwrap();
    assert!(svg.contains("<g class=\"diagram\""), "{svg}");
    assert!(svg.contains(">Author<"), "{svg}");
    assert!(svg.contains(">declare<"), "{svg}");
    assert!(
        !svg.contains("sequenceDiagram"),
        "the raw diagram source is not text flow: {svg}"
    );
    assert_eq!(svg, selagraph::projections::to_svg(&document));
}

#[test]
fn an_output_directive_for_an_unsupported_visual_target_is_diagnosed() {
    let error = selagraph::parser::parse(
        "document {\n  output {\n    cgm {\n      tone: sepia\n    }\n  }\n}\n\n~~ Scope\n\nBody.\n",
    )
    .expect_err("the unsupported output target is diagnosed");
    assert!(
        error
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Unresolved-006"
                && diagnostic.message.contains("cgm")
                && diagnostic.message.contains("not supported")),
        "{error:?}"
    );
}

#[test]
fn the_projection_matrix_lists_the_visual_model_rows() {
    let diagram = document("use diagram\n");
    let rows = matrix(&diagram);
    let entries: Vec<(&str, &str, &str)> = rows
        .iter()
        .map(|row| {
            (
                row.type_value.as_str(),
                row.projection.as_str(),
                row.target.as_str(),
            )
        })
        .collect();
    assert!(
        entries.contains(&("diagram.diagram", "svg", "svg")),
        "{entries:?}"
    );
    assert!(
        entries.contains(&("diagram.diagram", "mermaid-source", "mermaid")),
        "{entries:?}"
    );
    assert!(
        entries.contains(&("diagram.diagram", "plantuml-source", "plantuml")),
        "{entries:?}"
    );
    assert!(
        entries.contains(&("diagram.diagram", "png", "png")),
        "{entries:?}"
    );
    assert!(
        entries.contains(&("diagram.diagram", "postscript", "ps")),
        "{entries:?}"
    );

    let vector = document("use vector\n");
    let rows = matrix(&vector);
    let targets: Vec<&str> = rows.iter().map(|row| row.target.as_str()).collect();
    for target in ["svg", "pdf", "cgm", "emf", "wmf", "ps"] {
        assert!(targets.contains(&target), "{target} in {targets:?}");
    }
    for row in &rows {
        if matches!(row.target.as_str(), "cgm" | "emf" | "wmf") {
            assert!(!row.served, "{:?}", row);
            assert_eq!(row.diagnostic, Some("SG-Unresolved-006"));
            assert!(row.reason.is_some());
        } else {
            assert!(row.served, "{:?}", row);
            assert!(row.diagnostic.is_none());
        }
    }

    let raster = document("use raster\n");
    let rows = matrix(&raster);
    let targets: Vec<String> = rows.iter().map(|row| row.target.clone()).collect();
    for target in ["png", "apng", "mng", "jng"] {
        assert!(
            targets.iter().any(|value| value == target),
            "{target} in {targets:?}"
        );
    }
    for row in &rows {
        if matches!(row.target.as_str(), "apng" | "mng" | "jng") {
            assert!(!row.served, "{:?}", row);
            assert_eq!(row.diagnostic, Some("SG-Unresolved-006"));
        } else {
            assert!(row.served, "{:?}", row);
        }
    }

    let gml = document("use gml\n");
    let rows = matrix(&gml);
    assert!(rows
        .iter()
        .any(|row| row.type_value == "gml.feature" && row.target == "gml"));
}

#[test]
fn a_flat_flow_diagram_round_trips() {
    let source = "flowchart LR\n  A[Start] -->|go| B{Check}\n  B -.-> C(Done)\n";
    let diagram = Diagram::parse("mermaid", source).expect("the flow diagram parses");
    assert_eq!(diagram.kind, "flow");
    let ids: Vec<&str> = diagram.nodes.iter().map(|node| node.id.as_str()).collect();
    assert_eq!(ids, vec!["A", "B", "C"]);
    assert_eq!(diagram.nodes[0].label, "Start");
    assert_eq!(diagram.nodes[1].label, "Check");
    assert_eq!(diagram.edges.len(), 2);
    assert_eq!(diagram.edges[0].label.as_deref(), Some("go"));
    assert!(diagram.edges[1].dashed);
    let rendered = diagram.render("mermaid").expect("renders");
    assert_eq!(
        Diagram::parse("mermaid", &rendered).expect("the rendered flow parses"),
        diagram
    );
}

#[test]
fn a_mermaid_class_diagram_with_members_round_trips() {
    let source = "classDiagram\n  class Paddy {\n    +String code\n    +measuring()\n  }\n  class Grain\n  Paddy *-- Grain : contains\n";
    let diagram = Diagram::parse("mermaid", source).expect("the class diagram parses");
    let paddy = diagram.node("Paddy").expect("Paddy");
    assert_eq!(paddy.members, vec!["+String code", "+measuring()"]);
    assert_eq!(diagram.edges.len(), 1);
    assert_eq!(diagram.edges[0].relation, "composition");
    assert_eq!(diagram.edges[0].label.as_deref(), Some("contains"));
    let plantuml = diagram.render("plantuml").expect("renders PlantUML");
    assert_eq!(
        Diagram::parse("plantuml", &plantuml).expect("the rendered PlantUML parses"),
        diagram
    );
}

#[test]
fn diagram_values_are_stable_across_evaluation() {
    let document = document(MERMAID_SEQUENCE);
    let evaluated = selagraph::eval::evaluate(&document).expect("the document evaluates");
    let found = evaluated
        .root
        .content
        .iter()
        .find_map(|value| match value {
            Value::Node(node) if node.type_value == "diagram" => Some(node.as_ref()),
            _ => None,
        })
        .expect("the diagram node is in the evaluated graph");
    assert!(selagraph::algebra::diagram::is_diagram_node(found));
    assert_eq!(
        selagraph::algebra::diagram::diagram_surface(found).as_deref(),
        Some("mermaid")
    );
}

#[test]
fn a_diagram_node_projects_through_the_project_expression() {
    let document = document(
        "{\ntype: diagram\nid: seq\nsurface: mermaid\nkind: sequence\n\nsequenceDiagram\n  participant A as Author\n  A->>A: note\n}\n",
    );
    let evaluated = selagraph::eval::evaluate(&document).expect("the document evaluates");
    let value = selagraph::eval::evaluate_expression(&evaluated, "project(#seq, target: plantuml)")
        .expect("the diagram node projects");
    let text = match value {
        Value::Text(text) => text,
        other => panic!("expected text, got {other:?}"),
    };
    assert!(text.starts_with("@startuml\n"), "{text}");
    assert!(text.contains("A -> A: note"), "{text}");
}
