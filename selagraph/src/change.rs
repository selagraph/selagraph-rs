//! Change, diff and review (Extension 10).
//!
//! A Selagraph document is a model graph; its unit of review is the change,
//! not a line of text. This module implements the semantic diff of two graphs,
//! the canonical diff form, the three-way merge, the change set and the review
//! annotation:
//!
//! * [`diff`] compares two graphs by node identity and slot name and returns
//!   the ordered [`Change`] operations from the left graph to the right graph;
//! * [`canonical_diff`] serializes a diff in the canonical diff form — the
//!   `diff` list of change maps with the optional `base` and `result` refs — in
//!   the canonical order (graph order of the result graph, then the kind of
//!   operation, then the slot name);
//! * [`merge`] combines two graphs against a common base: a change made on one
//!   side only is applied, a change made on both sides to the same node or slot
//!   with different values is a [`Conflict`] recorded with both sides, and a
//!   node removed on one side and changed on the other is a conflict too;
//! * [`apply_change_set`] applies a list of changes as one unit — all apply or
//!   none — and [`ChangeSet`] carries the author and the date of a change set;
//! * [`validate_review_annotations`] reports a review annotation whose state is
//!   not one of the four states (`open`, `accepted`, `rejected`, `resolved`).
//!
//! Diagnostics (R3, *Diagnostics catalogue*): a change set that cannot be
//! applied as a unit is `SG-Diff-001`; an unresolved merge conflict is
//! `SG-Diff-002` (reported as [`Conflict`] values); a review annotation's state
//! outside the four states is `SG-Diff-003`; and two graphs that do not share a
//! root type are `SG-Diff-004`.
//!
//! The canonical diff is deterministic and locale-neutral: the same two graphs
//! produce byte-identical output on every run.

use std::collections::BTreeMap;

use serde_json::{Map as JsonMap, Value as Json};

use crate::core::{child_path, Diagnostic, Document, Node, Span, Value};

/// The four resolution states of a review annotation (Extension 10, *Review
/// annotation*).
pub const REVIEW_STATES: [&str; 4] = ["open", "accepted", "rejected", "resolved"];

/// A change operation of the semantic diff (Extension 10, *The diff*).
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// A node present in the right graph and absent from the left graph.
    NodeAdded {
        /// The path of the added node: `document.#id` or
        /// `document.type-value`, as [`crate::core::child_path`] produces.
        target: String,
        /// The type value of the added node.
        type_value: String,
    },
    /// A node present in the left graph and absent from the right graph.
    NodeRemoved {
        /// The path of the removed node.
        target: String,
    },
    /// A slot value changed, was added (`from` is [`Value::Nil`]) or was
    /// removed (`to` is [`Value::Nil`]).
    SlotChanged {
        /// The path of the node carrying the slot.
        target: String,
        /// The name of the slot.
        slot: String,
        /// The value before the change.
        from: Value,
        /// The value after the change.
        to: Value,
    },
    /// The authored content of a node changed: its prose or the order of its
    /// content nodes (Extension 10, *The diff* — derived content is compared
    /// as authored content unless the diff names it derived).
    ContentChanged {
        /// The path of the node whose content changed.
        target: String,
    },
}

impl Change {
    /// The canonical kind name of the operation: `node-added`, `node-removed`,
    /// `slot-changed` or `content-changed`.
    pub fn kind(&self) -> &'static str {
        match self {
            Change::NodeAdded { .. } => "node-added",
            Change::NodeRemoved { .. } => "node-removed",
            Change::SlotChanged { .. } => "slot-changed",
            Change::ContentChanged { .. } => "content-changed",
        }
    }

    /// The path of the target node of the operation.
    pub fn target(&self) -> &str {
        match self {
            Change::NodeAdded { target, .. }
            | Change::NodeRemoved { target }
            | Change::SlotChanged { target, .. }
            | Change::ContentChanged { target } => target,
        }
    }

    /// The slot the operation names, where it names one.
    pub fn slot(&self) -> Option<&str> {
        match self {
            Change::SlotChanged { slot, .. } => Some(slot),
            _ => None,
        }
    }
}

/// The semantic diff of two graphs: the ordered change operations from `left`
/// to `right` (Extension 10, *The diff*).
///
/// Nodes are matched by their identifier when they carry one; nodes without
/// an identifier are matched by type and position in graph order. Slots are
/// compared by name; a collection slot is compared by list order of its
/// elements. A node-valued slot is diffed as the node it holds when the two
/// nodes match by identity (otherwise the slot change carries both values).
/// Content is compared as authored content.
///
/// The changes are ordered in graph order of the result graph, then by the
/// kind of operation and the slot name. Two graphs with different root types
/// cannot be compared: the result is the diagnostic `SG-Diff-004`.
pub fn diff(left: &Document, right: &Document) -> Result<Vec<Change>, Vec<Diagnostic>> {
    if left.root.type_value != right.root.type_value {
        return Err(vec![Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Diff-004".to_string(),
            path: "document".to_string(),
            slot: Some("type".to_string()),
            value: Some(right.root.type_value.clone()),
            message: format!(
                "a diff compares two graphs that share a root type: `{}` and `{}` differ",
                left.root.type_value, right.root.type_value
            ),
            span: left
                .root
                .type_span_or_span()
                .or(right.root.type_span_or_span()),
        }]);
    }
    let mut differ = Differ {
        entries: Vec::new(),
        next_rank: 0,
    };
    differ.diff_node(&left.root, &right.root, "document", "document");
    differ
        .entries
        .sort_by(|(left_rank, left_change), (right_rank, right_change)| {
            left_rank
                .cmp(right_rank)
                .then_with(|| left_change.kind().cmp(right_change.kind()))
                .then_with(|| {
                    left_change
                        .slot()
                        .unwrap_or_default()
                        .cmp(right_change.slot().unwrap_or_default())
                })
                .then_with(|| left_change.target().cmp(right_change.target()))
        });
    Ok(differ
        .entries
        .into_iter()
        .map(|(_, change)| change)
        .collect())
}

struct Differ {
    entries: Vec<(usize, Change)>,
    next_rank: usize,
}

impl Differ {
    fn take_rank(&mut self) -> usize {
        let rank = self.next_rank;
        self.next_rank += 1;
        rank
    }

    fn diff_node(&mut self, left: &Node, right: &Node, left_path: &str, right_path: &str) {
        let rank = self.take_rank();
        let mut local: Vec<Change> = Vec::new();
        let mut slot_pairs: Vec<(&Node, &Node, String, String)> = Vec::new();

        if left.type_value != right.type_value {
            local.push(Change::SlotChanged {
                target: right_path.to_string(),
                slot: "type".to_string(),
                from: Value::Text(left.type_value.clone()),
                to: Value::Text(right.type_value.clone()),
            });
        }
        if left.locale != right.locale {
            local.push(Change::SlotChanged {
                target: right_path.to_string(),
                slot: "locale".to_string(),
                from: left
                    .locale
                    .as_ref()
                    .map(|locale| Value::Text(locale.clone()))
                    .unwrap_or(Value::Nil),
                to: right
                    .locale
                    .as_ref()
                    .map(|locale| Value::Text(locale.clone()))
                    .unwrap_or(Value::Nil),
            });
        }

        let mut slot_names: Vec<&str> = left
            .slots
            .keys()
            .chain(right.slots.keys())
            .map(String::as_str)
            .collect();
        slot_names.sort_unstable();
        slot_names.dedup();
        for slot in slot_names {
            match (left.slots.get(slot), right.slots.get(slot)) {
                (Some(left_value), Some(right_value)) => {
                    if left_value == right_value {
                        continue;
                    }
                    if let (Value::Node(left_node), Value::Node(right_node)) =
                        (left_value, right_value)
                    {
                        if nodes_match(left_node, right_node) {
                            let left_base = format!("{left_path}.{slot}");
                            let right_base = format!("{right_path}.{slot}");
                            slot_pairs.push((
                                left_node,
                                right_node,
                                child_path(&left_base, left_node),
                                child_path(&right_base, right_node),
                            ));
                            continue;
                        }
                    }
                    local.push(Change::SlotChanged {
                        target: right_path.to_string(),
                        slot: slot.to_string(),
                        from: left_value.clone(),
                        to: right_value.clone(),
                    });
                }
                (Some(left_value), None) => local.push(Change::SlotChanged {
                    target: right_path.to_string(),
                    slot: slot.to_string(),
                    from: left_value.clone(),
                    to: Value::Nil,
                }),
                (None, Some(right_value)) => local.push(Change::SlotChanged {
                    target: right_path.to_string(),
                    slot: slot.to_string(),
                    from: Value::Nil,
                    to: right_value.clone(),
                }),
                (None, None) => {}
            }
        }

        let matches = match_content(&left.content, &right.content);
        if filtered_content(&left.content, &matches.left_to_pair)
            != filtered_content(&right.content, &matches.right_to_pair)
        {
            local.push(Change::ContentChanged {
                target: right_path.to_string(),
            });
        }
        for &index in &matches.left_nodes {
            if !matches.left_to_pair.contains_key(&index) {
                if let Value::Node(child) = &left.content[index] {
                    local.push(Change::NodeRemoved {
                        target: child_path(left_path, child),
                    });
                }
            }
        }
        for change in local {
            self.entries.push((rank, change));
        }

        for (left_node, right_node, left_slot_path, right_slot_path) in slot_pairs {
            self.diff_node(left_node, right_node, &left_slot_path, &right_slot_path);
        }

        for &index in &matches.right_nodes {
            let Value::Node(right_node) = &right.content[index] else {
                continue;
            };
            if let Some(&pair) = matches.right_to_pair.get(&index) {
                let (left_index, _) = matches.pairs[pair];
                let Value::Node(left_node) = &left.content[left_index] else {
                    continue;
                };
                let left_child_path = child_path(left_path, left_node);
                let right_child_path = child_path(right_path, right_node);
                self.diff_node(left_node, right_node, &left_child_path, &right_child_path);
            } else {
                let child_rank = self.take_rank();
                self.entries.push((
                    child_rank,
                    Change::NodeAdded {
                        target: child_path(right_path, right_node),
                        type_value: right_node.type_value.clone(),
                    },
                ));
            }
        }
    }
}

