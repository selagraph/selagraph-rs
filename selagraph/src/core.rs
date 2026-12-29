//! The Selagraph model graph.
//!
//! A Selagraph document is a model graph (Selagraph Core 0, *The model
//! graph*): typed nodes — the text model, LutaML models and imported models —
//! joined by containment, slot, reference and relation edges. This crate holds
//! the graph the parser fills, the evaluator computes over and the projections
//! read. Nothing here parses, evaluates or projects: those are the
//! `selagraph-parser`, `selagraph-eval` and `selagraph-projections` crates.

use std::collections::BTreeMap;

use crate::lml::Vocabulary;

/// A type value: a dotted name whose first segment names a model and whose
/// remaining segments name a class of that model (Core I, *Type values*).
pub type TypeValue = String;

/// A quantity: a number with a unit, an optional uncertainty and the
/// significant figures the literal carries (Core I, *Quantities and units*).
#[derive(Debug, Clone, PartialEq)]
pub struct Quantity {
    /// The numeric value.
    pub number: f64,
    /// The unit expression: `%`, `µg`, `m/s²`.
    pub unit: String,
    /// The uncertainty, in the same unit, where the literal states one.
    pub uncertainty: Option<f64>,
    /// The number of significant figures the literal carries, where known.
    pub significant_figures: Option<usize>,
}

impl Quantity {
    /// A quantity of `number` in `unit`.
    pub fn new(number: f64, unit: impl Into<String>) -> Self {
        Quantity {
            number,
            unit: unit.into(),
            uncertainty: None,
            significant_figures: None,
        }
    }

    /// The same quantity with an uncertainty, in the same unit.
    pub fn with_uncertainty(mut self, uncertainty: f64) -> Self {
        self.uncertainty = Some(uncertainty);
        self
    }

    /// The canonical text of the quantity: `30 %`, `2.5 ± 0.1 µg`.
    pub fn render(&self) -> String {
        match self.uncertainty {
            Some(uncertainty) => format!(
                "{} ± {} {}",
                render_number(self.number),
                render_number(uncertainty),
                self.unit
            ),
            None => format!("{} {}", render_number(self.number), self.unit),
        }
    }
}

fn render_number(number: f64) -> String {
    if number.is_finite() && number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_992.0 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

/// A value of a slot (Extension 6, *Types and values*).
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// A text run.
    Text(String),
    /// A locale-neutral number.
    Number(f64),
    /// A quantity: a number with a unit (Core I, *Quantities and units*).
    Quantity(Quantity),
    /// A boolean.
    Boolean(bool),
    /// The absence of a value.
    Nil,
    /// A localized value: a map from locale tags to strings (Core I, *Locale
    /// and localized values*).
    Localized(BTreeMap<String, String>),
    /// A list of values, in list order.
    List(Vec<Value>),
    /// An ordered map of key-value entries.
    Map(BTreeMap<String, Value>),
    /// A reference to a node by identifier: `#id`, `#id.slot` or
    /// `#alias#anchor` (Core I, *References*).
    Reference(String),
    /// An expression value: the expression of `key: = expr` (Core I,
    /// *Expression values*), evaluated by the evaluator.
    Expression(String),
    /// A nested node.
    Node(Box<Node>),
}

/// A node of the graph: a typed model instance carrying its slots and its
/// content.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// The type value of the node.
    pub type_value: TypeValue,
    /// The identifier of the node, where it carries one.
    pub id: Option<String>,
    /// The locale of the node, where it declares one.
    pub locale: Option<String>,
    /// The scalar slots of the node, by slot name.
    pub slots: BTreeMap<String, Value>,
    /// The content of the node, in graph order.
    pub content: Vec<Value>,
}

impl Node {
    /// A node of a type value with no identifier, no slots and no content.
    pub fn new(type_value: impl Into<TypeValue>) -> Self {
        Node {
            type_value: type_value.into(),
            id: None,
            locale: None,
            slots: BTreeMap::new(),
            content: Vec::new(),
        }
    }
}

