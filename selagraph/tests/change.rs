//! The change samples through the engine (Selagraph Extension 10; G4, *The
//! samples*).
//!
//! `tests/fixtures/change/` holds the three documents of the sample corpus
//! (`samples/change/diff.sel`, `merge.sel` and `review.sel`). Each is read by
//! the engine's [`selagraph::change`]: the change set of `diff.sel` applies as
//! a unit, the conflict of `merge.sel` is the one a three-way merge records,
//! and `review.sel` reads as four annotations in the four states.

use std::path::{Path, PathBuf};

use selagraph::change::{self, Change, MergePolicy};
use selagraph::core::{Document, Node, Value};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/change")
}

fn fixture(name: &str) -> Document {
    let directory = fixtures_dir();
    let path = directory.join(name);
    let source = std::fs::read_to_string(&path).expect("the sample reads");
    selagraph::parser::parse_with_base(&source, Some(&directory))
        .unwrap_or_else(|diagnostics| panic!("{}: {diagnostics:?}", path.display()))
}

fn node_by_id<'a>(document: &'a Document, id: &str) -> &'a Node {
    fn find<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
        if node.id.as_deref() == Some(id) {
            return Some(node);
        }
        node.slots
            .values()
            .chain(node.content.iter())
            .find_map(|value| find_in_value(value, id))
    }
    fn find_in_value<'a>(value: &'a Value, id: &str) -> Option<&'a Node> {
        match value {
            Value::Node(node) => find(node, id),
            Value::List(items) => items.iter().find_map(|item| find_in_value(item, id)),
            Value::Map(map) => map.values().find_map(|item| find_in_value(item, id)),
            _ => None,
        }
    }
    find(&document.root, id).unwrap_or_else(|| panic!("the node `{id}` is in the document"))
}

fn text(node: &Node, slot: &str) -> String {
    match node.slots.get(slot) {
        Some(Value::Text(text)) => text.clone(),
        Some(Value::Reference(id)) => format!("#{id}"),
        Some(Value::Temporal(temporal)) => temporal.render(),
        Some(Value::Interval(interval)) => interval.render(),
        Some(Value::Version(version)) => version.render(),
        Some(Value::Formula(formula)) => formula.render(),
        Some(other) => panic!("the slot `{slot}` holds {other:?}"),
        None => panic!("the node carries no `{slot}` slot"),
    }
}

fn clause(obligation: &str, method: Option<&str>, content: &str) -> Document {
    let mut source = format!(
        "~~ Moisture content\ntype: iso-standard.section.clause\nid: clause-7\nobligation: {obligation}\n"
    );
    if let Some(method) = method {
        source.push_str(&format!("method: {method}\n"));
    }
    source.push_str(&format!("\n{content}\n"));
    selagraph::parser::parse(&source).expect("the clause parses")
}

#[test]
fn the_change_samples_parse_check_and_evaluate() {
    for name in ["diff.sel", "merge.sel", "review.sel"] {
        let document = fixture(name);
        assert!(
            selagraph::check::check(&document).is_empty(),
            "{name}: {:?}",
            selagraph::check::check(&document)
        );
        selagraph::eval::evaluate(&document)
            .unwrap_or_else(|diagnostics| panic!("{name}: {diagnostics:?}"));
    }
}

#[test]
fn diff_sel_records_a_change_set_of_change_operations() {
    let document = fixture("diff.sel");
    let set = node_by_id(&document, "cs-1");
    assert_eq!(set.type_value, "change-set");
    assert_eq!(text(set, "title"), "Tighten the moisture obligation");
    assert_eq!(text(set, "author"), "ISO");
    assert_eq!(text(set, "date"), "2026-12-27");
    assert_eq!(
        set.slots.get("changes"),
        Some(&Value::List(vec![
            Value::Reference("change-1".to_string()),
            Value::Reference("change-2".to_string()),
        ]))
    );

    let slot_change = node_by_id(&document, "change-1");
    assert_eq!(text(slot_change, "kind"), "slot-changed");
    assert_eq!(text(slot_change, "target"), "#clause-7");
    assert_eq!(text(slot_change, "slot"), "obligation");
    assert_eq!(text(slot_change, "from"), "recommended");
    assert_eq!(text(slot_change, "to"), "normative");

    let content_change = node_by_id(&document, "change-2");
    assert_eq!(text(content_change, "kind"), "content-changed");
    assert_eq!(text(content_change, "target"), "#clause-7");

    let clause = node_by_id(&document, "clause-7");
    assert_eq!(clause.type_value, "iso-standard.section.clause");
    assert_eq!(text(clause, "obligation"), "recommended");
}