/// Whether two nodes are matched by the diff: by identifier when both carry
/// one, otherwise by type value.
fn nodes_match(left: &Node, right: &Node) -> bool {
    match (&left.id, &right.id) {
        (Some(left_id), Some(right_id)) => left_id == right_id,
        (None, None) => left.type_value == right.type_value,
        _ => false,
    }
}

struct ContentMatches {
    pairs: Vec<(usize, usize)>,
    left_nodes: Vec<usize>,
    right_nodes: Vec<usize>,
    left_to_pair: BTreeMap<usize, usize>,
    right_to_pair: BTreeMap<usize, usize>,
}

/// Match the content nodes of two matched nodes: nodes carrying an identifier
/// by identifier, nodes without one by type and position in graph order.
fn match_content(left: &[Value], right: &[Value]) -> ContentMatches {
    let left_nodes: Vec<usize> = left
        .iter()
        .enumerate()
        .filter_map(|(index, value)| matches!(value, Value::Node(_)).then_some(index))
        .collect();
    let right_nodes: Vec<usize> = right
        .iter()
        .enumerate()
        .filter_map(|(index, value)| matches!(value, Value::Node(_)).then_some(index))
        .collect();
    let mut left_used = vec![false; left.len()];
    let mut right_paired = vec![false; right.len()];
    let mut pairs: Vec<(usize, usize)> = Vec::new();

    for &right_index in &right_nodes {
        let Value::Node(right_node) = &right[right_index] else {
            continue;
        };
        let Some(right_id) = &right_node.id else {
            continue;
        };
        let found = left_nodes.iter().copied().find(|&left_index| {
            if left_used[left_index] {
                return false;
            }
            matches!(
                &left[left_index],
                Value::Node(left_node)
                    if left_node.id.as_deref() == Some(right_id.as_str())
            )
        });
        if let Some(left_index) = found {
            left_used[left_index] = true;
            right_paired[right_index] = true;
            pairs.push((left_index, right_index));
        }
    }

    for &right_index in &right_nodes {
        if right_paired[right_index] {
            continue;
        }
        let Value::Node(right_node) = &right[right_index] else {
            continue;
        };
        if right_node.id.is_some() {
            continue;
        }
        let found = left_nodes.iter().copied().find(|&left_index| {
            if left_used[left_index] {
                return false;
            }
            matches!(
                &left[left_index],
                Value::Node(left_node)
                    if left_node.id.is_none()
                        && left_node.type_value == right_node.type_value
            )
        });
        if let Some(left_index) = found {
            left_used[left_index] = true;
            right_paired[right_index] = true;
            pairs.push((left_index, right_index));
        }
    }

    let mut left_to_pair = BTreeMap::new();
    let mut right_to_pair = BTreeMap::new();
    for (pair, &(left_index, right_index)) in pairs.iter().enumerate() {
        left_to_pair.insert(left_index, pair);
        right_to_pair.insert(right_index, pair);
    }
    ContentMatches {
        pairs,
        left_nodes,
        right_nodes,
        left_to_pair,
        right_to_pair,
    }
}

#[derive(PartialEq)]
enum FilteredItem<'a> {
    Paired(usize),
    Value(&'a Value),
}

/// The content sequence with unmatched nodes removed (they are reported as
/// node additions or removals) and matched nodes replaced by their pair.
fn filtered_content<'a>(
    content: &'a [Value],
    map: &BTreeMap<usize, usize>,
) -> Vec<FilteredItem<'a>> {
    content
        .iter()
        .enumerate()
        .filter_map(|(index, value)| {
            if matches!(value, Value::Node(_)) {
                map.get(&index).map(|pair| FilteredItem::Paired(*pair))
            } else {
                Some(FilteredItem::Value(value))
            }
        })
        .collect()
}

/// Serialize a diff in the canonical diff form (Extension 10, *The canonical
/// diff*).
///
/// The value is a JSON object with the `diff` list of change maps and the
/// optional `base` and `result` refs where supplied. A change map carries
/// `kind`, `target` and the operation's fields: `type` for `node-added`,
/// `slot`, `from` and `to` for `slot-changed`. Values are serialized in the
/// locale-neutral JSON form of the graph values. Keys are inserted in a fixed
/// order and collections keep their canonical order, so the output is
/// deterministic: the same two graphs produce the same string.
///
/// The changes are expected in the canonical order [`diff`] produces: graph
/// order of the result graph, then the kind of operation, then the slot name.
pub fn canonical_diff(changes: &[Change], base: Option<&str>, result: Option<&str>) -> String {
    let mut object = JsonMap::new();
    object.insert(
        "diff".to_string(),
        Json::Array(changes.iter().map(change_json).collect()),
    );
    if let Some(base) = base {
        object.insert("base".to_string(), Json::String(base.to_string()));
    }
    if let Some(result) = result {
        object.insert("result".to_string(), Json::String(result.to_string()));
    }
    serde_json::to_string(&Json::Object(object)).unwrap_or_else(|_| "{}".to_string())
}

/// The canonical diff of two documents, without `base` or `result` refs.
pub fn canonical_diff_between(
    left: &Document,
    right: &Document,
) -> Result<String, Vec<Diagnostic>> {
    let changes = diff(left, right)?;
    Ok(canonical_diff(&changes, None, None))
}

fn change_json(change: &Change) -> Json {
    let mut object = JsonMap::new();
    match change {
        Change::NodeAdded { target, type_value } => {
            object.insert("kind".to_string(), Json::String("node-added".to_string()));
            object.insert("target".to_string(), Json::String(target.clone()));
            object.insert("type".to_string(), Json::String(type_value.clone()));
        }
        Change::NodeRemoved { target } => {
            object.insert("kind".to_string(), Json::String("node-removed".to_string()));
            object.insert("target".to_string(), Json::String(target.clone()));
        }
        Change::SlotChanged {
            target,
            slot,
            from,
            to,
        } => {
            object.insert("kind".to_string(), Json::String("slot-changed".to_string()));
            object.insert("target".to_string(), Json::String(target.clone()));
            object.insert("slot".to_string(), Json::String(slot.clone()));
            object.insert("from".to_string(), value_json(from));
            object.insert("to".to_string(), value_json(to));
        }
        Change::ContentChanged { target } => {
            object.insert(
                "kind".to_string(),
                Json::String("content-changed".to_string()),
            );
            object.insert("target".to_string(), Json::String(target.clone()));
        }
    }
    Json::Object(object)
}

/// The locale-neutral JSON form of a graph value, in deterministic key order:
/// text as a string, a number as a JSON number (non-finite as null), a
/// quantity as its rendered text, a localized value as an object of locale to
/// text, a list as an array, a map as an object, a reference as `#id`, an
/// expression as `= expression`, and a node as `{type, id, locale, slots,
/// content}` with `id` and `locale` present where the node carries them.
pub fn value_json(value: &Value) -> Json {
    match value {
        Value::Text(text) => Json::String(text.clone()),
        Value::Number(number) => serde_json::Number::from_f64(*number)
            .map(Json::Number)
            .unwrap_or(Json::Null),
        Value::Quantity(quantity) => Json::String(quantity.render()),
        Value::Boolean(boolean) => Json::Bool(*boolean),
        Value::Nil => Json::Null,
        Value::Localized(map) => Json::Object(
            map.iter()
                .map(|(locale, text)| (locale.clone(), Json::String(text.clone())))
                .collect(),
        ),
        Value::List(items) => Json::Array(items.iter().map(value_json).collect()),
        Value::Map(map) => Json::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), value_json(value)))
                .collect(),
        ),
        Value::Reference(id) => Json::String(format!("#{id}")),
        Value::Expression(text) => Json::String(format!("= {text}")),
        Value::Temporal(temporal) => Json::String(temporal.render()),
        Value::Interval(interval) => Json::String(interval.render()),
        Value::Version(version) => Json::String(version.render()),
        Value::Formula(formula) => Json::String(formula.render()),
        Value::Node(node) => node_json(node),
    }
}

fn node_json(node: &Node) -> Json {
    let mut object = JsonMap::new();
    object.insert("type".to_string(), Json::String(node.type_value.clone()));
    if let Some(id) = &node.id {
        object.insert("id".to_string(), Json::String(id.clone()));
    }
    if let Some(locale) = &node.locale {
        object.insert("locale".to_string(), Json::String(locale.clone()));
    }
    let mut slots = JsonMap::new();
    for (key, value) in &node.slots {
        slots.insert(key.clone(), value_json(value));
    }
    object.insert("slots".to_string(), Json::Object(slots));
    object.insert(
        "content".to_string(),
        Json::Array(node.content.iter().map(value_json).collect()),
    );
    Json::Object(object)
}

/// The resolution policy of a three-way merge (Extension 10, *Three-way
/// merge*): the caller or the document states how a conflict is resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergePolicy {
    /// Resolve the conflict with our side's value.
    Ours,
    /// Resolve the conflict with their side's value.
    Theirs,
    /// Keep both values: a slot conflict becomes the list of the two values,
    /// a content conflict the concatenation of the two contents, and a
    /// removal conflict keeps the changed node.
    Both,
}

impl MergePolicy {
    /// The policy name as a word: `ours`, `theirs` or `both`.
    pub fn as_str(self) -> &'static str {
        match self {
            MergePolicy::Ours => "ours",
            MergePolicy::Theirs => "theirs",
            MergePolicy::Both => "both",
        }
    }
}

/// A merge conflict: a change made on both sides to the same node or slot, or
/// a node removed on one side and changed on the other (Extension 10, *Three-
/// way merge*).
///
/// A conflict holds both sides and is never silently resolved: `ours` and
/// `theirs` carry the two values, and `resolution` records the policy applied
/// to it, where one was supplied.
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    /// The identifier of the conflict node: `conflict-1`, `conflict-2`, …
    pub id: String,
    /// The path of the target node of the conflict.
    pub target: String,
    /// The slot the conflict names, where it names one.
    pub slot: Option<String>,
    /// Our side's value.
    pub ours: Value,
    /// Their side's value.
    pub theirs: Value,
    /// The policy that resolved the conflict, where one was supplied.
    pub resolution: Option<MergePolicy>,
}