/// The path of a child node from the path of its parent: `.#id` where the
/// child carries an identifier, `.type_value` otherwise.
///
/// This is the path form diagnostics name (`document.#clause-1`,
/// `document.iso-standard.section.scope`) and [`node_path`] reports for
/// `this.path` (Core II, *Introspection*): one path language for a node, its
/// diagnostics and its reports.
pub fn child_path(path: &str, child: &Node) -> String {
    match &child.id {
        Some(id) => format!("{path}.#{id}"),
        None => format!("{path}.{}", child.type_value),
    }
}

/// The path of a node from the document root: `document`, then `.#id` for a
/// node carrying an identifier and `.type_value` otherwise, and `.slot` for a
/// nested node held in a slot — the form [`crate::lml::validate`] reports.
///
/// Returns `None` when the node is not in the graph.
pub fn node_path(root: &Node, target: &Node) -> Option<String> {
    find_path_in_node(root, target, "document")
}

fn find_path_in_node(node: &Node, target: &Node, path: &str) -> Option<String> {
    if node == target {
        return Some(path.to_string());
    }
    for (slot, value) in &node.slots {
        let base = format!("{path}.{slot}");
        if let Some(found) = find_path_in_value(value, target, &base) {
            return Some(found);
        }
    }
    for value in &node.content {
        if let Some(found) = find_path_in_value(value, target, path) {
            return Some(found);
        }
    }
    None
}

fn find_path_in_value(value: &Value, target: &Node, base: &str) -> Option<String> {
    match value {
        Value::Node(node) => find_path_in_node(node, target, &child_path(base, node)),
        Value::List(items) => items
            .iter()
            .find_map(|item| find_path_in_value(item, target, base)),
        Value::Map(map) => map
            .values()
            .find_map(|item| find_path_in_value(item, target, base)),
        _ => None,
    }
}

/// The graph of a document: its root node and its vocabulary.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    /// The root node of the document.
    pub root: Node,
    /// The vocabulary the document's model imports loaded: its classes and
    /// slots, by type value.
    pub vocabulary: Vocabulary,
}

/// A diagnostic: a stable code, the path of the node, the slot and the value
/// it names, and a message (R3, *Diagnostics catalogue*).
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    /// The stable code of the diagnostic.
    pub code: String,
    /// The path of the node the diagnostic names.
    pub path: String,
    /// The slot the diagnostic names, where it names one.
    pub slot: Option<String>,
    /// The value the diagnostic names, where it names one.
    pub value: Option<String>,
    /// The message.
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_starts_empty() {
        let node = Node::new("iso-standard.section.scope");
        assert_eq!(node.type_value, "iso-standard.section.scope");
        assert_eq!(node.id, None);
        assert!(node.slots.is_empty());
        assert!(node.content.is_empty());
    }

    #[test]
    fn a_localized_value_is_a_map() {
        let mut title = BTreeMap::new();
        title.insert("en".to_string(), "Scope".to_string());
        let value = Value::Localized(title);
        assert_eq!(
            value,
            Value::Localized(BTreeMap::from([("en".to_string(), "Scope".to_string())]))
        );
    }

    #[test]
    fn a_node_path_names_its_type_or_identifier_from_the_root() {
        let mut root = Node::new("document");
        let mut scope = Node::new("iso-standard.section.scope");
        scope
            .slots
            .insert("title".to_string(), Value::Text("Scope".to_string()));
        let mut clause = Node::new("iso-standard.section.clause");
        clause.id = Some("clause-1".to_string());
        scope.content.push(Value::Node(Box::new(clause.clone())));
        root.content.push(Value::Node(Box::new(scope.clone())));
        assert_eq!(node_path(&root, &root).as_deref(), Some("document"));
        assert_eq!(
            node_path(&root, &scope).as_deref(),
            Some("document.iso-standard.section.scope")
        );
        assert_eq!(
            node_path(&root, &clause).as_deref(),
            Some("document.iso-standard.section.scope.#clause-1")
        );
        assert_eq!(
            child_path("document", &scope),
            "document.iso-standard.section.scope"
        );
        assert_eq!(child_path("document", &clause), "document.#clause-1");
        assert_eq!(node_path(&root, &Node::new("elsewhere")), None);
    }
}
