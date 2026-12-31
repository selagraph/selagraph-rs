//! Incremental evaluation (Core II, *Incremental and streaming evaluation*).
//!
//! Evaluation is a pure function of the document, its loaded models, its
//! declared inputs and its options, so the evaluation of a node can be cached
//! under the tuple of its inputs:
//!
//! ```text
//! key: (document, modules, inputs, options, path)
//! ```
//!
//! - `document` is the node as written: the fingerprint of its source subtree,
//!   source spans included;
//! - `modules` is the loaded vocabulary: the fingerprint of the document's
//!   vocabulary;
//! - `inputs` is every document input outside the node the evaluation read —
//!   the `let` bindings, rules and templates it named, the nodes its
//!   references resolved to, and whether it read the document root, its
//!   sections, its modules, its types, a model description or its place in
//!   the document — each with the fingerprint of the value it read;
//! - `options` is the limits in force and the rule/template recursion depth;
//! - `path` is the node's location, diagnostic path and effective locale.
//!
//! A change of any element of the tuple invalidates the node. An
//! [`IncrementalEvaluator`] keeps the cached evaluations of the nodes of the
//! document graph between evaluations. On a later evaluation it re-evaluates
//! only the nodes whose input tuple changed and the nodes that depend on them
//! (through `let` bindings, rules, templates, references or the document
//! globals): an unchanged node is served from the cache together with its
//! diagnostics, its budget usage and the inputs its own descendants read, so
//! the result is exactly the result of [`super::evaluate_with_limits`] —
//! same graph, same values, same diagnostics, same order.
//!
//! The evaluator is conservative where a value may be observed: a node that
//! reads the document root, its sections, the available types or its
//! back-references depends on the whole document (or the whole collection it
//! reads) and is invalidated by an edit anywhere in it; a node that reads a
//! `let` binding depends on the value of that binding; a node that cites
//! `#id` depends on the node the reference resolves to and its location.
//! Nodes that depend on nothing but their own source are re-evaluated only
//! when their own source changes.
//!
//! Evaluation budgets are preserved exactly: a cached node records the steps,
//! iterations and produced values its evaluation consumed, and on reuse that
//! usage is replayed into the shared budget counters. Where the replayed
//! usage would exceed a budget, or where the cached evaluation itself ended
//! on a budget diagnostic, the node is re-evaluated so the diagnostic and its
//! position are the diagnostic and position of a full evaluation.
//!
//! ```no_run
//! use selagraph::core::Document;
//! use selagraph::eval::IncrementalEvaluator;
//!
//! fn preview(document: &Document, edited: &Document) {
//!     let mut evaluator = IncrementalEvaluator::new();
//!     let first = evaluator.evaluate(document);
//!     let second = evaluator.evaluate(edited);
//!     if second.stats.reevaluated == 0 {
//!         // no node of the edit depends on anything that changed
//!     }
//! }
//! ```

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use super::expr::{self, Context, Limits, Usage};
use super::templates::Template;
use crate::core::{Diagnostic, Document, Node, Value};

/// The handle of one incremental evaluation run, shared by the contexts of
/// its nodes.
pub(crate) type RunRef = Rc<RefCell<Run>>;

/// A 64-bit fingerprint of an evaluation input.
type Fingerprint = u64;

/// The counters of an incremental evaluation.
///
/// The counters count cache units: the nodes of the graph a `for`, `repeat`,
/// `if`, `rule`, `template` or `view` body declares are evaluated in place
/// and are not cached as nodes of their own. Each `let` binding is one unit
/// too. A reused node counts every cache unit of the reused subtree as a
/// hit, so `hits + misses + reevaluated` is the number of cache units the
/// evaluation reached.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IncrementalStats {
    /// Nodes whose cached evaluation was reused — every node of a reused
    /// subtree counts as one hit.
    pub hits: u64,
    /// Nodes evaluated for which the cache held no entry.
    pub misses: u64,
    /// Nodes evaluated for which the cache held an entry whose input tuple
    /// changed — the edited node, a node depending on a changed `let`, rule,
    /// template, reference or module, or every node when the options change.
    pub reevaluated: u64,
    /// Cached entries discarded because their node (or `let` binding) left
    /// the document.
    pub invalidated: u64,
}

impl IncrementalStats {
    fn add(&mut self, other: IncrementalStats) {
        self.hits += other.hits;
        self.misses += other.misses;
        self.reevaluated += other.reevaluated;
        self.invalidated += other.invalidated;
    }
}

/// The result and the counters of one incremental evaluation.
#[derive(Debug, Clone, PartialEq)]
pub struct Evaluation {
    /// The evaluated document or the diagnostics of the evaluation: exactly
    /// the result of [`super::evaluate`] (or [`super::evaluate_with_limits`]).
    pub result: Result<Document, Vec<Diagnostic>>,
    /// The counters of this evaluation (not cumulative).
    pub stats: IncrementalStats,
}

impl Evaluation {
    /// The evaluated document or the diagnostics of the evaluation.
    pub fn into_result(self) -> Result<Document, Vec<Diagnostic>> {
        self.result
    }

    /// Whether the evaluation succeeded.
    pub fn is_ok(&self) -> bool {
        self.result.is_ok()
    }

    /// Whether the evaluation reported diagnostics.
    pub fn is_err(&self) -> bool {
        self.result.is_err()
    }
}

/// An evaluator that caches the evaluation of every node of the document
/// graph and re-evaluates only what a change invalidates (Core II,
/// *Incremental and streaming evaluation*).
///
/// [`IncrementalEvaluator::evaluate`] returns the same result as
/// [`super::evaluate`]; [`IncrementalEvaluator::stats`] reports the counters
/// accumulated over the evaluations it served.
///
/// A document passed to the evaluator is the parsed document (not an
/// evaluated one): the cache key of each node is the fingerprint of the
/// node as written.
#[derive(Debug, Clone, Default)]
pub struct IncrementalEvaluator {
    cache: Cache,
    total: IncrementalStats,
}

impl IncrementalEvaluator {
    /// An evaluator with an empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Evaluate a document over its own graph, reusing the cached evaluation
    /// of every node whose input tuple is unchanged.
    ///
    /// The result is exactly the result of [`super::evaluate`]; the evaluation
    /// is bounded by the document's own `limits { … }` over
    /// [`Limits::default`].
    pub fn evaluate(&mut self, document: &Document) -> Evaluation {
        self.evaluate_with_limits(document, &Limits::default())
    }

    /// Evaluate a document with explicit budgets, reusing the cached
    /// evaluation of every node whose input tuple is unchanged.
    ///
    /// The result is exactly the result of [`super::evaluate_with_limits`].
    /// A change of `limits` is a change of the options element of every
    /// node's key, so every node is re-evaluated under the new budget.
    pub fn evaluate_with_limits(&mut self, document: &Document, limits: &Limits) -> Evaluation {
        let cache = std::mem::take(&mut self.cache);
        let run = Rc::new(RefCell::new(Run::new(cache)));
        let result = super::evaluate_incrementally(document, limits, &run);
        let mut run = match Rc::try_unwrap(run) {
            Ok(cell) => cell.into_inner(),
            Err(shared) => std::mem::take(&mut *shared.borrow_mut()),
        };
        let stats = run.finish();
        self.cache = run.take_cache();
        self.total.add(stats);
        Evaluation { result, stats }
    }