impl Conflict {
    /// The conflict as a node of the result graph (`type: conflict`), carrying
    /// its target, slot, both sides and its resolution where one was applied.
    pub fn to_node(&self) -> Node {
        let mut node = Node::new("conflict");
        node.id = Some(self.id.clone());
        node.slots
            .insert("target".to_string(), Value::Text(self.target.clone()));
        if let Some(slot) = &self.slot {
            node.slots
                .insert("slot".to_string(), Value::Text(slot.clone()));
        }
        node.slots.insert("ours".to_string(), self.ours.clone());
        node.slots.insert("theirs".to_string(), self.theirs.clone());
        if let Some(resolution) = self.resolution {
            node.slots.insert(
                "resolution".to_string(),
                Value::Text(resolution.as_str().to_string()),
            );
        }
        node
    }
}

/// The result of a three-way merge: the merged graph and the conflicts it
/// recorded (Extension 10, *Three-way merge*).
#[derive(Debug, Clone, PartialEq)]
pub struct MergeResult {
    /// The merged document; every conflict is also a `type: conflict` node of
    /// its graph, appended to the document root.
    pub document: Document,
    /// The conflicts the merge recorded, including any resolved by a policy.
    pub conflicts: Vec<Conflict>,
}

/// Combine two graphs, ours and theirs, against the common base graph
/// (Extension 10, *Three-way merge*).
///
/// A change made on one side only is applied. A change made on both sides to
/// the same node or slot is a conflict recorded with both sides when the
/// values differ, and a node removed on one side and changed on the other is a
/// conflict too. Without a policy the merge is incomplete and reports the
/// conflicts; with a [`MergePolicy`] the policy resolves each conflict and the
/// resolution is recorded on the conflict.
///
/// Each conflict is also a node of the result graph (`type: conflict`, with
/// `target`, `slot`, `ours`, `theirs` and the applied `resolution`), appended
/// to the root content.
pub fn merge(
    base: &Document,
    ours: &Document,
    theirs: &Document,
    policy: Option<MergePolicy>,
) -> MergeResult {
    let ours_changes = match diff(base, ours) {
        Ok(changes) => changes,
        Err(_) => {
            return MergeResult {
                document: base.clone(),
                conflicts: Vec::new(),
            }
        }
    };
    let theirs_changes = match diff(base, theirs) {
        Ok(changes) => changes,
        Err(_) => {
            return MergeResult {
                document: base.clone(),
                conflicts: Vec::new(),
            }
        }
    };
    let (ours_pair, theirs_pair) = pair_by_key(&ours_changes, &theirs_changes);
    let removal = removal_conflicts(&ours_changes, &theirs_changes);
    let mut ours_removal_involved = vec![false; ours_changes.len()];
    let mut theirs_removal_involved = vec![false; theirs_changes.len()];
    for conflict in &removal {
        match conflict.remover {
            Side::Ours => ours_removal_involved[conflict.remover_index] = true,
            Side::Theirs => theirs_removal_involved[conflict.remover_index] = true,
        }
        match conflict.changer {
            Side::Ours => ours_removal_involved[conflict.changer_index] = true,
            Side::Theirs => theirs_removal_involved[conflict.changer_index] = true,
        }
    }

    let mut merger = Merger {
        base,
        ours,
        theirs,
        policy,
        conflicts: Vec::new(),
        actions: Vec::new(),
    };

    for (ours_index, ours_change) in ours_changes.iter().enumerate() {
        if let Some(theirs_index) = ours_pair[ours_index] {
            merger.pair(ours_change, &theirs_changes[theirs_index]);
        } else if !ours_removal_involved[ours_index] {
            merger.actions.push(MergeAction::Change {
                change: ours_change.clone(),
                side: Side::Ours,
            });
        }
    }
    for (theirs_index, theirs_change) in theirs_changes.iter().enumerate() {
        if theirs_pair[theirs_index].is_none() && !theirs_removal_involved[theirs_index] {
            merger.actions.push(MergeAction::Change {
                change: theirs_change.clone(),
                side: Side::Theirs,
            });
        }
    }
    for conflict in &removal {
        merger.removal_conflict(conflict, &ours_changes, &theirs_changes);
    }

    let Merger {
        conflicts, actions, ..
    } = merger;
    let mut document = base.clone();
    for action in &actions {
        execute_action(&mut document, base, ours, theirs, action);
    }
    for conflict in &conflicts {
        document
            .root
            .content
            .push(Value::Node(Box::new(conflict.to_node())));
    }
    MergeResult {
        document,
        conflicts,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Ours,
    Theirs,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum ChangeKey {
    Content(String),
    NodeAdded(String),
    NodeRemoved(String),
    Slot(String, String),
}

fn change_key(change: &Change) -> ChangeKey {
    match change {
        Change::ContentChanged { target } => ChangeKey::Content(target.clone()),
        Change::NodeAdded { target, .. } => ChangeKey::NodeAdded(target.clone()),
        Change::NodeRemoved { target } => ChangeKey::NodeRemoved(target.clone()),
        Change::SlotChanged { target, slot, .. } => ChangeKey::Slot(target.clone(), slot.clone()),
    }
}

fn pair_by_key(ours: &[Change], theirs: &[Change]) -> (Vec<Option<usize>>, Vec<Option<usize>>) {
    let mut ours_by_key: BTreeMap<ChangeKey, Vec<usize>> = BTreeMap::new();
    for (index, change) in ours.iter().enumerate() {
        ours_by_key
            .entry(change_key(change))
            .or_default()
            .push(index);
    }
    let mut theirs_by_key: BTreeMap<ChangeKey, Vec<usize>> = BTreeMap::new();
    for (index, change) in theirs.iter().enumerate() {
        theirs_by_key
            .entry(change_key(change))
            .or_default()
            .push(index);
    }
    let mut ours_pair = vec![None; ours.len()];
    let mut theirs_pair = vec![None; theirs.len()];
    for (key, ours_indices) in &ours_by_key {
        let Some(theirs_indices) = theirs_by_key.get(key) else {
            continue;
        };
        for (ours_index, theirs_index) in ours_indices.iter().zip(theirs_indices.iter()) {
            ours_pair[*ours_index] = Some(*theirs_index);
            theirs_pair[*theirs_index] = Some(*ours_index);
        }
    }
    (ours_pair, theirs_pair)
}

struct RemovalConflict {
    remover: Side,
    remover_index: usize,
    changer: Side,
    changer_index: usize,
}

fn removal_conflicts(ours: &[Change], theirs: &[Change]) -> Vec<RemovalConflict> {
    let mut conflicts = Vec::new();
    collect_removal_conflicts(Side::Ours, ours, Side::Theirs, theirs, &mut conflicts);
    collect_removal_conflicts(Side::Theirs, theirs, Side::Ours, ours, &mut conflicts);
    conflicts
}

fn collect_removal_conflicts(
    remover: Side,
    removing: &[Change],
    changer: Side,
    changing: &[Change],
    out: &mut Vec<RemovalConflict>,
) {
    for (remover_index, change) in removing.iter().enumerate() {
        let Change::NodeRemoved { target } = change else {
            continue;
        };
        for (changer_index, other) in changing.iter().enumerate() {
            if matches!(other, Change::NodeRemoved { .. } | Change::NodeAdded { .. }) {
                continue;
            }
            if target_in_subtree(other.target(), target) {
                out.push(RemovalConflict {
                    remover,
                    remover_index,
                    changer,
                    changer_index,
                });
            }
        }
    }
}

fn target_in_subtree(target: &str, ancestor: &str) -> bool {
    target == ancestor
        || target
            .strip_prefix(ancestor)
            .map(|rest| rest.starts_with('.'))
            .unwrap_or(false)
}

enum MergeAction {
    Change {
        change: Change,
        side: Side,
    },
    SetSlot {
        target: String,
        slot: String,
        value: Value,
    },
    SetContent {
        target: String,
        content: Vec<Value>,
    },
    RemoveNode {
        target: String,
    },
}

struct Merger<'a> {
    base: &'a Document,
    ours: &'a Document,
    theirs: &'a Document,
    policy: Option<MergePolicy>,
    conflicts: Vec<Conflict>,
    actions: Vec<MergeAction>,
}

impl Merger<'_> {
    fn push_conflict(&mut self, target: String, slot: Option<String>, ours: Value, theirs: Value) {
        let id = format!("conflict-{}", self.conflicts.len() + 1);
        self.conflicts.push(Conflict {
            id,
            target,
            slot,
            ours,
            theirs,
            resolution: self.policy,
        });
    }

    fn pair(&mut self, ours_change: &Change, theirs_change: &Change) {
        match (ours_change, theirs_change) {
            (
                Change::SlotChanged {
                    target,
                    slot,
                    to: ours_to,
                    ..
                },
                Change::SlotChanged { to: theirs_to, .. },
            ) => {
                if ours_change == theirs_change {
                    self.actions.push(MergeAction::Change {
                        change: ours_change.clone(),
                        side: Side::Ours,
                    });
                    return;
                }
                self.push_conflict(
                    target.clone(),
                    Some(slot.clone()),
                    ours_to.clone(),
                    theirs_to.clone(),
                );
                if let Some(policy) = self.policy {
                    let value = match policy {
                        MergePolicy::Ours => ours_to.clone(),
                        MergePolicy::Theirs => theirs_to.clone(),
                        MergePolicy::Both => Value::List(vec![ours_to.clone(), theirs_to.clone()]),
                    };
                    self.actions.push(MergeAction::SetSlot {
                        target: target.clone(),
                        slot: slot.clone(),
                        value,
                    });
                }
            }
            (
                Change::NodeAdded {
                    target: ours_target,
                    type_value: ours_type,
                },
                Change::NodeAdded {
                    target: theirs_target,
                    type_value: theirs_type,
                },
            ) => {
                let ours_node = added_node_in_side(self.ours, self.base, ours_target);
                let theirs_node = added_node_in_side(self.theirs, self.base, theirs_target);
                let same = match (&ours_node, &theirs_node) {
                    (Some(ours_node), Some(theirs_node)) => ours_node == theirs_node,
                    _ => ours_type == theirs_type,
                };
                if same {
                    self.actions.push(MergeAction::Change {
                        change: ours_change.clone(),
                        side: Side::Ours,
                    });
                    return;
                }
                let ours_value = node_or_type_value(ours_node.as_ref(), ours_type);
                let theirs_value = node_or_type_value(theirs_node.as_ref(), theirs_type);
                self.push_conflict(ours_target.clone(), None, ours_value, theirs_value);
                if let Some(policy) = self.policy {
                    match policy {
                        MergePolicy::Ours => self.actions.push(MergeAction::Change {
                            change: ours_change.clone(),
                            side: Side::Ours,
                        }),
                        MergePolicy::Theirs => self.actions.push(MergeAction::Change {
                            change: theirs_change.clone(),
                            side: Side::Theirs,
                        }),
                        MergePolicy::Both => {
                            self.actions.push(MergeAction::Change {
                                change: ours_change.clone(),
                                side: Side::Ours,
                            });
                            self.actions.push(MergeAction::Change {
                                change: theirs_change.clone(),
                                side: Side::Theirs,
                            });
                        }
                    }
                }
            }
            (Change::NodeRemoved { .. }, Change::NodeRemoved { .. }) => {
                self.actions.push(MergeAction::Change {
                    change: ours_change.clone(),
                    side: Side::Ours,
                });
            }
            (Change::ContentChanged { target }, Change::ContentChanged { .. }) => {
                let ours_content = node_content(self.ours, target);
                let theirs_content = node_content(self.theirs, target);
                if ours_content == theirs_content {
                    self.actions.push(MergeAction::Change {
                        change: ours_change.clone(),
                        side: Side::Ours,
                    });
                    return;
                }
                self.push_conflict(
                    target.clone(),
                    None,
                    Value::List(ours_content.clone()),
                    Value::List(theirs_content.clone()),
                );
                if let Some(policy) = self.policy {
                    let content = match policy {
                        MergePolicy::Ours => ours_content,
                        MergePolicy::Theirs => theirs_content,
                        MergePolicy::Both => {
                            let mut content = ours_content;
                            content.extend(theirs_content);
                            content
                        }
                    };
                    self.actions.push(MergeAction::SetContent {
                        target: target.clone(),
                        content,
                    });
                }
            }
            _ => {
                self.actions.push(MergeAction::Change {
                    change: ours_change.clone(),
                    side: Side::Ours,
                });
                self.actions.push(MergeAction::Change {
                    change: theirs_change.clone(),
                    side: Side::Theirs,
                });
            }
        }
    }

    fn removal_conflict(
        &mut self,
        conflict: &RemovalConflict,
        ours_changes: &[Change],
        theirs_changes: &[Change],
    ) {
        let (remover, remover_change) = match conflict.remover {
            Side::Ours => (Side::Ours, &ours_changes[conflict.remover_index]),
            Side::Theirs => (Side::Theirs, &theirs_changes[conflict.remover_index]),
        };
        let (changer, changed) = match conflict.changer {
            Side::Ours => (Side::Ours, &ours_changes[conflict.changer_index]),
            Side::Theirs => (Side::Theirs, &theirs_changes[conflict.changer_index]),
        };
        let Change::NodeRemoved { target } = remover_change else {
            return;
        };
        let changed_value = match changed {
            Change::SlotChanged { to, .. } => to.clone(),
            Change::ContentChanged { target } => {
                let document = match changer {
                    Side::Ours => self.ours,
                    Side::Theirs => self.theirs,
                };
                Value::List(node_content(document, target))
            }
            Change::NodeAdded { type_value, .. } => Value::Text(type_value.clone()),
            Change::NodeRemoved { .. } => Value::Nil,
        };
        let (ours_value, theirs_value) = match remover {
            Side::Ours => (Value::Nil, changed_value),
            Side::Theirs => (changed_value, Value::Nil),
        };
        self.push_conflict(
            target.clone(),
            changed.slot().map(|slot| slot.to_string()),
            ours_value,
            theirs_value,
        );
        if let Some(policy) = self.policy {
            match policy {
                MergePolicy::Ours => match remover {
                    Side::Ours => self.actions.push(MergeAction::RemoveNode {
                        target: target.clone(),
                    }),
                    Side::Theirs => self.actions.push(MergeAction::Change {
                        change: changed.clone(),
                        side: changer,
                    }),
                },
                MergePolicy::Theirs => match remover {
                    Side::Theirs => self.actions.push(MergeAction::RemoveNode {
                        target: target.clone(),
                    }),
                    Side::Ours => self.actions.push(MergeAction::Change {
                        change: changed.clone(),
                        side: changer,
                    }),
                },
                MergePolicy::Both => self.actions.push(MergeAction::Change {
                    change: changed.clone(),
                    side: changer,
                }),
            }
        }
    }
}

