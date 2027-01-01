//! Selagraph expressions: the syntax tree and its evaluation.
//!
//! Core I, *Expressions*, states the operators and their precedence; Core II,
//! *Evaluation*, states the context the expressions read. [`parse`] reads an
//! expression into its tree; [`Expr::evaluate`] evaluates the tree over a
//! [`Context`] — the document, the node in scope and the bindings.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use super::incremental::Dependency;
use super::templates::{self, Templates};
use crate::algebra::formula::{Formula, FormulaError};
use crate::algebra::temporal::{self, Interval, Temporal};
use crate::algebra::translit::{self, TransliterationError};
use crate::algebra::units::{self, UnitError};
use crate::algebra::version::{Version, VersionError, VersionRegistry};
use crate::core::{
    child_path, nearest_candidate, node_path, Diagnostic, Document, Node, Quantity, Value,
};

/// An expression of Core I.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// A literal number.
    Number(f64),
    /// A quantity literal: a number with a unit (Core I, *Quantities and
    /// units*).
    Quantity(Quantity),
    /// A temporal literal: a date, time, datetime or duration (Core I,
    /// *Dates, times and intervals*).
    Temporal(Box<Temporal>),
    /// An interval literal: two temporal values separated by a slash
    /// (Extension 6, *An interval*).
    Interval(Box<Interval>),
    /// A literal string.
    Text(String),
    /// A literal boolean.
    Boolean(bool),
    /// The literal `nil`.
    Nil,
    /// A reference to a node: `#id`.
    Reference(String),
    /// A list literal: `[a, b]`.
    List(Vec<Expr>),
    /// A name: a binding, an axis, a slot or a function name.
    Name(String),
    /// A path step: `target.name`.
    Step {
        /// The expression the step walks from.
        target: Box<Expr>,
        /// The name of the step.
        name: String,
    },
    /// An index: `target[index]`.
    Index {
        /// The expression the index selects from.
        target: Box<Expr>,
        /// The index expression.
        index: Box<Expr>,
    },
    /// A bracket predicate: `target[? predicate]`.
    Predicate {
        /// The expression the predicate filters.
        target: Box<Expr>,
        /// The predicate.
        predicate: Box<Expr>,
    },
    /// A `where` predicate: `target where predicate`.
    Where {
        /// The expression the predicate filters.
        target: Box<Expr>,
        /// The predicate.
        predicate: Box<Expr>,
    },
    /// A call: `callee(args)`, with the brace body of a template call where
    /// one is supplied (`callout("warning") { … }`; Extension 4, *Block
    /// parameters*).
    Call {
        /// The callee.
        callee: Box<Expr>,
        /// The arguments.
        args: Vec<Argument>,
        /// The content of the block parameter, where the call supplies one.
        block: Option<String>,
    },
    /// A unary operation: `-x` or `not x`.
    Unary {
        /// The operator.
        operator: UnaryOperator,
        /// The operand.
        operand: Box<Expr>,
    },
    /// A binary operation.
    Binary {
        /// The operator.
        operator: BinaryOperator,
        /// The left operand.
        left: Box<Expr>,
        /// The right operand.
        right: Box<Expr>,
    },
    /// A pipeline: `value |> operation`.
    Pipeline {
        /// The value passed to the operation.
        value: Box<Expr>,
        /// The operation applied to the value.
        operation: Box<Expr>,
    },
    /// A conditional: `if condition then then else otherwise`.
    If {
        /// The condition.
        condition: Box<Expr>,
        /// The result when the condition is true.
        then: Box<Expr>,
        /// The result when the condition is false.
        otherwise: Box<Expr>,
    },
    /// A `match` expression.
    Match {
        /// The value matched.
        value: Box<Expr>,
        /// The arms, in order.
        arms: Vec<Arm>,
        /// The `else` arm, where written.
        otherwise: Option<Box<Expr>>,
    },
    /// A lambda: `(x) -> body`.
    Lambda {
        /// The parameters.
        parameters: Vec<String>,
        /// The body.
        body: Box<Expr>,
    },
}

/// A call argument: a value, with a name where it is named.
#[derive(Debug, Clone, PartialEq)]
pub struct Argument {
    /// The name of the argument, where written as `name: value`.
    pub name: Option<String>,
    /// The value of the argument.
    pub value: Expr,
}

/// A pattern of a `match` arm.
#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    /// A literal the matched value must equal.
    Literal(Value),
}

/// One arm of a `match` expression.
#[derive(Debug, Clone, PartialEq)]
pub struct Arm {
    /// The pattern of the arm.
    pub pattern: Pattern,
    /// The result of the arm.
    pub result: Expr,
}

/// A unary operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOperator {
    /// `-`
    Negate,
    /// `not`
    Not,
}

/// A binary operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOperator {
    /// `or`
    Or,
    /// `and`
    And,
    /// `??`
    Coalesce,
    /// `in`
    In,
    /// `not in`
    NotIn,
    /// `==`
    Eq,
    /// `!=`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `<:`
    Subtype,
    /// `~=`
    Matches,
    /// `..`
    Range,
    /// `..<`
    RangeExclusive,
    /// `+`
    Add,
    /// `-`
    Subtract,
    /// `*`
    Multiply,
    /// `/`
    Divide,
    /// `mod`
    Modulo,
    /// `^`
    Power,
}

/// The evaluation limits (Core II, *Purity, determinism and budgets*).
///
/// A document declares the budgets the evaluator enforces in a `limits { … }`
/// node: `steps`, `iterations`, `depth` and `output`. A field the document
/// does not declare takes the default: 100 000 steps, 10 000 iterations, a
/// depth of 64 and 100 000 produced values. An evaluation over a budget is
/// `SG-Eval-001`; a rule or template recursing past the depth bound is
/// `SG-Eval-003`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The evaluation steps allowed.
    pub steps: usize,
    /// The loop iterations allowed.
    pub iterations: usize,
    /// The recursion depth of rules and templates allowed.
    pub depth: usize,
    /// The content values the evaluation may produce.
    pub output: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            steps: 100_000,
            iterations: 10_000,
            depth: 64,
            output: 100_000,
        }
    }
}

impl Limits {
    /// The limits a document declares over the defaults of [`Limits::default`].
    pub fn for_document(document: &Document) -> Self {
        Limits::for_document_over(document, Limits::default())
    }

    /// The limits a document declares over `base`: every field its
    /// `limits { … }` node names overrides the field of `base`.
    pub fn for_document_over(document: &Document, base: Limits) -> Self {
        let mut limits = base;
        let mut nodes = Vec::new();
        collect_nodes_of_type(&document.root, "limits", &mut nodes);
        for node in nodes {
            if let Some(value) = limit_field(node, "steps") {
                limits.steps = value;
            }
            if let Some(value) = limit_field(node, "iterations") {
                limits.iterations = value;
            }
            if let Some(value) = limit_field(node, "depth") {
                limits.depth = value;
            }
            if let Some(value) = limit_field(node, "output") {
                limits.output = value;
            }
        }
        limits
    }
}

/// The budget counters of one evaluation, shared by every frame of its
/// context stack.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Usage {
    /// The steps accounted.
    pub steps: usize,
    /// The loop iterations accounted.
    pub iterations: usize,
    /// The content values produced.
    pub output: usize,
}

impl Usage {
    /// The usage accumulated between `before` and this usage.
    pub(crate) fn delta_since(&self, before: &Usage) -> Usage {
        Usage {
            steps: self.steps.saturating_sub(before.steps),
            iterations: self.iterations.saturating_sub(before.iterations),
            output: self.output.saturating_sub(before.output),
        }
    }
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, other: Usage) {
        self.steps += other.steps;
        self.iterations += other.iterations;
        self.output += other.output;
    }
}

fn collect_nodes_of_type<'a>(node: &'a Node, type_value: &str, out: &mut Vec<&'a Node>) {
    for value in node.slots.values() {
        collect_nodes_in_value(value, type_value, out);
    }
    for value in &node.content {
        collect_nodes_in_value(value, type_value, out);
    }
}

fn collect_nodes_in_value<'a>(value: &'a Value, type_value: &str, out: &mut Vec<&'a Node>) {
    match value {
        Value::Node(node) => {
            if node.type_value == type_value {
                out.push(node);
            }
            collect_nodes_of_type(node, type_value, out);
        }
        Value::List(items) => {
            for item in items {
                collect_nodes_in_value(item, type_value, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_nodes_in_value(item, type_value, out);
            }
        }
        _ => {}
    }
}

fn limit_field(node: &Node, name: &str) -> Option<usize> {
    match node.slots.get(name) {
        Some(Value::Number(number)) if *number >= 0.0 => Some(*number as usize),
        Some(Value::Text(text)) => text.trim().parse().ok(),
        _ => None,
    }
}

/// The kind of a traced evaluation step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraceKind {
    /// A `let` binding evaluated into the context.
    Let,
    /// A rule application: a rule declaration spliced, or a `rule name`
    /// invocation.
    Rule,
    /// A template call.
    Template,
    /// An expression evaluation.
    Expression,
}

impl TraceKind {
    /// The name of the kind in a trace report: `let`, `rule`, `template` or
    /// `expression`.
    pub fn name(self) -> &'static str {
        match self {
            TraceKind::Let => "let",
            TraceKind::Rule => "rule",
            TraceKind::Template => "template",
            TraceKind::Expression => "expression",
        }
    }
}

/// One step recorded by a traced evaluation: what ran, where, and what it
/// produced.
#[derive(Debug, Clone, PartialEq)]
pub struct TraceStep {
    /// The kind of step.
    pub kind: TraceKind,
    /// The expression, binding, rule or template the step evaluated.
    pub label: String,
    /// The path of the node in scope when the step ran.
    pub path: String,
    /// The template or rule nesting depth of the step.
    pub depth: usize,
    /// The value after the step, rendered, where the step succeeded.
    pub value: Option<String>,
    /// The diagnostic of the step, where it failed.
    pub diagnostic: Option<Diagnostic>,
}

/// The steps a traced evaluation records, shared by every frame of its
/// context stack.
pub type TraceSink = Rc<RefCell<Vec<TraceStep>>>;

/// The most steps a traced evaluation records; later steps are dropped.
pub const TRACE_LIMIT: usize = 10_000;

/// The derived-slot evaluation state shared by every frame of one evaluation:
/// the stack of derived slots being computed, for cycle diagnostics.
#[derive(Debug, Clone, Default)]
pub(crate) struct DerivedState {
    /// The derived slots in progress, by graph identity and slot name.
    pub stack: Vec<String>,
}

/// The context an expression is evaluated in: the document, the node in scope
/// and the visible bindings.
#[derive(Debug, Clone)]
pub struct Context<'a> {
    /// The document the expression reads.
    pub document: &'a Document,
    /// The node in scope (`this`), where there is one.
    pub this: Option<Value>,
    /// The parent of the node in scope (`parent`), where there is one.
    pub parent: Option<Value>,
    /// The path of `this` from the document root: `document`, then `.#id` for
    /// a node carrying an identifier and `.type_value` otherwise, the form
    /// diagnostics name.
    pub path: String,
    /// The locale in scope: the locale of the nearest enclosing node that
    /// declares one, else the document's locale (`locale` of the root or its
    /// `meta` node), else `en` (Core I, *Locale and localized values*).
    pub locale: String,
    /// The visible bindings, by name.
    pub bindings: BTreeMap<String, Value>,
    /// The templates and views the document declares.
    pub templates: Templates,
    /// The functions the loaded models declare in their document profiles,
    /// by name.
    pub functions: Rc<BTreeMap<String, crate::lml::FunctionSchema>>,
    /// The rule declarations of the document, by name.
    pub rules: BTreeMap<String, Node>,
    /// Whether this context is a pure model-function body: only its bound
    /// parameters and pure operations are readable.
    pub pure: bool,
    /// The template and rule recursion depth.
    pub depth: usize,
    /// The limits the evaluator enforces.
    pub limits: Limits,
    /// The budget counters, shared by every frame of one evaluation.
    pub usage: Rc<RefCell<Usage>>,
    /// The trace sink of a traced evaluation, where one is attached; `None`
    /// for an untraced evaluation.
    pub trace: Option<TraceSink>,
    /// The path a recorded trace step names where it differs from `path`: the
    /// slot path while a slot's expression or interpolation is evaluated.
    pub trace_path: Option<String>,
    /// The evaluation cache of an incremental evaluation, where one is
    /// attached (Core II, *Incremental and streaming evaluation*); `None` for
    /// a plain evaluation. Every document input an expression reads is
    /// recorded on it, so the evaluation of a node is cached under the tuple
    /// of the inputs it actually read.
    pub(crate) incremental: Option<super::incremental::RunRef>,
    /// The derived slots being computed, shared across context frames.
    pub(crate) derived: Rc<RefCell<DerivedState>>,
}

impl<'a> Context<'a> {
    /// A context over a document: the document root is in scope and no name
    /// is bound.
    pub fn new(document: &'a Document) -> Self {
        let mut functions = BTreeMap::new();
        for function in document.vocabulary.functions() {
            functions.entry(function.name.clone()).or_insert(function);
        }
        Context {
            document,
            this: Some(Value::Node(Box::new(document.root.clone()))),
            parent: None,
            path: "document".to_string(),
            locale: crate::parser::document_locale(&document.root),
            bindings: BTreeMap::new(),
            templates: Templates::from_document(document),
            functions: Rc::new(functions),
            rules: super::collect_rule_declarations(document),
            pure: false,
            depth: 0,
            limits: Limits::for_document(document),
            usage: Rc::new(RefCell::new(Usage::default())),
            trace: None,
            trace_path: None,
            incremental: None,
            derived: Rc::new(RefCell::new(DerivedState::default())),
        }
    }

    /// Whether the evaluation records its steps in a trace sink.
    pub fn is_traced(&self) -> bool {
        self.trace.is_some()
    }

    /// The path a trace step names: the slot path while a slot expression is
    /// evaluated, the path of the node in scope otherwise.
    pub fn trace_path(&self) -> String {
        self.trace_path.clone().unwrap_or_else(|| self.path.clone())
    }

    /// Record one step in the trace sink, where the evaluation is traced.
    ///
    /// A step after the [`TRACE_LIMIT`]th is dropped, so a traced evaluation
    /// is bounded like the untraced one; an untraced context records nothing.
    pub fn record(
        &self,
        kind: TraceKind,
        label: impl Into<String>,
        value: Option<String>,
        diagnostic: Option<Diagnostic>,
    ) {
        let Some(sink) = &self.trace else {
            return;
        };
        let mut steps = sink.borrow_mut();
        if steps.len() >= TRACE_LIMIT {
            return;
        }
        steps.push(TraceStep {
            kind,
            label: label.into(),
            path: self.trace_path(),
            depth: self.depth,
            value,
            diagnostic,
        });
    }

    /// The same context with another node in scope.
    pub fn with_this(&self, this: Value) -> Self {
        let path = match &this {
            Value::Node(node) => {
                // The path of a node is its place in the document.
                self.depend(super::incremental::Dependency::Document);
                node_path(&self.document.root, node).unwrap_or_else(|| self.path.clone())
            }
            _ => self.path.clone(),
        };
        let locale = match &this {
            Value::Node(node) => node.locale.clone().unwrap_or_else(|| self.locale.clone()),
            _ => self.locale.clone(),
        };
        Context {
            document: self.document,
            this: Some(this),
            parent: self.parent.clone(),
            path,
            locale,
            bindings: self.bindings.clone(),
            templates: self.templates.clone(),
            functions: Rc::clone(&self.functions),
            rules: self.rules.clone(),
            pure: self.pure,
            depth: self.depth,
            limits: self.limits,
            usage: Rc::clone(&self.usage),
            trace: self.trace.clone(),
            trace_path: self.trace_path.clone(),
            incremental: self.incremental.clone(),
            derived: Rc::clone(&self.derived),
        }
    }

    /// Record that the evaluation reads `dependency`, a document input
    /// outside the node in scope: a `let` binding, a rule, a template, a
    /// referenced node, the document root, its sections, modules or types
    /// (Core II, *Incremental and streaming evaluation*). A plain evaluation
    /// records nothing.
    pub(crate) fn depend(&self, dependency: super::incremental::Dependency) {
        let Some(incremental) = &self.incremental else {
            return;
        };
        super::incremental::record(self, incremental, dependency, None);
    }

    /// Record `dependency` with the value the evaluation read (`dependency`
    /// is one whose value is computed where it is read).
    pub(crate) fn depend_on(&self, dependency: super::incremental::Dependency, value: &Value) {
        let Some(incremental) = &self.incremental else {
            return;
        };
        super::incremental::record(self, incremental, dependency, Some(value));
    }

    /// Account one evaluation step; `SG-Eval-001` when the step budget is
    /// exceeded.
    pub fn tick(&self) -> Result<(), Diagnostic> {
        let mut usage = self.usage.borrow_mut();
        usage.steps += 1;
        if usage.steps > self.limits.steps {
            Err(self.budget_error("steps", usage.steps, self.limits.steps))
        } else {
            Ok(())
        }
    }

    /// Account one loop iteration; `SG-Eval-001` when the iteration budget is
    /// exceeded.
    pub fn iteration(&self) -> Result<(), Diagnostic> {
        let mut usage = self.usage.borrow_mut();
        usage.iterations += 1;
        if usage.iterations > self.limits.iterations {
            Err(self.budget_error("iterations", usage.iterations, self.limits.iterations))
        } else {
            Ok(())
        }
    }

    /// Account `count` produced content values; `SG-Eval-001` when the output
    /// budget is exceeded.
    pub fn produce(&self, count: usize) -> Result<(), Diagnostic> {
        let mut usage = self.usage.borrow_mut();
        usage.output += count;
        if usage.output > self.limits.output {
            Err(self.budget_error("output", usage.output, self.limits.output))
        } else {
            Ok(())
        }
    }

    /// `SG-Eval-003` for a rule or a template recursing past the depth bound.
    pub fn depth_exceeded(&self, kind: &str, name: &str) -> Diagnostic {
        Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Eval-003".to_string(),
            path: self.path.clone(),
            slot: None,
            value: Some(name.to_string()),
            message: format!(
                "the {kind} `{name}` recurses past the depth bound ({})",
                self.limits.depth
            ),
            span: None,
        }
    }

    fn budget_error(&self, budget: &str, reached: usize, limit: usize) -> Diagnostic {
        Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Eval-001".to_string(),
            path: self.path.clone(),
            slot: None,
            value: Some(reached.to_string()),
            message: format!(
                "the evaluation budget `{budget}` is exceeded: reached {reached} of {limit}"
            ),
            span: None,
        }
    }
}

fn diagnostic(code: &str, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: code.to_string(),
        path: String::new(),
        slot: None,
        value: None,
        message: message.into(),
        span: None,
    }
}

/// The `SG-Lex-004` diagnostic of a brace span opened and not closed. Out of
/// line so the interpolator's stack frame stays small on the recursive path.
#[inline(never)]
pub(crate) fn unterminated_span_diagnostic() -> Diagnostic {
    diagnostic("SG-Lex-004", "a brace span is opened and not closed")
}

/// The identifiers of the nodes of the document, for a reference suggestion.
fn document_ids(document: &Document) -> Vec<String> {
    let mut ids = Vec::new();
    collect_document_ids(&document.root, &mut ids);
    ids
}

fn collect_document_ids(node: &Node, ids: &mut Vec<String>) {
    if let Some(id) = &node.id {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    for value in &node.content {
        collect_ids_in_value(value, ids);
    }
    for value in node.slots.values() {
        collect_ids_in_value(value, ids);
    }
}

fn collect_ids_in_value(value: &Value, ids: &mut Vec<String>) {
    match value {
        Value::Node(node) => collect_document_ids(node, ids),
        Value::List(items) => {
            for item in items {
                collect_ids_in_value(item, ids);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_ids_in_value(item, ids);
            }
        }
        _ => {}
    }
}

/// A suggestion naming the nearest node identifier of the document.
fn reference_suggestion(reference: &str, context: &Context<'_>) -> Option<String> {
    let ids = document_ids(context.document);
    nearest_candidate(reference, ids.iter().map(String::as_str))
        .map(|nearest| format!("Use \"#{nearest}\"."))
}

/// A suggestion naming the nearest class of a loaded model.
fn type_value_suggestion(type_value: &str, context: &Context<'_>) -> Option<String> {
    let candidates = context.document.vocabulary.type_values();
    nearest_candidate(type_value, candidates.iter().map(String::as_str))
        .map(|nearest| format!("Use \"{nearest}\"."))
}

/// The slot names of `node` and its class: the candidates a
/// `SG-Unresolved-002` suggestion names.
fn slot_candidates_for(node: &Node, context: &Context<'_>) -> Vec<String> {
    let mut out = Vec::new();
    for slot in node.slots.keys() {
        if !out.contains(slot) {
            out.push(slot.clone());
        }
    }
    if let Some(class) = context.document.vocabulary.class(&node.type_value) {
        for slot in class.slots.keys() {
            if !out.contains(slot) {
                out.push(slot.clone());
            }
        }
    }
    out
}

fn slot_suggestion_for(name: &str, node: &Node, context: &Context<'_>) -> Option<String> {
    let candidates = slot_candidates_for(node, context);
    nearest_candidate(name, candidates.iter().map(String::as_str))
        .map(|nearest| format!("Use \"{nearest}\"."))
}

fn slot_constraint_for(node: &Node, context: &Context<'_>) -> String {
    let candidates = slot_candidates_for(node, context);
    format!("{}.slots: enum({})", node.type_value, candidates.join(", "))
}

/// The `SG-Unresolved-004` diagnostic of a quantity whose unit resolves to no
/// unit of the units model. Out of line so the evaluator's stack frame stays
/// small on the recursive path.
#[inline(never)]
fn unknown_unit_diagnostic(unit: &str, context: &Context<'_>) -> Diagnostic {
    let candidates = units::unit_candidates(context.document);
    let suggestion = nearest_candidate(unit, candidates.iter().map(String::as_str))
        .map(|nearest| format!("Use \"{nearest}\"."));
    Diagnostic {
        constraint: Some("unit: a unit symbol of the units model".to_string()),
        suggestion,
        code: "SG-Unresolved-004".to_string(),
        path: context.path.clone(),
        slot: None,
        value: Some(unit.to_string()),
        message: format!("the unit `{unit}` resolves to no unit of the units model"),
        span: None,
    }
}

/// The `SG-Unresolved-002` diagnostic of a name that resolves to no slot of the
/// node in scope. Out of line so `resolve_name`'s stack frame stays small on
/// the recursive path.
#[inline(never)]
fn unknown_slot_diagnostic(name: &str, context: &Context<'_>) -> Diagnostic {
    let (constraint, suggestion) = match &context.this {
        Some(Value::Node(node)) => (
            slot_constraint_for(node, context),
            slot_suggestion_for(name, node, context),
        ),
        _ => ("slot: a slot of the node in scope".to_string(), None),
    };
    diagnostic(
        "SG-Unresolved-002",
        format!("`{name}` resolves to no slot of the node's type"),
    )
    .with_constraint(constraint)
    .with_suggestion_option(suggestion)
}

// ---- tokens ----

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Name(String),
    Number(f64),
    Quantity(Quantity),
    Temporal(Temporal),
    Interval(Interval),
    Text(String),
    Reference(String),
    And,
    Or,
    Not,
    In,
    If,
    Then,
    Else,
    Match,
    True,
    False,
    Nil,
    Where,
    Mod,
    PipeGt,
    Coalesce,
    Arrow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Subtype,
    Matches,
    Range,
    RangeExclusive,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Dot,
    Question,
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
}