    /// The counters accumulated over every evaluation this evaluator served.
    pub fn stats(&self) -> IncrementalStats {
        self.total
    }

    /// The number of nodes whose evaluation is cached.
    pub fn cached_nodes(&self) -> usize {
        self.cache.nodes.len()
    }

    /// Whether the cache holds no node evaluation.
    pub fn is_empty(&self) -> bool {
        self.cache.nodes.is_empty() && self.cache.lets.is_empty()
    }

    /// Drop the cached evaluations and reset the counters.
    pub fn reset(&mut self) {
        self.cache = Cache::default();
        self.total = IncrementalStats::default();
    }
}

/// The cache the evaluator keeps between evaluations.
#[derive(Debug, Clone, Default)]
struct Cache {
    nodes: BTreeMap<String, NodeEntry>,
    lets: BTreeMap<String, LetEntry>,
    generation: u64,
}

/// The kind of a document input an evaluation read, for the cache key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Dependency {
    /// A `let` binding, by name.
    Binding(String),
    /// A rule declaration, by name.
    Rule(String),
    /// A template declaration, by name.
    Template(String),
    /// A reference `#id`, resolved to the node carrying the identifier.
    Reference(String),
    /// The parent node in scope.
    Parent,
    /// The document root (`root`, `doc`).
    Root,
    /// The whole document: a node's place in it (`this.path` of another
    /// node), its back-references, a path computed for a predicate.
    Document,
    /// The sections of the document.
    Sections,
    /// The loaded modules (`modules.loaded`).
    Modules,
    /// The available types (`types.available`).
    Types,
    /// A model description (`model.describe(<type>)`).
    Describe(String),
}

/// The evaluation options element of the cache key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Options {
    limits: Limits,
    depth: usize,
}

/// The path element of the cache key: the node's location, its diagnostic
/// path and the locale in scope for it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Site {
    location: String,
    path: String,
    locale: String,
}

/// The cache key of a node: the tuple of its evaluation inputs (Core II,
/// *Incremental and streaming evaluation*).
#[derive(Debug, Clone, PartialEq, Eq)]
struct NodeKey {
    /// The node as written: the fingerprint of its source subtree.
    document: Fingerprint,
    /// The loaded modules: the fingerprint of the vocabulary.
    modules: Fingerprint,
    /// The document inputs the evaluation read.
    inputs: BTreeMap<Dependency, Fingerprint>,
    /// The limits in force and the recursion depth.
    options: Options,
    /// The node's location, diagnostic path and effective locale.
    path: Site,
}

/// The cached evaluation of one node.
#[derive(Debug, Clone)]
struct NodeEntry {
    key: NodeKey,
    evaluated: Node,
    diagnostics: Vec<Diagnostic>,
    usage: Usage,
    /// The number of cacheable nodes of the raw subtree, for hit accounting.
    subtree: u64,
    /// Whether the evaluation ended on a budget diagnostic: such an entry is
    /// never replayed, it is re-evaluated so the diagnostic is exact.
    budget_error: bool,
    generation: u64,
}

/// The cached evaluation of one `let` binding.
#[derive(Debug, Clone)]
struct LetEntry {
    key: NodeKey,
    value: Result<Value, Diagnostic>,
    usage: Usage,
    budget_error: bool,
}

/// The raw inputs of a node: the fingerprint of its source subtree and the
/// number of cacheable nodes it holds.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RawNode {
    fingerprint: Fingerprint,
    subtree: u64,
}

/// The decision of the cache for one node.
pub(crate) enum NodeLookup {
    /// The node was unchanged: its cached evaluation replaces the node.
    Reuse {
        node: Box<Node>,
        diagnostics: Vec<Diagnostic>,
        usage: Usage,
    },
    /// The node must be evaluated.
    Evaluate,
}

/// The decision of the cache for one `let` binding.
pub(crate) enum LetLookup {
    /// The binding was unchanged: its cached value is reused.
    Reuse {
        value: Box<Result<Value, Diagnostic>>,
        usage: Usage,
    },
    /// The binding must be evaluated.
    Evaluate,
}

/// One frame of the dependency recorder: the inputs read while evaluating
/// one node, or one dynamic body (a loop iteration, a rule or template body)
/// inside it.
#[derive(Debug, Clone, Default)]
struct Frame {
    /// Whether the frame is a cacheable node: a dynamic frame's
    /// context-local inputs derive from the enclosing node.
    cacheable: bool,
    deps: BTreeMap<Dependency, Fingerprint>,
}

/// The state of one incremental evaluation run.
#[derive(Debug, Default)]
pub(crate) struct Run {
    cache: Cache,
    generation: u64,
    frames: Vec<Frame>,
    /// The `let` bindings in scope once the bindings were evaluated.
    base: BTreeMap<String, Value>,
    base_ready: bool,
    /// The names of the document's `let` bindings.
    base_names: BTreeSet<String>,
    /// The locations of the document's `let` bindings.
    let_locations: BTreeSet<String>,
    aborted: bool,
    stats: IncrementalStats,
    /// The fingerprint of the raw node at each location, computed once.
    raw: BTreeMap<String, Fingerprint>,
    /// The fingerprints of global inputs, computed once per run.
    resolved: BTreeMap<Dependency, Fingerprint>,
    modules: Option<Fingerprint>,
}

impl Run {
    fn new(mut cache: Cache) -> Self {
        let generation = cache.generation + 1;
        cache.generation = generation;
        Run {
            cache,
            generation,
            ..Run::default()
        }
    }

    fn take_cache(&mut self) -> Cache {
        std::mem::take(&mut self.cache)
    }

    /// Record the `let` bindings of the document and their locations.
    pub(crate) fn begin(&mut self, locations: BTreeSet<String>, names: BTreeSet<String>) {
        self.let_locations = locations;
        self.base_names = names;
    }

    /// Record the evaluated `let` bindings: the document inputs of nodes.
    pub(crate) fn set_base(&mut self, bindings: BTreeMap<String, Value>) {
        self.base = bindings;
        self.base_ready = true;
    }

    /// Mark the run as aborted by a failing `let` binding: the cached nodes
    /// are not invalidated by an abort.
    pub(crate) fn abort(&mut self) {
        self.aborted = true;
    }

    /// Push the dependency frame of a node being evaluated.
    pub(crate) fn push_frame(&mut self, cacheable: bool) {
        self.frames.push(Frame {
            cacheable,
            deps: BTreeMap::new(),
        });
    }

    /// Pop the innermost frame and merge its dependencies into the frame
    /// enclosing it.
    fn pop_frame(&mut self) -> BTreeMap<Dependency, Fingerprint> {
        let frame = self.frames.pop().unwrap_or_default();
        if let Some(parent) = self.frames.last_mut() {
            parent
                .deps
                .extend(frame.deps.iter().map(|(key, value)| (key.clone(), *value)));
        }
        frame.deps
    }