fn node_or_type_value(node: Option<&Node>, type_value: &str) -> Value {
    match node {
        Some(node) => Value::Node(Box::new(node.clone())),
        None => Value::Text(type_value.to_string()),
    }
}

fn execute_action(
    document: &mut Document,
    base: &Document,
    ours: &Document,
    theirs: &Document,
    action: &MergeAction,
) {
    match action {
        MergeAction::Change { change, side } => {
            let side_document = match side {
                Side::Ours => ours,
                Side::Theirs => theirs,
            };
            apply_merge_change(document, base, change, side_document);
        }
        MergeAction::SetSlot {
            target,
            slot,
            value,
        } => {
            if let Some(node) = find_node_mut(&mut document.root, "document", target) {
                if *value == Value::Nil {
                    node.slots.remove(slot);
                } else {
                    node.slots.insert(slot.clone(), value.clone());
                }
            }
        }
        MergeAction::SetContent { target, content } => {
            if let Some(node) = find_node_mut(&mut document.root, "document", target) {
                node.content = content.clone();
            }
        }
        MergeAction::RemoveNode { target } => {
            let _ = remove_node_by_path(&mut document.root, target);
        }
    }
}

fn apply_merge_change(
    document: &mut Document,
    base: &Document,
    change: &Change,
    side_document: &Document,
) {
    match change {
        Change::SlotChanged {
            target, slot, to, ..
        } => {
            if let Some(node) = find_node_mut(&mut document.root, "document", target) {
                if *to == Value::Nil {
                    node.slots.remove(slot);
                } else {
                    node.slots.insert(slot.clone(), to.clone());
                }
            }
        }
        Change::NodeRemoved { target } => {
            let _ = remove_node_by_path(&mut document.root, target);
        }
        Change::ContentChanged { target } => {
            if let Some(source) = node_at_path(side_document, target) {
                if let Some(node) = find_node_mut(&mut document.root, "document", target) {
                    node.content = source.content;
                }
            }
        }
        Change::NodeAdded { target, type_value } => {
            let node = added_node_in_side(side_document, base, target)
                .unwrap_or_else(|| Node::new(type_value.clone()));
            let _ = insert_node_at_target(document, side_document, target, node);
        }
    }
}

/// A change set: a group of change operations proposed, applied or rejected as
/// one unit, with its identifier, title, author and date (Extension 10, *The
/// change set*).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChangeSet {
    /// The identifier of the change set, where it carries one.
    pub id: Option<String>,
    /// The title of the change set, where it carries one.
    pub title: Option<String>,
    /// The author of the change set, where one is recorded.
    pub author: Option<String>,
    /// The date of the change set, where one is recorded.
    pub date: Option<String>,
    /// The changes of the set, applied together or not at all.
    pub changes: Vec<Change>,
}

impl ChangeSet {
    /// A change set of `changes` with no identifier, title, author or date.
    pub fn new(changes: Vec<Change>) -> Self {
        ChangeSet {
            changes,
            ..ChangeSet::default()
        }
    }

    /// The same change set with its author recorded.
    pub fn with_author(mut self, author: impl Into<String>) -> Self {
        self.author = Some(author.into());
        self
    }

    /// The same change set with its date recorded.
    pub fn with_date(mut self, date: impl Into<String>) -> Self {
        self.date = Some(date.into());
        self
    }

    /// Apply the changes of this change set to `document` as one unit: all
    /// apply or none (see [`apply_change_set`]).
    pub fn apply(&self, document: &Document) -> Result<Document, Vec<Diagnostic>> {
        apply_change_set(document, &self.changes)
    }
}

/// Apply a list of change operations to a document as one unit (Extension 10,
/// *The change set*).
///
/// A change set applies atomically: every operation applies or the result is
/// the diagnostic `SG-Diff-001` naming the operation that failed, and the
/// original graph is unchanged. A [`Change::SlotChanged`] must find its `from`
/// value in the slot ([`Value::Nil`] for an absent slot); a
/// [`Change::NodeAdded`] adds a node of its type (carrying the identifier of
/// its target path, where it names one) at the end of its parent's content; a
/// [`Change::NodeRemoved`] removes the node its target names. A
/// [`Change::ContentChanged`] carries no content value, so it verifies that
/// its target exists and leaves the graph as it is.
pub fn apply_change_set(
    document: &Document,
    changes: &[Change],
) -> Result<Document, Vec<Diagnostic>> {
    let mut result = document.clone();
    for change in changes {
        if let Err(diagnostic) = apply_change(&mut result, change) {
            return Err(vec![diagnostic]);
        }
    }
    Ok(result)
}