fn is_name_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '-'
}

fn lex(text: &str) -> Result<Vec<Token>, Diagnostic> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if character.is_whitespace() {
            index += 1;
            continue;
        }
        if let Some((token, end)) = lex_temporal(&chars, index) {
            tokens.push(token);
            index = end;
            continue;
        }
        if character == '"' || character == '\'' {
            let (value, next) = lex_text(&chars, index, character)?;
            tokens.push(Token::Text(value));
            index = next;
            continue;
        }
        if character == '#' {
            let mut cursor = index + 1;
            let mut name = String::new();
            while cursor < chars.len() && (is_name_char(chars[cursor]) || chars[cursor] == '#') {
                name.push(chars[cursor]);
                cursor += 1;
            }
            if name.is_empty() {
                return Err(diagnostic(
                    "SG-Lex-001",
                    "a reference needs an identifier after `#`",
                ));
            }
            tokens.push(Token::Reference(name));
            index = cursor;
            continue;
        }
        if character.is_ascii_digit() {
            let mut cursor = index;
            let mut number = String::new();
            while cursor < chars.len() && chars[cursor].is_ascii_digit() {
                number.push(chars[cursor]);
                cursor += 1;
            }
            if cursor + 1 < chars.len()
                && chars[cursor] == '.'
                && chars[cursor + 1].is_ascii_digit()
            {
                number.push('.');
                cursor += 1;
                while cursor < chars.len() && chars[cursor].is_ascii_digit() {
                    number.push(chars[cursor]);
                    cursor += 1;
                }
            }
            if matches!(chars.get(cursor), Some('e') | Some('E')) {
                let mut probe = cursor + 1;
                if matches!(chars.get(probe), Some('+') | Some('-')) {
                    probe += 1;
                }
                let digits_start = probe;
                while probe < chars.len() && chars[probe].is_ascii_digit() {
                    probe += 1;
                }
                if probe > digits_start {
                    number.extend(&chars[cursor..probe]);
                    cursor = probe;
                }
            }
            let value: f64 = number
                .parse()
                .map_err(|_| diagnostic("SG-Lex-001", format!("invalid number `{number}`")))?;
            match lex_quantity(&chars, cursor, value, &number) {
                Some((quantity, end)) => {
                    tokens.push(Token::Quantity(quantity));
                    index = end;
                }
                None => {
                    tokens.push(Token::Number(value));
                    index = cursor;
                }
            }
            continue;
        }
        if character.is_alphabetic() || character == '_' {
            let mut cursor = index;
            let mut name = String::new();
            while cursor < chars.len() && is_name_char(chars[cursor]) {
                name.push(chars[cursor]);
                cursor += 1;
            }
            tokens.push(match name.as_str() {
                "and" => Token::And,
                "or" => Token::Or,
                "not" => Token::Not,
                "in" => Token::In,
                "if" => Token::If,
                "then" => Token::Then,
                "else" => Token::Else,
                "match" => Token::Match,
                "true" => Token::True,
                "false" => Token::False,
                "nil" => Token::Nil,
                "where" => Token::Where,
                "mod" => Token::Mod,
                _ => Token::Name(name),
            });
            index = cursor;
            continue;
        }
        let next = chars.get(index + 1).copied();
        let next2 = chars.get(index + 2).copied();
        let (token, length) = match (character, next) {
            ('|', Some('>')) => (Token::PipeGt, 2),
            ('?', Some('?')) => (Token::Coalesce, 2),
            ('-', Some('>')) => (Token::Arrow, 2),
            ('=', Some('=')) => (Token::Eq, 2),
            ('!', Some('=')) => (Token::Ne, 2),
            ('<', Some('=')) => (Token::Le, 2),
            ('>', Some('=')) => (Token::Ge, 2),
            ('<', Some(':')) => (Token::Subtype, 2),
            ('~', Some('=')) => (Token::Matches, 2),
            ('.', Some('.')) => {
                if next2 == Some('<') {
                    (Token::RangeExclusive, 3)
                } else {
                    (Token::Range, 2)
                }
            }
            ('(', _) => (Token::LParen, 1),
            (')', _) => (Token::RParen, 1),
            ('[', _) => (Token::LBracket, 1),
            (']', _) => (Token::RBracket, 1),
            ('{', _) => (Token::LBrace, 1),
            ('}', _) => (Token::RBrace, 1),
            (',', _) => (Token::Comma, 1),
            (':', _) => (Token::Colon, 1),
            ('.', _) => (Token::Dot, 1),
            ('?', _) => (Token::Question, 1),
            ('+', _) => (Token::Plus, 1),
            ('-', _) => (Token::Minus, 1),
            ('*', _) => (Token::Star, 1),
            ('/', _) => (Token::Slash, 1),
            ('^', _) => (Token::Caret, 1),
            ('<', _) => (Token::Lt, 1),
            ('>', _) => (Token::Gt, 1),
            _ => {
                return Err(diagnostic(
                    "SG-Lex-001",
                    format!("unexpected character `{character}` in an expression"),
                ))
            }
        };
        tokens.push(token);
        index += length;
    }
    Ok(tokens)
}

/// Read a temporal literal or an interval at `start`, where one begins
/// there: a date (`2016-05-01`), a datetime (`2016-05-01T09:00:00Z`), a time
/// (`09:00`), a duration (`P30D`) or an interval (`2016-01-01/P1Y`).
fn lex_temporal(chars: &[char], start: usize) -> Option<(Token, usize)> {
    let first = *chars.get(start)?;
    if first == 'P' {
        let (duration, end) = scan_duration(chars, start)?;
        return Some((Token::Temporal(Temporal::Duration(duration)), end));
    }
    if !first.is_ascii_digit() {
        return None;
    }
    let (temporal, end) = scan_temporal_at(chars, start)?;
    if chars.get(end) == Some(&'/') {
        if let Some((right, end2)) = scan_duration(chars, end + 1)
            .map(|(duration, end)| (Temporal::Duration(duration), end))
            .or_else(|| scan_temporal_at(chars, end + 1))
        {
            if let Some(interval) = Interval::new(temporal.clone(), right) {
                return Some((Token::Interval(interval), end2));
            }
        }
    }
    Some((Token::Temporal(temporal), end))
}

fn scan_digits(chars: &[char], start: usize, count: usize) -> Option<usize> {
    let end = start + count;
    if end <= chars.len()
        && chars[start..end]
            .iter()
            .all(|character| character.is_ascii_digit())
    {
        Some(end)
    } else {
        None
    }
}

fn scan_temporal_at(chars: &[char], start: usize) -> Option<(Temporal, usize)> {
    // A datetime or a date: `YYYY`, `YYYY-MM` or `YYYY-MM-DD`.
    if let Some(after_year) = scan_digits(chars, start, 4) {
        if chars.get(after_year) == Some(&'-') {
            if let Some(after_month) = scan_digits(chars, after_year + 1, 2) {
                let mut end = after_month;
                let mut is_datetime = false;
                if chars.get(end) == Some(&'-') {
                    if let Some(after_day) = scan_digits(chars, end + 1, 2) {
                        end = after_day;
                        if matches!(chars.get(end), Some('T') | Some('t')) {
                            if let Some(after_time) = scan_time_at(chars, end + 1) {
                                end = after_time;
                                is_datetime = true;
                            }
                        }
                    }
                }
                if chars
                    .get(end)
                    .is_some_and(|character| character.is_alphanumeric() || *character == '_')
                {
                    return None;
                }
                let text: String = chars[start..end].iter().collect();
                if is_datetime {
                    let datetime = temporal::parse_datetime(&text)?;
                    return Some((Temporal::DateTime(datetime), end));
                }
                let date = temporal::parse_date(&text)?;
                return Some((Temporal::Date(date), end));
            }
        }
        if is_bare_year_boundary(chars, after_year) {
            let text: String = chars[start..after_year].iter().collect();
            let date = temporal::parse_date(&text)?;
            return Some((Temporal::Date(date), after_year));
        }
    }
    // A standalone time: `HH:MM`, optionally with seconds, fraction and
    // offset.
    let end = scan_time_at(chars, start)?;
    if chars
        .get(end)
        .is_some_and(|character| character.is_alphanumeric() || *character == '_')
    {
        return None;
    }
    let text: String = chars[start..end].iter().collect();
    temporal::parse_time(&text).map(|time| (Temporal::Time(time), end))
}

/// Whether a four-digit year ends a date literal: not the start of a number
/// (`2016.5`, `2016e3`), an identifier (`2016g`) or a quantity (`2016 µg`),
/// not a list or argument element (`round(1234, digits: 2)`, `[1234, 5678]`)
/// and not arithmetic on a number (`2016 - 5`). A bare year is a date at year
/// precision (`2016`), a range end (`2016..2018`) or an interval end
/// (`2016/2017`).
fn is_bare_year_boundary(chars: &[char], end: usize) -> bool {
    let Some(&next) = chars.get(end) else {
        return true;
    };
    if next.is_ascii_digit() || next.is_alphabetic() || next == '_' {
        return false;
    }
    if next == '.' {
        return chars.get(end + 1) == Some(&'.');
    }
    if matches!(next, ',' | ')' | ']' | '}' | ':' | ';') {
        return false;
    }
    if next.is_whitespace() {
        let mut index = end;
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        let Some(&following) = chars.get(index) else {
            return true;
        };
        if matches!(following, ',' | ')' | ']' | '}' | ':' | ';') {
            return false;
        }
        if is_unit_start(following) {
            let mut unit_end = index;
            while unit_end < chars.len() && is_unit_continue(chars[unit_end]) {
                unit_end += 1;
            }
            let unit: String = chars[index..unit_end].iter().collect();
            if !is_expression_keyword(&unit) || unit == "mod" {
                return false;
            }
        }
        if matches!(following, '+' | '-' | '*' | '/' | '^') {
            let mut after = index + 1;
            while after < chars.len() && chars[after].is_whitespace() {
                after += 1;
            }
            if chars
                .get(after)
                .is_some_and(|character| character.is_ascii_digit() || *character == '.')
            {
                return false;
            }
        }
        return true;
    }
    if matches!(next, '+' | '-' | '*' | '^') {
        let mut after = end + 1;
        while after < chars.len() && chars[after].is_whitespace() {
            after += 1;
        }
        if chars
            .get(after)
            .is_some_and(|character| character.is_ascii_digit() || *character == '.')
        {
            return false;
        }
    }
    true
}

fn scan_time_at(chars: &[char], start: usize) -> Option<usize> {
    let after_hour = scan_digits(chars, start, 2)?;
    if chars.get(after_hour) != Some(&':') {
        return None;
    }
    let mut end = scan_digits(chars, after_hour + 1, 2)?;
    if chars.get(end) == Some(&':') {
        if let Some(after_seconds) = scan_digits(chars, end + 1, 2) {
            end = after_seconds;
            if chars.get(end) == Some(&'.') {
                let mut cursor = end + 1;
                let digits_start = cursor;
                while cursor < chars.len() && chars[cursor].is_ascii_digit() {
                    cursor += 1;
                }
                if cursor > digits_start {
                    end = cursor;
                }
            }
        }
    }
    match chars.get(end) {
        Some('Z') | Some('z') => {
            end += 1;
        }
        Some('+') | Some('-') => {
            if let Some(after_offset_hour) = scan_digits(chars, end + 1, 2) {
                if chars.get(after_offset_hour) == Some(&':') {
                    if let Some(after_offset_minute) = scan_digits(chars, after_offset_hour + 1, 2)
                    {
                        end = after_offset_minute;
                    }
                }
            }
        }
        _ => {}
    }
    Some(end)
}

fn scan_duration(chars: &[char], start: usize) -> Option<(temporal::Duration, usize)> {
    if chars.get(start) != Some(&'P') {
        return None;
    }
    let mut end = start + 1;
    while end < chars.len()
        && (chars[end].is_ascii_digit()
            || matches!(
                chars[end],
                'P' | 'Y' | 'M' | 'W' | 'D' | 'T' | 'H' | 'S' | '.' | ','
            ))
    {
        end += 1;
    }
    if chars
        .get(end)
        .is_some_and(|character| character.is_alphanumeric() || *character == '_')
    {
        return None;
    }
    let text: String = chars[start..end].iter().collect();
    temporal::parse_duration(&text).map(|duration| (duration, end))
}

/// Read a quantity after a number: an optional uncertainty `± number` and a
/// unit expression (`%`, `µg`, `m/s²`), written after a space. An expression
/// keyword after the number (`in`, `mod`, `and`, …) is not a unit.
///
/// The quantity carries the significant figures of its literal (Extension 6,
/// *Numbers and quantities*): the digits written, without leading zeros.
fn lex_quantity(
    chars: &[char],
    start: usize,
    number: f64,
    literal: &str,
) -> Option<(Quantity, usize)> {
    let mut cursor = start;
    while cursor < chars.len() && (chars[cursor] == ' ' || chars[cursor] == '\t') {
        cursor += 1;
    }
    if cursor >= chars.len() {
        return None;
    }
    let mut uncertainty = None;
    if chars[cursor] == '±' {
        let mut position = cursor + 1;
        while position < chars.len() && chars[position].is_whitespace() {
            position += 1;
        }
        let digits_start = position;
        while position < chars.len() && (chars[position].is_ascii_digit() || chars[position] == '.')
        {
            position += 1;
        }
        if position > digits_start {
            let text: String = chars[digits_start..position].iter().collect();
            if let Ok(value) = text.parse::<f64>() {
                uncertainty = Some(value);
                cursor = position;
                while cursor < chars.len() && (chars[cursor] == ' ' || chars[cursor] == '\t') {
                    cursor += 1;
                }
            }
        }
    }
    if cursor >= chars.len() || !is_unit_start(chars[cursor]) {
        return None;
    }
    let mut end = cursor;
    while end < chars.len() && is_unit_continue(chars[end]) {
        end += 1;
    }
    let unit: String = chars[cursor..end].iter().collect();
    if is_expression_keyword(&unit) {
        return None;
    }
    let mut quantity = Quantity::new(number, unit);
    quantity.significant_figures = Some(significant_figures(literal));
    if let Some(uncertainty) = uncertainty {
        quantity = quantity.with_uncertainty(uncertainty);
    }
    Some((quantity, end))
}

/// The significant figures a numeric literal carries (Extension 6, *Numbers
/// and quantities*): the digits written, without leading zeros. A literal
/// that is all zeros carries one significant figure.
fn significant_figures(literal: &str) -> usize {
    let mantissa = literal.split(['e', 'E']).next().unwrap_or(literal);
    let digits: Vec<char> = mantissa
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect();
    let first = digits
        .iter()
        .position(|character| *character != '0')
        .unwrap_or(digits.len());
    if first == digits.len() {
        1
    } else {
        digits.len() - first
    }
}

fn is_unit_start(character: char) -> bool {
    character.is_alphabetic() || matches!(character, '%' | '°' | 'µ' | 'μ' | 'Ω' | 'Å')
}

fn is_unit_continue(character: char) -> bool {
    character.is_alphanumeric()
        || matches!(
            character,
            '%' | '°'
                | 'µ'
                | 'μ'
                | 'Ω'
                | 'Å'
                | '²'
                | '³'
                | '⁴'
                | '⁵'
                | '⁶'
                | '⁷'
                | '⁸'
                | '⁹'
                | '⁰'
                | '¹'
                | '⁻'
                | '·'
                | '⋅'
                | '/'
                | '^'
                | '_'
        )
}

fn is_expression_keyword(unit: &str) -> bool {
    matches!(
        unit,
        "and"
            | "or"
            | "not"
            | "in"
            | "if"
            | "then"
            | "else"
            | "match"
            | "where"
            | "mod"
            | "true"
            | "false"
            | "nil"
    )
}

fn lex_text(chars: &[char], start: usize, quote: char) -> Result<(String, usize), Diagnostic> {
    let mut out = String::new();
    let mut index = start + 1;
    while index < chars.len() {
        match chars[index] {
            character if character == quote => return Ok((out, index + 1)),
            '\\' => {
                index += 1;
                let Some(&escaped) = chars.get(index) else {
                    break;
                };
                out.push(match escaped {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    other => other,
                });
                index += 1;
            }
            other => {
                out.push(other);
                index += 1;
            }
        }
    }
    Err(diagnostic(
        "SG-Lex-001",
        "unterminated string in an expression",
    ))
}

// ---- parser ----

/// Parse an expression.
pub fn parse(text: &str) -> Result<Expr, Diagnostic> {
    if let Some((call_text, block)) = split_call_block(text) {
        if let Ok(mut expression) = parse_tokens(call_text) {
            if let Expr::Call { block: slot, .. } = &mut expression {
                *slot = Some(block);
                return Ok(expression);
            }
        }
    }
    parse_tokens(text)
}

/// Parse an expression's tokens, without a trailing block body.
fn parse_tokens(text: &str) -> Result<Expr, Diagnostic> {
    let mut parser = Parser {
        tokens: lex(text)?,
        position: 0,
    };
    let expression = parser.parse_expr()?;
    if let Some(token) = parser.peek() {
        return Err(diagnostic(
            "SG-Lex-001",
            format!("unexpected token {token:?} after the expression"),
        ));
    }
    Ok(expression)
}