#[test]
fn the_change_set_of_diff_sel_applies_as_a_unit() {
    let document = fixture("diff.sel");
    let changes = vec![
        Change::SlotChanged {
            target: "document.#clause-7".to_string(),
            slot: "obligation".to_string(),
            from: Value::Text("recommended".to_string()),
            to: Value::Text("normative".to_string()),
        },
        Change::ContentChanged {
            target: "document.#clause-7".to_string(),
        },
    ];
    let set = change::ChangeSet::new(changes.clone())
        .with_author("ISO")
        .with_date("2026-12-27");
    assert_eq!(set.author.as_deref(), Some("ISO"));
    assert_eq!(set.date.as_deref(), Some("2026-12-27"));
    let applied = set.apply(&document).expect("the change set applies");
    let clause = node_by_id(&applied, "clause-7");
    assert_eq!(
        clause.slots.get("obligation"),
        Some(&Value::Text("normative".to_string()))
    );

    // The diff of the two revisions is the recorded change operation, and it
    // is the same on every run.
    let expected = vec![changes[0].clone()];
    assert_eq!(change::diff(&document, &applied), Ok(expected.clone()));
    assert_eq!(change::diff(&document, &applied), Ok(expected.clone()));
    let canonical = change::canonical_diff(&expected, Some("cs-1"), None);
    assert_eq!(
        canonical,
        "{\"diff\":[{\"kind\":\"slot-changed\",\"target\":\"document.#clause-7\",\"slot\":\"obligation\",\"from\":\"recommended\",\"to\":\"normative\"}],\"base\":\"cs-1\"}"
    );
    assert_eq!(
        change::canonical_diff_between(&document, &document),
        Ok("{\"diff\":[]}".to_string())
    );

    // A set with one operation that cannot apply applies nothing and reports
    // SG-Diff-001.
    let failing = vec![
        changes[0].clone(),
        Change::NodeRemoved {
            target: "document.#missing".to_string(),
        },
    ];
    let error = change::apply_change_set(&document, &failing).expect_err("the set fails as a unit");
    assert_eq!(error.len(), 1);
    assert_eq!(error[0].code, "SG-Diff-001");
    assert_eq!(error[0].path, "document.#missing");
    assert_eq!(
        node_by_id(&document, "clause-7").slots.get("obligation"),
        Some(&Value::Text("recommended".to_string())),
        "the original graph is unchanged"
    );
}

#[test]
fn merge_sel_is_the_result_of_a_three_way_merge_with_a_conflict() {
    let sample = fixture("merge.sel");
    let recorded = node_by_id(&sample, "conflict-1");
    assert_eq!(recorded.type_value, "conflict");
    assert_eq!(text(recorded, "target"), "document.#clause-7");
    assert_eq!(text(recorded, "slot"), "obligation");
    assert_eq!(text(recorded, "ours"), "normative");
    assert_eq!(text(recorded, "theirs"), "may");
    assert!(!recorded.slots.contains_key("resolution"));
    assert_eq!(
        text(node_by_id(&sample, "clause-7"), "obligation"),
        "recommended"
    );
    assert_eq!(text(node_by_id(&sample, "clause-7"), "method"), "ISO 712");

    // Our side tightened the obligation and named the method; their side
    // relaxed the obligation. The method is applied, the obligation is a
    // conflict with both sides, and the base value stays.
    let base = clause(
        "recommended",
        None,
        "The moisture content shall be determined.",
    );
    let ours = clause(
        "normative",
        Some("ISO 712"),
        "The moisture content shall be determined as specified in ISO 712.",
    );
    let theirs = clause(
        "may",
        None,
        "The moisture content shall be determined as specified in ISO 712.",
    );
    let result = change::merge(&base, &ours, &theirs, None);
    assert_eq!(result.conflicts.len(), 1);
    assert_eq!(result.conflicts[0].to_node(), *recorded);
    let clause = node_by_id(&result.document, "clause-7");
    assert_eq!(
        clause.slots.get("obligation"),
        Some(&Value::Text("recommended".to_string()))
    );
    assert_eq!(
        clause.slots.get("method"),
        Some(&Value::Text("ISO 712".to_string()))
    );
    assert_eq!(
        clause.content,
        vec![Value::Text(
            "The moisture content shall be determined as specified in ISO 712.".to_string()
        )]
    );

    // A policy resolves the conflict and records the resolution on it.
    let resolved = change::merge(&base, &ours, &theirs, Some(MergePolicy::Theirs));
    assert_eq!(resolved.conflicts[0].resolution, Some(MergePolicy::Theirs));
    assert_eq!(
        node_by_id(&resolved.document, "clause-7")
            .slots
            .get("obligation"),
        Some(&Value::Text("may".to_string()))
    );
}

#[test]
fn review_sel_reads_four_annotations_in_the_four_states() {
    let document = fixture("review.sel");
    let annotations = change::review_annotations(&document);
    let states: Vec<&str> = annotations
        .iter()
        .filter_map(|annotation| annotation.state.as_deref())
        .collect();
    assert_eq!(states, ["open", "accepted", "rejected", "resolved"]);
    let paths: Vec<&str> = annotations
        .iter()
        .map(|annotation| annotation.path.as_str())
        .collect();
    assert_eq!(
        paths,
        [
            "document.#clause-7.#review-1",
            "document.#clause-7.#review-2",
            "document.#clause-7.#review-3",
            "document.#clause-7.#review-4",
        ]
    );
    assert!(annotations[0].reviewer.is_none());
    assert_eq!(annotations[0].target.as_deref(), Some("#clause-7"));
    assert_eq!(
        annotations[0].text.as_deref(),
        Some("The obligation should stay recommended.")
    );
    for (annotation, date) in annotations[1..]
        .iter()
        .zip(["20170101", "20170102", "20170103"])
    {
        assert_eq!(annotation.reviewer.as_deref(), Some("ISO"));
        assert_eq!(annotation.date.as_deref(), Some(date));
        assert_eq!(annotation.target.as_deref(), Some("#clause-7"));
    }
    assert!(
        change::validate_review_annotations(&document).is_empty(),
        "every state is one of the four states"
    );
    assert!(change::REVIEW_STATES.contains(&"resolved"));
}