fn apply_change(document: &mut Document, change: &Change) -> Result<(), Diagnostic> {
    match change {
        Change::NodeAdded { target, type_value } => {
            let Some((parent_path, id)) = added_parent_and_id(target, type_value) else {
                return Err(apply_error(
                    target,
                    None,
                    Some(type_value.clone()),
                    "the target path names no parent node",
                    find_node(&document.root, "document", target).and_then(|node| node.span),
                ));
            };
            if id.is_some() && find_node(&document.root, "document", target).is_some() {
                return Err(apply_error(
                    target,
                    None,
                    Some(type_value.clone()),
                    "a node already carries this target path",
                    find_node(&document.root, "document", target).and_then(|node| node.span),
                ));
            }
            let parent_span =
                find_node(&document.root, "document", &parent_path).and_then(|node| node.span);
            let Some(parent) = find_node_mut(&mut document.root, "document", &parent_path) else {
                return Err(apply_error(
                    target,
                    None,
                    Some(type_value.clone()),
                    "the parent node of the added node does not exist",
                    parent_span,
                ));
            };
            let mut node = Node::new(type_value.clone());
            node.id = id;
            parent.content.push(Value::Node(Box::new(node)));
            Ok(())
        }
        Change::NodeRemoved { target } => {
            let span = find_node(&document.root, "document", target).and_then(|node| node.span);
            match remove_node_by_path(&mut document.root, target) {
                Some(_) => Ok(()),
                None => Err(apply_error(
                    target,
                    None,
                    None,
                    "the node to remove does not exist",
                    span,
                )),
            }
        }
        Change::SlotChanged {
            target,
            slot,
            from,
            to,
        } => {
            let node_span =
                find_node(&document.root, "document", target).and_then(|node| node.slot_span(slot));
            let Some(node) = find_node_mut(&mut document.root, "document", target) else {
                return Err(apply_error(
                    target,
                    Some(slot.clone()),
                    None,
                    "the target node of the slot change does not exist",
                    node_span,
                ));
            };
            let current = node.slots.get(slot).cloned().unwrap_or(Value::Nil);
            if &current != from {
                return Err(apply_error(
                    target,
                    Some(slot.clone()),
                    Some(display_value(&current)),
                    &format!(
                        "the slot holds {}, not the expected {}",
                        display_value(&current),
                        display_value(from)
                    ),
                    node_span,
                ));
            }
            if *to == Value::Nil {
                node.slots.remove(slot);
            } else {
                node.slots.insert(slot.clone(), to.clone());
            }
            Ok(())
        }
        Change::ContentChanged { target } => {
            let span = find_node(&document.root, "document", target).and_then(|node| node.span);
            if find_node(&document.root, "document", target).is_some() {
                Ok(())
            } else {
                Err(apply_error(
                    target,
                    None,
                    None,
                    "the target node of the content change does not exist",
                    span,
                ))
            }
        }
    }
}

fn apply_error(
    target: &str,
    slot: Option<String>,
    value: Option<String>,
    reason: &str,
    span: Option<Span>,
) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-Diff-001".to_string(),
        path: target.to_string(),
        slot,
        value,
        message: format!("the change set cannot be applied as a unit: {reason}"),
        span,
    }
}

fn display_value(value: &Value) -> String {
    serde_json::to_string(&value_json(value)).unwrap_or_default()
}

/// The parent path and identifier of an added node target:
/// `document.#clause-7` adds `clause-7` under `document`;
/// `document.scope.note` adds a node without an identifier under
/// `document.scope`.
fn added_parent_and_id(target: &str, type_value: &str) -> Option<(String, Option<String>)> {
    if let Some((parent, segment)) = target.rsplit_once('.') {
        if let Some(id) = segment.strip_prefix('#') {
            return Some((parent.to_string(), Some(id.to_string())));
        }
    }
    if let Some(parent) = target.strip_suffix(&format!(".{type_value}")) {
        return Some((parent.to_string(), None));
    }
    if let Some(index) = target.rfind(".#") {
        return Some((
            target[..index].to_string(),
            Some(target[index + 2..].to_string()),
        ));
    }
    None
}

fn added_node_parent(target: &str, type_value: &str, id: Option<&str>) -> Option<String> {
    if let Some(id) = id {
        if let Some(parent) = target.strip_suffix(&format!(".#{id}")) {
            return Some(parent.to_string());
        }
    }
    target
        .strip_suffix(&format!(".{type_value}"))
        .map(|parent| parent.to_string())
}

/// Find a node by its path, using the same path language as
/// [`crate::core::node_path`]: `document`, `.slot` for slot-held nodes,
/// `.#id` for a node carrying an identifier and `.type-value` otherwise.
fn find_node<'a>(node: &'a Node, path: &str, target: &str) -> Option<&'a Node> {
    if path == target {
        return Some(node);
    }
    for (slot, value) in &node.slots {
        let base = format!("{path}.{slot}");
        if let Some(found) = find_node_in_value(value, &base, target) {
            return Some(found);
        }
    }
    for value in &node.content {
        if let Some(found) = find_node_in_value(value, path, target) {
            return Some(found);
        }
    }
    None
}

fn find_node_in_value<'a>(value: &'a Value, base: &str, target: &str) -> Option<&'a Node> {
    match value {
        Value::Node(child) => find_node(child, &child_path(base, child), target),
        Value::List(items) => items
            .iter()
            .find_map(|item| find_node_in_value(item, base, target)),
        Value::Map(map) => map
            .values()
            .find_map(|item| find_node_in_value(item, base, target)),
        _ => None,
    }
}

fn find_node_mut<'a>(node: &'a mut Node, path: &str, target: &str) -> Option<&'a mut Node> {
    if path == target {
        return Some(node);
    }
    for (slot, value) in node.slots.iter_mut() {
        let base = format!("{path}.{slot}");
        if let Some(found) = find_node_in_value_mut(value, &base, target) {
            return Some(found);
        }
    }
    for value in node.content.iter_mut() {
        if let Some(found) = find_node_in_value_mut(value, path, target) {
            return Some(found);
        }
    }
    None
}

fn find_node_in_value_mut<'a>(
    value: &'a mut Value,
    base: &str,
    target: &str,
) -> Option<&'a mut Node> {
    match value {
        Value::Node(child) => {
            let path = child_path(base, child);
            find_node_mut(child, &path, target)
        }
        Value::List(items) => items
            .iter_mut()
            .find_map(|item| find_node_in_value_mut(item, base, target)),
        Value::Map(map) => map
            .values_mut()
            .find_map(|item| find_node_in_value_mut(item, base, target)),
        _ => None,
    }
}

/// All nodes whose path equals `target`, in graph order.
fn nodes_at_path<'a>(root: &'a Node, target: &str) -> Vec<&'a Node> {
    let mut found = Vec::new();
    collect_nodes_at(root, "document", target, &mut found);
    found
}

fn collect_nodes_at<'a>(node: &'a Node, path: &str, target: &str, out: &mut Vec<&'a Node>) {
    if path == target {
        out.push(node);
    }
    for (slot, value) in &node.slots {
        let base = format!("{path}.{slot}");
        collect_nodes_at_in_value(value, &base, target, out);
    }
    for value in &node.content {
        collect_nodes_at_in_value(value, path, target, out);
    }
}