/// Split a template call's trailing brace body off the expression text:
/// `callout("warning") { Do not exceed the stated dose. }` splits into the
/// call text and the content of the block parameter. A brace at the top
/// level that follows a closing parenthesis and runs to the end of the text
/// is a block body; anything else (`match kind { … }`) is left to the
/// expression parser.
fn split_call_block(text: &str) -> Option<(&str, String)> {
    let bytes = text.as_bytes();
    let mut parens = 0usize;
    let mut brackets = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if in_quotes {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_quotes = false;
            }
            index += 1;
            continue;
        }
        match byte {
            b'"' => in_quotes = true,
            b'(' => parens += 1,
            b')' => parens = parens.saturating_sub(1),
            b'[' => brackets += 1,
            b']' => brackets = brackets.saturating_sub(1),
            b'{' if parens == 0 && brackets == 0 => {
                let previous = bytes[..index]
                    .iter()
                    .rev()
                    .find(|candidate| !candidate.is_ascii_whitespace())
                    .copied();
                if previous != Some(b')') {
                    index += 1;
                    continue;
                }
                let end = matching_brace_bytes(bytes, index)?;
                if !text[end + 1..].trim().is_empty() {
                    return None;
                }
                let body = text[index + 1..end].trim().to_string();
                return Some((&text[..index], body));
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// The index of the `}` matching the `{` at `start`, respecting quotes and
/// nested braces.
fn matching_brace_bytes(bytes: &[u8], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    for (offset, &byte) in bytes[start..].iter().enumerate() {
        if in_quotes {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_quotes = false;
            }
            continue;
        }
        match byte {
            b'"' => in_quotes = true,
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(start + offset);
                }
            }
            _ => {}
        }
    }
    None
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn bump(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.position).cloned();
        if token.is_some() {
            self.position += 1;
        }
        token
    }

    fn at(&self, token: &Token) -> bool {
        self.peek() == Some(token)
    }

    fn eat(&mut self, token: &Token) -> bool {
        if self.at(token) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, token: &Token) -> Result<(), Diagnostic> {
        if self.eat(token) {
            Ok(())
        } else {
            Err(diagnostic(
                "SG-Lex-001",
                format!("expected {token:?} in an expression"),
            ))
        }
    }

    fn parse_expr(&mut self) -> Result<Expr, Diagnostic> {
        self.parse_pipeline()
    }

    fn parse_pipeline(&mut self) -> Result<Expr, Diagnostic> {
        let mut value = self.parse_where()?;
        while self.eat(&Token::PipeGt) {
            let operation = self.parse_where()?;
            value = Expr::Pipeline {
                value: Box::new(value),
                operation: Box::new(operation),
            };
        }
        Ok(value)
    }

    fn parse_where(&mut self) -> Result<Expr, Diagnostic> {
        let mut value = self.parse_or()?;
        while self.eat(&Token::Where) {
            let predicate = self.parse_or()?;
            value = Expr::Where {
                target: Box::new(value),
                predicate: Box::new(predicate),
            };
        }
        Ok(value)
    }

    fn parse_or(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_and()?;
        while self.eat(&Token::Or) {
            let right = self.parse_and()?;
            left = binary(BinaryOperator::Or, left, right);
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_coalesce()?;
        while self.eat(&Token::And) {
            let right = self.parse_coalesce()?;
            left = binary(BinaryOperator::And, left, right);
        }
        Ok(left)
    }

    fn parse_coalesce(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_membership()?;
        while self.eat(&Token::Coalesce) {
            let right = self.parse_membership()?;
            left = binary(BinaryOperator::Coalesce, left, right);
        }
        Ok(left)
    }

    fn parse_membership(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_comparison()?;
        loop {
            if self.eat(&Token::In) {
                let right = self.parse_comparison()?;
                left = binary(BinaryOperator::In, left, right);
            } else if self.at(&Token::Not) && self.tokens.get(self.position + 1) == Some(&Token::In)
            {
                self.position += 2;
                let right = self.parse_comparison()?;
                left = binary(BinaryOperator::NotIn, left, right);
            } else {
                break;
            }
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Expr, Diagnostic> {
        let left = self.parse_subtype()?;
        let operator = match self.peek() {
            Some(Token::Eq) => Some(BinaryOperator::Eq),
            Some(Token::Ne) => Some(BinaryOperator::Ne),
            Some(Token::Lt) => Some(BinaryOperator::Lt),
            Some(Token::Le) => Some(BinaryOperator::Le),
            Some(Token::Gt) => Some(BinaryOperator::Gt),
            Some(Token::Ge) => Some(BinaryOperator::Ge),
            _ => None,
        };
        if let Some(operator) = operator {
            self.position += 1;
            let right = self.parse_subtype()?;
            Ok(binary(operator, left, right))
        } else {
            Ok(left)
        }
    }

    fn parse_subtype(&mut self) -> Result<Expr, Diagnostic> {
        let left = self.parse_range()?;
        let operator = match self.peek() {
            Some(Token::Subtype) => Some(BinaryOperator::Subtype),
            Some(Token::Matches) => Some(BinaryOperator::Matches),
            _ => None,
        };
        if let Some(operator) = operator {
            self.position += 1;
            let right = self.parse_range()?;
            Ok(binary(operator, left, right))
        } else {
            Ok(left)
        }
    }

    fn parse_range(&mut self) -> Result<Expr, Diagnostic> {
        let left = self.parse_additive()?;
        let operator = match self.peek() {
            Some(Token::Range) => Some(BinaryOperator::Range),
            Some(Token::RangeExclusive) => Some(BinaryOperator::RangeExclusive),
            _ => None,
        };
        if let Some(operator) = operator {
            self.position += 1;
            let right = self.parse_additive()?;
            Ok(binary(operator, left, right))
        } else {
            Ok(left)
        }
    }

    fn parse_additive(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let operator = match self.peek() {
                Some(Token::Plus) => BinaryOperator::Add,
                Some(Token::Minus) => BinaryOperator::Subtract,
                _ => break,
            };
            self.position += 1;
            let right = self.parse_multiplicative()?;
            left = binary(operator, left, right);
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_power()?;
        loop {
            let operator = match self.peek() {
                Some(Token::Star) => BinaryOperator::Multiply,
                Some(Token::Slash) => BinaryOperator::Divide,
                Some(Token::Mod) => BinaryOperator::Modulo,
                _ => break,
            };
            self.position += 1;
            let right = self.parse_power()?;
            left = binary(operator, left, right);
        }
        Ok(left)
    }

    fn parse_power(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_unary()?;
        while self.eat(&Token::Caret) {
            let right = self.parse_unary()?;
            left = binary(BinaryOperator::Power, left, right);
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, Diagnostic> {
        let operator = match self.peek() {
            Some(Token::Minus) => Some(UnaryOperator::Negate),
            Some(Token::Not) => Some(UnaryOperator::Not),
            _ => None,
        };
        if let Some(operator) = operator {
            self.position += 1;
            let operand = self.parse_unary()?;
            Ok(Expr::Unary {
                operator,
                operand: Box::new(operand),
            })
        } else {
            self.parse_postfix()
        }
    }

    fn parse_postfix(&mut self) -> Result<Expr, Diagnostic> {
        let mut value = self.parse_primary()?;
        loop {
            if self.eat(&Token::Dot) {
                match self.bump() {
                    Some(Token::Name(name)) => {
                        if self.eat(&Token::LParen) {
                            let args = self.parse_arguments()?;
                            value = Expr::Call {
                                callee: Box::new(Expr::Step {
                                    target: Box::new(value),
                                    name,
                                }),
                                args,
                                block: None,
                            };
                        } else {
                            value = Expr::Step {
                                target: Box::new(value),
                                name,
                            };
                        }
                    }
                    Some(Token::Star) => {
                        value = Expr::Step {
                            target: Box::new(value),
                            name: "*".to_string(),
                        };
                    }
                    _ => {
                        return Err(diagnostic(
                            "SG-Lex-001",
                            "expected a name after `.` in an expression",
                        ))
                    }
                }
            } else if self.eat(&Token::LBracket) {
                if self.eat(&Token::Question) {
                    let predicate = self.parse_expr()?;
                    self.expect(&Token::RBracket)?;
                    value = Expr::Predicate {
                        target: Box::new(value),
                        predicate: Box::new(predicate),
                    };
                } else {
                    let index = self.parse_expr()?;
                    self.expect(&Token::RBracket)?;
                    value = Expr::Index {
                        target: Box::new(value),
                        index: Box::new(index),
                    };
                }
            } else if self.eat(&Token::Question) {
                // an optional step; carries no change of value here
            } else {
                break;
            }
        }
        Ok(value)
    }

    fn parse_primary(&mut self) -> Result<Expr, Diagnostic> {
        match self.bump() {
            Some(Token::Number(number)) => Ok(Expr::Number(number)),
            Some(Token::Quantity(quantity)) => Ok(Expr::Quantity(quantity)),
            Some(Token::Temporal(temporal)) => Ok(Expr::Temporal(Box::new(temporal))),
            Some(Token::Interval(interval)) => Ok(Expr::Interval(Box::new(interval))),
            Some(Token::Text(text)) => Ok(Expr::Text(text)),
            Some(Token::True) => Ok(Expr::Boolean(true)),
            Some(Token::False) => Ok(Expr::Boolean(false)),
            Some(Token::Nil) => Ok(Expr::Nil),
            Some(Token::Reference(reference)) => Ok(Expr::Reference(reference)),
            Some(Token::Name(name)) => {
                if self.eat(&Token::LParen) {
                    let args = self.parse_arguments()?;
                    Ok(Expr::Call {
                        callee: Box::new(Expr::Name(name)),
                        args,
                        block: None,
                    })
                } else {
                    Ok(Expr::Name(name))
                }
            }
            Some(Token::LParen) => {
                let saved = self.position;
                if let Some(lambda) = self.try_lambda()? {
                    Ok(lambda)
                } else {
                    self.position = saved;
                    let expression = self.parse_expr()?;
                    self.expect(&Token::RParen)?;
                    Ok(expression)
                }
            }
            Some(Token::LBracket) => {
                let mut items = Vec::new();
                if !self.eat(&Token::RBracket) {
                    loop {
                        items.push(self.parse_expr()?);
                        if self.eat(&Token::Comma) {
                            continue;
                        }
                        self.expect(&Token::RBracket)?;
                        break;
                    }
                }
                Ok(Expr::List(items))
            }
            Some(Token::If) => {
                let condition = self.parse_expr()?;
                self.expect(&Token::Then)?;
                let then = self.parse_expr()?;
                self.expect(&Token::Else)?;
                let otherwise = self.parse_expr()?;
                Ok(Expr::If {
                    condition: Box::new(condition),
                    then: Box::new(then),
                    otherwise: Box::new(otherwise),
                })
            }
            Some(Token::Match) => {
                let value = self.parse_expr()?;
                self.expect(&Token::LBrace)?;
                let mut arms = Vec::new();
                let mut otherwise = None;
                while !self.eat(&Token::RBrace) {
                    if self.eat(&Token::Else) {
                        self.expect(&Token::Arrow)?;
                        otherwise = Some(Box::new(self.parse_expr()?));
                    } else {
                        let pattern = self.parse_pattern()?;
                        self.expect(&Token::Arrow)?;
                        let result = self.parse_expr()?;
                        arms.push(Arm { pattern, result });
                    }
                    self.eat(&Token::Comma);
                }
                Ok(Expr::Match {
                    value: Box::new(value),
                    arms,
                    otherwise,
                })
            }
            other => Err(diagnostic(
                "SG-Lex-001",
                format!("unexpected token {other:?} in an expression"),
            )),
        }
    }

    fn try_lambda(&mut self) -> Result<Option<Expr>, Diagnostic> {
        let saved = self.position;
        let mut parameters = Vec::new();
        loop {
            match self.peek() {
                Some(Token::Name(name)) => {
                    parameters.push(name.clone());
                    self.position += 1;
                }
                Some(Token::RParen) => {
                    self.position += 1;
                    break;
                }
                _ => {
                    self.position = saved;
                    return Ok(None);
                }
            }
            match self.peek() {
                Some(Token::Comma) => self.position += 1,
                Some(Token::RParen) => {
                    self.position += 1;
                    break;
                }
                _ => {
                    self.position = saved;
                    return Ok(None);
                }
            }
        }
        if !self.eat(&Token::Arrow) {
            self.position = saved;
            return Ok(None);
        }
        let body = self.parse_expr()?;
        Ok(Some(Expr::Lambda {
            parameters,
            body: Box::new(body),
        }))
    }

    fn parse_arguments(&mut self) -> Result<Vec<Argument>, Diagnostic> {
        let mut args = Vec::new();
        if self.eat(&Token::RParen) {
            return Ok(args);
        }
        loop {
            let named = matches!(
                (self.peek(), self.tokens.get(self.position + 1)),
                (Some(Token::Name(_)), Some(Token::Colon))
            );
            let argument = if named {
                let Some(Token::Name(name)) = self.bump() else {
                    unreachable!("checked above")
                };
                self.expect(&Token::Colon)?;
                let value = self.parse_expr()?;
                Argument {
                    name: Some(name),
                    value,
                }
            } else {
                Argument {
                    name: None,
                    value: self.parse_expr()?,
                }
            };
            args.push(argument);
            if self.eat(&Token::Comma) {
                continue;
            }
            self.expect(&Token::RParen)?;
            break;
        }
        Ok(args)
    }

    fn parse_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        match self.bump() {
            Some(Token::Text(text)) => Ok(Pattern::Literal(Value::Text(text))),
            Some(Token::Number(number)) => Ok(Pattern::Literal(Value::Number(number))),
            Some(Token::True) => Ok(Pattern::Literal(Value::Boolean(true))),
            Some(Token::False) => Ok(Pattern::Literal(Value::Boolean(false))),
            Some(Token::Nil) => Ok(Pattern::Literal(Value::Nil)),
            other => Err(diagnostic(
                "SG-Lex-001",
                format!("unexpected pattern {other:?} in a match"),
            )),
        }
    }
}

fn binary(operator: BinaryOperator, left: Expr, right: Expr) -> Expr {
    Expr::Binary {
        operator,
        left: Box::new(left),
        right: Box::new(right),
    }
}

// ---- evaluation ----

impl Expr {
    /// Evaluate the expression in a context.
    ///
    /// Where the context carries a trace sink, the step and its value (or the
    /// diagnostic it failed with) are recorded after it evaluates; the result
    /// itself is the same as an untraced evaluation.
    pub fn evaluate(&self, context: &Context<'_>) -> Result<Value, Diagnostic> {
        let result = context.tick().and_then(|()| self.evaluate_inner(context));
        if context.is_traced() {
            let label = render_expression(self);
            match &result {
                Ok(value) => context.record(
                    TraceKind::Expression,
                    label,
                    Some(render_trace_value(value)),
                    None,
                ),
                Err(diagnostic) => {
                    context.record(TraceKind::Expression, label, None, Some(diagnostic.clone()))
                }
            }
        }
        result
    }

    fn evaluate_inner(&self, context: &Context<'_>) -> Result<Value, Diagnostic> {
        match self {
            Expr::Number(number) => Ok(Value::Number(*number)),
            Expr::Quantity(quantity) => {
                if let Some(unit) = units::unknown_unit(&quantity.unit, context.document) {
                    return Err(unknown_unit_diagnostic(&unit, context));
                }
                Ok(Value::Quantity(quantity.clone()))
            }
            Expr::Temporal(temporal) => Ok(Value::Temporal(temporal.clone())),
            Expr::Interval(interval) => Ok(Value::Interval(interval.clone())),
            Expr::Text(text) => Ok(Value::Text(text.clone())),
            Expr::Boolean(boolean) => Ok(Value::Boolean(*boolean)),
            Expr::Nil => Ok(Value::Nil),
            Expr::Reference(reference) => resolve_reference(reference, context),
            Expr::List(items) => {
                let mut values = Vec::new();
                for item in items {
                    values.push(item.evaluate(context)?);
                }
                Ok(Value::List(values))
            }
            Expr::Name(name) => resolve_name(name, context),
            Expr::Step { target, name } => {
                let value = target.evaluate(context)?;
                step(&value, name, context)
            }
            Expr::Index { target, index } => {
                let value = target.evaluate(context)?;
                let index = index.evaluate(context)?;
                index_value(&value, &index)
            }
            Expr::Predicate { target, predicate } | Expr::Where { target, predicate } => {
                filter(target, predicate, context)
            }
            Expr::Call {
                callee,
                args,
                block,
            } => evaluate_call(callee, args, block.as_deref(), context),
            Expr::Unary { operator, operand } => {
                let value = operand.evaluate(context)?;
                match operator {
                    UnaryOperator::Negate => match value {
                        Value::Number(number) => Ok(Value::Number(-number)),
                        Value::Quantity(quantity) => Ok(Value::Quantity(Quantity {
                            number: -quantity.number,
                            ..quantity
                        })),
                        other => Err(not_a_number(&other)),
                    },
                    UnaryOperator::Not => Ok(Value::Boolean(not(as_boolean(&value)?))),
                }
            }
            Expr::Binary {
                operator,
                left,
                right,
            } => evaluate_binary(*operator, left, right, context),
            Expr::Pipeline { value, operation } => {
                let value = value.evaluate(context)?;
                pipeline(&value, operation, context)
            }
            Expr::If {
                condition,
                then,
                otherwise,
            } => {
                let condition = condition.evaluate(context)?;
                if as_boolean(&condition)? {
                    then.evaluate(context)
                } else {
                    otherwise.evaluate(context)
                }
            }
            Expr::Match {
                value,
                arms,
                otherwise,
            } => {
                let value = value.evaluate(context)?;
                for arm in arms {
                    let Pattern::Literal(literal) = &arm.pattern;
                    if *literal == value {
                        return arm.result.evaluate(context);
                    }
                }
                match otherwise {
                    Some(otherwise) => otherwise.evaluate(context),
                    None => Err(diagnostic(
                        "SG-Eval-005",
                        "no arm of the match matches the value and there is no else",
                    )),
                }
            }
            Expr::Lambda { .. } => Err(diagnostic(
                "SG-Eval-005",
                "a lambda is only an argument of a function",
            )),
        }
    }
}

fn not(boolean: bool) -> bool {
    !boolean
}

fn as_boolean(value: &Value) -> Result<bool, Diagnostic> {
    match value {
        Value::Boolean(boolean) => Ok(*boolean),
        other => Err(diagnostic(
            "SG-Type-010",
            format!("a condition is not a boolean (got {})", describe(other)),
        )),
    }
}

/// A short description of a value, for diagnostics.
pub fn describe_value(value: &Value) -> &'static str {
    describe(value)
}

/// Evaluate a call expression: a builtin, a template, a model function or a
/// method on a receiver. Kept out of [`Expr::evaluate`] so the recursive
/// evaluation keeps a small stack frame.
fn evaluate_call(
    callee: &Expr,
    args: &[Argument],
    block: Option<&str>,
    context: &Context<'_>,
) -> Result<Value, Diagnostic> {
    if let Expr::Name(name) = callee {
        if context.pure && matches!(name.as_str(), "project" | "xref") {
            return Err(diagnostic(
                "SG-Eval-005",
                format!("`{name}` is not available in a pure model function"),
            ));
        }
        if name == "project" && block.is_none() {
            context.depend(Dependency::Template("project".to_string()));
            if context.templates.template("project").is_none() {
                return evaluate_project(args, context);
            }
        }
        if name == "xref" && block.is_none() {
            context.depend(Dependency::Template("xref".to_string()));
            if context.templates.template("xref").is_none() {
                return evaluate_xref(args, context);
            }
        }
        if name == "transform" && block.is_none() {
            if context.pure {
                return Err(diagnostic(
                    "SG-Eval-005",
                    "`transform` is not available in a pure model function",
                ));
            }
            if context.templates.template("transform").is_none() {
                return evaluate_transform(args, context);
            }
        }
        if block.is_none()
            && matches!(name.as_str(), "transliterate" | "version" | "math")
            && context.templates.template(name).is_none()
            && !context.functions.contains_key(name)
        {
            return match name.as_str() {
                "transliterate" => evaluate_transliterate(args, context),
                "version" => evaluate_version(args, context),
                _ => evaluate_math(args, context),
            };
        }
        let has_lambda = args
            .iter()
            .any(|argument| matches!(argument.value, Expr::Lambda { .. }));
        if has_lambda {
            return evaluate_lambda_call(name, args, context);
        }
    }
    let mut values = Vec::new();
    for argument in args {
        values.push(argument.value.evaluate(context)?);
    }
    match callee {
        Expr::Name(name) => {
            context.depend(Dependency::Template(name.clone()));
            if let Some(template) = context.templates.template(name) {
                templates::call_template(template, args, &values, context, block)
            } else if block.is_some() {
                Err(diagnostic(
                    "SG-Type-011",
                    format!("`{name}` is not a template: only a template takes a block parameter"),
                ))
            } else if let Some(function) = context.functions.get(name) {
                context.depend(Dependency::Modules);
                call_model_function(function, args, &values, context)
            } else {
                apply_function(name, &values, context)
            }
        }
        Expr::Step { target, name } => {
            evaluate_step_call(callee, target, name, args, block, values, context)
        }
        _ => Err(diagnostic(
            "SG-Eval-005",
            "only a named function can be called",
        )),
    }
}

/// Evaluate a call whose first argument is a lambda (`filter`, `map`).
fn evaluate_lambda_call(
    name: &str,
    args: &[Argument],
    context: &Context<'_>,
) -> Result<Value, Diagnostic> {
    if let Some(first) = args
        .iter()
        .find(|argument| !matches!(argument.value, Expr::Lambda { .. }))
    {
        let value = first.value.evaluate(context)?;
        if let Some(result) = apply_list_function(name, &value, args, context)? {
            return Ok(result);
        }
    }
    Err(diagnostic(
        "SG-Eval-005",
        "a lambda argument is not supported here",
    ))
}

/// Evaluate a call whose callee is a dotted step (`m.fn.percent(…)`,
/// `user.name()`): a model function, a template, a special dotted builtin or
/// a method on the receiver.
#[allow(clippy::too_many_arguments)]
fn evaluate_step_call(
    callee: &Expr,
    target: &Expr,
    name: &str,
    args: &[Argument],
    block: Option<&str>,
    values: Vec<Value>,
    context: &Context<'_>,
) -> Result<Value, Diagnostic> {
    if let Some(dotted) = type_name(callee) {
        if let Some(result) = apply_dotted(&dotted, &values, context) {
            return result;
        }
        if let Some(template) = context.templates.template(&dotted) {
            context.depend(Dependency::Template(dotted.clone()));
            if context.pure && block.is_some() {
                return Err(diagnostic(
                    "SG-Eval-005",
                    "a block parameter is not available in a pure model function",
                ));
            }
            return templates::call_template(template, args, &values, context, block);
        }
        if let Some(function) = context.functions.get(&dotted) {
            context.depend(Dependency::Modules);
            if block.is_some() {
                return Err(diagnostic(
                    "SG-Type-011",
                    format!(
                        "`{}` is a function, not a template; it takes no block parameter",
                        function.name
                    ),
                ));
            }
            return call_model_function(function, args, &values, context);
        }
        if let Some(root) = callee_root_name(callee) {
            if context.document.vocabulary.has_module(root) && !root_name_is_bound(context, root) {
                let declared: Vec<&str> = context.functions.keys().map(String::as_str).collect();
                let called = dotted.strip_prefix(&format!("{root}.")).unwrap_or(&dotted);
                let suggestion = nearest_candidate(called, declared.iter().copied())
                    .map(|nearest| format!("Use \"{root}.{nearest}\"."));
                return Err(diagnostic(
                    "SG-Unresolved-010",
                    format!("`{dotted}` resolves to no function declared by the model `{root}`"),
                )
                .with_constraint(format!("{root}.function: enum({})", declared.join(", ")))
                .with_suggestion_option(suggestion));
            }
        }
    }
    if context.pure {
        return Err(diagnostic(
            "SG-Eval-005",
            format!("`{name}` is not available in a pure model function"),
        ));
    }
    let receiver = target.evaluate(context)?;
    let mut receiver_args = vec![receiver];
    receiver_args.extend(values);
    apply_function(name, &receiver_args, context)
}

/// The source-like text of an expression: the operands and operators of the
/// tree in order, with text literals quoted.
///
/// It is the label a traced evaluation records for a step, and is a pure
/// function of the tree.
pub fn render_expression(expr: &Expr) -> String {
    match expr {
        Expr::Number(number) => super::render_value(&Value::Number(*number)),
        Expr::Quantity(quantity) => quantity.render(),
        Expr::Temporal(temporal) => temporal.render(),
        Expr::Interval(interval) => interval.render(),
        Expr::Text(text) => format!("{text:?}"),
        Expr::Boolean(boolean) => boolean.to_string(),
        Expr::Nil => "nil".to_string(),
        Expr::Reference(reference) => format!("#{reference}"),
        Expr::List(items) => format!(
            "[{}]",
            items
                .iter()
                .map(render_expression)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::Name(name) => name.clone(),
        Expr::Step { target, name } => format!("{}.{}", render_expression(target), name),
        Expr::Index { target, index } => {
            format!(
                "{}[{}]",
                render_expression(target),
                render_expression(index)
            )
        }
        Expr::Predicate { target, predicate } => format!(
            "{}[? {}]",
            render_expression(target),
            render_expression(predicate)
        ),
        Expr::Where { target, predicate } => format!(
            "{} where {}",
            render_expression(target),
            render_expression(predicate)
        ),
        Expr::Call {
            callee,
            args,
            block,
        } => {
            let arguments: Vec<String> = args
                .iter()
                .map(|argument| match &argument.name {
                    Some(name) => format!("{name}: {}", render_expression(&argument.value)),
                    None => render_expression(&argument.value),
                })
                .collect();
            let mut text = format!("{}({})", render_expression(callee), arguments.join(", "));
            if block.is_some() {
                text.push_str(" { … }");
            }
            text
        }
        Expr::Unary { operator, operand } => match operator {
            UnaryOperator::Negate => format!("-{}", render_expression(operand)),
            UnaryOperator::Not => format!("not {}", render_expression(operand)),
        },
        Expr::Binary {
            operator,
            left,
            right,
        } => format!(
            "{} {} {}",
            render_expression(left),
            operator_symbol(*operator),
            render_expression(right)
        ),
        Expr::Pipeline { value, operation } => format!(
            "{} |> {}",
            render_expression(value),
            render_expression(operation)
        ),
        Expr::If {
            condition,
            then,
            otherwise,
        } => format!(
            "if {} then {} else {}",
            render_expression(condition),
            render_expression(then),
            render_expression(otherwise)
        ),
        Expr::Match {
            value,
            arms,
            otherwise,
        } => {
            let mut parts: Vec<String> = arms
                .iter()
                .map(|arm| {
                    let pattern = match &arm.pattern {
                        Pattern::Literal(literal) => render_trace_value(literal),
                    };
                    format!("{pattern} -> {}", render_expression(&arm.result))
                })
                .collect();
            if let Some(otherwise) = otherwise {
                parts.push(format!("else -> {}", render_expression(otherwise)));
            }
            format!(
                "match {} {{ {} }}",
                render_expression(value),
                parts.join(", ")
            )
        }
        Expr::Lambda { parameters, body } => {
            format!("({}) -> {}", parameters.join(", "), render_expression(body))
        }
    }
}

fn operator_symbol(operator: BinaryOperator) -> &'static str {
    match operator {
        BinaryOperator::Or => "or",
        BinaryOperator::And => "and",
        BinaryOperator::Coalesce => "??",
        BinaryOperator::In => "in",
        BinaryOperator::NotIn => "not in",
        BinaryOperator::Eq => "==",
        BinaryOperator::Ne => "!=",
        BinaryOperator::Lt => "<",
        BinaryOperator::Le => "<=",
        BinaryOperator::Gt => ">",
        BinaryOperator::Ge => ">=",
        BinaryOperator::Subtype => "<:",
        BinaryOperator::Matches => "~=",
        BinaryOperator::Range => "..",
        BinaryOperator::RangeExclusive => "..<",
        BinaryOperator::Add => "+",
        BinaryOperator::Subtract => "-",
        BinaryOperator::Multiply => "*",
        BinaryOperator::Divide => "/",
        BinaryOperator::Modulo => "mod",
        BinaryOperator::Power => "^",
    }
}

/// The entries of a list or map a trace step renders before eliding the rest.
const TRACE_VALUE_ITEMS: usize = 8;

/// Render a value for a trace step: a number or quantity as written, text
/// quoted, a list or map bounded to its first eight entries, a node as
/// `<type #id>`, and `nil` as `nil`.
pub fn render_trace_value(value: &Value) -> String {
    match value {
        Value::Text(text) => format!("{text:?}"),
        Value::Nil => "nil".to_string(),
        Value::Localized(map) => {
            let entries: Vec<String> = map
                .iter()
                .take(TRACE_VALUE_ITEMS)
                .map(|(locale, text)| format!("{locale}: {text:?}"))
                .collect();
            bounded('{', '}', &entries, map.len(), "entries")
        }
        Value::List(items) => {
            let rendered: Vec<String> = items
                .iter()
                .take(TRACE_VALUE_ITEMS)
                .map(render_trace_value)
                .collect();
            bounded('[', ']', &rendered, items.len(), "items")
        }
        Value::Map(map) => {
            let rendered: Vec<String> = map
                .iter()
                .take(TRACE_VALUE_ITEMS)
                .map(|(key, item)| format!("{key}: {}", render_trace_value(item)))
                .collect();
            bounded('{', '}', &rendered, map.len(), "entries")
        }
        Value::Node(node) => match &node.id {
            Some(id) => format!("<{} #{}>", node.type_value, id),
            None => format!("<{}>", node.type_value),
        },
        Value::Reference(reference) => format!("#{reference}"),
        Value::Expression(text) => format!("= {text}"),
        Value::Temporal(temporal) => temporal.render(),
        Value::Interval(interval) => interval.render(),
        Value::Version(version) => version.render(),
        Value::Formula(formula) => formula.render(),
        Value::Number(_) | Value::Quantity(_) | Value::Boolean(_) => super::render_value(value),
    }
}

fn bounded(open: char, close: char, shown: &[String], total: usize, noun: &str) -> String {
    if total > shown.len() {
        format!("{open}{}, … ({total} {noun}){close}", shown.join(", "))
    } else {
        format!("{open}{}{close}", shown.join(", "))
    }
}

fn describe(value: &Value) -> &'static str {
    match value {
        Value::Text(_) => "a text",
        Value::Number(_) => "a number",
        Value::Quantity(_) => "a quantity",
        Value::Boolean(_) => "a boolean",
        Value::Nil => "nil",
        Value::Localized(_) => "a localized value",
        Value::List(_) => "a list",
        Value::Map(_) => "a map",
        Value::Reference(_) => "a reference",
        Value::Expression(_) => "an expression",
        Value::Temporal(temporal) => match temporal.as_ref() {
            Temporal::Date(_) => "a date",
            Temporal::Time(_) => "a time",
            Temporal::DateTime(_) => "a datetime",
            Temporal::Duration(_) => "a duration",
        },
        Value::Interval(_) => "an interval",
        Value::Version(_) => "a version",
        Value::Formula(_) => "a formula",
        Value::Node(_) => "a node",
    }
}

fn not_a_number(value: &Value) -> Diagnostic {
    diagnostic(
        "SG-Eval-005",
        format!("expected a number, got {}", describe(value)),
    )
}

/// Resolve a reference `#id` to the node carrying the identifier (Core I,
/// *References*); a reference that names no node is `SG-Ref-001`.
fn resolve_reference(reference: &str, context: &Context<'_>) -> Result<Value, Diagnostic> {
    context.depend(Dependency::Reference(reference.to_string()));
    match find_node_by_id(&context.document.root, reference) {
        Some(node) => Ok(Value::Node(Box::new(node.clone()))),
        None => Err(diagnostic(
            "SG-Ref-001",
            format!("the reference `#{reference}` names no node"),
        )
        .with_constraint("reference: a node identifier of the document")
        .with_suggestion_option(reference_suggestion(reference, context))),
    }
}

fn find_node_by_id<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
    if node_has_id(node, id) {
        return Some(node);
    }
    for value in &node.content {
        if let Some(found) = find_node_in_value(value, id) {
            return Some(found);
        }
    }
    for value in node.slots.values() {
        if let Some(found) = find_node_in_value(value, id) {
            return Some(found);
        }
    }
    None
}