    /// Merge the dependencies of a reused node into the frame being built.
    fn merge(&mut self, deps: &BTreeMap<Dependency, Fingerprint>) {
        if let Some(parent) = self.frames.last_mut() {
            parent
                .deps
                .extend(deps.iter().map(|(k, v)| (k.clone(), *v)));
        }
    }

    /// The raw inputs of a node: the fingerprint of its source subtree and
    /// the number of cacheable nodes it holds.
    pub(crate) fn node_inputs(&mut self, node: &Node, location: &str) -> RawNode {
        RawNode {
            fingerprint: self.node_fingerprint(node, Some(location)),
            subtree: node_subtree(node),
        }
    }

    /// Look up the cached evaluation of a node under the tuple of its inputs:
    /// reuse it where every element of the tuple is unchanged, otherwise
    /// evaluate the node.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn lookup_node(
        &mut self,
        location: Option<&str>,
        path: &str,
        node: &Node,
        raw: &Option<RawNode>,
        context: &Context<'_>,
        parent: Option<&Value>,
    ) -> NodeLookup {
        let (Some(location), Some(raw)) = (location, raw) else {
            return NodeLookup::Evaluate;
        };
        let Some(entry) = self.cache.nodes.get(location) else {
            self.stats.misses += 1;
            return NodeLookup::Evaluate;
        };
        let key = entry.key.clone();
        let usage = entry.usage.clone();
        let subtree = entry.subtree;
        let budget_error = entry.budget_error;
        let locale = node
            .locale
            .clone()
            .unwrap_or_else(|| context.locale.clone());
        let options = Options {
            limits: context.limits,
            depth: context.depth,
        };
        let unchanged = key.document == raw.fingerprint
            && key.options == options
            && key.path.location == location
            && key.path.path == path
            && key.path.locale == locale
            && key.modules == self.modules_fingerprint(context.document);
        if !unchanged || budget_error || !self.dependencies_unchanged(&key, context, parent) {
            self.stats.reevaluated += 1;
            return NodeLookup::Evaluate;
        }
        // The replayed usage must not cross a budget or the diagnostic would
        // be produced inside the node; a zero delta never crosses.
        let current = context.usage.borrow();
        let fits = (usage.steps == 0 || current.steps + usage.steps <= context.limits.steps)
            && (usage.iterations == 0
                || current.iterations + usage.iterations <= context.limits.iterations)
            && (usage.output == 0 || current.output + usage.output <= context.limits.output);
        drop(current);
        if !fits {
            // The replayed usage would cross a budget: regenerate the exact
            // diagnostic by evaluating the node.
            self.stats.reevaluated += 1;
            return NodeLookup::Evaluate;
        }
        let (evaluated, diagnostics) = match self.cache.nodes.get(location) {
            Some(entry) => (entry.evaluated.clone(), entry.diagnostics.clone()),
            None => unreachable!("the entry was present"),
        };
        self.stats.hits += subtree;
        self.mark_subtree(location);
        self.merge(&key.inputs);
        NodeLookup::Reuse {
            node: Box::new(evaluated),
            diagnostics,
            usage,
        }
    }

    /// Store the evaluation of a node under the tuple of its inputs.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn store_node(
        &mut self,
        location: Option<&str>,
        path: &str,
        raw: Option<RawNode>,
        node: &Node,
        context: &Context<'_>,
        diagnostics: &[Diagnostic],
        usage: Usage,
    ) {
        let deps = self.pop_frame();
        let (Some(location), Some(raw)) = (location, raw) else {
            return;
        };
        let locale = node
            .locale
            .clone()
            .unwrap_or_else(|| context.locale.clone());
        let key = NodeKey {
            document: raw.fingerprint,
            modules: self.modules_fingerprint(context.document),
            inputs: deps,
            options: Options {
                limits: context.limits,
                depth: context.depth,
            },
            path: Site {
                location: location.to_string(),
                path: path.to_string(),
                locale,
            },
        };
        let budget_error = diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Eval-001");
        self.cache.nodes.insert(
            location.to_string(),
            NodeEntry {
                key,
                evaluated: node.clone(),
                diagnostics: diagnostics.to_vec(),
                usage,
                subtree: raw.subtree,
                budget_error,
                generation: self.generation,
            },
        );
    }

    /// Look up the cached value of a `let` binding.
    pub(crate) fn lookup_let(
        &mut self,
        location: &str,
        path: &str,
        binding: &Node,
        context: &Context<'_>,
    ) -> LetLookup {
        let raw = self.node_fingerprint(binding, Some(location));
        let Some(entry) = self.cache.lets.get(location) else {
            self.stats.misses += 1;
            return LetLookup::Evaluate;
        };
        let key = entry.key.clone();
        let usage = entry.usage.clone();
        let budget_error = entry.budget_error;
        let options = Options {
            limits: context.limits,
            depth: context.depth,
        };
        let unchanged = key.document == raw
            && key.options == options
            && key.path.location == location
            && key.path.path == path
            && key.path.locale == context.locale
            && key.modules == self.modules_fingerprint(context.document);
        if !unchanged
            || budget_error
            || !self.dependencies_unchanged(&key, context, context.parent.as_ref())
        {
            self.stats.reevaluated += 1;
            return LetLookup::Evaluate;
        }
        // The replayed usage must not cross a budget or the diagnostic would
        // be produced inside the binding; a zero delta never crosses.
        let current = context.usage.borrow();
        let fits = (usage.steps == 0 || current.steps + usage.steps <= context.limits.steps)
            && (usage.iterations == 0
                || current.iterations + usage.iterations <= context.limits.iterations)
            && (usage.output == 0 || current.output + usage.output <= context.limits.output);
        drop(current);
        if !fits {
            self.stats.reevaluated += 1;
            return LetLookup::Evaluate;
        }
        let value = match self.cache.lets.get(location) {
            Some(entry) => entry.value.clone(),
            None => unreachable!("the entry was present"),
        };
        self.stats.hits += 1;
        LetLookup::Reuse {
            value: Box::new(value),
            usage,
        }
    }

    /// Store the evaluation of a `let` binding.
    pub(crate) fn store_let(
        &mut self,
        location: &str,
        path: &str,
        binding: &Node,
        context: &Context<'_>,
        result: &Result<Value, Diagnostic>,
        usage: Usage,
    ) {
        let deps = self.pop_frame();
        let raw = self.node_fingerprint(binding, Some(location));
        let key = NodeKey {
            document: raw,
            modules: self.modules_fingerprint(context.document),
            inputs: deps,
            options: Options {
                limits: context.limits,
                depth: context.depth,
            },
            path: Site {
                location: location.to_string(),
                path: path.to_string(),
                locale: context.locale.clone(),
            },
        };
        let budget_error = matches!(result, Err(diagnostic) if diagnostic.code == "SG-Eval-001");
        self.cache.lets.insert(
            location.to_string(),
            LetEntry {
                key,
                value: result.clone(),
                usage,
                budget_error,
            },
        );
    }

    /// Whether every dependency recorded in `key` still resolves to the
    /// fingerprint it was recorded with.
    fn dependencies_unchanged(
        &mut self,
        key: &NodeKey,
        context: &Context<'_>,
        parent: Option<&Value>,
    ) -> bool {
        for (dependency, recorded) in &key.inputs {
            if self.resolve(context, dependency, parent) != *recorded {
                return false;
            }
        }
        true
    }

    /// Resolve a dependency to its current fingerprint. `parent` is the node
    /// in the `parent` position of the node being evaluated (the context
    /// passed to a lookup is the enclosing node's).
    fn resolve(
        &mut self,
        context: &Context<'_>,
        dependency: &Dependency,
        parent: Option<&Value>,
    ) -> Fingerprint {
        match dependency {
            Dependency::Binding(name) => {
                let bindings = if self.base_ready {
                    &self.base
                } else {
                    &context.bindings
                };
                bindings
                    .get(name)
                    .map(fingerprint_value_direct)
                    .unwrap_or_else(absent_fingerprint)
            }
            Dependency::Parent => parent
                .map(fingerprint_value_direct)
                .unwrap_or_else(absent_fingerprint),
            _ => {
                if let Some(fingerprint) = self.resolved.get(dependency) {
                    return *fingerprint;
                }
                let fingerprint = match dependency {
                    Dependency::Rule(name) => context
                        .rules
                        .get(name)
                        .map(|node| {
                            digest(|h| {
                                h.write_u8(20);
                                format!("{node:?}").hash(h);
                            })
                        })
                        .unwrap_or_else(absent_fingerprint),
                    Dependency::Template(name) => context
                        .templates
                        .template(name)
                        .map(fingerprint_template)
                        .unwrap_or_else(absent_fingerprint),
                    Dependency::Reference(id) => self.reference_fingerprint(context.document, id),
                    Dependency::Root | Dependency::Document => {
                        self.root_fingerprint(context.document)
                    }
                    Dependency::Sections => {
                        fingerprint_value_direct(&expr::sections_of(context.document))
                    }
                    Dependency::Modules => {
                        fingerprint_value_direct(&expr::modules_value(context.document))
                    }
                    Dependency::Types => {
                        fingerprint_value_direct(&expr::types_value(context.document))
                    }
                    Dependency::Describe(type_value) => {
                        fingerprint_value_direct(&super::describe(context.document, type_value))
                    }
                    Dependency::Binding(_) | Dependency::Parent => unreachable!("handled above"),
                };
                self.resolved.insert(dependency.clone(), fingerprint);
                fingerprint
            }
        }
    }

    /// The fingerprint of the loaded vocabulary: the `modules` element of the
    /// cache key.
    fn modules_fingerprint(&mut self, document: &Document) -> Fingerprint {
        if let Some(fingerprint) = self.modules {
            return fingerprint;
        }
        let fingerprint = digest(|h| {
            h.write_u8(30);
            format!("{:?}", document.vocabulary).hash(h);
        });
        self.modules = Some(fingerprint);
        fingerprint
    }

    /// The fingerprint of the document root: the `document` fingerprint of
    /// inputs that read the whole graph.
    fn root_fingerprint(&mut self, document: &Document) -> Fingerprint {
        self.node_fingerprint(&document.root, Some("document"))
    }

    /// The fingerprint of the node a reference `#id` resolves to — its
    /// location and its source subtree — or the absent marker.
    fn reference_fingerprint(&mut self, document: &Document, id: &str) -> Fingerprint {
        let found = self.find_reference(&document.root, "document", id);
        match found {
            Some((location, node_fingerprint)) => digest(|h| {
                h.write_u8(40);
                location.hash(h);
                node_fingerprint.hash(h);
            }),
            None => absent_fingerprint(),
        }
    }

    /// Find the node carrying the identifier `id`, in the order references
    /// resolve (`find_node_by_id`): the node itself, then its content, then
    /// its slots.
    fn find_reference(
        &mut self,
        node: &Node,
        location: &str,
        id: &str,
    ) -> Option<(String, Fingerprint)> {
        if node.id.as_deref() == Some(id) {
            return Some((
                location.to_string(),
                self.node_fingerprint(node, Some(location)),
            ));
        }
        for (index, value) in node.content.iter().enumerate() {
            let child = format!("{location}/content:{index}");
            if let Some(found) = self.find_reference_in_value(value, &child, id) {
                return Some(found);
            }
        }
        for (key, value) in &node.slots {
            let child = format!("{location}/slot:{key}");
            if let Some(found) = self.find_reference_in_value(value, &child, id) {
                return Some(found);
            }
        }
        None
    }

    fn find_reference_in_value(
        &mut self,
        value: &Value,
        location: &str,
        id: &str,
    ) -> Option<(String, Fingerprint)> {
        match value {
            Value::Node(node) => self.find_reference(node, location, id),
            Value::List(items) => {
                for (index, item) in items.iter().enumerate() {
                    let child = format!("{location}[{index}]");
                    if let Some(found) = self.find_reference_in_value(item, &child, id) {
                        return Some(found);
                    }
                }
                None
            }
            Value::Map(map) => {
                for (key, item) in map {
                    let child = format!("{location}.{key}");
                    if let Some(found) = self.find_reference_in_value(item, &child, id) {
                        return Some(found);
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// Mark the reused entry and every cached descendant as seen in this
    /// generation.
    fn mark_subtree(&mut self, location: &str) {
        let generation = self.generation;
        if let Some(entry) = self.cache.nodes.get_mut(location) {
            entry.generation = generation;
        }
        let descendants: Vec<String> = self
            .cache
            .nodes
            .range(location.to_string()..)
            .take_while(|(key, _)| key.starts_with(location))
            .filter(|(key, _)| {
                key.len() > location.len()
                    && matches!(key.as_bytes()[location.len()], b'/' | b'[' | b'.')
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in descendants {
            if let Some(entry) = self.cache.nodes.get_mut(&key) {
                entry.generation = generation;
            }
        }
    }

    /// The fingerprint of the raw subtree of `node`. Where `location` is
    /// known, the fingerprint is memoized for the run.
    fn node_fingerprint(&mut self, node: &Node, location: Option<&str>) -> Fingerprint {
        if let Some(location) = location {
            if let Some(fingerprint) = self.raw.get(location) {
                return *fingerprint;
            }
        }
        let mut h = DefaultHasher::new();
        h.write_u8(12);
        node.type_value.hash(&mut h);
        node.id.hash(&mut h);
        node.locale.hash(&mut h);
        hash_span_opt(node.span, &mut h);
        hash_span_opt(node.type_span, &mut h);
        h.write_usize(node.slot_spans.len());
        for (key, span) in &node.slot_spans {
            key.hash(&mut h);
            hash_span(*span, &mut h);
        }
        h.write_usize(node.content_spans.len());
        for span in &node.content_spans {
            hash_span_opt(*span, &mut h);
        }
        h.write_usize(node.slots.len());
        for (key, value) in &node.slots {
            key.hash(&mut h);
            let child = location.map(|location| format!("{location}/slot:{key}"));
            self.value_fingerprint(value, child.as_deref()).hash(&mut h);
        }
        h.write_usize(node.content.len());
        for (index, value) in node.content.iter().enumerate() {
            let child = location.map(|location| format!("{location}/content:{index}"));
            self.value_fingerprint(value, child.as_deref()).hash(&mut h);
        }
        let fingerprint = h.finish();
        if let Some(location) = location {
            self.raw.insert(location.to_string(), fingerprint);
        }
        fingerprint
    }

    fn value_fingerprint(&mut self, value: &Value, location: Option<&str>) -> Fingerprint {
        match value {
            Value::Node(node) => self.node_fingerprint(node, location),
            Value::List(items) => {
                let mut h = DefaultHasher::new();
                h.write_u8(7);
                for (index, item) in items.iter().enumerate() {
                    let child = location.map(|location| format!("{location}[{index}]"));
                    self.value_fingerprint(item, child.as_deref()).hash(&mut h);
                }
                h.finish()
            }
            Value::Map(map) => {
                let mut h = DefaultHasher::new();
                h.write_u8(8);
                for (key, item) in map {
                    key.hash(&mut h);
                    let child = location.map(|location| format!("{location}.{key}"));
                    self.value_fingerprint(item, child.as_deref()).hash(&mut h);
                }
                h.finish()
            }
            other => digest(|h| hash_value(other, h)),
        }
    }

    /// Finish the run: prune the entries whose node (or `let` binding) left
    /// the document, and return the counters of this evaluation.
    fn finish(&mut self) -> IncrementalStats {
        if !self.aborted {
            let generation = self.generation;
            let before = self.cache.nodes.len();
            self.cache
                .nodes
                .retain(|_, entry| entry.generation == generation);
            self.stats.invalidated += (before - self.cache.nodes.len()) as u64;
            let locations = self.let_locations.clone();
            let before = self.cache.lets.len();
            self.cache
                .lets
                .retain(|location, _| locations.contains(location));
            self.stats.invalidated += (before - self.cache.lets.len()) as u64;
        }
        self.stats
    }
}

/// Record that the evaluation read `dependency`, with the resolved value
/// where the caller computed it. A plain evaluation records nothing; a
/// dependency read in a dynamic frame that names a loop variable or a
/// template parameter is internal to the node being evaluated, and a
/// `parent` read there derives from the enclosing node.
pub(crate) fn record(
    context: &Context<'_>,
    incremental: &RunRef,
    dependency: Dependency,
    value: Option<&Value>,
) {
    let mut run = incremental.borrow_mut();
    let Some(frame) = run.frames.last() else {
        return;
    };
    let cacheable = frame.cacheable;
    if let Dependency::Binding(name) = &dependency {
        if !run.base_names.contains(name) {
            // A loop variable, a template parameter or a lambda parameter:
            // its value derives from the expressions evaluated in this node.
            return;
        }
    }
    if !cacheable && matches!(dependency, Dependency::Parent) {
        // The parent of a node evaluated in a rule, template or loop body is
        // a raw node of the enclosing node, or the value the body was called
        // with, whose own dependency is already recorded.
        return;
    }
    let fingerprint = match value {
        Some(value) => fingerprint_value_direct(value),
        None => run.resolve(context, &dependency, context.parent.as_ref()),
    };
    if let Some(frame) = run.frames.last_mut() {
        frame.deps.insert(dependency, fingerprint);
    }
}

/// The number of cacheable nodes of a raw subtree: the node, its slot nodes
/// and its content nodes, not descending into the body of a control node
/// (`for`, `repeat`, `if`, `rule`) or into a `template` or `view`.
fn node_subtree(node: &Node) -> u64 {
    if matches!(node.type_value.as_str(), "template" | "view") {
        return 0;
    }
    let mut total = 1;
    for value in node.slots.values() {
        total += value_subtree(value, false);
    }
    for value in &node.content {
        total += value_subtree(value, true);
    }
    total
}

fn value_subtree(value: &Value, content: bool) -> u64 {
    match value {
        Value::Node(node) => {
            if content && matches!(node.type_value.as_str(), "for" | "repeat" | "if" | "rule") {
                0
            } else {
                node_subtree(node)
            }
        }
        Value::List(items) => items.iter().map(|item| value_subtree(item, content)).sum(),
        Value::Map(map) => map.values().map(|item| value_subtree(item, content)).sum(),
        _ => 0,
    }
}

fn digest(write: impl FnOnce(&mut DefaultHasher)) -> Fingerprint {
    let mut h = DefaultHasher::new();
    write(&mut h);
    h.finish()
}

fn absent_fingerprint() -> Fingerprint {
    digest(|h| h.write_u8(0))
}

fn hash_span_opt(span: Option<crate::core::Span>, h: &mut DefaultHasher) {
    match span {
        Some(span) => {
            h.write_u8(1);
            hash_span(span, h);
        }
        None => h.write_u8(0),
    }
}

fn hash_span(span: crate::core::Span, h: &mut DefaultHasher) {
    h.write_usize(span.start);
    h.write_usize(span.end);
    h.write_usize(span.line);
    h.write_usize(span.column);
}

fn hash_value(value: &Value, h: &mut DefaultHasher) {
    match value {
        Value::Text(text) => {
            h.write_u8(1);
            text.hash(h);
        }
        Value::Number(number) => {
            h.write_u8(2);
            h.write_u64(number.to_bits());
        }
        Value::Quantity(quantity) => {
            h.write_u8(3);
            h.write_u64(quantity.number.to_bits());
            quantity.unit.hash(h);
            quantity.uncertainty.map(f64::to_bits).hash(h);
            quantity.significant_figures.hash(h);
        }
        Value::Boolean(boolean) => {
            h.write_u8(4);
            boolean.hash(h);
        }
        Value::Nil => h.write_u8(5),
        Value::Localized(map) => {
            h.write_u8(6);
            map.len().hash(h);
            for (locale, text) in map {
                locale.hash(h);
                text.hash(h);
            }
        }
        Value::List(items) => {
            h.write_u8(7);
            items.len().hash(h);
            for item in items {
                hash_value(item, h);
            }
        }
        Value::Map(map) => {
            h.write_u8(8);
            map.len().hash(h);
            for (key, item) in map {
                key.hash(h);
                hash_value(item, h);
            }
        }
        Value::Reference(reference) => {
            h.write_u8(9);
            reference.hash(h);
        }
        Value::Expression(text) => {
            h.write_u8(10);
            text.hash(h);
        }
        Value::Node(node) => {
            h.write_u8(11);
            h.write_u8(12);
            hash_node_fields(node, h);
        }
        Value::Temporal(temporal) => {
            h.write_u8(13);
            temporal.render().hash(h);
        }
        Value::Interval(interval) => {
            h.write_u8(14);
            interval.start.render().hash(h);
            interval.end.render().hash(h);
        }
        Value::Version(version) => {
            h.write_u8(15);
            version.scheme.hash(h);
            version.value.hash(h);
        }
        Value::Formula(formula) => {
            h.write_u8(16);
            formula.surface.hash(h);
            formula.text.hash(h);
        }
    }
}

/// The fingerprint of a value, hashing nested nodes directly (no location
/// memoization): the fingerprints of `let` binding values and parent nodes.
fn fingerprint_value_direct(value: &Value) -> Fingerprint {
    digest(|h| hash_value(value, h))
}

fn hash_node_fields(node: &Node, h: &mut DefaultHasher) {
    node.type_value.hash(h);
    node.id.hash(h);
    node.locale.hash(h);
    hash_span_opt(node.span, h);
    hash_span_opt(node.type_span, h);
    h.write_usize(node.slot_spans.len());
    for (key, span) in &node.slot_spans {
        key.hash(h);
        hash_span(*span, h);
    }
    h.write_usize(node.content_spans.len());
    for span in &node.content_spans {
        hash_span_opt(*span, h);
    }
    h.write_usize(node.slots.len());
    for (key, value) in &node.slots {
        key.hash(h);
        hash_value(value, h);
    }
    h.write_usize(node.content.len());
    for value in &node.content {
        hash_value(value, h);
    }
}

/// The fingerprint of a template declaration.
fn fingerprint_template(template: &Template) -> Fingerprint {
    digest(|h| {
        h.write_u8(21);
        format!("{template:?}").hash(h);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document_from(source: &str) -> Document {
        crate::parser::parse(source).expect("the document parses")
    }

    /// The number of cacheable nodes of a raw graph.
    fn cacheable_nodes(document: &Document) -> u64 {
        node_subtree(&document.root)
    }

    /// Assert that an incremental evaluation equals a full evaluation,
    /// exactly: the same document including source metadata, or the same
    /// diagnostics.
    fn assert_equals_full(evaluation: &Evaluation, document: &Document, label: &str) {
        assert_equals_full_with(evaluation, document, &Limits::default(), label);
    }

    fn assert_equals_full_with(
        evaluation: &Evaluation,
        document: &Document,
        limits: &Limits,
        label: &str,
    ) {
        let full = super::super::evaluate_with_limits(document, limits);
        assert_eq!(
            evaluation.result.is_ok(),
            full.is_ok(),
            "{label}: ok mismatch: {:?} — full {:?}",
            evaluation.result,
            full
        );
        match (&evaluation.result, &full) {
            (Ok(incremental), Ok(full)) => {
                assert_eq!(incremental, full, "{label}: graphs differ");
                assert_eq!(
                    format!("{incremental:?}"),
                    format!("{full:?}"),
                    "{label}: documents differ including source metadata"
                );
            }
            (Err(incremental), Err(full)) => {
                assert_eq!(incremental, full, "{label}: diagnostics differ");
            }
            _ => unreachable!("the ok states were compared"),
        }
    }

    /// The section of the evaluated root with type value `type_value`.
    fn section<'a>(document: &'a Document, type_value: &str) -> &'a Node {
        document
            .root
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.type_value == type_value => Some(node.as_ref()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {type_value} section"))
    }

    #[test]
    fn a_first_evaluation_equals_a_full_evaluation() {
        let document =
            document_from("~~ Scope\ntype: iso-standard.section.scope\n\nRice is a grain.\n");
        let mut evaluator = IncrementalEvaluator::new();
        let evaluation = evaluator.evaluate(&document);
        assert_equals_full(&evaluation, &document, "first");
        assert_eq!(evaluation.stats.hits, 0);
        assert_eq!(evaluation.stats.misses, cacheable_nodes(&document));
        assert_eq!(evaluation.stats.reevaluated, 0);
        assert_eq!(evaluation.stats.invalidated, 0);
        assert_eq!(evaluator.cached_nodes() as u64, cacheable_nodes(&document));
    }

    #[test]
    fn an_unchanged_document_is_served_from_the_cache() {
        let source = "let year = 2026\n\n~~ Scope\ntype: iso-standard.section.scope\n\nPublished in { year }.\n";
        let document = document_from(source);
        let mut evaluator = IncrementalEvaluator::new();
        let first = evaluator.evaluate(&document);
        assert_equals_full(&first, &document, "first");
        // The root, the section, the `let` node and the `let` binding.
        let total = cacheable_nodes(&document) + 1;
        assert_eq!(total, 4);
        assert_eq!(first.stats.misses, total);

        let second = evaluator.evaluate(&document);
        assert_equals_full(&second, &document, "second");
        assert_eq!(
            second.stats,
            IncrementalStats {
                hits: total,
                misses: 0,
                reevaluated: 0,
                invalidated: 0,
            }
        );
        assert_eq!(evaluator.stats().hits, total);
        assert_eq!(evaluator.stats().misses, total);
    }

    #[test]
    fn a_prose_edit_re_evaluates_only_the_edited_path_and_its_dependents() {
        let source = "~~ Scope\ntype: iso-standard.section.scope\n\nFirst grain.\n\n{\ntype: demo.note\ntext: Kept.\n}\n\n~~ Terms\ntype: iso-standard.section.terms\n\nSecond grain.\n";
        let document = document_from(source);
        let mut evaluator = IncrementalEvaluator::new();
        let first = evaluator.evaluate(&document);
        assert_equals_full(&first, &document, "first");
        assert_eq!(cacheable_nodes(&document), 4);

        let edited = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nFirst grain.\n\n{\ntype: demo.note\ntext: Kept.\n}\n\n~~ Terms\ntype: iso-standard.section.terms\n\nSecond grain, edited.\n",
        );
        let evaluation = evaluator.evaluate(&edited);
        assert_equals_full(&evaluation, &edited, "prose edit");
        let stats = evaluation.stats;
        // The untouched scope section is reused with its note (two nodes);
        // the root and the edited terms section are re-evaluated.
        assert_eq!(stats.hits, 2, "the untouched subtree is reused: {stats:?}");
        assert_eq!(stats.misses, 0, "{stats:?}");
        assert_eq!(stats.reevaluated, 2, "{stats:?}");
        assert_eq!(stats.invalidated, 0, "{stats:?}");
    }

    #[test]
    fn a_changed_let_invalidates_only_the_nodes_that_read_it() {
        let source = "let scale = 10\n\n~~ Scope\ntype: iso-standard.section.scope\n\nScale is { scale }.\n\n{\ntype: demo.note\ntext: Kept.\n}\n";
        let document = document_from(source);
        let mut evaluator = IncrementalEvaluator::new();
        let first = evaluator.evaluate(&document);
        assert_equals_full(&first, &document, "first");
        assert_eq!(cacheable_nodes(&document), 4);

        // Same length: the node spans of the rest of the document hold.
        let edited = document_from(
            "let scale = 11\n\n~~ Scope\ntype: iso-standard.section.scope\n\nScale is { scale }.\n\n{\ntype: demo.note\ntext: Kept.\n}\n",
        );
        let evaluation = evaluator.evaluate(&edited);
        assert_equals_full(&evaluation, &edited, "let value edit");
        let stats = evaluation.stats;
        assert_eq!(stats.misses, 0, "{stats:?}");
        // The root, the `let` node and its binding and the reading scope
        // section are re-evaluated; the note that reads nothing is reused.
        assert_eq!(stats.reevaluated, 4, "{stats:?}");
        assert_eq!(stats.hits, 1, "{stats:?}");

        let full = super::super::evaluate(&edited).unwrap();
        let scope = section(&full, "iso-standard.section.scope");
        assert_eq!(
            scope.content[0],
            Value::Text("Scale is 11.".to_string()),
            "the dependent paragraph takes the new value"
        );
    }

    #[test]
    fn a_new_and_a_removed_node_change_the_graph_and_the_counters() {
        let base = "~~ Scope\ntype: iso-standard.section.scope\n\nFirst grain.\n";
        let document = document_from(base);
        let mut evaluator = IncrementalEvaluator::new();
        evaluator.evaluate(&document);

        let added = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nFirst grain.\n\n{\ntype: demo.note\ntext: Second.\n}\n",
        );
        let evaluation = evaluator.evaluate(&added);
        assert_equals_full(&evaluation, &added, "added node");
        assert_eq!(evaluation.stats.misses, 1, "{:?}", evaluation.stats);
        assert_eq!(evaluation.stats.reevaluated, 2, "{:?}", evaluation.stats);

        let removed = document_from(base);
        let evaluation = evaluator.evaluate(&removed);
        assert_equals_full(&evaluation, &removed, "removed node");
        assert_eq!(evaluation.stats.invalidated, 1, "{:?}", evaluation.stats);
        assert_eq!(evaluation.stats.misses, 0, "{:?}", evaluation.stats);
        assert_eq!(evaluation.stats.reevaluated, 2, "{:?}", evaluation.stats);
    }

    #[test]
    fn an_expression_reading_another_slot_of_its_node_is_re_evaluated_with_it() {
        let source = "~~ Scope\ntype: iso-standard.section.scope\ncount: 2\ndouble: = count * 2\n";
        let document = document_from(source);
        let mut evaluator = IncrementalEvaluator::new();
        let first = evaluator.evaluate(&document);
        assert_equals_full(&first, &document, "first");
        assert_eq!(cacheable_nodes(&document), 2);

        let edited = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\ncount: 3\ndouble: = count * 2\n",
        );
        let evaluation = evaluator.evaluate(&edited);
        assert_equals_full(&evaluation, &edited, "slot edit");
        let stats = evaluation.stats;
        assert_eq!(stats.reevaluated, 2, "{stats:?}");
        assert_eq!(stats.hits, 0, "{stats:?}");
        let full = super::super::evaluate(&edited).unwrap();
        let scope = section(&full, "iso-standard.section.scope");
        assert_eq!(scope.slots.get("double"), Some(&Value::Number(6.0)));
    }

    #[test]
    fn a_reference_depends_on_its_target() {
        let source = "~~ Scope\ntype: iso-standard.section.scope\n\nPlain prose.\n\n{\ntype: demo.note\ntext: Kept.\n}\n\nSee { #target.title }.\n\n~~ Terms\ntype: iso-standard.section.terms\n\n{\ntype: demo.note\nid: target\ntitle: Old title\n}\n";
        let document = document_from(source);
        let mut evaluator = IncrementalEvaluator::new();
        let first = evaluator.evaluate(&document);
        assert_equals_full(&first, &document, "first");
        assert_eq!(cacheable_nodes(&document), 5);

        // Same length: the node spans of the rest of the document hold.
        let edited = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nPlain prose.\n\n{\ntype: demo.note\ntext: Kept.\n}\n\nSee { #target.title }.\n\n~~ Terms\ntype: iso-standard.section.terms\n\n{\ntype: demo.note\nid: target\ntitle: New title\n}\n",
        );
        let evaluation = evaluator.evaluate(&edited);
        assert_equals_full(&evaluation, &edited, "target edit");
        let stats = evaluation.stats;
        // The root, the scope section, the terms section and the target are
        // re-evaluated; the note that reads nothing is reused.
        assert_eq!(stats.hits, 1, "the note is reused: {stats:?}");
        assert_eq!(stats.reevaluated, 4, "{stats:?}");
        let full = super::super::evaluate(&edited).unwrap();
        let scope = section(&full, "iso-standard.section.scope");
        assert!(
            scope
                .content
                .iter()
                .any(|value| *value == Value::Text("See New title.".to_string())),
            "the reference takes the new title: {:?}",
            scope.content
        );
    }

    #[test]
    fn a_changed_rule_invalidates_its_invocation() {
        let source = "~~ Scope\ntype: iso-standard.section.scope\n\nrule banner {\nHello rule.\n}\n\n~~ Terms\ntype: iso-standard.section.terms\n\nrule banner\n\n{\ntype: demo.note\ntext: Kept.\n}\n";
        let document = document_from(source);
        let mut evaluator = IncrementalEvaluator::new();
        let first = evaluator.evaluate(&document);
        assert_equals_full(&first, &document, "first");
        assert_eq!(cacheable_nodes(&document), 4);

        // Same length: the node spans of the rest of the document hold.
        let edited = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nrule banner {\nOther rule.\n}\n\n~~ Terms\ntype: iso-standard.section.terms\n\nrule banner\n\n{\ntype: demo.note\ntext: Kept.\n}\n",
        );
        let evaluation = evaluator.evaluate(&edited);
        assert_equals_full(&evaluation, &edited, "rule edit");
        let stats = evaluation.stats;
        // The root, the declaring scope section and the invoking terms
        // section are re-evaluated; the note is reused.
        assert_eq!(stats.hits, 1, "the note is reused: {stats:?}");
        assert_eq!(stats.reevaluated, 3, "{stats:?}");
        let full = super::super::evaluate(&edited).unwrap();
        let terms = section(&full, "iso-standard.section.terms");
        assert!(
            terms
                .content
                .iter()
                .any(|value| *value == Value::Text("Other rule.".to_string())),
            "the invocation takes the new derivation: {:?}",
            terms.content
        );
    }

    #[test]
    fn a_changed_template_invalidates_its_calls() {
        let source = "template greet() -> demo.greeting {\n  text: Hello\n}\n\n~~ Scope\ntype: iso-standard.section.scope\n\n{ greet() }\n\n{\ntype: demo.note\ntext: Kept.\n}\n";
        let document = document_from(source);
        let mut evaluator = IncrementalEvaluator::new();
        let first = evaluator.evaluate(&document);
        assert_equals_full(&first, &document, "first");
        assert_eq!(cacheable_nodes(&document), 3);

        // Same length: the node spans of the rest of the document hold.
        let edited = document_from(
            "template greet() -> demo.greeting {\n  text: Howdy\n}\n\n~~ Scope\ntype: iso-standard.section.scope\n\n{ greet() }\n\n{\ntype: demo.note\ntext: Kept.\n}\n",
        );
        let evaluation = evaluator.evaluate(&edited);
        assert_equals_full(&evaluation, &edited, "template edit");
        let stats = evaluation.stats;
        // The root and the calling scope section are re-evaluated; the note
        // is reused.
        assert_eq!(stats.hits, 1, "the note is reused: {stats:?}");
        assert_eq!(stats.reevaluated, 2, "{stats:?}");
        let full = super::super::evaluate(&edited).unwrap();
        let scope = section(&full, "iso-standard.section.scope");
        let greeting = match &scope.content[0] {
            Value::Node(node) => node,
            other => panic!("expected the greeting node, got {other:?}"),
        };
        assert_eq!(
            greeting.slots.get("text"),
            Some(&Value::Text("Howdy".to_string()))
        );
    }

    #[test]
    fn changed_options_re_evaluate_every_node() {
        let source = "~~ Scope\ntype: iso-standard.section.scope\n\nAlpha { 1 + 1 }.\n";
        let document = document_from(source);
        let mut evaluator = IncrementalEvaluator::new();
        evaluator.evaluate(&document);
        let total = cacheable_nodes(&document);
        assert_eq!(total, 2);

        let limits = Limits {
            steps: 50,
            ..Limits::default()
        };
        let evaluation = evaluator.evaluate_with_limits(&document, &limits);
        assert_equals_full_with(&evaluation, &document, &limits, "options change");
        assert_eq!(
            evaluation.stats.reevaluated, total,
            "{:?}",
            evaluation.stats
        );
        assert_eq!(evaluation.stats.hits, 0, "{:?}", evaluation.stats);
    }

    #[test]
    fn a_changed_model_invalidates_every_node() {
        // A change of the loaded modules is a change of the `modules` element
        // of every key.
        let source = "~~ Scope\ntype: iso-standard.section.scope\n\nAlpha { 1 + 1 }.\n";
        let document = document_from(source);
        let mut evaluator = IncrementalEvaluator::new();
        evaluator.evaluate(&document);
        let total = cacheable_nodes(&document);

        let mut edited = document_from(source);
        edited.vocabulary.modules.insert(
            "demo".to_string(),
            crate::lml::ModuleSchema {
                name: "demo".to_string(),
                ..crate::lml::ModuleSchema::default()
            },
        );
        let evaluation = evaluator.evaluate(&edited);
        let full = super::super::evaluate(&edited);
        assert_eq!(evaluation.result, full);
        assert_eq!(evaluation.stats.hits, 0, "{:?}", evaluation.stats);
        assert_eq!(
            evaluation.stats.reevaluated, total,
            "{:?}",
            evaluation.stats
        );
    }

    #[test]
    fn diagnostics_are_replayed_when_a_node_is_reused() {
        let source = "~~ Scope\ntype: iso-standard.section.scope\n\nAlpha { 1 + 1 }.\n\nBeta { nope + 1 }.\n";
        let document = document_from(source);
        let mut evaluator = IncrementalEvaluator::new();
        let first = evaluator.evaluate(&document);
        assert_equals_full(&first, &document, "first");
        assert!(first.is_err(), "{:?}", first.result);
        let first_diagnostics = first.result.clone().unwrap_err();

        let second = evaluator.evaluate(&document);
        assert_equals_full(&second, &document, "second");
        assert_eq!(second.result.clone().unwrap_err(), first_diagnostics);
        assert_eq!(second.stats.hits, 2, "{:?}", second.stats);
        assert_eq!(second.stats.reevaluated, 0, "{:?}", second.stats);
    }

    #[test]
    fn a_budget_error_is_reproduced_after_an_earlier_node_grows() {
        let limits = Limits {
            iterations: 5,
            ..Limits::default()
        };
        let source = "let n = 1\n\n~~ Loop\ntype: iso-standard.section.loop\n\nrepeat n as i {\nAlpha.\n}\n\n~~ Beta\ntype: iso-standard.section.beta\n\nBeta { 1 + 1 }.\n";
        let document = document_from(source);
        let mut evaluator = IncrementalEvaluator::new();
        let first = evaluator.evaluate_with_limits(&document, &limits);
        assert_equals_full_with(&first, &document, &limits, "first");
        assert!(first.is_ok(), "the first evaluation fits its budget");

        // n grows from 1 to 9 (same length): the loop exceeds the iteration
        // budget, and the unchanged Beta section after it must reproduce the
        // exact diagnostic position and message of a full evaluation.
        let edited = document_from(
            "let n = 9\n\n~~ Loop\ntype: iso-standard.section.loop\n\nrepeat n as i {\nAlpha.\n}\n\n~~ Beta\ntype: iso-standard.section.beta\n\nBeta { 1 + 1 }.\n",
        );
        let evaluation = evaluator.evaluate_with_limits(&edited, &limits);
        assert_equals_full_with(&evaluation, &edited, &limits, "edited");
        assert!(evaluation.is_err(), "{:?}", evaluation.result);
        assert!(
            evaluation
                .result
                .as_ref()
                .unwrap_err()
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Eval-001"),
            "{:?}",
            evaluation.result
        );
        // The unchanged Beta section is reused (its replay adds nothing to
        // the crossed budget).
        assert_eq!(evaluation.stats.hits, 1, "{:?}", evaluation.stats);
    }

    #[test]
    fn a_removed_node_entry_is_pruned() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nFirst grain.\n\n{\ntype: demo.note\ntext: Second.\n}\n",
        );
        let mut evaluator = IncrementalEvaluator::new();
        evaluator.evaluate(&document);
        assert_eq!(evaluator.cached_nodes() as u64, cacheable_nodes(&document));

        let smaller = document_from("~~ Scope\ntype: iso-standard.section.scope\n\nFirst grain.\n");
        let evaluation = evaluator.evaluate(&smaller);
        assert_equals_full(&evaluation, &smaller, "smaller");
        assert_eq!(
            evaluator.cached_nodes() as u64,
            cacheable_nodes(&smaller),
            "the removed node's entry is dropped"
        );
        assert_eq!(evaluation.stats.invalidated, 1, "{:?}", evaluation.stats);
    }

    #[test]
    fn reset_drops_the_cache_and_the_counters() {
        let document = document_from("~~ Scope\ntype: iso-standard.section.scope\n");
        let mut evaluator = IncrementalEvaluator::new();
        evaluator.evaluate(&document);
        assert!(!evaluator.is_empty());
        evaluator.reset();
        assert!(evaluator.is_empty());
        assert_eq!(evaluator.stats(), IncrementalStats::default());
        let evaluation = evaluator.evaluate(&document);
        assert_eq!(evaluation.stats.hits, 0);
        assert_eq!(evaluation.stats.misses, cacheable_nodes(&document));
    }

    #[test]
    fn a_failing_let_binding_leaves_the_node_cache_intact() {
        let good = "let n = 1\n\n~~ Scope\ntype: iso-standard.section.scope\n\nValue { n }.\n";
        let document = document_from(good);
        let mut evaluator = IncrementalEvaluator::new();
        evaluator.evaluate(&document);
        let cached = evaluator.cached_nodes();

        let broken = document_from(
            "let n = nope\n\n~~ Scope\ntype: iso-standard.section.scope\n\nValue { n }.\n",
        );
        let evaluation = evaluator.evaluate(&broken);
        assert_equals_full(&evaluation, &broken, "broken let");
        assert!(evaluation.is_err(), "{:?}", evaluation.result);
        assert_eq!(evaluation.stats.invalidated, 0, "{:?}", evaluation.stats);
        assert_eq!(evaluator.cached_nodes(), cached);
    }

    #[test]
    fn a_type_without_slots_evaluates_unchanged() {
        let node = Node::new("demo.sample");
        assert_eq!(node_subtree(&node), 1);
    }
}