fn collect_nodes_at_in_value<'a>(
    value: &'a Value,
    base: &str,
    target: &str,
    out: &mut Vec<&'a Node>,
) {
    match value {
        Value::Node(child) => {
            let path = child_path(base, child);
            collect_nodes_at(child, &path, target, out);
        }
        Value::List(items) => {
            for item in items {
                collect_nodes_at_in_value(item, base, target, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_nodes_at_in_value(item, base, target, out);
            }
        }
        _ => {}
    }
}

fn node_at_path(document: &Document, target: &str) -> Option<Node> {
    nodes_at_path(&document.root, target)
        .first()
        .map(|node| (*node).clone())
}

/// The node a `node-added` change of `side` introduced at `target`. Where
/// several nodes share the path (siblings without an identifier), pick the
/// one that is not also in `base`, preferring the last in content order.
fn added_node_in_side(side: &Document, base: &Document, target: &str) -> Option<Node> {
    let candidates = nodes_at_path(&side.root, target);
    if candidates.is_empty() {
        return None;
    }
    if candidates.len() == 1 {
        return Some(candidates[0].clone());
    }
    let base_candidates = nodes_at_path(&base.root, target);
    for candidate in candidates.iter().rev() {
        let in_base = base_candidates.contains(candidate);
        if !in_base {
            return Some((*candidate).clone());
        }
    }
    candidates.last().map(|node| (*node).clone())
}

fn node_content(document: &Document, target: &str) -> Vec<Value> {
    nodes_at_path(&document.root, target)
        .first()
        .map(|node| node.content.clone())
        .unwrap_or_default()
}

fn remove_node_by_path(root: &mut Node, target: &str) -> Option<Node> {
    remove_node_in_node(root, "document", target)
}

fn remove_node_in_node(node: &mut Node, path: &str, target: &str) -> Option<Node> {
    let mut direct = None;
    for (index, value) in node.content.iter().enumerate() {
        if let Value::Node(child) = value {
            if child_path(path, child) == target {
                direct = Some(index);
                break;
            }
        }
    }
    if let Some(index) = direct {
        if let Value::Node(child) = node.content.remove(index) {
            return Some(*child);
        }
    }
    for value in node.content.iter_mut() {
        match value {
            Value::Node(child) => {
                let child_node_path = child_path(path, child);
                if let Some(removed) = remove_node_in_node(child, &child_node_path, target) {
                    return Some(removed);
                }
            }
            Value::List(items) => {
                if let Some(removed) = remove_node_in_value(items, path, target) {
                    return Some(removed);
                }
            }
            Value::Map(map) => {
                if let Some(removed) = remove_node_in_map(map, path, target) {
                    return Some(removed);
                }
            }
            _ => {}
        }
    }
    for (slot, value) in node.slots.iter_mut() {
        let base = format!("{path}.{slot}");
        match value {
            Value::Node(child) => {
                let child_node_path = child_path(&base, child);
                if child_node_path == target {
                    let old = std::mem::replace(value, Value::Nil);
                    return match old {
                        Value::Node(child) => Some(*child),
                        _ => None,
                    };
                }
                if let Some(removed) = remove_node_in_node(child, &child_node_path, target) {
                    return Some(removed);
                }
            }
            Value::List(items) => {
                if let Some(removed) = remove_node_in_value(items, &base, target) {
                    return Some(removed);
                }
            }
            Value::Map(map) => {
                if let Some(removed) = remove_node_in_map(map, &base, target) {
                    return Some(removed);
                }
            }
            _ => {}
        }
    }
    None
}

fn remove_node_in_value(items: &mut Vec<Value>, base: &str, target: &str) -> Option<Node> {
    let mut index = 0;
    while index < items.len() {
        let direct = match &items[index] {
            Value::Node(child) => child_path(base, child) == target,
            _ => false,
        };
        if direct {
            if let Value::Node(child) = items.remove(index) {
                return Some(*child);
            }
        }
        match &mut items[index] {
            Value::Node(child) => {
                let child_node_path = child_path(base, child);
                if let Some(removed) = remove_node_in_node(child, &child_node_path, target) {
                    return Some(removed);
                }
            }
            Value::List(inner) => {
                if let Some(removed) = remove_node_in_value(inner, base, target) {
                    return Some(removed);
                }
            }
            Value::Map(map) => {
                if let Some(removed) = remove_node_in_map(map, base, target) {
                    return Some(removed);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn remove_node_in_map(map: &mut BTreeMap<String, Value>, base: &str, target: &str) -> Option<Node> {
    for value in map.values_mut() {
        match value {
            Value::Node(child) => {
                let child_node_path = child_path(base, child);
                if child_node_path == target {
                    let old = std::mem::replace(value, Value::Nil);
                    return match old {
                        Value::Node(child) => Some(*child),
                        _ => None,
                    };
                }
                if let Some(removed) = remove_node_in_node(child, &child_node_path, target) {
                    return Some(removed);
                }
            }
            Value::List(items) => {
                if let Some(removed) = remove_node_in_value(items, base, target) {
                    return Some(removed);
                }
            }
            Value::Map(inner) => {
                if let Some(removed) = remove_node_in_map(inner, base, target) {
                    return Some(removed);
                }
            }
            _ => {}
        }
    }
    None
}

fn content_index_in_parent(root: &Node, target: &str) -> Option<usize> {
    content_index_in_node(root, "document", target)
}

fn content_index_in_node(node: &Node, path: &str, target: &str) -> Option<usize> {
    for (index, value) in node.content.iter().enumerate() {
        if let Value::Node(child) = value {
            if child_path(path, child) == target {
                return Some(index);
            }
        }
    }
    for value in &node.content {
        match value {
            Value::Node(child) => {
                let child_node_path = child_path(path, child);
                if let Some(found) = content_index_in_node(child, &child_node_path, target) {
                    return Some(found);
                }
            }
            Value::List(items) => {
                if let Some(found) = content_index_in_value(items, path, target) {
                    return Some(found);
                }
            }
            Value::Map(map) => {
                if let Some(found) = content_index_in_map(map, path, target) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    for (slot, value) in &node.slots {
        let base = format!("{path}.{slot}");
        match value {
            Value::Node(child) => {
                let child_node_path = child_path(&base, child);
                if let Some(found) = content_index_in_node(child, &child_node_path, target) {
                    return Some(found);
                }
            }
            Value::List(items) => {
                if let Some(found) = content_index_in_value(items, &base, target) {
                    return Some(found);
                }
            }
            Value::Map(map) => {
                if let Some(found) = content_index_in_map(map, &base, target) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn content_index_in_value(items: &[Value], base: &str, target: &str) -> Option<usize> {
    for value in items {
        match value {
            Value::Node(child) => {
                let child_node_path = child_path(base, child);
                if let Some(found) = content_index_in_node(child, &child_node_path, target) {
                    return Some(found);
                }
            }
            Value::List(inner) => {
                if let Some(found) = content_index_in_value(inner, base, target) {
                    return Some(found);
                }
            }
            Value::Map(map) => {
                if let Some(found) = content_index_in_map(map, base, target) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn content_index_in_map(map: &BTreeMap<String, Value>, base: &str, target: &str) -> Option<usize> {
    for value in map.values() {
        match value {
            Value::Node(child) => {
                let child_node_path = child_path(base, child);
                if let Some(found) = content_index_in_node(child, &child_node_path, target) {
                    return Some(found);
                }
            }
            Value::List(items) => {
                if let Some(found) = content_index_in_value(items, base, target) {
                    return Some(found);
                }
            }
            Value::Map(inner) => {
                if let Some(found) = content_index_in_map(inner, base, target) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn insert_node_at_target(
    document: &mut Document,
    side_document: &Document,
    target: &str,
    node: Node,
) -> bool {
    let Some(parent_path) = added_node_parent(target, &node.type_value, node.id.as_deref()) else {
        return false;
    };
    let index = content_index_in_parent(&side_document.root, target);
    let Some(parent) = find_node_mut(&mut document.root, "document", &parent_path) else {
        return false;
    };
    let insert_at = index
        .unwrap_or(parent.content.len())
        .min(parent.content.len());
    parent
        .content
        .insert(insert_at, Value::Node(Box::new(node)));
    true
}

/// A review annotation read from the graph: its target, state, text, reviewer
/// and date (Extension 10, *Review annotation*).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewAnnotation {
    /// The path of the annotation node.
    pub path: String,
    /// The reviewer named by the annotation (`review(name: …)` or the `name`
    /// slot).
    pub reviewer: Option<String>,
    /// The date named by the annotation (`review(…, date: …)` or the `date`
    /// slot).
    pub date: Option<String>,
    /// The node or change the annotation attaches to.
    pub target: Option<String>,
    /// The resolution state: one of `open`, `accepted`, `rejected`, `resolved`
    /// when valid.
    pub state: Option<String>,
    /// The text of the annotation.
    pub text: Option<String>,
    /// The source span of the annotation node.
    pub span: Option<Span>,
    /// The source span of its `state` slot or head.
    pub state_span: Option<Span>,
}

/// Read every review annotation of the graph (Extension 10, *Review
/// annotation*).
///
/// Both forms are read: a node typed `review` (`{ type: review … }`), and the
/// `review(name:, date:) { … }` group form the parser stores as a node whose
/// head starts with `review(` or whose type value is `review`. A review
/// annotation is a node with a target, a state, a text, a reviewer and a date.
pub fn review_annotations(document: &Document) -> Vec<ReviewAnnotation> {
    let mut nodes = Vec::new();
    collect_review_nodes(&document.root, "document", &mut nodes);
    nodes
        .into_iter()
        .map(|(node, path)| read_review_annotation(node, path))
        .collect()
}

fn collect_review_nodes<'a>(node: &'a Node, path: &str, out: &mut Vec<(&'a Node, String)>) {
    if is_review_node(node) {
        out.push((node, path.to_string()));
    }
    for (slot, value) in &node.slots {
        let base = format!("{path}.{slot}");
        collect_review_nodes_in_value(value, &base, out);
    }
    for value in &node.content {
        collect_review_nodes_in_value(value, path, out);
    }
}

fn collect_review_nodes_in_value<'a>(
    value: &'a Value,
    base: &str,
    out: &mut Vec<(&'a Node, String)>,
) {
    match value {
        Value::Node(child) => {
            let path = child_path(base, child);
            collect_review_nodes(child, &path, out);
        }
        Value::List(items) => {
            for item in items {
                collect_review_nodes_in_value(item, base, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_review_nodes_in_value(item, base, out);
            }
        }
        _ => {}
    }
}

fn is_review_node(node: &Node) -> bool {
    if node.type_value == "review" || node.type_value.starts_with("review(") {
        return true;
    }
    match node.slots.get("head") {
        Some(Value::Text(head)) => {
            let trimmed = head.trim();
            trimmed == "review" || trimmed.starts_with("review(")
        }
        _ => false,
    }
}

fn read_review_annotation(node: &Node, path: String) -> ReviewAnnotation {
    let head = match node.slots.get("head") {
        Some(Value::Text(head)) => Some(head.clone()),
        _ => None,
    };
    let parameters = head.as_deref().map(review_parameters).unwrap_or_default();
    let reviewer = parameters
        .get("name")
        .cloned()
        .or_else(|| slot_text(node, "name"))
        .or_else(|| slot_text(node, "reviewer"));
    let date = parameters
        .get("date")
        .cloned()
        .or_else(|| slot_text(node, "date"));
    ReviewAnnotation {
        path,
        reviewer,
        date,
        target: slot_text(node, "target"),
        state: slot_text(node, "state"),
        text: slot_text(node, "text"),
        span: node.span,
        state_span: node.slot_span("state"),
    }
}

fn review_parameters(head: &str) -> BTreeMap<String, String> {
    let mut parameters = BTreeMap::new();
    let trimmed = head.trim();
    let Some(start) = trimmed.find('(') else {
        return parameters;
    };
    let Some(end) = trimmed.rfind(')') else {
        return parameters;
    };
    if end <= start {
        return parameters;
    }
    for part in split_top_level_commas(&trimmed[start + 1..end]) {
        if let Some((key, value)) = part.split_once(':') {
            parameters.insert(key.trim().to_string(), unquote(value.trim()));
        }
    }
    parameters
}

fn split_top_level_commas(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut current = String::new();
    for character in text.chars() {
        match character {
            '"' => {
                in_quotes = !in_quotes;
                current.push(character);
            }
            '[' | '{' | '(' if !in_quotes => {
                depth += 1;
                current.push(character);
            }
            ']' | '}' | ')' if !in_quotes => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            ',' if !in_quotes && depth == 0 => {
                parts.push(current.clone());
                current.clear();
            }
            other => current.push(other),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
        .into_iter()
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

fn unquote(text: &str) -> String {
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        text[1..text.len() - 1].to_string()
    } else {
        text.to_string()
    }
}

fn slot_text(node: &Node, slot: &str) -> Option<String> {
    node.slots.get(slot).and_then(value_text)
}

fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.clone()),
        Value::Number(number) => Some(format!("{number}")),
        Value::Quantity(quantity) => Some(quantity.render()),
        Value::Boolean(boolean) => Some(boolean.to_string()),
        Value::Nil => None,
        Value::Localized(map) => map.values().next().cloned(),
        Value::List(_) => serde_json::to_string(&value_json(value)).ok(),
        Value::Map(_) => serde_json::to_string(&value_json(value)).ok(),
        Value::Reference(id) => Some(format!("#{id}")),
        Value::Expression(text) => Some(text.clone()),
        Value::Temporal(temporal) => Some(temporal.render()),
        Value::Interval(interval) => Some(interval.render()),
        Value::Version(version) => Some(version.render()),
        Value::Formula(formula) => Some(formula.render()),
        Value::Node(node) => serde_json::to_string(&node_json(node)).ok(),
    }
}

/// Validate the review annotations of a document: every annotation's state
/// must be one of `open`, `accepted`, `rejected` or `resolved` (Extension 10,
/// *Review annotation*).
///
/// A state outside the four states, or a missing state, is the diagnostic
/// `SG-Diff-003` naming the path, the `state` slot and the value.
pub fn validate_review_annotations(document: &Document) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for annotation in review_annotations(document) {
        match annotation.state.as_deref() {
            Some(state) if REVIEW_STATES.contains(&state) => {}
            Some(state) => diagnostics.push(Diagnostic { constraint: None, suggestion: None,
                code: "SG-Diff-003".to_string(),
                path: annotation.path,
                slot: Some("state".to_string()),
                value: Some(state.to_string()),
                message: format!(
                    "the review annotation's state `{state}` is not one of open, accepted, rejected, resolved"
                ),
                span: annotation.state_span.or(annotation.span),
            }),
            None => diagnostics.push(Diagnostic { constraint: None, suggestion: None,
                code: "SG-Diff-003".to_string(),
                path: annotation.path,
                slot: Some("state".to_string()),
                value: None,
                message: "the review annotation has no state; it must be one of open, accepted, rejected, resolved".to_string(),
                span: annotation.span,
            }),
        }
    }
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;

    fn document(source: &str) -> Document {
        parse(source).expect("the document parses")
    }

    fn slot_change(
        target: &str,
        slot: &str,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Change {
        Change::SlotChanged {
            target: target.to_string(),
            slot: slot.to_string(),
            from: Value::Text(from.into()),
            to: Value::Text(to.into()),
        }
    }

    #[test]
    fn equal_graphs_have_an_empty_diff() {
        let source = "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nBody.\n";
        let left = document(source);
        let right = document(source);
        assert!(diff(&left, &right).expect("the diff compares").is_empty());
    }

    #[test]
    fn a_changed_slot_is_a_slot_changed_operation() {
        let left = document("{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n");
        let right = document("{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n");
        let changes = diff(&left, &right).expect("the diff compares");
        assert_eq!(
            changes,
            vec![slot_change(
                "document.#clause-7",
                "obligation",
                "recommended",
                "normative"
            )]
        );
    }

    #[test]
    fn an_added_node_is_a_node_added_operation() {
        let left = document("{\ntype: probe.clause\nid: clause-6\n}\n");
        let right = document(
            "{\ntype: probe.clause\nid: clause-6\n}\n\n{\ntype: probe.clause\nid: clause-7\n}\n",
        );
        let changes = diff(&left, &right).expect("the diff compares");
        assert_eq!(
            changes,
            vec![Change::NodeAdded {
                target: "document.#clause-7".to_string(),
                type_value: "probe.clause".to_string(),
            }]
        );
    }

    #[test]
    fn a_removed_node_is_a_node_removed_operation() {
        let left = document(
            "{\ntype: probe.clause\nid: clause-7\n}\n\n{\ntype: probe.clause\nid: clause-8\n}\n",
        );
        let right = document("{\ntype: probe.clause\nid: clause-7\n}\n");
        let changes = diff(&left, &right).expect("the diff compares");
        assert_eq!(
            changes,
            vec![Change::NodeRemoved {
                target: "document.#clause-8".to_string(),
            }]
        );
    }

    #[test]
    fn a_changed_content_is_a_content_changed_operation() {
        let left = document("{\ntype: note\n\nA.\n}\n");
        let right = document("{\ntype: note\n\nB.\n}\n");
        let changes = diff(&left, &right).expect("the diff compares");
        assert_eq!(
            changes,
            vec![Change::ContentChanged {
                target: "document.note".to_string(),
            }]
        );
    }

    #[test]
    fn a_reordered_collection_slot_changes_the_slot() {
        let left = document("{\ntype: probe.clause\nid: c\ntags: [a, b, c]\n}\n");
        let right = document("{\ntype: probe.clause\nid: c\ntags: [c, a, b]\n}\n");
        let changes = diff(&left, &right).expect("the diff compares");
        assert_eq!(
            changes,
            vec![Change::SlotChanged {
                target: "document.#c".to_string(),
                slot: "tags".to_string(),
                from: Value::List(vec![
                    Value::Text("a".to_string()),
                    Value::Text("b".to_string()),
                    Value::Text("c".to_string()),
                ]),
                to: Value::List(vec![
                    Value::Text("c".to_string()),
                    Value::Text("a".to_string()),
                    Value::Text("b".to_string()),
                ]),
            }]
        );
    }

    #[test]
    fn nodes_without_identifier_are_matched_by_type_and_position() {
        let left = document("{\ntype: note\nid: first\n\nA.\n}\n\n{\ntype: note\n\nHello.\n}\n");
        let right = document("{\ntype: note\nid: first\n\nA.\n}\n\n{\ntype: note\n\nChanged.\n}\n");
        let changes = diff(&left, &right).expect("the diff compares");
        assert_eq!(
            changes,
            vec![Change::ContentChanged {
                target: "document.note".to_string(),
            }]
        );
    }

    #[test]
    fn a_nested_added_node_is_named_by_its_parent_path() {
        let left = document("~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nBody.\n");
        let right = document(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nBody.\n\n{\ntype: note\n\nA.\n}\n",
        );
        let changes = diff(&left, &right).expect("the diff compares");
        assert_eq!(
            changes,
            vec![Change::NodeAdded {
                target: "document.#scope.note".to_string(),
                type_value: "note".to_string(),
            }]
        );
    }

    #[test]
    fn different_root_types_are_a_diagnostic() {
        let mut left = document("Body.\n");
        let mut right = document("Body.\n");
        right.root.type_value = "other-root".to_string();
        let error = diff(&left, &right).expect_err("the root types differ");
        assert_eq!(error.len(), 1);
        assert_eq!(error[0].code, "SG-Diff-004");
        assert_eq!(error[0].path, "document");
        assert_eq!(error[0].slot.as_deref(), Some("type"));
        left.root.type_value = "document".to_string();
        assert!(diff(&left, &document("Body.\n")).is_ok());
    }

    #[test]
    fn canonical_diff_is_deterministic_and_ordered() {
        let left = document(
            "{\ntype: probe.clause\nid: clause-7\nobligation: recommended\ntags: [a, b]\n}\n",
        );
        let right = document(
            "{\ntype: probe.clause\nid: clause-7\nobligation: normative\ntags: [b, a]\n}\n\n{\ntype: probe.clause\nid: clause-9\n}\n",
        );
        let changes = diff(&left, &right).expect("the diff compares");
        let first = canonical_diff(&changes, Some("#rev-1"), Some("#rev-2"));
        let second = canonical_diff(&changes, Some("#rev-1"), Some("#rev-2"));
        assert_eq!(first, second);

        let value: Json = serde_json::from_str(&first).expect("the canonical diff is JSON");
        assert_eq!(value["base"], "#rev-1");
        assert_eq!(value["result"], "#rev-2");
        let diff_entries = value["diff"].as_array().expect("diff is a list");
        assert_eq!(diff_entries.len(), 3);
        // Graph order of the result: #clause-7, then #clause-9.
        assert_eq!(diff_entries[0]["kind"], "slot-changed");
        assert_eq!(diff_entries[0]["target"], "document.#clause-7");
        assert_eq!(diff_entries[0]["slot"], "obligation");
        assert_eq!(diff_entries[0]["from"], "recommended");
        assert_eq!(diff_entries[0]["to"], "normative");
        assert_eq!(diff_entries[1]["kind"], "slot-changed");
        assert_eq!(diff_entries[1]["slot"], "tags");
        assert_eq!(diff_entries[1]["from"], serde_json::json!(["a", "b"]));
        assert_eq!(diff_entries[1]["to"], serde_json::json!(["b", "a"]));
        assert_eq!(diff_entries[2]["kind"], "node-added");
        assert_eq!(diff_entries[2]["target"], "document.#clause-9");
        assert_eq!(diff_entries[2]["type"], "probe.clause");
    }

    #[test]
    fn canonical_diff_omits_absent_refs_and_matches_for_equal_graphs() {
        let left = document("Body.\n");
        let right = document("Body.\n");
        let canonical = canonical_diff_between(&left, &right).expect("the diff compares");
        assert_eq!(canonical, "{\"diff\":[]}");
        let with_refs = canonical_diff(&[], Some("base"), None);
        let value: Json = serde_json::from_str(&with_refs).expect("JSON");
        assert!(value.get("result").is_none());
        assert_eq!(value["base"], "base");
    }

    #[test]
    fn merge_applies_a_one_sided_change() {
        let base = document("{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n");
        let ours = document("{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n");
        let theirs = document("{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n");
        let result = merge(&base, &ours, &theirs, None);
        assert!(result.conflicts.is_empty());
        let node = find_node(&result.document.root, "document", "document.#clause-7")
            .expect("the node is present");
        assert_eq!(
            node.slots.get("obligation"),
            Some(&Value::Text("normative".to_string()))
        );
    }

    #[test]
    fn merge_applies_changes_to_different_slots_of_the_same_node() {
        let base =
            document("{\ntype: probe.clause\nid: clause-7\nobligation: recommended\ntitle: A\n}\n");
        let ours =
            document("{\ntype: probe.clause\nid: clause-7\nobligation: normative\ntitle: A\n}\n");
        let theirs =
            document("{\ntype: probe.clause\nid: clause-7\nobligation: recommended\ntitle: B\n}\n");
        let result = merge(&base, &ours, &theirs, None);
        assert!(result.conflicts.is_empty(), "{:?}", result.conflicts);
        let node = find_node(&result.document.root, "document", "document.#clause-7")
            .expect("the node is present");
        assert_eq!(
            node.slots.get("obligation"),
            Some(&Value::Text("normative".to_string()))
        );
        assert_eq!(node.slots.get("title"), Some(&Value::Text("B".to_string())));
    }

    #[test]
    fn merge_records_a_conflict_with_both_sides() {
        let base = document("{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n");
        let ours = document("{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n");
        let theirs = document("{\ntype: probe.clause\nid: clause-7\nobligation: may\n}\n");
        let result = merge(&base, &ours, &theirs, None);
        assert_eq!(result.conflicts.len(), 1);
        let conflict = &result.conflicts[0];
        assert_eq!(conflict.id, "conflict-1");
        assert_eq!(conflict.target, "document.#clause-7");
        assert_eq!(conflict.slot.as_deref(), Some("obligation"));
        assert_eq!(conflict.ours, Value::Text("normative".to_string()));
        assert_eq!(conflict.theirs, Value::Text("may".to_string()));
        assert!(conflict.resolution.is_none());
        // The conflict is a node of the result graph.
        let conflict_node = result
            .document
            .root
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.type_value == "conflict" => Some(node),
                _ => None,
            })
            .expect("the conflict node is in the graph");
        assert_eq!(conflict_node.id.as_deref(), Some("conflict-1"));
        assert_eq!(
            conflict_node.slots.get("target"),
            Some(&Value::Text("document.#clause-7".to_string()))
        );
        assert_eq!(
            conflict_node.slots.get("ours"),
            Some(&Value::Text("normative".to_string()))
        );
        assert_eq!(
            conflict_node.slots.get("theirs"),
            Some(&Value::Text("may".to_string()))
        );
        // Without a policy neither side silently wins: the base value stays.
        let node = find_node(&result.document.root, "document", "document.#clause-7")
            .expect("the node is present");
        assert_eq!(
            node.slots.get("obligation"),
            Some(&Value::Text("recommended".to_string()))
        );
    }

    #[test]
    fn merge_policies_resolve_a_slot_conflict() {
        let base = document("{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n");
        let ours = document("{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n");
        let theirs = document("{\ntype: probe.clause\nid: clause-7\nobligation: may\n}\n");

        let with_ours = merge(&base, &ours, &theirs, Some(MergePolicy::Ours));
        let node = find_node(&with_ours.document.root, "document", "document.#clause-7")
            .expect("the node is present");
        assert_eq!(
            node.slots.get("obligation"),
            Some(&Value::Text("normative".to_string()))
        );
        assert_eq!(with_ours.conflicts[0].resolution, Some(MergePolicy::Ours));

        let with_theirs = merge(&base, &ours, &theirs, Some(MergePolicy::Theirs));
        let node = find_node(&with_theirs.document.root, "document", "document.#clause-7")
            .expect("the node is present");
        assert_eq!(
            node.slots.get("obligation"),
            Some(&Value::Text("may".to_string()))
        );

        let with_both = merge(&base, &ours, &theirs, Some(MergePolicy::Both));
        let node = find_node(&with_both.document.root, "document", "document.#clause-7")
            .expect("the node is present");
        assert_eq!(
            node.slots.get("obligation"),
            Some(&Value::List(vec![
                Value::Text("normative".to_string()),
                Value::Text("may".to_string()),
            ]))
        );
    }

    #[test]
    fn merge_records_a_remove_versus_change_conflict() {
        let base = document("{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n");
        let ours = document("");
        let theirs = document("{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n");
        let result = merge(&base, &ours, &theirs, None);
        assert_eq!(result.conflicts.len(), 1);
        let conflict = &result.conflicts[0];
        assert_eq!(conflict.target, "document.#clause-7");
        assert_eq!(conflict.slot.as_deref(), Some("obligation"));
        assert_eq!(conflict.ours, Value::Nil);
        assert_eq!(conflict.theirs, Value::Text("normative".to_string()));
        assert!(find_node(&result.document.root, "document", "document.#clause-7").is_some());

        let resolved = merge(&base, &ours, &theirs, Some(MergePolicy::Theirs));
        let node = find_node(&resolved.document.root, "document", "document.#clause-7")
            .expect("the node is kept");
        assert_eq!(
            node.slots.get("obligation"),
            Some(&Value::Text("normative".to_string()))
        );
        let removed = merge(&base, &ours, &theirs, Some(MergePolicy::Ours));
        assert!(find_node(&removed.document.root, "document", "document.#clause-7").is_none());
    }

    #[test]
    fn merge_applies_a_one_sided_node_addition_with_its_subtree() {
        let base = document("{\ntype: probe.clause\nid: clause-6\n}\n");
        let ours = document(
            "{\ntype: probe.clause\nid: clause-6\n}\n\n{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n",
        );
        let theirs = document("{\ntype: probe.clause\nid: clause-6\n}\n");
        let result = merge(&base, &ours, &theirs, None);
        assert!(result.conflicts.is_empty());
        let node = find_node(&result.document.root, "document", "document.#clause-7")
            .expect("the added node is present");
        assert_eq!(
            node.slots.get("obligation"),
            Some(&Value::Text("normative".to_string()))
        );
    }

    #[test]
    fn merge_applies_a_one_sided_content_change() {
        let base = document("{\ntype: note\n\nA.\n}\n");
        let ours = document("{\ntype: note\n\nA.\n}\n");
        let theirs = document("{\ntype: note\n\nB.\n}\n");
        let result = merge(&base, &ours, &theirs, None);
        assert!(result.conflicts.is_empty());
        let node = find_node(&result.document.root, "document", "document.note")
            .expect("the node is present");
        assert_eq!(node.content, vec![Value::Text("B.".to_string())]);
    }

    #[test]
    fn an_identical_change_on_both_sides_is_not_a_conflict() {
        let base = document("{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n");
        let changed = document("{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n");
        let result = merge(&base, &changed, &changed, None);
        assert!(result.conflicts.is_empty());
        let node = find_node(&result.document.root, "document", "document.#clause-7")
            .expect("the node is present");
        assert_eq!(
            node.slots.get("obligation"),
            Some(&Value::Text("normative".to_string()))
        );
    }

    #[test]
    fn a_change_set_applies_its_changes() {
        let document = document(
            "{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n\n{\ntype: probe.clause\nid: clause-8\n}\n",
        );
        let changes = vec![
            slot_change(
                "document.#clause-7",
                "obligation",
                "recommended",
                "normative",
            ),
            Change::NodeRemoved {
                target: "document.#clause-8".to_string(),
            },
            Change::NodeAdded {
                target: "document.#clause-9".to_string(),
                type_value: "probe.clause".to_string(),
            },
        ];
        let result = apply_change_set(&document, &changes).expect("the changes apply");
        let clause = find_node(&result.root, "document", "document.#clause-7").expect("clause");
        assert_eq!(
            clause.slots.get("obligation"),
            Some(&Value::Text("normative".to_string()))
        );
        assert!(find_node(&result.root, "document", "document.#clause-8").is_none());
        let added = find_node(&result.root, "document", "document.#clause-9").expect("added");
        assert_eq!(added.type_value, "probe.clause");
        assert_eq!(added.id.as_deref(), Some("clause-9"));
    }

    #[test]
    fn a_change_set_is_atomic_on_failure() {
        let original =
            document("{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n");
        let before = original.clone();
        let changes = vec![
            slot_change(
                "document.#clause-7",
                "obligation",
                "recommended",
                "normative",
            ),
            Change::NodeRemoved {
                target: "document.#missing".to_string(),
            },
        ];
        let error = apply_change_set(&original, &changes).expect_err("the set fails");
        assert_eq!(error.len(), 1);
        assert_eq!(error[0].code, "SG-Diff-001");
        assert_eq!(original, before);
    }

    #[test]
    fn a_change_set_fails_when_the_slot_does_not_hold_the_from_value() {
        let original = document("{\ntype: probe.clause\nid: clause-7\nobligation: may\n}\n");
        let changes = vec![slot_change(
            "document.#clause-7",
            "obligation",
            "recommended",
            "normative",
        )];
        let error = apply_change_set(&original, &changes).expect_err("the set fails");
        assert_eq!(error[0].code, "SG-Diff-001");
        assert_eq!(error[0].slot.as_deref(), Some("obligation"));
    }

    #[test]
    fn a_change_set_records_its_author_and_date() {
        let change_set = ChangeSet::new(vec![Change::ContentChanged {
            target: "document.note".to_string(),
        }])
        .with_author("alice")
        .with_date("2026-12-28");
        assert_eq!(change_set.author.as_deref(), Some("alice"));
        assert_eq!(change_set.date.as_deref(), Some("2026-12-28"));
        let document = document("{\ntype: note\n\nA.\n}\n");
        let applied = change_set.apply(&document).expect("the change set applies");
        assert_eq!(applied, document);
    }

    #[test]
    fn the_four_review_states_validate() {
        for state in ["open", "accepted", "rejected", "resolved"] {
            let document = document(&format!(
                "{{\ntype: review\nid: review-1\ntarget: #change-1\nstate: {state}\ntext: A note.\n}}\n"
            ));
            assert!(
                validate_review_annotations(&document).is_empty(),
                "state {state} must be valid"
            );
        }
    }

    #[test]
    fn an_invalid_review_state_is_a_diagnostic() {
        let document = document(
            "{\ntype: review\nid: review-1\ntarget: #change-1\nstate: pending\ntext: A note.\n}\n",
        );
        let diagnostics = validate_review_annotations(&document);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "SG-Diff-003");
        assert_eq!(diagnostics[0].slot.as_deref(), Some("state"));
        assert_eq!(diagnostics[0].value.as_deref(), Some("pending"));
        assert_eq!(diagnostics[0].path, "document.#review-1");
    }

    #[test]
    fn the_review_group_form_is_read_with_its_reviewer_and_date() {
        let document = document(
            "review(name: ISO, date: 20170101) {\n  target: #change-1\n  state: open\n  text: The obligation should stay recommended.\n}\n",
        );
        let annotations = review_annotations(&document);
        assert_eq!(annotations.len(), 1);
        let annotation = &annotations[0];
        assert_eq!(annotation.reviewer.as_deref(), Some("ISO"));
        assert_eq!(annotation.date.as_deref(), Some("20170101"));
        assert_eq!(annotation.target.as_deref(), Some("#change-1"));
        assert_eq!(annotation.state.as_deref(), Some("open"));
        assert_eq!(
            annotation.text.as_deref(),
            Some("The obligation should stay recommended.")
        );
        assert!(validate_review_annotations(&document).is_empty());
    }

    #[test]
    fn a_review_group_with_an_invalid_state_is_a_diagnostic() {
        let document = document(
            "review(name: ISO, date: 20170101) {\n  target: #change-1\n  state: maybe\n}\n",
        );
        let diagnostics = validate_review_annotations(&document);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "SG-Diff-003");
        assert_eq!(diagnostics[0].value.as_deref(), Some("maybe"));
    }
}