/// Whether `node` carries `id`: its identifier as written, or an anchor of an
/// included document under the include name (`#alias#anchor`).
fn node_has_id(node: &Node, id: &str) -> bool {
    match node.id.as_deref() {
        Some(node_id) => {
            node_id == id
                || (!id.contains('#')
                    && node_id
                        .strip_suffix(&format!("#{id}"))
                        .is_some_and(|prefix| !prefix.is_empty()))
        }
        None => false,
    }
}

fn find_node_in_value<'a>(value: &'a Value, id: &str) -> Option<&'a Node> {
    match value {
        Value::Node(node) => find_node_by_id(node, id),
        Value::List(items) => items.iter().find_map(|item| find_node_in_value(item, id)),
        Value::Map(map) => map.values().find_map(|value| find_node_in_value(value, id)),
        _ => None,
    }
}

fn resolve_name(name: &str, context: &Context<'_>) -> Result<Value, Diagnostic> {
    if context.pure {
        if let Some(value) = context.bindings.get(name) {
            return Ok(value.clone());
        }
        if matches!(name, "this" | "self") {
            if let Some(this) = &context.this {
                return Ok(this.clone());
            }
        }
        if let Some(Value::Node(node)) = &context.this {
            if let Some(value) = node.slots.get(name) {
                return Ok(value.clone());
            }
            if let Some(value) = derived_slot_value(context, node, name)? {
                return Ok(value);
            }
            match name {
                "type" => return Ok(Value::Text(node.type_value.clone())),
                "id" => return Ok(node.id.clone().map(Value::Text).unwrap_or(Value::Nil)),
                "locale" => return Ok(node.locale.clone().map(Value::Text).unwrap_or(Value::Nil)),
                _ => {}
            }
        }
        if matches!(
            name,
            "this" | "self" | "root" | "doc" | "parent" | "sections" | "modules" | "types"
        ) {
            return Err(diagnostic(
                "SG-Eval-005",
                format!("`{name}` is not available in a pure model function"),
            ));
        }
        return Err(diagnostic(
            "SG-Unresolved-002",
            format!("`{name}` resolves to no parameter of a pure model function"),
        )
        .with_constraint("parameter: a parameter of the model function"));
    }
    match name {
        "this" | "self" => Ok(context.this.clone().unwrap_or(Value::Nil)),
        "root" | "doc" => {
            context.depend(Dependency::Root);
            Ok(Value::Node(Box::new(context.document.root.clone())))
        }
        "parent" => {
            context.depend(Dependency::Parent);
            Ok(context.parent.clone().unwrap_or(Value::Nil))
        }
        "sections" => {
            context.depend(Dependency::Sections);
            Ok(sections_of(context.document))
        }
        "modules" => {
            context.depend(Dependency::Modules);
            Ok(modules_value(context.document))
        }
        "types" => {
            context.depend(Dependency::Types);
            Ok(types_value(context.document))
        }
        _ => {
            // A binding shadows the slots of the node in scope: the lookup
            // is an input whether or not a binding answers it.
            context.depend(Dependency::Binding(name.to_string()));
            if let Some(value) = context.bindings.get(name) {
                return Ok(value.clone());
            }
            if let Some(Value::Node(node)) = &context.this {
                if let Some(value) = node.slots.get(name) {
                    return Ok(value.clone());
                }
                match name {
                    "type" => return Ok(Value::Text(node.type_value.clone())),
                    "id" => return Ok(node.id.clone().map(Value::Text).unwrap_or(Value::Nil)),
                    "locale" => {
                        return Ok(node.locale.clone().map(Value::Text).unwrap_or(Value::Nil))
                    }
                    _ => {}
                }
            }
            Err(unknown_slot_diagnostic(name, context))
        }
    }
}

fn is_section(node: &Node) -> bool {
    node.slots.contains_key("depth") || node.type_value.contains("section")
}

fn collect_sections(node: &Node, out: &mut Vec<Value>) {
    for child in &node.content {
        if let Value::Node(child) = child {
            // A loop body is a template until the evaluator expands it.
            if matches!(child.type_value.as_str(), "for" | "repeat" | "if") {
                continue;
            }
            if is_section(child) {
                out.push(Value::Node(child.clone()));
            }
            collect_sections(child, out);
        }
    }
}

/// The sections of a document: its section nodes, in document order.
pub fn sections_of(document: &Document) -> Value {
    let mut out = Vec::new();
    collect_sections(&document.root, &mut out);
    Value::List(out)
}

/// The sections of a node: its descendant section nodes, in document order
/// (Core I, *Paths and axes*: `this.sections`, `s.sections`).
pub fn sections_of_node(node: &Node) -> Value {
    let mut out = Vec::new();
    collect_sections(node, &mut out);
    Value::List(out)
}

pub(super) fn modules_value(document: &Document) -> Value {
    let mut loaded: Vec<Value> = Vec::new();
    collect_use_modules(&document.root, &mut loaded);
    let mut map = BTreeMap::new();
    map.insert("loaded".to_string(), Value::List(loaded));
    Value::Map(map)
}

fn collect_use_modules(node: &Node, out: &mut Vec<Value>) {
    for value in &node.content {
        if let Value::Node(child) = value {
            if child.type_value == "use" {
                if let Some(Value::Text(text)) = child.content.first() {
                    let module = text.split_whitespace().next().unwrap_or("");
                    if !module.is_empty()
                        && !out.iter().any(|v| v == &Value::Text(module.to_string()))
                    {
                        out.push(Value::Text(module.to_string()));
                    }
                }
            }
            collect_use_modules(child, out);
        }
    }
}

pub(super) fn types_value(document: &Document) -> Value {
    let mut map = BTreeMap::new();
    map.insert(
        "available".to_string(),
        Value::List(
            crate::eval::available_types(document)
                .into_iter()
                .map(Value::Text)
                .collect(),
        ),
    );
    Value::Map(map)
}

pub(crate) fn collect_type_values(node: &Node, visit: &mut impl FnMut(&str)) {
    for value in &node.content {
        if let Value::Node(child) = value {
            visit(&child.type_value);
            collect_type_values(child, visit);
        }
    }
}

fn apply_dotted(
    name: &str,
    args: &[Value],
    context: &Context<'_>,
) -> Option<Result<Value, Diagnostic>> {
    match name {
        "model.describe" => Some(describe_type(args, context)),
        "model.instance" => Some(instance_value(args, context)),
        "model.instances" => Some(instances_value(args, context)),
        _ => None,
    }
}

/// The builtin `model.instance(<type>, <name>)`: the named instance the class
/// declares (Extension 1, *Instances, mappings and transforms*), as a node of
/// the class carrying the instance's slots.
fn instance_value(args: &[Value], context: &Context<'_>) -> Result<Value, Diagnostic> {
    let (Some(Value::Text(type_value)), Some(Value::Text(name))) = (args.first(), args.get(1))
    else {
        return Err(diagnostic(
            "SG-Eval-005",
            "model.instance takes a type value and an instance name",
        ));
    };
    let vocabulary = &context.document.vocabulary;
    let Some(class) = vocabulary.class(type_value) else {
        return Err(diagnostic(
            "SG-Unresolved-001",
            format!("the type value `{type_value}` resolves to no class of the loaded model"),
        )
        .with_constraint("type: a class of a loaded model")
        .with_suggestion_option(type_value_suggestion(type_value, context)));
    };
    let Some(instance) = class.instances.get(name) else {
        let instances: Vec<&str> = class.instances.keys().map(String::as_str).collect();
        let suggestion = nearest_candidate(name, instances.iter().copied())
            .map(|nearest| format!("Use \"{nearest}\"."));
        return Err(Diagnostic {
            constraint: Some(format!(
                "{type_value}.instance: enum({})",
                instances.join(", ")
            )),
            suggestion,
            code: "SG-Unresolved-014".to_string(),
            path: context.path.clone(),
            slot: None,
            value: Some(format!("{type_value}.{name}")),
            message: format!("the class `{type_value}` declares no named instance `{name}`"),
            span: None,
        });
    };
    context.depend(Dependency::Modules);
    let mut node = Node::new(class.type_value.clone());
    node.slots = instance.slots.clone();
    Ok(Value::Node(Box::new(node)))
}

/// The builtin `model.instances(<type>)`: the names of the named instances
/// the class declares, in name order.
fn instances_value(args: &[Value], context: &Context<'_>) -> Result<Value, Diagnostic> {
    let Some(Value::Text(type_value)) = args.first() else {
        return Err(diagnostic(
            "SG-Eval-005",
            "model.instances takes a type value",
        ));
    };
    let vocabulary = &context.document.vocabulary;
    let Some(class) = vocabulary.class(type_value) else {
        return Err(diagnostic(
            "SG-Unresolved-001",
            format!("the type value `{type_value}` resolves to no class of the loaded model"),
        )
        .with_constraint("type: a class of a loaded model")
        .with_suggestion_option(type_value_suggestion(type_value, context)));
    };
    context.depend(Dependency::Modules);
    Ok(Value::List(
        class
            .instances
            .keys()
            .map(|name| Value::Text(name.clone()))
            .collect(),
    ))
}

fn describe_type(args: &[Value], context: &Context<'_>) -> Result<Value, Diagnostic> {
    let Some(Value::Text(type_value)) = args.first() else {
        return Err(diagnostic(
            "SG-Eval-005",
            "model.describe takes a type value",
        ));
    };
    let description = crate::eval::describe(context.document, type_value);
    context.depend_on(Dependency::Describe(type_value.clone()), &description);
    Ok(description)
}

/// The value of a derived slot of `node` (`name`), computed from the other
/// slots of the instance (Extension 1, *Derived slots*; Core II, *Derived
/// slots and instances*). Returns `None` when the node's class declares no
/// such slot or the slot is not derived.
///
/// The expression is evaluated in a pure context over the instance: it reads
/// the instance's slots (other derived slots included, recursively) and the
/// pure model functions, and never the document. A dependency cycle is
/// `SG-Type-015`, a value outside the declared type is `SG-Type-001`, and the
/// evaluation is charged to the caller's budget.
pub(crate) fn derived_slot_value(
    context: &Context<'_>,
    node: &Node,
    name: &str,
) -> Result<Option<Value>, Diagnostic> {
    let Some(class) = context.document.vocabulary.class(&node.type_value) else {
        return Ok(None);
    };
    let Some(slot) = class.slots.get(name) else {
        return Ok(None);
    };
    let Some(expression) = slot.derive.clone() else {
        return Ok(None);
    };
    let identity = node_path(&context.document.root, node).unwrap_or_else(|| {
        format!(
            "{}.{}",
            node.type_value,
            node.id.clone().unwrap_or_default()
        )
    });
    let key = format!("{identity}#{name}");
    if context
        .derived
        .borrow()
        .stack
        .iter()
        .any(|entry| entry == &key)
    {
        return Err(Diagnostic {
            constraint: Some(format!("{}.{name}: derived slot acyclic", class.type_value)),
            suggestion: Some(format!("Break the cycle in the derived slot `{name}`.")),
            code: "SG-Type-015".to_string(),
            path: context.path.clone(),
            slot: Some(name.to_string()),
            value: Some(class.type_value.clone()),
            message: format!(
                "the derived slot `{name}` of `{}` depends on itself",
                class.type_value
            ),
            span: None,
        });
    }
    if context.depth >= context.limits.depth {
        return Err(context.depth_exceeded("derived slot", name));
    }
    context.derived.borrow_mut().stack.push(key);
    let result = evaluate_derived_slot(context, node, class, slot, &expression, name);
    context.derived.borrow_mut().stack.pop();
    result.map(Some)
}

fn evaluate_derived_slot(
    context: &Context<'_>,
    node: &Node,
    class: &crate::lml::ClassSchema,
    slot: &crate::lml::SlotSchema,
    expression: &str,
    name: &str,
) -> Result<Value, Diagnostic> {
    let parsed = parse(expression).map_err(|mut diagnostic| {
        if diagnostic.slot.is_none() {
            diagnostic.slot = Some(name.to_string());
        }
        diagnostic
    })?;
    let mut inner = context.clone();
    inner.this = Some(Value::Node(Box::new(node.clone())));
    inner.parent = None;
    inner.bindings = BTreeMap::new();
    inner.pure = true;
    inner.depth = context.depth + 1;
    inner.locale = node
        .locale
        .clone()
        .unwrap_or_else(|| context.locale.clone());
    inner.derived = Rc::clone(&context.derived);
    let value = parsed.evaluate(&inner).map_err(|mut diagnostic| {
        if diagnostic.slot.is_none() {
            diagnostic.slot = Some(name.to_string());
        }
        diagnostic
    })?;
    if let Some(type_name) = &slot.type_name {
        let module = class
            .type_value
            .split_once('.')
            .map(|(module, _)| module)
            .unwrap_or("");
        if !value_matches_type_name(&context.document.vocabulary, module, type_name, &value) {
            return Err(Diagnostic {
                constraint: Some(format!("{}.{name}: {type_name}", class.type_value)),
                suggestion: Some(format!("Evaluate the derived slot to a `{type_name}`.")),
                code: "SG-Type-001".to_string(),
                path: context.path.clone(),
                slot: Some(name.to_string()),
                value: Some(type_name.clone()),
                message: format!(
                    "the derived slot `{name}` of `{}` evaluates to {}, which is not its declared type `{type_name}`",
                    class.type_value,
                    describe(&value)
                ),
                span: None,
            });
        }
    }
    Ok(value)
}

/// Evaluate a derived slot of `node` over `document` (used by
/// materialization and transform application, where no evaluation context is
/// at hand).
pub(crate) fn derived_slot_for_document(
    document: &crate::core::Document,
    node: &Node,
    name: &str,
) -> Result<Option<Value>, Diagnostic> {
    let context = Context::new(document);
    derived_slot_value(&context, node, name)
}

/// Evaluate the builtin `transform(<instance>, <name>)`: carry an instance of
/// one model to an instance of another through the declared transform, inline
/// (Extension 1, *Instances, mappings and transforms*).
fn evaluate_transform(arguments: &[Argument], context: &Context<'_>) -> Result<Value, Diagnostic> {
    let positional: Vec<&Argument> = arguments
        .iter()
        .filter(|argument| argument.name.is_none())
        .collect();
    let Some(first) = positional.first() else {
        return Err(diagnostic(
            "SG-Eval-005",
            "transform takes an instance and a transform name",
        ));
    };
    let value = first.value.evaluate(context)?;
    let node = match value {
        Value::Node(node) => node,
        other => {
            return Err(diagnostic(
                "SG-Eval-005",
                format!("transform takes a node, got {}", describe(&other)),
            ))
        }
    };
    let name_argument = positional.get(1).copied().or_else(|| {
        arguments
            .iter()
            .find(|argument| matches!(argument.name.as_deref(), Some("to" | "transform")))
    });
    let Some(name_argument) = name_argument else {
        return Err(diagnostic(
            "SG-Eval-005",
            "transform takes a transform name",
        ));
    };
    let name = match &name_argument.value {
        Expr::Name(name) => name.clone(),
        Expr::Text(text) => text.clone(),
        expression => match expression.evaluate(context)? {
            Value::Text(text) => text,
            other => {
                return Err(diagnostic(
                    "SG-Eval-005",
                    format!("the transform name is text, got {}", describe(&other)),
                ))
            }
        },
    };
    context.depend(Dependency::Modules);
    let carried = crate::transform::transform_value(context.document, &node, &name).map_err(
        |mut diagnostic| {
            if diagnostic.path.is_empty() {
                diagnostic.path = context.path.clone();
            }
            diagnostic
        },
    )?;
    Ok(Value::Node(Box::new(carried)))
}

/// The string form of a function argument: a text literal, a bare name (a
/// scheme or a script) or an expression evaluating to text.
fn argument_string(argument: &Argument, context: &Context<'_>) -> Result<String, Diagnostic> {
    match &argument.value {
        Expr::Text(text) => Ok(text.clone()),
        Expr::Name(name) => Ok(name.clone()),
        other => match other.evaluate(context)? {
            Value::Text(text) => Ok(text),
            Value::Number(number) => Ok(format!("{number}")),
            value => Err(diagnostic(
                "SG-Eval-005",
                format!("expected a text argument, got {}", describe(&value)),
            )),
        },
    }
}

fn positional_argument(args: &[Argument]) -> Option<&Argument> {
    args.iter().find(|argument| argument.name.is_none())
}

fn named_argument<'a>(args: &'a [Argument], name: &str) -> Option<&'a Argument> {
    args.iter()
        .find(|argument| argument.name.as_deref() == Some(name))
}

/// Evaluate the builtin `transliterate(text, to: "<script>", scheme:
/// "<conversion system>")` (Extension 6, *Transliteration*): convert `text`
/// by the named conversion system of the ISO 24229 register. An unknown
/// scheme is `SG-Unresolved-005`; a target the system does not convert to is
/// `SG-Eval-005`.
fn evaluate_transliterate(
    arguments: &[Argument],
    context: &Context<'_>,
) -> Result<Value, Diagnostic> {
    let Some(positional) = positional_argument(arguments) else {
        return Err(set_error("transliterate", "a text, `to:` and `scheme:`"));
    };
    let value = positional.value.evaluate(context)?;
    let Value::Text(text) = value else {
        return Err(set_error("transliterate", "a text, `to:` and `scheme:`"));
    };
    let Some(to) = named_argument(arguments, "to") else {
        return Err(set_error("transliterate", "a `to:` target script"));
    };
    let to = argument_string(to, context)?;
    let Some(scheme) = named_argument(arguments, "scheme") else {
        return Err(set_error("transliterate", "a `scheme:` conversion system"));
    };
    let scheme = argument_string(scheme, context)?;
    match translit::transliterate(&text, &to, &scheme) {
        Ok(converted) => Ok(Value::Text(converted)),
        Err(TransliterationError::UnknownScheme { scheme, register }) => {
            let candidates = translit::conversion_systems();
            let suggestion = nearest_candidate(
                &scheme,
                candidates.iter().map(|system| system.code.as_str()),
            )
            .map(|nearest| format!("Use \"{nearest}\"."));
            Err(Diagnostic {
                constraint: Some(format!("scheme: enum({register})")),
                suggestion,
                code: "SG-Unresolved-005".to_string(),
                path: context.path.clone(),
                slot: None,
                value: Some(scheme.clone()),
                message: format!(
                    "the scheme `{scheme}` resolves to no conversion system; registered conversion systems: {register}"
                ),
                span: None,
            })
        }
        Err(TransliterationError::UnsupportedTarget {
            scheme,
            target,
            supported,
        }) => Err(diagnostic(
            "SG-Eval-005",
            format!(
                "the conversion system `{scheme}` does not convert to the target script `{target}` (it converts to: {supported})"
            ),
        )),
    }
}

/// Evaluate the builtin `version(value[, scheme: "<scheme>"])` (Extension 6,
/// *Versions*): parse a version under its scheme. An unknown scheme is
/// `SG-Unresolved-005`; a value that does not parse under the scheme is
/// `SG-Type-005`.
fn evaluate_version(arguments: &[Argument], context: &Context<'_>) -> Result<Value, Diagnostic> {
    let Some(positional) = positional_argument(arguments) else {
        return Err(set_error(
            "version",
            "a version string and an optional scheme",
        ));
    };
    let value = positional.value.evaluate(context)?;
    let Value::Text(value) = value else {
        return Err(set_error(
            "version",
            "a version string and an optional scheme",
        ));
    };
    let scheme = match named_argument(arguments, "scheme") {
        Some(argument) => argument_string(argument, context)?,
        None => "semver".to_string(),
    };
    let registry = VersionRegistry::from_document(context.document);
    match Version::parse_in(&registry, &scheme, &value) {
        Ok(version) => Ok(Value::Version(Box::new(version))),
        Err(VersionError::UnknownScheme(scheme)) => {
            let listing = registry.listing();
            let suggestion = nearest_candidate(&scheme, listing.split(", "))
                .map(|nearest| format!("Use \"{nearest}\"."));
            Err(Diagnostic {
                constraint: Some(format!("scheme: enum({listing})")),
                suggestion,
                code: "SG-Unresolved-005".to_string(),
                path: context.path.clone(),
                slot: None,
                value: Some(scheme.clone()),
                message: format!(
                    "the scheme `{scheme}` resolves to no version scheme; registered version schemes: {listing}"
                ),
                span: None,
            })
        }
        Err(VersionError::Invalid {
            scheme,
            value,
            reason,
        }) => Err(Diagnostic {
            constraint: Some(format!("version({scheme})")),
            suggestion: Some(format!("Correct the version: {reason}.")),
            code: "SG-Type-005".to_string(),
            path: context.path.clone(),
            slot: None,
            value: Some(value.clone()),
            message: format!(
                "the version string `{value}` does not parse under the `{scheme}` scheme: {reason}"
            ),
            span: None,
        }),
    }
}

/// The diagnostic of a formula that cannot be read from its surface.
fn formula_error(error: FormulaError) -> Diagnostic {
    match error {
        FormulaError::UnsupportedSurface(surface) => {
            let surfaces = crate::algebra::formula::FORMULA_SURFACES;
            let suggestion = nearest_candidate(&surface, surfaces.iter().copied())
                .map(|nearest| format!("Use \"{nearest}\"."));
            Diagnostic {
                constraint: Some(format!("surface: enum({})", surfaces.join(", "))),
                suggestion,
                code: "SG-Unresolved-008".to_string(),
                path: String::new(),
                slot: Some("surface".to_string()),
                value: Some(surface.clone()),
                message: format!(
                    "the surface `{surface}` resolves to no surface of the math model: {}",
                    surfaces.join(", ")
                ),
                span: None,
            }
        }
        FormulaError::Parse { surface, message } => Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Surface-001".to_string(),
            path: String::new(),
            slot: None,
            value: Some(surface.clone()),
            message: format!("the `{surface}` surface cannot parse the formula: {message}"),
            span: None,
        },
    }
}

/// Evaluate the builtin `math(text[, surface: "<surface>"])` (Core I,
/// *Formulas*; Extension 6, *Formulas*): read a formula from its surface
/// into its semantic tree.
fn evaluate_math(arguments: &[Argument], context: &Context<'_>) -> Result<Value, Diagnostic> {
    let Some(positional) = positional_argument(arguments) else {
        return Err(set_error("math", "a formula text and an optional surface"));
    };
    let value = positional.value.evaluate(context)?;
    let Value::Text(text) = value else {
        return Err(set_error("math", "a formula text and an optional surface"));
    };
    let surface = match named_argument(arguments, "surface") {
        Some(argument) => argument_string(argument, context)?,
        None => "asciimath".to_string(),
    };
    Formula::parse(&surface, &text)
        .map(|formula| Value::Formula(Box::new(formula)))
        .map_err(formula_error)
}

/// Read the formula a `math.formula` node carries: its `surface` slot and
/// its content text.
fn formula_from_node(node: &Node) -> Result<Formula, Diagnostic> {
    let surface = match node.slots.get("surface") {
        Some(Value::Text(surface)) => surface.clone(),
        _ => "asciimath".to_string(),
    };
    let text = node
        .content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    Formula::parse(&surface, &text).map_err(formula_error)
}

/// Project a formula value or a formula node to a formula target (MathML,
/// SVG, LaTeX or ASCIIMath).
fn project_formula(value: &Value, target: &str) -> Result<Value, Diagnostic> {
    let rendered = match value {
        Value::Formula(formula) => formula.render_to(target),
        Value::Node(node)
            if node.type_value == "math.formula" || node.type_value.ends_with(".formula") =>
        {
            formula_from_node(node)?.render_to(target)
        }
        other => {
            return Err(diagnostic(
                "SG-Eval-005",
                format!(
                    "project with target `{target}` takes a formula, got {}",
                    describe(other)
                ),
            ))
        }
    };
    rendered.map(Value::Text).ok_or_else(|| {
        let targets = crate::projections::TARGETS;
        let suggestion = nearest_candidate(target, targets.iter().copied())
            .map(|nearest| format!("Use \"{nearest}\"."));
        diagnostic(
            "SG-Unresolved-006",
            format!("the formula target `{target}` is not a projection target"),
        )
        .with_constraint(format!("target: enum({})", targets.join(", ")))
        .with_suggestion_option(suggestion)
    })
}

/// Evaluate the builtin `xref(#id[, locality: …, style: …])`: the
/// cross-reference placeholder the presentation projections resolve with the
/// numbering pass (selagraph/selagraph#70). A reference that names no node is
/// `SG-Ref-001`.
fn evaluate_xref(arguments: &[Argument], context: &Context<'_>) -> Result<Value, Diagnostic> {
    let Some(argument) = arguments.iter().find(|argument| argument.name.is_none()) else {
        return Err(diagnostic("SG-Eval-005", "xref takes a reference `#id`"));
    };
    let (target, slot) = match &argument.value {
        Expr::Reference(reference) => (reference.clone(), None),
        Expr::Step { target, name } if matches!(target.as_ref(), Expr::Reference(_)) => {
            let Expr::Reference(reference) = target.as_ref() else {
                unreachable!("the guard checked the target is a reference")
            };
            (reference.clone(), Some(name.clone()))
        }
        other => match other.evaluate(context)? {
            Value::Node(node) => match node.id.clone() {
                Some(id) => (id, None),
                None => {
                    return Err(diagnostic(
                        "SG-Eval-005",
                        "xref takes a reference `#id` to a node with an identifier",
                    ))
                }
            },
            Value::Text(id) => (id, None),
            _ => return Err(diagnostic("SG-Eval-005", "xref takes a reference `#id`")),
        },
    };
    context.depend(Dependency::Reference(target.clone()));
    if find_node_by_id(&context.document.root, &target).is_none() {
        return Err(diagnostic(
            "SG-Ref-001",
            format!("the reference `#{target}` names no node"),
        )
        .with_constraint("reference: a node identifier of the document")
        .with_suggestion_option(reference_suggestion(&target, context)));
    }
    let mut locality = None;
    let mut style = None;
    for argument in arguments {
        let Some(name) = argument.name.as_deref() else {
            continue;
        };
        match name {
            "locality" => locality = Some(argument_text(&argument.value, context)?),
            "style" => style = Some(argument_text(&argument.value, context)?),
            _ => {}
        }
    }
    Ok(crate::projections::xref_value(
        &target,
        slot.as_deref(),
        locality.as_deref(),
        style.as_deref(),
    ))
}

/// The text of an `xref` named argument: a text, a bare name (`style: short`)
/// or an expression that evaluates to text.
fn argument_text(expression: &Expr, context: &Context<'_>) -> Result<String, Diagnostic> {
    match expression {
        Expr::Name(name) => Ok(name.clone()),
        Expr::Text(text) => Ok(text.clone()),
        _ => match expression.evaluate(context)? {
            Value::Text(text) => Ok(text),
            Value::Number(number) => Ok(format!("{number}")),
            other => Err(diagnostic(
                "SG-Eval-005",
                format!("an xref option is text, got {}", describe(&other)),
            )),
        },
    }
}

/// Evaluate the builtin `project(value, target: ...)`: the description
/// projects to a JSON Schema when its target is `json-schema`; any other
/// target is `SG-Unresolved-006`, as for [`crate::projections::project`].
fn evaluate_project(arguments: &[Argument], context: &Context<'_>) -> Result<Value, Diagnostic> {
    let target = match arguments
        .iter()
        .find(|argument| argument.name.as_deref() == Some("target"))
    {
        Some(Argument {
            value: Expr::Name(name),
            ..
        }) => name.clone(),
        Some(Argument {
            value: Expr::Text(text),
            ..
        }) => text.clone(),
        Some(_) => {
            return Err(diagnostic(
                "SG-Eval-005",
                "the target of `project` is a target name",
            ))
        }
        None => {
            return Err(diagnostic(
                "SG-Eval-005",
                "project takes a named `target` argument",
            ))
        }
    };
    let Some(argument) = arguments.iter().find(|argument| argument.name.is_none()) else {
        return Err(diagnostic(
            "SG-Eval-005",
            "project takes a value to project",
        ));
    };
    let value = argument.value.evaluate(context)?;
    match target.as_str() {
        "json-schema" => project_json_schema(&value, context),
        "mathml" | "svg" | "latex" | "latexmath" | "asciimath" | "umath" | "omml" | "openmath" => {
            project_formula(&value, &target)
        }
        "mermaid" | "plantuml" => project_diagram(&value, &target),
        "gml" => project_gml(&value),
        other => Err(crate::projections::unknown_target_diagnostic(
            context.document,
            other,
        )),
    }
}

/// Evaluate `project(<diagram node>, target: mermaid|plantuml)`: read the
/// diagram node through its surface into the diagram model and render it back
/// to the target surface (Extension 2, *Mermaid and PlantUML*; R4, *Diagrams
/// and visual*).
fn project_diagram(value: &Value, target: &str) -> Result<Value, Diagnostic> {
    let Value::Node(node) = value else {
        return Err(diagnostic(
            "SG-Eval-005",
            format!(
                "project with target `{target}` takes a diagram node, got {}",
                describe(value)
            ),
        ));
    };
    let Some(surface) = crate::algebra::diagram::diagram_surface(node) else {
        return Err(diagnostic(
            "SG-Eval-005",
            format!(
                "the diagram node `{}` declares no `surface`",
                node.type_value
            ),
        ));
    };
    let source = crate::algebra::diagram::diagram_source(node);
    let diagram = crate::algebra::diagram::Diagram::parse(&surface, &source).map_err(|error| {
        diagnostic(
            "SG-Surface-001",
            format!("the diagram surface cannot parse its text: {error}"),
        )
    })?;
    let rendered = diagram.render(target).map_err(|error| {
        diagnostic(
            "SG-Surface-001",
            format!("the diagram surface cannot render `{target}`: {error}"),
        )
    })?;
    Ok(Value::Text(rendered))
}

/// Evaluate `project(<gml feature node>, target: gml)`.
fn project_gml(value: &Value) -> Result<Value, Diagnostic> {
    let Value::Node(node) = value else {
        return Err(diagnostic(
            "SG-Eval-005",
            format!(
                "project with target `gml` takes a GML feature node, got {}",
                describe(value)
            ),
        ));
    };
    let document = Document {
        root: node.as_ref().clone(),
        vocabulary: Default::default(),
    };
    Ok(Value::Text(crate::projections::to_gml(&document)))
}

fn project_json_schema(value: &Value, context: &Context<'_>) -> Result<Value, Diagnostic> {
    let Value::Map(description) = value else {
        return Err(diagnostic(
            "SG-Eval-005",
            format!(
                "project with target `json-schema` takes a model description, got {}",
                describe(value)
            ),
        ));
    };
    let Some(Value::Text(type_value)) = description.get("type") else {
        return Err(diagnostic(
            "SG-Eval-005",
            "project with target `json-schema` takes a model description (a map with a `type`)",
        ));
    };
    let Some(schema) = crate::schema::json_schema(&context.document.vocabulary, type_value) else {
        return Err(diagnostic(
            "SG-Eval-005",
            format!(
                "the model description of `{type_value}` resolves to no class in the vocabulary"
            ),
        ));
    };
    Ok(value_from_json(&schema))
}

pub(crate) fn value_from_json(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Nil,
        serde_json::Value::Bool(flag) => Value::Boolean(*flag),
        serde_json::Value::Number(number) => Value::Number(number.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(text) => Value::Text(text.clone()),
        serde_json::Value::Array(items) => Value::List(items.iter().map(value_from_json).collect()),
        serde_json::Value::Object(map) => Value::Map(
            map.iter()
                .map(|(key, value)| (key.clone(), value_from_json(value)))
                .collect(),
        ),
    }
}

fn step(value: &Value, name: &str, context: &Context<'_>) -> Result<Value, Diagnostic> {
    match value {
        Value::Node(node) => {
            if name == "*" {
                return Ok(Value::List(node.content.clone()));
            }
            match name {
                "type" => Ok(Value::Text(node.type_value.clone())),
                "id" => Ok(node.id.clone().map(Value::Text).unwrap_or(Value::Nil)),
                "locale" => Ok(node.locale.clone().map(Value::Text).unwrap_or(Value::Nil)),
                "path" => {
                    if matches!(&context.this, Some(Value::Node(current)) if current.as_ref() == node.as_ref())
                    {
                        return Ok(Value::Text(context.path.clone()));
                    }
                    // The path of another node is its place in the document.
                    context.depend(Dependency::Document);
                    Ok(node_path(&context.document.root, node)
                        .map(Value::Text)
                        .unwrap_or(Value::Nil))
                }
                "sections" => Ok(node
                    .slots
                    .get("sections")
                    .cloned()
                    .unwrap_or_else(|| sections_of_node(node))),
                _ => {
                    if let Some(value) = node.slots.get(name) {
                        return Ok(value.clone());
                    }
                    if let Some(value) = derived_slot_value(context, node, name)? {
                        return Ok(value);
                    }
                    let (constraint, suggestion) = (
                        slot_constraint_for(node, context),
                        slot_suggestion_for(name, node, context),
                    );
                    Err(diagnostic(
                        "SG-Unresolved-002",
                        format!("`{name}` resolves to no slot of the node's type"),
                    )
                    .with_constraint(constraint)
                    .with_suggestion_option(suggestion))
                }
            }
        }
        Value::Map(map) => map
            .get(name)
            .cloned()
            .ok_or_else(|| diagnostic("SG-Eval-004", format!("the map has no entry `{name}`"))),
        Value::List(items) => {
            let mut out = Vec::new();
            for item in items {
                out.push(step(item, name, context)?);
            }
            Ok(Value::List(out))
        }
        other => Err(diagnostic(
            "SG-Eval-004",
            format!("a step `{name}` does not apply to {}", describe(other)),
        )),
    }
}

fn index_value(value: &Value, index: &Value) -> Result<Value, Diagnostic> {
    let Value::Number(number) = index else {
        return Err(diagnostic("SG-Type-001", "an index must be an integer"));
    };
    let index = *number as i64;
    match value {
        Value::List(items) => {
            let position = if index < 0 {
                items.len() as i64 + index
            } else {
                index
            };
            if position < 0 || position as usize >= items.len() {
                return Ok(Value::Nil);
            }
            Ok(items[position as usize].clone())
        }
        other => Err(diagnostic(
            "SG-Eval-004",
            format!("an index does not apply to {}", describe(other)),
        )),
    }
}

fn filter(target: &Expr, predicate: &Expr, context: &Context<'_>) -> Result<Value, Diagnostic> {
    let value = target.evaluate(context)?;
    let Value::List(items) = value else {
        return Err(diagnostic("SG-Eval-005", "a predicate applies to a list"));
    };
    let mut out = Vec::new();
    for item in items {
        let inner = context.with_this(item.clone());
        let keep = predicate.evaluate(&inner)?;
        if as_boolean(&keep)? {
            out.push(item);
        }
    }
    Ok(Value::List(out))
}

fn evaluate_binary(
    operator: BinaryOperator,
    left: &Expr,
    right: &Expr,
    context: &Context<'_>,
) -> Result<Value, Diagnostic> {
    match operator {
        BinaryOperator::Coalesce => {
            let left = left.evaluate(context)?;
            if left == Value::Nil {
                right.evaluate(context)
            } else {
                Ok(left)
            }
        }
        BinaryOperator::And | BinaryOperator::Or => {
            let left_value = left.evaluate(context)?;
            let left_boolean = as_boolean(&left_value)?;
            let right_value = right.evaluate(context)?;
            let right_boolean = as_boolean(&right_value)?;
            let result = match operator {
                BinaryOperator::And => left_boolean && right_boolean,
                _ => left_boolean || right_boolean,
            };
            Ok(Value::Boolean(result))
        }
        BinaryOperator::Subtype => {
            let left = left.evaluate(context)?;
            let Some(right_name) = type_name(right) else {
                return Err(diagnostic(
                    "SG-Eval-005",
                    "the right side of `<:` is a type value",
                ));
            };
            let Value::Text(left_type) = left else {
                return Err(diagnostic("SG-Eval-005", "`<:` tests a type value"));
            };
            let vocabulary = &context.document.vocabulary;
            let matched = left_type == right_name
                || left_type.starts_with(&format!("{right_name}."))
                || vocabulary.is_subtype(&left_type, &right_name)
                || left_type.split_once('.').is_some_and(|(module, _)| {
                    vocabulary
                        .resolve_type_name(module, &right_name)
                        .is_some_and(|expected| vocabulary.is_subtype(&left_type, &expected))
                });
            Ok(Value::Boolean(matched))
        }
        BinaryOperator::Matches => {
            let left = left.evaluate(context)?;
            let right = right.evaluate(context)?;
            let (Value::Text(value), Value::Text(pattern)) = (left, right) else {
                return Err(diagnostic(
                    "SG-Eval-005",
                    "`~=` compares a type value with a type pattern",
                ));
            };
            Ok(Value::Boolean(glob_match(&pattern, &value)))
        }
        BinaryOperator::In | BinaryOperator::NotIn => {
            let left = left.evaluate(context)?;
            let right = right.evaluate(context)?;
            let contained = match &right {
                Value::List(items) => items.contains(&left),
                Value::Text(text) => match &left {
                    Value::Text(needle) => text.contains(needle.as_str()),
                    _ => false,
                },
                Value::Interval(interval) => match &left {
                    Value::Temporal(temporal) => interval.contains(temporal),
                    _ => false,
                },
                other => {
                    return Err(diagnostic(
                        "SG-Eval-005",
                        format!(
                            "`in` looks in a list, a text or an interval, not {}",
                            describe(other)
                        ),
                    ))
                }
            };
            let result = if operator == BinaryOperator::In {
                contained
            } else {
                !contained
            };
            Ok(Value::Boolean(result))
        }
        _ => {
            let left_value = left.evaluate(context)?;
            let right_value = right.evaluate(context)?;
            match operator {
                BinaryOperator::Eq => Ok(Value::Boolean(left_value == right_value)),
                BinaryOperator::Ne => Ok(Value::Boolean(left_value != right_value)),
                BinaryOperator::Lt
                | BinaryOperator::Le
                | BinaryOperator::Gt
                | BinaryOperator::Ge => {
                    let ordering = compare(&left_value, &right_value, context.document)?;
                    let result = match operator {
                        BinaryOperator::Lt => ordering.is_lt(),
                        BinaryOperator::Le => ordering.is_le(),
                        BinaryOperator::Gt => ordering.is_gt(),
                        _ => ordering.is_ge(),
                    };
                    Ok(Value::Boolean(result))
                }
                BinaryOperator::Add => match (left_value, right_value) {
                    (Value::Number(a), Value::Number(b)) => Ok(Value::Number(a + b)),
                    (Value::Text(a), Value::Text(b)) => Ok(Value::Text(a + &b)),
                    (Value::Quantity(a), Value::Quantity(b)) => {
                        combine_quantities(&a, &b, |a, b| a + b, "+", context.document)
                    }
                    (a, b) => temporal_add(&a, &b),
                },
                BinaryOperator::Subtract => match (left_value, right_value) {
                    (Value::Number(a), Value::Number(b)) => Ok(Value::Number(a - b)),
                    (Value::Quantity(a), Value::Quantity(b)) => {
                        combine_quantities(&a, &b, |a, b| a - b, "-", context.document)
                    }
                    (a, b) => temporal_subtract(&a, &b),
                },
                BinaryOperator::Multiply => match (left_value, right_value) {
                    (Value::Number(a), Value::Number(b)) => Ok(Value::Number(a * b)),
                    (Value::Quantity(a), Value::Number(b)) => {
                        Ok(Value::Quantity(scale_quantity(&a, b, |a, b| a * b)))
                    }
                    (Value::Number(a), Value::Quantity(b)) => {
                        Ok(Value::Quantity(scale_quantity(&b, a, |a, b| a * b)))
                    }
                    (Value::Quantity(a), Value::Quantity(b)) => {
                        multiply_quantities(&a, &b, context)
                    }
                    (a, b) => Err(arithmetic_error("*", &a, &b)),
                },
                BinaryOperator::Divide => match (left_value, right_value) {
                    (Value::Number(a), Value::Number(b)) => Ok(Value::Number(a / b)),
                    (Value::Quantity(a), Value::Number(b)) => {
                        Ok(Value::Quantity(scale_quantity(&a, b, |a, b| a / b)))
                    }
                    (Value::Quantity(a), Value::Quantity(b)) => divide_quantities(&a, &b, context),
                    (a, b) => Err(arithmetic_error("/", &a, &b)),
                },
                BinaryOperator::Modulo => match (left_value, right_value) {
                    (Value::Number(a), Value::Number(b)) => Ok(Value::Number(a % b)),
                    (a, b) => Err(arithmetic_error("mod", &a, &b)),
                },
                BinaryOperator::Power => match (left_value, right_value) {
                    (Value::Number(a), Value::Number(b)) => Ok(Value::Number(a.powf(b))),
                    (a, b) => Err(arithmetic_error("^", &a, &b)),
                },
                BinaryOperator::Range | BinaryOperator::RangeExclusive => {
                    let exclusive = operator == BinaryOperator::RangeExclusive;
                    if let (Value::Temporal(start), Value::Temporal(end)) =
                        (&left_value, &right_value)
                    {
                        if let (Temporal::Date(start), Temporal::Date(end)) =
                            (start.as_ref(), end.as_ref())
                        {
                            return date_range_value(start, end, exclusive, context);
                        }
                    }
                    match (&left_value, &right_value) {
                        (Value::Number(start), Value::Number(end)) => {
                            range_value(*start, *end, exclusive, context)
                        }
                        (left, right) => Err(diagnostic(
                            "SG-Eval-005",
                            format!(
                                "`{}` takes a number or a date at each end, not {} and {}",
                                operator_symbol(operator),
                                describe(left),
                                describe(right)
                            ),
                        )),
                    }
                }
                _ => unreachable!("handled above"),
            }
        }
    }
}

fn arithmetic_error(symbol: &str, left: &Value, right: &Value) -> Diagnostic {
    diagnostic(
        "SG-Eval-005",
        format!(
            "`{symbol}` cannot apply to {} and {}",
            describe(left),
            describe(right)
        ),
    )
}

/// The values of a range `start..end` (inclusive) or `start..<end`
/// (exclusive) (Core I, *Ranges*): a sequence of whole numbers from `start`
/// to `end`, bounded by the output budget (`SG-Eval-001`). An empty range
/// (the end before the start) yields an empty list.
fn range_value(
    start: f64,
    end: f64,
    exclusive: bool,
    context: &Context<'_>,
) -> Result<Value, Diagnostic> {
    let symbol = if exclusive { "..<" } else { ".." };
    const EXACT: f64 = 9_007_199_254_740_992.0;
    if !start.is_finite()
        || !end.is_finite()
        || start.fract() != 0.0
        || end.fract() != 0.0
        || start.abs() > EXACT
        || end.abs() > EXACT
    {
        return Err(diagnostic(
            "SG-Eval-005",
            format!("`{symbol}` takes whole numbers at each end"),
        ));
    }
    let start = start as i128;
    let end = end as i128;
    let count = if end < start {
        0i128
    } else if exclusive {
        end - start
    } else {
        end - start + 1
    };
    if count > context.limits.output as i128 {
        return Err(context.budget_error(
            "output",
            context.limits.output.saturating_add(1),
            context.limits.output,
        ));
    }
    let count = count as usize;
    context.produce(count)?;
    let mut items = Vec::with_capacity(count);
    for offset in 0..count {
        items.push(Value::Number((start + offset as i128) as f64));
    }
    Ok(Value::List(items))
}

/// The values of a date range `start..end` (inclusive) or `start..<end`
/// (exclusive) (Core I, *Ranges*): a sequence of dates stepping at the
/// precision of the start date, bounded by the output budget (`SG-Eval-001`).
fn date_range_value(
    start: &temporal::Date,
    end: &temporal::Date,
    exclusive: bool,
    context: &Context<'_>,
) -> Result<Value, Diagnostic> {
    let limit = context.limits.output;
    let Some(dates) = temporal::date_range(start, end, exclusive, limit) else {
        return Err(context.budget_error("output", limit.saturating_add(1), limit));
    };
    context.produce(dates.len())?;
    Ok(Value::List(
        dates
            .into_iter()
            .map(|date| Value::Temporal(Box::new(Temporal::Date(date))))
            .collect(),
    ))
}

/// The date arithmetic the value algebra defines on temporal values: a date
/// or datetime plus or minus a duration, two durations combined, and the
/// difference of two dates or datetimes as a duration.
fn temporal_add(left: &Value, right: &Value) -> Result<Value, Diagnostic> {
    let (Value::Temporal(temporal_left), Value::Temporal(temporal_right)) = (left, right) else {
        return Err(arithmetic_error("+", left, right));
    };
    let (temporal_left, temporal_right) = (temporal_left.as_ref(), temporal_right.as_ref());
    let result = match (temporal_left, temporal_right) {
        (start @ (Temporal::Date(_) | Temporal::DateTime(_)), Temporal::Duration(duration)) => {
            start
                .add_duration(duration)
                .map(|temporal| Value::Temporal(Box::new(temporal)))
        }
        (Temporal::Duration(duration), start @ (Temporal::Date(_) | Temporal::DateTime(_))) => {
            start
                .add_duration(duration)
                .map(|temporal| Value::Temporal(Box::new(temporal)))
        }
        (Temporal::Duration(left_duration), Temporal::Duration(right_duration)) => {
            Some(Value::Temporal(Box::new(Temporal::Duration(
                duration_combine(left_duration, right_duration, true),
            ))))
        }
        _ => None,
    };
    result.ok_or_else(|| {
        diagnostic(
            "SG-Eval-005",
            format!("`+` cannot add {} and {}", describe(left), describe(right)),
        )
    })
}

fn temporal_subtract(left: &Value, right: &Value) -> Result<Value, Diagnostic> {
    let (Value::Temporal(temporal_left), Value::Temporal(temporal_right)) = (left, right) else {
        return Err(arithmetic_error("-", left, right));
    };
    let (temporal_left, temporal_right) = (temporal_left.as_ref(), temporal_right.as_ref());
    let result = match (temporal_left, temporal_right) {
        (start @ (Temporal::Date(_) | Temporal::DateTime(_)), Temporal::Duration(duration)) => {
            start
                .subtract_duration(duration)
                .map(|temporal| Value::Temporal(Box::new(temporal)))
        }
        (Temporal::Duration(left_duration), Temporal::Duration(right_duration)) => {
            if left_duration >= right_duration {
                Some(Value::Temporal(Box::new(Temporal::Duration(
                    duration_combine(left_duration, right_duration, false),
                ))))
            } else {
                None
            }
        }
        (Temporal::Date(left_date), Temporal::Date(right_date)) => {
            let difference = left_date.day_number() - right_date.day_number();
            (difference >= 0).then(|| {
                Value::Temporal(Box::new(Temporal::Duration(temporal::Duration {
                    years: 0,
                    months: 0,
                    weeks: 0,
                    days: difference as u32,
                    hours: 0,
                    minutes: 0,
                    seconds: 0.0,
                    has_time_component: false,
                })))
            })
        }
        (Temporal::DateTime(left_datetime), Temporal::DateTime(right_datetime)) => {
            let difference = left_datetime.nominal_seconds() - right_datetime.nominal_seconds();
            (difference >= 0.0).then(|| {
                Value::Temporal(Box::new(Temporal::Duration(temporal::Duration {
                    years: 0,
                    months: 0,
                    weeks: 0,
                    days: 0,
                    hours: 0,
                    minutes: 0,
                    seconds: difference,
                    has_time_component: true,
                })))
            })
        }
        _ => None,
    };
    result.ok_or_else(|| {
        diagnostic(
            "SG-Eval-005",
            format!(
                "`-` cannot subtract {} from {}",
                describe(right),
                describe(left)
            ),
        )
    })
}

fn duration_combine(
    left: &temporal::Duration,
    right: &temporal::Duration,
    add: bool,
) -> temporal::Duration {
    let combine = |a: u32, b: u32| if add { a + b } else { a.saturating_sub(b) };
    temporal::Duration {
        years: combine(left.years, right.years),
        months: combine(left.months, right.months),
        weeks: combine(left.weeks, right.weeks),
        days: combine(left.days, right.days),
        hours: combine(left.hours, right.hours),
        minutes: combine(left.minutes, right.minutes),
        seconds: if add {
            left.seconds + right.seconds
        } else {
            left.seconds - right.seconds
        },
        has_time_component: left.has_time_component
            || right.has_time_component
            || left.hours != 0
            || right.hours != 0
            || left.minutes != 0
            || right.minutes != 0
            || left.seconds != 0.0
            || right.seconds != 0.0,
    }
}

fn scale_quantity(quantity: &Quantity, by: f64, operation: impl Fn(f64, f64) -> f64) -> Quantity {
    Quantity {
        number: operation(quantity.number, by),
        unit: quantity.unit.clone(),
        uncertainty: quantity
            .uncertainty
            .map(|uncertainty| operation(uncertainty, by.abs())),
        significant_figures: quantity.significant_figures,
    }
}

/// The significant figures of a result combining two quantities: those of
/// the least precise operand (Extension 6, *Numbers and quantities*).
fn combined_significant_figures(left: &Quantity, right: &Quantity) -> Option<usize> {
    match (left.significant_figures, right.significant_figures) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(figures), None) | (None, Some(figures)) => Some(figures),
        (None, None) => None,
    }
}

fn combined_unit(left: &str, right: &str, operator: char) -> String {
    let left = left.trim();
    let right = right.trim();
    if operator == '*' {
        if left == right {
            format!("{left}²")
        } else if left == "1" {
            right.to_string()
        } else if right == "1" {
            left.to_string()
        } else {
            format!("{left}·{right}")
        }
    } else if left == right {
        "1".to_string()
    } else if right == "1" {
        left.to_string()
    } else {
        format!("{left}/{right}")
    }
}

fn multiply_quantities(
    left: &Quantity,
    right: &Quantity,
    context: &Context<'_>,
) -> Result<Value, Diagnostic> {
    for quantity in [left, right] {
        if units::parse_unit_in(&quantity.unit, context.document).is_none() {
            return Err(unknown_unit_diagnostic(&quantity.unit, context));
        }
    }
    let number = left.number * right.number;
    let uncertainty = if left.uncertainty.is_none() && right.uncertainty.is_none() {
        None
    } else {
        Some(
            left.uncertainty.unwrap_or(0.0).abs() * right.number.abs()
                + right.uncertainty.unwrap_or(0.0).abs() * left.number.abs(),
        )
    };
    Ok(Value::Quantity(Quantity {
        number,
        unit: combined_unit(&left.unit, &right.unit, '*'),
        uncertainty,
        significant_figures: combined_significant_figures(left, right),
    }))
}

fn divide_quantities(
    left: &Quantity,
    right: &Quantity,
    context: &Context<'_>,
) -> Result<Value, Diagnostic> {
    let left_unit = units::parse_unit_in(&left.unit, context.document)
        .ok_or_else(|| unknown_unit_diagnostic(&left.unit, context))?;
    let right_unit = units::parse_unit_in(&right.unit, context.document)
        .ok_or_else(|| unknown_unit_diagnostic(&right.unit, context))?;
    if left_unit.dimension == right_unit.dimension {
        let converted = convert_quantity(right, &left.unit, context.document)?;
        return Ok(Value::Number(left.number / converted.number));
    }
    let number = left.number / right.number;
    let uncertainty = if left.uncertainty.is_none() && right.uncertainty.is_none() {
        None
    } else {
        let denominator = right.number * right.number;
        if denominator == 0.0 {
            Some(f64::INFINITY)
        } else {
            Some(
                (left.uncertainty.unwrap_or(0.0).abs() * right.number.abs()
                    + right.uncertainty.unwrap_or(0.0).abs() * left.number.abs())
                    / denominator,
            )
        }
    };
    Ok(Value::Quantity(Quantity {
        number,
        unit: combined_unit(&left.unit, &right.unit, '/'),
        uncertainty,
        significant_figures: combined_significant_figures(left, right),
    }))
}

/// Combine two quantities of compatible dimensions (Extension 6, *Numbers and
/// quantities*): a unit differs only in scale (metres and centimetres), so the
/// right-hand value is converted to the unit of the left-hand value before
/// the operation. Units of incompatible dimensions (mass and length) are
/// `SG-Eval-005`.
fn combine_quantities(
    left: &Quantity,
    right: &Quantity,
    operation: impl Fn(f64, f64) -> f64,
    symbol: &str,
    document: &Document,
) -> Result<Value, Diagnostic> {
    let right = if left.unit.trim() == right.unit.trim() {
        right.clone()
    } else {
        convert_quantity(right, &left.unit, document).map_err(|error| {
            if error.code == "SG-Unresolved-004" {
                error
            } else {
                diagnostic(
                    "SG-Eval-005",
                    format!(
                        "`{symbol}` cannot combine quantities of incompatible units `{}` and `{}`",
                        left.unit, right.unit
                    ),
                )
            }
        })?
    };
    let uncertainty = match (left.uncertainty, right.uncertainty) {
        (None, None) => None,
        (value, None) | (None, value) => value.map(f64::abs),
        (Some(a), Some(b)) => Some(a.abs() + b.abs()),
    };
    Ok(Value::Quantity(Quantity {
        number: operation(left.number, right.number),
        unit: left.unit.clone(),
        uncertainty,
        significant_figures: combined_significant_figures(left, &right),
    }))
}

fn compare(
    left: &Value,
    right: &Value,
    document: &Document,
) -> Result<std::cmp::Ordering, Diagnostic> {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => {
            Ok(a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        }
        (Value::Quantity(a), Value::Quantity(b)) => {
            let b_number = if a.unit.trim() == b.unit.trim() {
                b.number
            } else {
                convert_quantity(b, &a.unit, document)
                    .map_err(|error| {
                        if error.code == "SG-Unresolved-004" {
                            error
                        } else {
                            diagnostic(
                                "SG-Eval-005",
                                format!(
                                    "cannot order quantities of incompatible units `{}` and `{}`",
                                    a.unit, b.unit
                                ),
                            )
                        }
                    })?
                    .number
            };
            Ok(a.number
                .partial_cmp(&b_number)
                .unwrap_or(std::cmp::Ordering::Equal))
        }
        (Value::Text(a), Value::Text(b)) => Ok(a.cmp(b)),
        (Value::Temporal(a), Value::Temporal(b)) => a.compare(b).ok_or_else(|| {
            diagnostic(
                "SG-Eval-005",
                format!("cannot order {} and {}", describe(left), describe(right)),
            )
        }),
        (Value::Version(a), Value::Version(b)) => a.compare(b).ok_or_else(|| {
            diagnostic(
                "SG-Eval-005",
                format!(
                    "cannot order a version of scheme `{}` and a version of scheme `{}`",
                    a.scheme, b.scheme
                ),
            )
        }),
        _ => Err(diagnostic(
            "SG-Eval-005",
            format!("cannot order {} and {}", describe(left), describe(right)),
        )),
    }
}

fn type_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.clone()),
        Expr::Step { target, name } => Some(format!("{}.{name}", type_name(target)?)),
        _ => None,
    }
}

/// Glob matching for type patterns: `*` matches any run of characters.
fn glob_match(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let first = parts[0];
    let last = parts[parts.len() - 1];
    if !text.starts_with(first) || !text.ends_with(last) {
        return false;
    }
    let mut rest = &text[first.len()..text.len().saturating_sub(last.len())];
    for part in &parts[1..parts.len() - 1] {
        match rest.find(part) {
            Some(position) => rest = &rest[position + part.len()..],
            None => return false,
        }
    }
    true
}

fn pipeline(value: &Value, operation: &Expr, context: &Context<'_>) -> Result<Value, Diagnostic> {
    match operation {
        Expr::Name(name) => apply_function(name, std::slice::from_ref(value), context),
        Expr::Call { callee, args, .. } => {
            let Expr::Name(name) = callee.as_ref() else {
                return Err(diagnostic(
                    "SG-Eval-005",
                    "only a named function can be a pipeline step",
                ));
            };
            let has_lambda = args
                .iter()
                .any(|argument| matches!(argument.value, Expr::Lambda { .. }));
            if has_lambda || name == "sort" {
                if let Some(result) = apply_list_function(name, value, args, context)? {
                    return Ok(result);
                }
            }
            let mut values = vec![value.clone()];
            for argument in args {
                values.push(argument.value.evaluate(context)?);
            }
            apply_function(name, &values, context)
        }
        _ => Err(diagnostic("SG-Eval-005", "a pipeline step is a function")),
    }
}

/// The higher-order functions: `filter(list, (x) -> …)`, `map(list, (x) -> …)`
/// and `sort(list, by: "slot")`. `value` is the list the function receives
/// (the pipeline value, or the first non-lambda argument of a call).
fn apply_list_function(
    name: &str,
    value: &Value,
    args: &[Argument],
    context: &Context<'_>,
) -> Result<Option<Value>, Diagnostic> {
    match name {
        "filter" | "map" => {
            let Some(Argument {
                value: Expr::Lambda { parameters, body },
                ..
            }) = args
                .iter()
                .find(|argument| matches!(argument.value, Expr::Lambda { .. }))
            else {
                return Ok(None);
            };
            let Value::List(items) = value else {
                return Err(diagnostic(
                    "SG-Eval-005",
                    format!("`{name}` applies to a list"),
                ));
            };
            let parameter = parameters
                .first()
                .cloned()
                .unwrap_or_else(|| "it".to_string());
            let mut out = Vec::new();
            for item in items {
                let mut inner = context.clone();
                inner.bindings.insert(parameter.clone(), item.clone());
                let result = body.evaluate(&inner)?;
                if name == "filter" {
                    if as_boolean(&result)? {
                        out.push(item.clone());
                    }
                } else {
                    out.push(result);
                }
            }
            Ok(Some(Value::List(out)))
        }
        "sort" => {
            let field = args
                .iter()
                .find_map(|argument| match (&argument.name, &argument.value) {
                    (Some(name), Expr::Text(text)) if name == "by" => Some(text.clone()),
                    _ => None,
                });
            let Some(field) = field else {
                return Ok(None);
            };
            let Value::List(items) = value else {
                return Err(diagnostic("SG-Eval-005", "`sort` applies to a list"));
            };
            let mut keyed: Vec<(String, Value)> = Vec::new();
            for item in items {
                let key = step(item, &field, context)?;
                let text = match key {
                    Value::Text(text) => text,
                    other => format!("{other:?}"),
                };
                keyed.push((text, item.clone()));
            }
            keyed.sort_by(|a, b| a.0.cmp(&b.0));
            Ok(Some(Value::List(
                keyed.into_iter().map(|(_, value)| value).collect(),
            )))
        }
        _ => Ok(None),
    }
}

fn apply_function(name: &str, args: &[Value], context: &Context<'_>) -> Result<Value, Diagnostic> {
    match (name, args) {
        ("count", [Value::List(items)]) => Ok(Value::Number(items.len() as f64)),
        ("count", [Value::Text(text)]) => Ok(Value::Number(text.chars().count() as f64)),
        ("first", [Value::List(items)]) => Ok(items.first().cloned().unwrap_or(Value::Nil)),
        ("last", [Value::List(items)]) => Ok(items.last().cloned().unwrap_or(Value::Nil)),
        ("join", [Value::List(items), Value::Text(separator)]) => {
            let mut parts = Vec::new();
            for item in items {
                match item {
                    Value::Text(text) => parts.push(text.clone()),
                    other => parts.push(describe(other).to_string()),
                }
            }
            Ok(Value::Text(parts.join(separator)))
        }
        ("sum", [Value::List(items)]) => {
            let mut total = 0.0;
            for item in items {
                let Value::Number(number) = item else {
                    return Err(set_error("sum", "a list of numbers"));
                };
                total += number;
            }
            Ok(Value::Number(total))
        }
        ("exists", [Value::List(items)]) => Ok(Value::Boolean(!items.is_empty())),
        ("empty", [Value::List(items)]) => Ok(Value::Boolean(items.is_empty())),
        ("convert", [Value::Quantity(quantity), Value::Text(target)]) => {
            convert_quantity(quantity, target, context.document).map(Value::Quantity)
        }
        ("convert", _) => Err(set_error("convert", "a quantity and a target unit")),
        ("number", [Value::Number(number)]) => Ok(Value::Number(*number)),
        ("number", [Value::Text(text)]) => {
            let trimmed = text.trim();
            match trimmed.parse::<f64>() {
                Ok(number) if number.is_finite() => Ok(Value::Number(number)),
                _ => Err(conversion_error("number", trimmed)),
            }
        }
        ("number", _) => Err(set_error("number", "a text or a number")),
        ("string", [value]) => string_conversion(value)
            .map(Value::Text)
            .ok_or_else(|| set_error("string", "a scalar value")),
        ("string", _) => Err(set_error("string", "a value")),
        ("date", [Value::Temporal(temporal)]) if matches!(temporal.as_ref(), Temporal::Date(_)) => {
            Ok(Value::Temporal(temporal.clone()))
        }
        ("date", [Value::Text(text)]) => match temporal::parse_temporal(text.trim()) {
            Some(Temporal::Date(date)) => Ok(Value::Temporal(Box::new(Temporal::Date(date)))),
            _ => Err(conversion_error("date", text.trim())),
        },
        ("date", _) => Err(set_error("date", "a date or a date string")),
        ("round", [Value::Number(number)]) => Ok(Value::Number(number.round())),
        ("round", [Value::Number(number), Value::Number(digits)]) => {
            round_number(*number, *digits).map(Value::Number)
        }
        ("round", _) => Err(set_error("round", "a number and optional digits")),
        ("backrefs", [Value::Node(node)]) => {
            if context.pure {
                return Err(diagnostic(
                    "SG-Eval-005",
                    "`backrefs` reads the document and is not available in a pure model function",
                ));
            }
            // The back-references of a node are read off the whole document.
            context.depend(Dependency::Document);
            Ok(backrefs(node, context))
        }
        ("backrefs", _) => Err(set_error("backrefs", "a node")),
        (other, _) => Err(diagnostic(
            "SG-Unresolved-010",
            format!("`{other}` resolves to no function"),
        )
        .with_constraint("function: a builtin or a declared function")),
    }
}

/// Call a function a loaded model declares in its document profile (Core II,
/// *Function declarations*): bind and type-check the arguments, then evaluate
/// the body in a pure context that reads only the parameters.
fn call_model_function(
    function: &crate::lml::FunctionSchema,
    arguments: &[Argument],
    values: &[Value],
    context: &Context<'_>,
) -> Result<Value, Diagnostic> {
    if context.depth >= context.limits.depth {
        return Err(context.depth_exceeded("function", &function.name));
    }
    context.tick()?;
    let bindings = bind_function_arguments(function, arguments, values, context)?;
    let body = parse(&function.body)?;
    let mut inner = context.clone();
    inner.bindings = bindings;
    inner.this = None;
    inner.parent = None;
    inner.path = format!("document.{}", function.name);
    inner.pure = true;
    inner.depth = context.depth + 1;
    let result = body.evaluate(&inner)?;
    if let Some(returns) = &function.returns {
        if !value_matches_type_name(
            &context.document.vocabulary,
            &function.module,
            returns,
            &result,
        ) {
            return Err(Diagnostic {
                constraint: Some(format!("{}: returns {returns}", function.name)),
                suggestion: Some(format!("Return a value of type `{returns}`.")),
                code: "SG-Type-001".to_string(),
                path: inner.path,
                slot: None,
                value: Some(returns.clone()),
                message: format!(
                    "the function `{}` returns {}, which is not its declared result type `{returns}`",
                    function.name,
                    describe(&result)
                ),
                span: None,
            });
        }
    }
    Ok(result)
}

/// Bind a model function's call arguments: positional arguments fill the
/// parameters in order, named arguments by name, and every parameter is
/// required and type-checked (`SG-Type-011`).
fn bind_function_arguments(
    function: &crate::lml::FunctionSchema,
    arguments: &[Argument],
    values: &[Value],
    context: &Context<'_>,
) -> Result<BTreeMap<String, Value>, Diagnostic> {
    let parameters = &function.parameters;
    if values.len() > parameters.len() {
        return Err(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Type-011".to_string(),
            path: String::new(),
            slot: None,
            value: Some(function.name.clone()),
            message: format!(
                "the function `{}` takes {} parameter(s), got {} argument(s)",
                function.name,
                parameters.len(),
                values.len()
            ),
            span: None,
        });
    }
    let mut bindings = BTreeMap::new();
    let mut positional = 0usize;
    for (index, value) in values.iter().enumerate() {
        match arguments
            .get(index)
            .and_then(|argument| argument.name.as_ref())
        {
            Some(name) => {
                if !parameters.iter().any(|(parameter, _)| parameter == name) {
                    return Err(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Type-011".to_string(),
                        path: String::new(),
                        slot: Some(name.clone()),
                        value: Some(function.name.clone()),
                        message: format!(
                            "the function `{}` has no parameter `{name}`",
                            function.name
                        ),
                        span: None,
                    });
                }
                bindings.insert(name.clone(), value.clone());
            }
            None => {
                while positional < parameters.len()
                    && bindings.contains_key(&parameters[positional].0)
                {
                    positional += 1;
                }
                if positional >= parameters.len() {
                    return Err(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Type-011".to_string(),
                        path: String::new(),
                        slot: None,
                        value: Some(function.name.clone()),
                        message: format!(
                            "the function `{}` takes {} parameter(s), got {} argument(s)",
                            function.name,
                            parameters.len(),
                            values.len()
                        ),
                        span: None,
                    });
                }
                bindings.insert(parameters[positional].0.clone(), value.clone());
            }
        }
    }
    for (name, type_name) in parameters {
        let Some(value) = bindings.get(name).cloned() else {
            return Err(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Type-011".to_string(),
                path: String::new(),
                slot: Some(name.clone()),
                value: Some(function.name.clone()),
                message: format!(
                    "the function `{}` requires the argument `{name}`",
                    function.name
                ),
                span: None,
            });
        };
        if let Some(type_name) = type_name {
            let value = coerce_argument_value(type_name, &value);
            if !value_matches_type_name(
                &context.document.vocabulary,
                &function.module,
                type_name,
                &value,
            ) {
                return Err(Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Type-011".to_string(),
                    path: String::new(),
                    slot: Some(name.clone()),
                    value: Some(function.name.clone()),
                    message: format!(
                        "the argument `{name}` of `{}` is {}, not a `{type_name}`",
                        function.name,
                        describe(&value)
                    ),
                    span: None,
                });
            }
            bindings.insert(name.clone(), value);
        }
    }
    Ok(bindings)
}

/// Whether `value` is a temporal value the predicate accepts.
fn is_temporal(value: &Value, predicate: impl Fn(&Temporal) -> bool) -> bool {
    match value {
        Value::Temporal(temporal) => predicate(temporal.as_ref()),
        _ => false,
    }
}

/// Coerce a declaration's text value to the declared scalar type where the
/// engine stores slot values as text: a quantity slot written `2.5 µg` binds
/// a quantity in a function body.
fn coerce_argument_value(type_name: &str, value: &Value) -> Value {
    let base = type_name
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches("[]")
        .trim();
    if base.eq_ignore_ascii_case("quantity") {
        if let Value::Text(text) = value {
            if let Ok(Expr::Quantity(quantity)) = parse(text.trim()) {
                return Value::Quantity(quantity);
            }
        }
    } else if matches!(
        base.to_ascii_lowercase().as_str(),
        "number" | "integer" | "int" | "float" | "decimal"
    ) {
        if let Value::Text(text) = value {
            if let Ok(number) = text.trim().parse::<f64>() {
                if number.is_finite() {
                    return Value::Number(number);
                }
            }
        }
    } else if matches!(base.to_ascii_lowercase().as_str(), "boolean" | "bool") {
        if let Value::Text(text) = value {
            match text.trim() {
                "true" => return Value::Boolean(true),
                "false" => return Value::Boolean(false),
                _ => {}
            }
        }
    } else if let Value::Text(text) = value {
        let trimmed = text.trim();
        let lower = base.to_ascii_lowercase();
        match lower.as_str() {
            "date" => {
                if let Some(temporal) = temporal::parse_temporal(trimmed) {
                    if matches!(temporal, Temporal::Date(_)) {
                        return Value::Temporal(Box::new(temporal));
                    }
                }
            }
            "time" => {
                if let Some(time) = temporal::parse_time(trimmed) {
                    return Value::Temporal(Box::new(Temporal::Time(time)));
                }
            }
            "datetime" | "date_time" => {
                if let Some(datetime) = temporal::parse_datetime(trimmed) {
                    return Value::Temporal(Box::new(Temporal::DateTime(datetime)));
                }
            }
            "duration" | "day_time_duration" | "year_month_duration" => {
                if let Some(duration) = temporal::parse_duration(trimmed) {
                    return Value::Temporal(Box::new(Temporal::Duration(duration)));
                }
            }
            "interval" => {
                if let Some(interval) = temporal::parse_interval(trimmed) {
                    return Value::Interval(Box::new(interval));
                }
            }
            "version" => {
                if let Ok(version) = Version::parse("semver", trimmed) {
                    return Value::Version(Box::new(version));
                }
            }
            "formula" => {
                if let Ok(formula) = Formula::parse("asciimath", trimmed) {
                    return Value::Formula(Box::new(formula));
                }
            }
            _ => {}
        }
    }
    value.clone()
}

/// Whether a value fits a declared type name (Core II, *Types*; Extension 6):
/// scalar types, collection forms and class types resolved in the declaring
/// module.
pub(crate) fn value_matches_type_name(
    vocabulary: &crate::lml::Vocabulary,
    module: &str,
    type_name: &str,
    value: &Value,
) -> bool {
    let type_name = type_name.trim();
    if type_name.is_empty() || matches!(type_name, "content" | "any" | "value") {
        return true;
    }
    let (base, collection) = if let Some(inner) = type_name
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
    {
        (inner.trim(), true)
    } else if let Some(inner) = type_name.strip_suffix("[]") {
        (inner.trim(), true)
    } else {
        (type_name, false)
    };
    if collection {
        return match value {
            Value::List(items) => items
                .iter()
                .all(|item| value_matches_type_name(vocabulary, module, base, item)),
            _ => false,
        };
    }
    match base.to_ascii_lowercase().as_str() {
        "string" | "str" | "text" | "uri" | "token" | "email" | "symbol" | "email_address" => {
            matches!(value, Value::Text(_) | Value::Localized(_))
        }
        "date" => {
            matches!(value, Value::Text(_) | Value::Localized(_))
                || is_temporal(value, |temporal| matches!(temporal, Temporal::Date(_)))
        }
        "time" => {
            matches!(value, Value::Text(_) | Value::Localized(_))
                || is_temporal(value, |temporal| matches!(temporal, Temporal::Time(_)))
        }
        "datetime" | "date_time" | "date_with_timezone" | "date_time_with_timezone" => {
            matches!(value, Value::Text(_) | Value::Localized(_))
                || is_temporal(value, |temporal| matches!(temporal, Temporal::DateTime(_)))
        }
        "duration" | "day_time_duration" | "year_month_duration" => {
            is_temporal(value, |temporal| matches!(temporal, Temporal::Duration(_)))
        }
        "interval" => matches!(value, Value::Interval(_)),
        "version" => matches!(value, Value::Version(_)),
        "formula" => matches!(value, Value::Formula(_)),
        "number" | "integer" | "int" | "float" | "double" | "decimal" | "rational" => {
            matches!(value, Value::Number(_))
        }
        "boolean" | "bool" => matches!(value, Value::Boolean(_)),
        "quantity" => matches!(value, Value::Quantity(_)),
        "nil" | "null" => matches!(value, Value::Nil),
        "map" | "object" | "hash" => matches!(value, Value::Map(_) | Value::Node(_)),
        "list" => matches!(value, Value::List(_)),
        _ => match value {
            Value::Node(node) => {
                let qualified = vocabulary.qualify_type_name(module, base);
                node.type_value == base
                    || node.type_value == qualified
                    || node.type_value.starts_with(&format!("{qualified}."))
                    || vocabulary.is_subtype(&node.type_value, &qualified)
                    || vocabulary.is_subtype(&node.type_value, base)
                    || node.type_value.rsplit('.').next() == Some(base)
            }
            _ => false,
        },
    }
}

/// Convert a quantity to the unit `target` (Extension 6, *Quantities and
/// units*): an explicit conversion names its target unit; a conversion
/// between dimensions is `SG-Eval-005` and an unknown unit is
/// `SG-Unresolved-004`. The significant figures of the input are preserved.
fn convert_quantity(
    quantity: &Quantity,
    target: &str,
    document: &Document,
) -> Result<Quantity, Diagnostic> {
    match units::convert(
        quantity.number,
        quantity.uncertainty,
        &quantity.unit,
        target,
        document,
    ) {
        Ok((number, uncertainty)) => Ok(Quantity {
            number,
            unit: target.trim().to_string(),
            uncertainty,
            significant_figures: quantity.significant_figures,
        }),
        Err(UnitError::UnknownUnit(unit)) => {
            let candidates = units::unit_candidates(document);
            let suggestion = nearest_candidate(&unit, candidates.iter().map(String::as_str))
                .map(|nearest| format!("Use \"{nearest}\"."));
            Err(Diagnostic {
                constraint: Some("unit: a unit symbol of the units model".to_string()),
                suggestion,
                code: "SG-Unresolved-004".to_string(),
                path: String::new(),
                slot: None,
                value: Some(unit.clone()),
                message: format!("the unit `{unit}` resolves to no unit of the units model"),
                span: None,
            })
        }
        Err(UnitError::Incompatible {
            from,
            to,
            from_dimension,
            to_dimension,
        }) => Err(diagnostic(
            "SG-Eval-005",
            format!(
                "cannot convert the unit `{from}` to `{to}`: {from_dimension} and {to_dimension} are incompatible dimensions"
            ),
        )),
    }
}

/// The root name of a dotted callee (`rice.fn.percent` → `rice`).
fn callee_root_name(expression: &Expr) -> Option<&str> {
    match expression {
        Expr::Name(name) => Some(name),
        Expr::Step { target, .. } => callee_root_name(target),
        _ => None,
    }
}

/// Whether a name is bound in the current context (a parameter/binding, a
/// slot of the node in scope, or a document global), so a dotted callee
/// starting with it is not a model-qualified function name.
fn root_name_is_bound(context: &Context<'_>, name: &str) -> bool {
    if context.bindings.contains_key(name)
        || matches!(
            name,
            "this" | "self" | "root" | "doc" | "parent" | "sections" | "modules" | "types"
        )
    {
        return true;
    }
    matches!(&context.this, Some(Value::Node(node)) if node.slots.contains_key(name))
}

/// The nodes that reference the given node: a reference `#id`, an
/// `xref(#id)`, or an inline construct whose `target` is a reference (Core II,
/// *Introspection*).
fn backrefs(target: &Node, context: &Context<'_>) -> Value {
    let Some(id) = target.id.as_deref() else {
        return Value::List(Vec::new());
    };
    let mut out = Vec::new();
    collect_backrefs(&context.document.root, "document", id, &mut out);
    Value::List(out)
}

fn collect_backrefs(node: &Node, path: &str, target_id: &str, out: &mut Vec<Value>) {
    if node.id.as_deref() != Some(target_id) && node_references(node, target_id) {
        out.push(Value::Node(Box::new(node.clone())));
    }
    for value in &node.content {
        collect_backrefs_in_value(value, path, target_id, out);
    }
    for (slot, value) in &node.slots {
        collect_backrefs_in_value(value, &format!("{path}.{slot}"), target_id, out);
    }
}

fn collect_backrefs_in_value(value: &Value, base: &str, target_id: &str, out: &mut Vec<Value>) {
    match value {
        Value::Node(child) => {
            let child_path = child_path(base, child);
            collect_backrefs(child, &child_path, target_id, out);
        }
        Value::List(items) => {
            for item in items {
                collect_backrefs_in_value(item, base, target_id, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_backrefs_in_value(item, base, target_id, out);
            }
        }
        _ => {}
    }
}

fn node_references(node: &Node, id: &str) -> bool {
    node.content
        .iter()
        .any(|value| value_references_id(value, id))
        || node
            .slots
            .values()
            .any(|value| value_references_id(value, id))
}

fn value_references_id(value: &Value, id: &str) -> bool {
    match value {
        Value::Reference(reference) => reference_matches_id(reference, id),
        Value::Text(text) | Value::Expression(text) => text_references_id(text, id),
        Value::List(items) => items.iter().any(|item| value_references_id(item, id)),
        Value::Map(map) => map.values().any(|item| value_references_id(item, id)),
        _ => false,
    }
}

fn reference_matches_id(reference: &str, id: &str) -> bool {
    reference == id
        || reference.starts_with(&format!("{id}."))
        || reference.starts_with(&format!("{id}#"))
}

/// Whether a text writes a reference to `id`: a `#id` token (a reference
/// value, an `xref(#id)` or an inline construct's `target: #id`).
fn text_references_id(text: &str, id: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if character == '\\' {
            index += 2;
            continue;
        }
        if character != '#' {
            index += 1;
            continue;
        }
        let mut end = index + 1;
        let mut name = String::new();
        while end < chars.len() && (chars[end].is_alphanumeric() || matches!(chars[end], '_' | '-'))
        {
            name.push(chars[end]);
            end += 1;
        }
        if name.is_empty() {
            index += 1;
        } else {
            if name == id {
                return true;
            }
            index = end;
        }
    }
    false
}

fn set_error(name: &str, expectation: &str) -> Diagnostic {
    diagnostic("SG-Eval-005", format!("`{name}` expects {expectation}"))
}

/// The diagnostic of an explicit conversion that cannot be performed
/// (Extension 6, *Conversions*): `SG-Eval-005`.
fn conversion_error(name: &str, value: &str) -> Diagnostic {
    diagnostic(
        "SG-Eval-005",
        format!("the conversion `{name}` cannot convert `{value}`"),
    )
}

/// The string form of a scalar value for `string(value)` (Extension 6,
/// *Conversions*).
fn string_conversion(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.clone()),
        Value::Number(_)
        | Value::Boolean(_)
        | Value::Quantity(_)
        | Value::Temporal(_)
        | Value::Interval(_)
        | Value::Version(_)
        | Value::Formula(_) => Some(crate::eval::render_value(value)),
        Value::Nil => Some("nil".to_string()),
        _ => None,
    }
}

/// `round(number, digits: n)` (Core I, *Calls and lambdas*): round `number`
/// to `digits` decimal places (negative digits round to the left of the
/// decimal point).
fn round_number(number: f64, digits: f64) -> Result<f64, Diagnostic> {
    if !digits.is_finite() || digits.fract() != 0.0 || digits.abs() > 308.0 {
        return Err(diagnostic(
            "SG-Eval-005",
            "`round` expects whole `digits` between -308 and 308",
        ));
    }
    let factor = 10f64.powi(digits as i32);
    if !factor.is_finite() || factor == 0.0 {
        return Err(diagnostic(
            "SG-Eval-005",
            "`round` cannot scale by the requested number of digits",
        ));
    }
    Ok((number * factor).round() / factor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document_from(source: &str) -> Document {
        crate::parser::parse(source).expect("the document parses")
    }

    #[test]
    fn a_path_selects_a_slot() {
        let document = document_from("~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n");
        let context = Context::new(&document);
        let value = parse("sections[0].title")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        assert_eq!(value, Value::Text("Scope".to_string()));
    }

    #[test]
    fn a_bracket_predicate_filters_and_a_pipeline_counts() {
        let document = document_from(
            "~~ Normative references\ntype: iso-standard.section.normref\nobligation: normative\n\n~~ Terms\ntype: iso-standard.section.terms\nobligation: informative\n",
        );
        let context = Context::new(&document);
        let value = parse("sections[? obligation == \"normative\"] |> count")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        assert_eq!(value, Value::Number(1.0));
    }

    #[test]
    fn a_where_predicate_matches_the_bracket_form() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\n~~ Terms\ntype: iso-standard.section.terms\n",
        );
        let context = Context::new(&document);
        let value = parse("sections where type ~= \"*.terms\" |> count")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        assert_eq!(value, Value::Number(1.0));
    }

    #[test]
    fn a_match_expression_selects_an_arm() {
        let document = document_from("");
        let mut context = Context::new(&document);
        context
            .bindings
            .insert("kind".to_string(), Value::Text("annex".to_string()));
        let value = parse("match kind { \"clause\" -> 1, \"annex\" -> 2, else -> 3 }")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        assert_eq!(value, Value::Number(2.0));
    }

    #[test]
    fn an_unknown_slot_is_a_diagnostic() {
        let document = document_from("~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n");
        let context = Context::new(&document);
        let error = parse("sections[0].nosuchslot")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(error.code, "SG-Unresolved-002");
    }

    #[test]
    fn count_of_sections_is_the_length() {
        let document = document_from("~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n");
        let context = Context::new(&document);
        let value = parse("count(sections)")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        assert_eq!(value, Value::Number(1.0));
    }

    #[test]
    fn a_reference_resolves_to_the_node_carrying_its_id() {
        let document =
            document_from("~~ Scope\ntype: iso-standard.section.scope\nid: clause-1\n\nBody.\n");
        let context = Context::new(&document);
        let value = parse("#clause-1").unwrap().evaluate(&context).unwrap();
        let Value::Node(node) = value else {
            panic!("expected a node, got {value:?}");
        };
        assert_eq!(node.type_value, "iso-standard.section.scope");
        assert_eq!(node.id.as_deref(), Some("clause-1"));
    }

    #[test]
    fn a_step_walks_from_a_reference() {
        let document =
            document_from("~~ Scope\ntype: iso-standard.section.scope\nid: clause-1\n\nBody.\n");
        let context = Context::new(&document);
        let value = parse("#clause-1.title")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        assert_eq!(value, Value::Text("Scope".to_string()));
    }

    #[test]
    fn an_unresolved_reference_is_sg_ref_001() {
        let document = document_from("~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n");
        let context = Context::new(&document);
        let error = parse("#nosuch").unwrap().evaluate(&context).unwrap_err();
        assert_eq!(error.code, "SG-Ref-001");
    }

    #[test]
    fn an_xref_evaluates_to_a_placeholder_with_its_options() {
        let document =
            document_from("~~ Scope\ntype: iso-standard.section.scope\nid: clause-1\n\nBody.\n");
        let context = Context::new(&document);
        let value = parse("xref(#clause-1, locality: \"clause 4\", style: short)")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        let Value::Node(node) = value else {
            panic!("expected an xref node, got {value:?}");
        };
        assert_eq!(node.type_value, "xref");
        assert_eq!(
            node.slots.get("target"),
            Some(&Value::Reference("clause-1".to_string()))
        );
        assert_eq!(
            node.slots.get("locality"),
            Some(&Value::Text("clause 4".to_string()))
        );
        assert_eq!(
            node.slots.get("style"),
            Some(&Value::Text("short".to_string()))
        );
    }

    #[test]
    fn an_xref_to_no_node_is_sg_ref_001() {
        let document = document_from("~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n");
        let context = Context::new(&document);
        let error = parse("xref(#nosuch)")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(error.code, "SG-Ref-001");
    }

    fn numbers(values: &[f64]) -> Value {
        Value::List(values.iter().map(|value| Value::Number(*value)).collect())
    }

    #[test]
    fn a_range_evaluates_to_its_sequence() {
        let document = document_from("");
        let context = Context::new(&document);
        assert_eq!(
            parse("1..4").unwrap().evaluate(&context).unwrap(),
            numbers(&[1.0, 2.0, 3.0, 4.0])
        );
        assert_eq!(
            parse("1..<4").unwrap().evaluate(&context).unwrap(),
            numbers(&[1.0, 2.0, 3.0])
        );
        assert_eq!(
            parse("1..1").unwrap().evaluate(&context).unwrap(),
            numbers(&[1.0])
        );
        assert_eq!(
            parse("1..<1").unwrap().evaluate(&context).unwrap(),
            Value::List(Vec::new())
        );
        assert_eq!(
            parse("5..1").unwrap().evaluate(&context).unwrap(),
            Value::List(Vec::new())
        );
        assert_eq!(
            parse("-2..1").unwrap().evaluate(&context).unwrap(),
            numbers(&[-2.0, -1.0, 0.0, 1.0])
        );
    }

    #[test]
    fn a_range_is_indexable_countable_and_membership_testable() {
        let document = document_from("");
        let context = Context::new(&document);
        assert_eq!(
            parse("count(1..10)").unwrap().evaluate(&context).unwrap(),
            Value::Number(10.0)
        );
        assert_eq!(
            parse("count(1..<10)").unwrap().evaluate(&context).unwrap(),
            Value::Number(9.0)
        );
        assert_eq!(
            parse("(1..10)[2]").unwrap().evaluate(&context).unwrap(),
            Value::Number(3.0)
        );
        assert_eq!(
            parse("5 in 1..10").unwrap().evaluate(&context).unwrap(),
            Value::Boolean(true)
        );
        assert_eq!(
            parse("11 in 1..10").unwrap().evaluate(&context).unwrap(),
            Value::Boolean(false)
        );
        assert_eq!(
            parse("(1..10)[? this > 8]")
                .unwrap()
                .evaluate(&context)
                .unwrap(),
            numbers(&[9.0, 10.0])
        );
    }

    #[test]
    fn a_range_takes_numbers_at_each_end() {
        let document = document_from("");
        let context = Context::new(&document);
        let error = parse("\"a\"..10").unwrap().evaluate(&context).unwrap_err();
        assert_eq!(error.code, "SG-Eval-005");
        let error = parse("1..\"b\"").unwrap().evaluate(&context).unwrap_err();
        assert_eq!(error.code, "SG-Eval-005");
        let error = parse("1..1.5").unwrap().evaluate(&context).unwrap_err();
        assert_eq!(error.code, "SG-Eval-005");
    }

    #[test]
    fn a_range_beyond_the_output_budget_is_sg_eval_001() {
        let document = document_from("limits {\n  output: 5\n}\n");
        let context = Context::new(&document);
        let error = parse("1..10").unwrap().evaluate(&context).unwrap_err();
        assert_eq!(error.code, "SG-Eval-001");
    }

    #[test]
    fn a_quantity_literal_carries_its_significant_figures() {
        let document = document_from("");
        let context = Context::new(&document);
        let figures = |source: &str| match parse(source).unwrap().evaluate(&context).unwrap() {
            Value::Quantity(quantity) => quantity.significant_figures,
            other => panic!("expected a quantity, got {other:?}"),
        };
        assert_eq!(figures("2.5 µg"), Some(2));
        assert_eq!(figures("0.050 g"), Some(2));
        assert_eq!(figures("15 %"), Some(2));
        assert_eq!(figures("100 mg"), Some(3));
        assert_eq!(figures("2.50 ± 0.1 µg"), Some(3));
        assert_eq!(figures("0 g"), Some(1));
        assert_eq!(
            parse("2.5 ± 0.1 µg").unwrap().evaluate(&context).unwrap(),
            Value::Quantity(
                Quantity::new(2.5, "µg")
                    .with_uncertainty(0.1)
                    .with_significant_figures(2)
            )
        );
    }

    #[test]
    fn an_operation_preserves_the_significant_figures_of_a_quantity() {
        let document = document_from("");
        let context = Context::new(&document);
        let Value::Quantity(converted) = parse("convert(2.5 µg, to: \"mg\")")
            .unwrap()
            .evaluate(&context)
            .unwrap()
        else {
            panic!("convert yields a quantity");
        };
        assert_eq!(converted.significant_figures, Some(2));
        assert!((converted.number - 0.0025).abs() < 1e-12);
        let Value::Quantity(scaled) = parse("2.5 µg * 2").unwrap().evaluate(&context).unwrap()
        else {
            panic!("scale yields a quantity");
        };
        assert_eq!(scaled.significant_figures, Some(2));
        assert_eq!(scaled.number, 5.0);
    }

    #[test]
    fn quantities_of_compatible_units_combine_and_convert() {
        let document = document_from("");
        let context = Context::new(&document);
        let Value::Quantity(sum) = parse("1 m + 100 cm").unwrap().evaluate(&context).unwrap()
        else {
            panic!("the sum is a quantity");
        };
        assert_eq!(sum.unit, "m");
        assert!((sum.number - 2.0).abs() < 1e-9, "{sum:?}");
        let Value::Quantity(difference) =
            parse("1 kg - 500 g").unwrap().evaluate(&context).unwrap()
        else {
            panic!("the difference is a quantity");
        };
        assert_eq!(difference.unit, "kg");
        assert!((difference.number - 0.5).abs() < 1e-9, "{difference:?}");
        let error = parse("1 m + 1 kg").unwrap().evaluate(&context).unwrap_err();
        assert_eq!(error.code, "SG-Eval-005");
        assert_eq!(
            parse("100 cm < 2 m").unwrap().evaluate(&context).unwrap(),
            Value::Boolean(true)
        );
        assert_eq!(
            parse("1 m / 100 cm").unwrap().evaluate(&context).unwrap(),
            Value::Number(1.0)
        );
    }

    #[test]
    fn temporal_literals_parse_compare_and_keep_their_precision() {
        let document = document_from("");
        let context = Context::new(&document);
        let value = |source: &str| parse(source).unwrap().evaluate(&context).unwrap();
        let date = value("2016-05-01");
        assert!(matches!(
            &date,
            Value::Temporal(temporal) if temporal.render() == "2016-05-01"
        ));
        assert_eq!(
            value("2016-05-01 == 2016-05-01T00:00:00Z"),
            Value::Boolean(false)
        );
        assert_eq!(value("2016-05-01 < 2016-06-01"), Value::Boolean(true));
        assert_eq!(crate::eval::render_value(&value("P30D")), "P30D");
        assert_eq!(
            crate::eval::render_value(&value("2016-05-01 + P1Y")),
            "2017-05-01"
        );
        assert_eq!(
            value("2016-05-01 in 2016-01-01/2017-01-01"),
            Value::Boolean(true)
        );
        assert_eq!(
            value("2016-01-01/P1Y == 2016-01-01/2017-01-01"),
            Value::Boolean(true)
        );
    }

    #[test]
    fn a_date_range_steps_by_days_and_respects_the_output_budget() {
        let document = document_from("");
        let context = Context::new(&document);
        let Value::List(dates) = parse("2016-01-01..2016-01-03")
            .unwrap()
            .evaluate(&context)
            .unwrap()
        else {
            panic!("a date range is a list");
        };
        assert_eq!(dates.len(), 3);
        assert_eq!(render_trace_value(&dates[2]), "2016-01-03");
        let Value::List(dates) = parse("2016-01-01..<2016-01-03")
            .unwrap()
            .evaluate(&context)
            .unwrap()
        else {
            panic!("a date range is a list");
        };
        assert_eq!(dates.len(), 2);
        let limited = document_from("limits {\n  output: 2\n}\n");
        let context = Context::new(&limited);
        let error = parse("2016-01-01..2016-01-03")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(error.code, "SG-Eval-001");
    }

    #[test]
    fn durations_and_datetimes_parse_as_values() {
        let document = document_from("");
        let context = Context::new(&document);
        let value = |source: &str| parse(source).unwrap().evaluate(&context).unwrap();
        assert_eq!(crate::eval::render_value(&value("P30D")), "P30D");
        assert_eq!(crate::eval::render_value(&value("PT2H30M")), "PT2H30M");
        assert_eq!(
            crate::eval::render_value(&value("2016-05-01T09:00:00Z")),
            "2016-05-01T09:00:00Z"
        );
        assert_eq!(value("P30D < P1Y"), Value::Boolean(true));
        assert_eq!(
            value("2016-05-01T23:30:00Z + PT2H"),
            value("2016-05-02T01:30:00Z")
        );
        let error = parse("2016-05-01 < 2016-05-01T00:00:00Z")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(error.code, "SG-Eval-005");
    }

    #[test]
    fn versions_parse_compare_and_report_unknown_schemes() {
        let document = document_from("");
        let context = Context::new(&document);
        assert_eq!(
            parse("version(\"1.2.3\") < version(\"1.3.0\")")
                .unwrap()
                .evaluate(&context)
                .unwrap(),
            Value::Boolean(true)
        );
        assert_eq!(
            parse("version(\"1.2.3\") == version(\"1.2.3\")")
                .unwrap()
                .evaluate(&context)
                .unwrap(),
            Value::Boolean(true)
        );
        assert_eq!(
            crate::eval::render_value(
                &parse("version(\"1.2.3\")")
                    .unwrap()
                    .evaluate(&context)
                    .unwrap()
            ),
            "1.2.3"
        );
        let invalid = parse("version(\"one.two.three\")")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(invalid.code, "SG-Type-005");
        let unknown = parse("version(\"1.2.3\", scheme: \"nosuch\")")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(unknown.code, "SG-Unresolved-005");
        assert!(unknown.message.contains("semver"), "{}", unknown.message);
    }

    #[test]
    fn transliteration_uses_the_conversion_system_register() {
        let document = document_from("");
        let context = Context::new(&document);
        assert_eq!(
            parse("transliterate(\"東京\", to: \"Latn\", scheme: \"US:ja-Jpan:ja-Latn:2010\")")
                .unwrap()
                .evaluate(&context)
                .unwrap(),
            Value::Text("Tōkyō".to_string())
        );
        assert_eq!(
            parse("transliterate(\"東京\", to: \"Latn\", scheme: \"UN:ja-Jpan:Latn:2017\")")
                .unwrap()
                .evaluate(&context)
                .unwrap(),
            Value::Text("Tōkyō".to_string())
        );
        let unknown =
            parse("transliterate(\"東京\", to: \"Latn\", scheme: \"XX:ja-Jpan:Latn:2000\")")
                .unwrap()
                .evaluate(&context)
                .unwrap_err();
        assert_eq!(unknown.code, "SG-Unresolved-005");
        assert!(unknown.message.contains("US:ja-Jpan:ja-Latn:2010"));
        let target =
            parse("transliterate(\"東京\", to: \"Cyrl\", scheme: \"US:ja-Jpan:ja-Latn:2010\")")
                .unwrap()
                .evaluate(&context)
                .unwrap_err();
        assert_eq!(target.code, "SG-Eval-005");
    }

    #[test]
    fn formulas_have_semantic_equality_rendering_and_projections() {
        let document = document_from("");
        let context = Context::new(&document);
        assert_eq!(
            parse("math(\"t_90 = x\") == math(\"t_90 = x\")")
                .unwrap()
                .evaluate(&context)
                .unwrap(),
            Value::Boolean(true)
        );
        assert_eq!(
            parse("math(\"a / b\") == math(\"\\\\frac{a}{b}\", surface: \"latexmath\")")
                .unwrap()
                .evaluate(&context)
                .unwrap(),
            Value::Boolean(true)
        );
        assert_eq!(
            crate::eval::render_value(
                &parse("math(\"t_90\")").unwrap().evaluate(&context).unwrap()
            ),
            "t_90"
        );
        let mathml = parse("project(math(\"a / b\"), target: mathml)")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        assert!(
            matches!(&mathml, Value::Text(text) if text.contains("<mfrac>")),
            "{mathml:?}"
        );
        let latex = parse("project(math(\"a / b\"), target: latex)")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        assert!(matches!(&latex, Value::Text(text) if text.contains("\\frac")));
        let svg = parse("project(math(\"t_90\"), target: svg)")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        assert!(matches!(&svg, Value::Text(text) if text.contains("<svg")));
        let omml = parse("project(math(\"a / b\"), target: omml)")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        assert!(matches!(&omml, Value::Text(text) if text.contains("<m:f>")));
        let openmath = parse("project(math(\"a / b\"), target: openmath)")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        assert!(
            matches!(&openmath, Value::Text(text) if text.contains("<OMS cd=\"arith1\" name=\"divide\"/>"))
        );
        let error = parse("math(\"(\")")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(error.code, "SG-Surface-001");
    }

    #[test]
    fn a_formula_node_projects_to_mathml() {
        let document =
            document_from("{\ntype: math.formula\nid: eq-1\nsurface: asciimath\n\nx = 1\n}\n");
        let context = Context::new(&document);
        let projected = parse("project(#eq-1, target: mathml)")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        assert!(
            matches!(&projected, Value::Text(text) if text.contains("<math")),
            "{projected:?}"
        );
    }

    #[test]
    fn unknown_units_are_sg_unresolved_004() {
        let document = document_from("");
        let context = Context::new(&document);
        let error = parse("5 blorps").unwrap().evaluate(&context).unwrap_err();
        assert_eq!(error.code, "SG-Unresolved-004");
        let error = parse("convert(2.5 µg, to: \"blorps\")")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(error.code, "SG-Unresolved-004");
    }

    #[test]
    fn the_specification_units_convert_by_dimension() {
        let document = document_from("");
        let context = Context::new(&document);
        let Value::Quantity(celsius) = parse("25 °C").unwrap().evaluate(&context).unwrap() else {
            panic!("a quantity");
        };
        assert_eq!(celsius.unit, "°C");
        let Value::Quantity(kelvin) = parse("convert(25 °C, to: \"K\")")
            .unwrap()
            .evaluate(&context)
            .unwrap()
        else {
            panic!("a quantity");
        };
        assert!((kelvin.number - 298.15).abs() < 1e-9, "{kelvin:?}");
        let Value::Quantity(gravity) = parse("9.80665 m/s²").unwrap().evaluate(&context).unwrap()
        else {
            panic!("a quantity");
        };
        assert_eq!(gravity.unit, "m/s²");
        let Value::Quantity(centimetres) = parse("convert(9.80665 m/s², to: \"cm/s²\")")
            .unwrap()
            .evaluate(&context)
            .unwrap()
        else {
            panic!("a quantity");
        };
        assert!(
            (centimetres.number - 980.665).abs() < 1e-9,
            "{centimetres:?}"
        );
        let Value::Quantity(percent) = parse("convert(100 mg/kg, to: \"%\")")
            .unwrap()
            .evaluate(&context)
            .unwrap()
        else {
            panic!("a quantity");
        };
        assert!((percent.number - 0.01).abs() < 1e-12, "{percent:?}");
        let Value::Quantity(sum) = parse("100 mg/kg + 50 mg/kg")
            .unwrap()
            .evaluate(&context)
            .unwrap()
        else {
            panic!("a quantity");
        };
        assert_eq!(sum.unit, "mg/kg");
        assert!((sum.number - 150.0).abs() < 1e-9);
    }

    #[test]
    fn a_bare_four_digit_year_is_a_date_at_year_precision() {
        let document = document_from("");
        let context = Context::new(&document);
        let value = |source: &str| parse(source).unwrap().evaluate(&context).unwrap();
        assert!(matches!(
            &value("2016"),
            Value::Temporal(temporal) if temporal.render() == "2016"
        ));
        assert_eq!(value("2016 == 2016"), Value::Boolean(true));
        assert_eq!(value("2016 == 2016-01-01"), Value::Boolean(false));
        assert_eq!(value("1 == 1 mm"), Value::Boolean(false));
        assert_eq!(value("2016 < 2017"), Value::Boolean(true));
        assert_eq!(value("2016-05 == 2016-05"), Value::Boolean(true));
        assert_eq!(value("2016-05 == 2016-05-01"), Value::Boolean(false));
        // A year stays a date in an interval and a range.
        assert_eq!(crate::eval::render_value(&value("2016/2017")), "2016/2017");
        let Value::List(years) = value("2016..2018") else {
            panic!("a date range is a list");
        };
        assert_eq!(
            years
                .iter()
                .map(render_trace_value)
                .collect::<Vec<String>>(),
            vec!["2016", "2017", "2018"]
        );
        // A four-digit number in arithmetic, a decimal or an exponent is a
        // number, and a unit after it makes a quantity.
        assert_eq!(value("2016 + 1"), Value::Number(2017.0));
        assert_eq!(value("2016.5"), Value::Number(2016.5));
        assert_eq!(value("2016e3"), Value::Number(2_016_000.0));
        let Value::Quantity(mass) = value("2016 µg") else {
            panic!("a quantity");
        };
        assert_eq!(mass.unit, "µg");
    }

    #[test]
    fn exponent_literals_and_quantity_products_and_quotients() {
        let document = document_from("");
        let context = Context::new(&document);
        let value = |source: &str| parse(source).unwrap().evaluate(&context).unwrap();
        let Value::Number(avogadro) = value("6.022e23") else {
            panic!("a number");
        };
        assert!((avogadro - 6.022e23).abs() / 6.022e23 < 1e-12);
        assert_eq!(value("1e2"), Value::Number(100.0));
        assert_eq!(value("2.5E-1"), Value::Number(0.25));
        let Value::Quantity(weighted) = value("6.022e2 µg") else {
            panic!("a quantity");
        };
        assert_eq!(weighted.number, 602.2);
        assert_eq!(weighted.significant_figures, Some(4));
        let Value::Quantity(area) = value("2 m * 3 m") else {
            panic!("a product of quantities is a quantity");
        };
        assert_eq!(area.unit, "m²");
        assert_eq!(area.number, 6.0);
        assert_eq!(area.significant_figures, Some(1));
        let Value::Quantity(rate) = value("10 m / 2 s") else {
            panic!("a quotient of quantities is a quantity");
        };
        assert_eq!(rate.unit, "m/s");
        assert_eq!(rate.number, 5.0);
        let Value::Quantity(product) = value("2 m * 3 kg") else {
            panic!("a product of different dimensions is a quantity");
        };
        assert_eq!(product.unit, "m·kg");
        assert_eq!(value("1 m / 100 cm"), Value::Number(1.0));
        let Value::Quantity(uncertain) = value("2.5 ± 0.1 µg * 2.0 ± 0.2 µg") else {
            panic!("a product with uncertainty is a quantity");
        };
        assert_eq!(uncertain.unit, "µg²");
        assert!((uncertain.number - 5.0).abs() < 1e-12);
        assert!((uncertain.uncertainty.unwrap() - 0.7).abs() < 1e-12);
        let error = parse("5 blorps * 2 m")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(error.code, "SG-Unresolved-004");
    }

    #[test]
    fn explicit_conversions_and_rounding() {
        let document = document_from("");
        let context = Context::new(&document);
        let value = |source: &str| parse(source).unwrap().evaluate(&context).unwrap();
        assert_eq!(value("number(\"42\")"), Value::Number(42.0));
        assert_eq!(value("number(\" 3.5 \")"), Value::Number(3.5));
        assert_eq!(value("number(\"1e3\")"), Value::Number(1000.0));
        assert_eq!(value("number(7)"), Value::Number(7.0));
        assert_eq!(value("string(17301)"), Value::Text("17301".to_string()));
        assert_eq!(value("string(2.5)"), Value::Text("2.5".to_string()));
        assert_eq!(value("string(true)"), Value::Text("true".to_string()));
        assert_eq!(
            crate::eval::render_value(&value("date(\"2016-05-01\")")),
            "2016-05-01"
        );
        assert_eq!(value("round(3.14159)"), Value::Number(3.0));
        let Value::Number(rounded) = value("round(1.23456, digits: 3)") else {
            panic!("round yields a number");
        };
        assert!((rounded - 1.235).abs() < 1e-12);
        let Value::Number(scaled) = value("round(1234, digits: -2)") else {
            panic!("round yields a number");
        };
        assert!((scaled - 1200.0).abs() < 1e-9);
        let error = parse("number(\"forty-two\")")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(error.code, "SG-Eval-005");
        let error = parse("date(\"not a date\")")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(error.code, "SG-Eval-005");
    }

    #[test]
    fn formula_surfaces_parse_render_and_project() {
        let document = document_from("");
        let context = Context::new(&document);
        let value = |source: &str| parse(source).unwrap().evaluate(&context).unwrap();
        let ascii = value("math(\"a / b\")");
        assert_eq!(value("math(\"a/b\", surface: \"umath\")"), ascii);
        assert_eq!(
            value("math(\"<m:oMath><m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:oMath>\", surface: \"omml\")"),
            ascii
        );
        assert_eq!(
            value("math(\"<OMOBJ><OMA><OMS cd=\\\"arith1\\\" name=\\\"divide\\\"/><OMV name=\\\"a\\\"/><OMV name=\\\"b\\\"/></OMA></OMOBJ>\", surface: \"openmath\")"),
            ascii
        );
        let Value::Text(omml) = value("project(math(\"a / b\"), target: omml)") else {
            panic!("an OMML projection is text");
        };
        assert!(omml.starts_with("<m:oMath"), "{omml}");
        assert!(omml.contains("<m:f>"), "{omml}");
        let Value::Text(openmath) = value("project(math(\"a / b\"), target: openmath)") else {
            panic!("an OpenMath projection is text");
        };
        assert!(openmath.contains("<OMOBJ"), "{openmath}");
        assert!(openmath.contains("divide"), "{openmath}");
        let Value::Text(umath) = value("project(math(\"a / b\"), target: umath)") else {
            panic!("a UnicodeMath projection is text");
        };
        assert!(umath.contains("a / b"), "{umath}");
        assert_eq!(
            value("project(math(\"a / b\"), target: umath)"),
            value("project(math(\"a / b\"), target: asciimath)")
        );
        let error = parse("math(\"<m:oMath>\", surface: \"omml\")")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(error.code, "SG-Surface-001");
        let error = parse("math(\"x\", surface: \"nosuch\")")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(error.code, "SG-Unresolved-008");
    }

    #[test]
    fn a_formula_node_in_another_surface_projects_to_omml() {
        let document = document_from("{\ntype: math.formula\nid: eq-1\nsurface: umath\n\na/b\n}\n");
        let context = Context::new(&document);
        let projected = parse("project(#eq-1, target: omml)")
            .unwrap()
            .evaluate(&context)
            .unwrap();
        assert!(
            matches!(&projected, Value::Text(text) if text.contains("<m:f>")),
            "{projected:?}"
        );
    }

    #[test]
    fn a_declared_version_scheme_parses_and_orders_versions() {
        let document = document_from(
            "{\ntype: version.scheme\nid: release\npattern: \"major.minor.patch\"\norder: [minor, major, patch]\n}\n",
        );
        let context = Context::new(&document);
        let value = |source: &str| parse(source).unwrap().evaluate(&context).unwrap();
        assert_eq!(
            value(
                "version(\"1.2.3\", scheme: \"release\") < version(\"1.5.0\", scheme: \"release\")"
            ),
            Value::Boolean(true)
        );
        // `minor` compares before `major`, as the declared order says.
        assert_eq!(
            value(
                "version(\"2.0.0\", scheme: \"release\") < version(\"1.9.0\", scheme: \"release\")"
            ),
            Value::Boolean(true)
        );
        assert_eq!(
            value("version(\"1.2.3\", scheme: \"release\") == version(\"1.2.3\", scheme: \"release\")"),
            Value::Boolean(true)
        );
        let invalid = parse("version(\"1.2\", scheme: \"release\")")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(invalid.code, "SG-Type-005");
        let unknown = parse("version(\"1.2.3\", scheme: \"nosuch\")")
            .unwrap()
            .evaluate(&context)
            .unwrap_err();
        assert_eq!(unknown.code, "SG-Unresolved-005");
        assert!(unknown.message.contains("release"), "{}", unknown.message);
        assert!(unknown.message.contains("semver"), "{}", unknown.message);
    }
}
