//! A Turtle (RDF 1.1) reader and writer for the semantic interoperability
//! adapters: iiRDS, SHACL and OWL.
//!
//! The module reads the practical Turtle subset the standards use — prefix
//! and base directives, IRIs, prefixed names, blank node labels, blank node
//! property lists, collections, literals with language tags and datatypes,
//! `a`, `;` and `,` lists — into an ordered [`Graph`] of triples, and writes
//! a [`Graph`] back to deterministic Turtle. It is deliberately small and
//! dependency-free; it rejects malformed input with a message rather than
//! guessing.

use std::collections::BTreeMap;

/// The RDF namespace.
pub const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
/// The RDFS namespace.
pub const RDFS: &str = "http://www.w3.org/2000/01/rdf-schema#";
/// The XSD namespace.
pub const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
/// The OWL namespace.
pub const OWL: &str = "http://www.w3.org/2002/07/owl#";
/// The SHACL namespace.
pub const SH: &str = "http://www.w3.org/ns/shacl#";
/// The iiRDS namespace.
pub const IIRDS: &str = "https://iirds.tekom.de/iirds#";

/// An RDF term that names a node: an IRI or a blank node.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NodeId {
    /// An absolute IRI.
    Iri(String),
    /// A blank node with its label (without the `_:` prefix).
    Blank(String),
}

impl From<&NodeId> for NodeId {
    fn from(node: &NodeId) -> Self {
        node.clone()
    }
}

impl NodeId {
    /// The textual form of the node: its IRI or `_:label`.
    pub fn text(&self) -> String {
        match self {
            NodeId::Iri(iri) => iri.clone(),
            NodeId::Blank(label) => format!("_:{label}"),
        }
    }
}

/// An RDF literal: its lexical value and optional language tag or datatype IRI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Literal {
    /// The lexical value.
    pub value: String,
    /// The language tag (`en`, `de-DE`), where one is given.
    pub language: Option<String>,
    /// The datatype IRI, where one is given.
    pub datatype: Option<String>,
}

impl Literal {
    /// A plain string literal.
    pub fn new(value: impl Into<String>) -> Self {
        Literal {
            value: value.into(),
            language: None,
            datatype: None,
        }
    }

    /// A string literal with a language tag.
    pub fn with_language(value: impl Into<String>, language: impl Into<String>) -> Self {
        Literal {
            value: value.into(),
            language: Some(language.into()),
            datatype: None,
        }
    }

    /// A literal with a datatype IRI.
    pub fn with_datatype(value: impl Into<String>, datatype: impl Into<String>) -> Self {
        Literal {
            value: value.into(),
            language: None,
            datatype: Some(datatype.into()),
        }
    }
}

/// An RDF object: a node (IRI or blank node) or a literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RdfValue {
    /// An IRI or blank node resource.
    Node(NodeId),
    /// A literal.
    Literal(Literal),
}

impl RdfValue {
    /// The IRI of the value, where it is an IRI node.
    pub fn iri(&self) -> Option<&str> {
        match self {
            RdfValue::Node(NodeId::Iri(iri)) => Some(iri),
            _ => None,
        }
    }

    /// The literal text of the value, where it is a literal.
    pub fn literal(&self) -> Option<&str> {
        match self {
            RdfValue::Literal(literal) => Some(&literal.value),
            _ => None,
        }
    }

    /// The textual form of the value: its IRI or its literal value.
    pub fn text(&self) -> String {
        match self {
            RdfValue::Node(NodeId::Iri(iri)) => iri.clone(),
            RdfValue::Node(NodeId::Blank(label)) => format!("_:{label}"),
            RdfValue::Literal(literal) => literal.value.clone(),
        }
    }
}

/// One RDF triple.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Triple {
    /// The subject: an IRI or blank node.
    pub subject: NodeId,
    /// The predicate IRI.
    pub predicate: String,
    /// The object.
    pub object: RdfValue,
}

/// An ordered RDF graph with its prefix map.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Graph {
    /// The declared prefixes, by prefix (the empty prefix for the default).
    pub prefixes: BTreeMap<String, String>,
    /// The triples, in insertion order.
    pub triples: Vec<Triple>,
}

impl Graph {
    /// An empty graph.
    pub fn new() -> Self {
        Graph::default()
    }

    /// Declare a prefix and its namespace IRI.
    pub fn add_prefix(&mut self, prefix: &str, iri: &str) {
        self.prefixes.insert(prefix.to_string(), iri.to_string());
    }

    /// Whether the graph has a prefix bound to `iri`.
    pub fn prefix_for(&self, iri: &str) -> Option<&str> {
        self.prefixes
            .iter()
            .find(|(_, uri)| uri.as_str() == iri)
            .map(|(prefix, _)| prefix.as_str())
    }

    /// Add a triple. The subject may be owned or borrowed.
    pub fn add<S: Into<NodeId>>(&mut self, subject: S, predicate: &str, object: RdfValue) {
        self.triples.push(Triple {
            subject: subject.into(),
            predicate: predicate.to_string(),
            object,
        });
    }

    /// Add a triple whose object is an IRI.
    pub fn add_iri<S: Into<NodeId>>(&mut self, subject: S, predicate: &str, object: &str) {
        self.add(
            subject,
            predicate,
            RdfValue::Node(NodeId::Iri(object.to_string())),
        );
    }

    /// Add a triple whose object is a literal.
    pub fn add_literal<S: Into<NodeId>>(&mut self, subject: S, predicate: &str, literal: Literal) {
        self.add(subject, predicate, RdfValue::Literal(literal));
    }

    /// Whether the graph has no triples.
    pub fn is_empty(&self) -> bool {
        self.triples.is_empty()
    }

    /// The objects of `subject` for `predicate`, in insertion order.
    pub fn objects<'a>(&'a self, subject: &NodeId, predicate: &str) -> Vec<&'a RdfValue> {
        self.triples
            .iter()
            .filter(|triple| &triple.subject == subject && triple.predicate == predicate)
            .map(|triple| &triple.object)
            .collect()
    }

    /// The first object of `subject` for `predicate`.
    pub fn first<'a>(&'a self, subject: &NodeId, predicate: &str) -> Option<&'a RdfValue> {
        self.triples
            .iter()
            .find(|triple| &triple.subject == subject && triple.predicate == predicate)
            .map(|triple| &triple.object)
    }

    /// The first literal value of `subject` for `predicate`.
    pub fn first_literal(&self, subject: &NodeId, predicate: &str) -> Option<&str> {
        self.first(subject, predicate).and_then(RdfValue::literal)
    }

    /// The subjects that carry `rdf:type` `type_iri`, in first-seen order.
    pub fn subjects_with_type(&self, type_iri: &str) -> Vec<NodeId> {
        let predicate = format!("{RDF}type");
        let mut subjects = Vec::new();
        for triple in &self.triples {
            if triple.predicate == predicate && triple.object.iri() == Some(type_iri) {
                if !subjects.contains(&triple.subject) {
                    subjects.push(triple.subject.clone());
                }
            }
        }
        subjects
    }

    /// All subjects that appear in the graph, in first-seen order.
    pub fn subjects(&self) -> Vec<NodeId> {
        let mut subjects = Vec::new();
        for triple in &self.triples {
            if !subjects.contains(&triple.subject) {
                subjects.push(triple.subject.clone());
            }
        }
        subjects
    }

    /// The predicates of `subject` in first-seen order.
    pub fn predicates(&self, subject: &NodeId) -> Vec<String> {
        let mut predicates = Vec::new();
        for triple in &self.triples {
            if &triple.subject == subject && !predicates.contains(&triple.predicate) {
                predicates.push(triple.predicate.clone());
            }
        }
        predicates
    }

    /// Serialize the graph as deterministic Turtle: the declared prefixes in
    /// name order, then each subject's triples grouped in first-seen order.
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        for (prefix, iri) in &self.prefixes {
            out.push_str(&format!("@prefix {prefix}: <{}> .\n", escape_iri(iri)));
        }
        if !self.prefixes.is_empty() {
            out.push('\n');
        }
        let subjects = self.subjects();
        for subject in &subjects {
            let subject_text = self.render_node(subject);
            let mut lines = Vec::new();
            for predicate in self.predicates(subject) {
                let mut objects = Vec::new();
                for value in self.objects(subject, &predicate) {
                    objects.push(self.render_value(value));
                }
                lines.push(format!(
                    "{subject_text} {} {} .",
                    self.render_iri(&predicate),
                    objects.join(", ")
                ));
            }
            out.push_str(&lines.join("\n"));
            out.push('\n');
        }
        out
    }

    fn render_node(&self, node: &NodeId) -> String {
        match node {
            NodeId::Iri(iri) => self.render_iri(iri),
            NodeId::Blank(label) => format!("_:{label}"),
        }
    }

    fn render_iri(&self, iri: &str) -> String {
        if let Some((prefix, local)) = self.compress_iri(iri) {
            format!("{prefix}:{local}")
        } else {
            format!("<{}>", escape_iri(iri))
        }
    }

    fn compress_iri(&self, iri: &str) -> Option<(String, String)> {
        let mut best: Option<(&str, &str, usize)> = None;
        for (prefix, uri) in &self.prefixes {
            if let Some(local) = iri.strip_prefix(uri) {
                if !local.is_empty() && is_prefixed_local(local) {
                    let better = best
                        .map(|(_, _, length)| uri.len() > length)
                        .unwrap_or(true);
                    if better {
                        best = Some((prefix.as_str(), local, uri.len()));
                    }
                }
            }
        }
        best.map(|(prefix, local, _)| (prefix.to_string(), local.to_string()))
    }

    fn render_value(&self, value: &RdfValue) -> String {
        match value {
            RdfValue::Node(node) => {
                if let NodeId::Blank(label) = node {
                    format!("_:{label}")
                } else if let NodeId::Iri(iri) = node {
                    self.render_iri(iri)
                } else {
                    unreachable!()
                }
            }
            RdfValue::Literal(literal) => {
                let mut out = format!("\"{}\"", escape_literal(&literal.value));
                if let Some(language) = &literal.language {
                    out.push('@');
                    out.push_str(language);
                } else if let Some(datatype) = &literal.datatype {
                    if datatype != &format!("{XSD}string") {
                        out.push_str("^^");
                        out.push_str(&self.render_iri(datatype));
                    }
                }
                out
            }
        }
    }

    /// Parse Turtle text into a graph.
    pub fn parse(source: &str) -> Result<Graph, String> {
        let mut parser = Parser {
            source,
            position: 0,
            prefixes: BTreeMap::new(),
            base: None,
            graph: Graph::new(),
            blank_counter: 0,
        };
        parser.parse_document()?;
        let mut graph = parser.graph;
        graph.prefixes = parser.prefixes;
        Ok(graph)
    }
}

fn escape_iri(iri: &str) -> String {
    iri.replace('>', "%3E").replace('<', "%3C")
}

fn escape_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

fn is_prefixed_local(local: &str) -> bool {
    !local.is_empty()
        && local
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '%'))
        && !local.ends_with('.')
}

struct Parser<'a> {
    source: &'a str,
    position: usize,
    prefixes: BTreeMap<String, String>,
    base: Option<String>,
    graph: Graph,
    blank_counter: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.source[self.position..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let character = self.peek()?;
        self.position += character.len_utf8();
        Some(character)
    }

    fn starts_with(&self, text: &str) -> bool {
        self.rest().starts_with(text)
    }

    fn error(&self, message: impl Into<String>) -> String {
        let message = message.into();
        let line = self.source[..self.position.min(self.source.len())]
            .matches('\n')
            .count()
            + 1;
        format!("{message} (line {line})")
    }

    fn skip_ws_comments(&mut self) {
        loop {
            while let Some(character) = self.peek() {
                if character.is_whitespace() {
                    self.position += character.len_utf8();
                } else {
                    break;
                }
            }
            if self.peek() == Some('#') {
                while let Some(character) = self.peek() {
                    self.position += character.len_utf8();
                    if character == '\n' {
                        break;
                    }
                }
                continue;
            }
            break;
        }
    }

    fn parse_document(&mut self) -> Result<(), String> {
        loop {
            self.skip_ws_comments();
            if self.rest().is_empty() {
                return Ok(());
            }
            if self.parse_directive()? {
                continue;
            }
            let subject = self.parse_subject()?;
            self.parse_predicate_object_list(&subject)?;
            self.skip_ws_comments();
            if self.bump() != Some('.') {
                return Err(self.error("expected `.` after the triple"));
            }
        }
    }

    fn parse_directive(&mut self) -> Result<bool, String> {
        let rest = self.rest();
        let lower_start: String = rest
            .chars()
            .take(8)
            .collect::<String>()
            .to_ascii_lowercase();
        if lower_start.starts_with("@prefix") {
            self.advance_chars(7);
            self.parse_prefix_directive(true)?;
            return Ok(true);
        }
        if lower_start.starts_with("prefix ") || lower_start.starts_with("prefix\t") {
            self.advance_chars(6);
            self.parse_prefix_directive(false)?;
            return Ok(true);
        }
        if lower_start.starts_with("@base") {
            self.advance_chars(5);
            self.skip_ws_comments();
            let base = self.parse_iri_ref()?;
            self.base = Some(base);
            self.skip_ws_comments();
            if self.peek() == Some('.') {
                self.bump();
            }
            return Ok(true);
        }
        if lower_start.starts_with("base ") || lower_start.starts_with("base\t") {
            self.advance_chars(4);
            self.skip_ws_comments();
            let base = self.parse_iri_ref()?;
            self.base = Some(base);
            return Ok(true);
        }
        Ok(false)
    }

    fn advance_chars(&mut self, count: usize) {
        for _ in 0..count {
            self.bump();
        }
    }

    fn parse_prefix_directive(&mut self, require_dot: bool) -> Result<(), String> {
        self.skip_ws_comments();
        let prefix = self.parse_prefix_label()?;
        self.skip_ws_comments();
        let iri = self.parse_iri_ref()?;
        self.prefixes.insert(prefix, iri);
        self.skip_ws_comments();
        if require_dot {
            if self.bump() != Some('.') {
                return Err(self.error("expected `.` after the @prefix directive"));
            }
        }
        Ok(())
    }

    fn parse_prefix_label(&mut self) -> Result<String, String> {
        let mut label = String::new();
        while let Some(character) = self.peek() {
            if character == ':' {
                self.bump();
                return Ok(label);
            }
            if character.is_whitespace() || matches!(character, '<' | '>' | '.' | ';' | ',') {
                return Err(self.error("expected a prefix label ending in `:`"));
            }
            label.push(character);
            self.bump();
        }
        Err(self.error("unterminated prefix label"))
    }

    fn parse_iri_ref(&mut self) -> Result<String, String> {
        if self.bump() != Some('<') {
            return Err(self.error("expected an IRI reference `<…>`"));
        }
        let mut iri = String::new();
        loop {
            let Some(character) = self.bump() else {
                return Err(self.error("unterminated IRI reference"));
            };
            match character {
                '>' => break,
                '\\' => {
                    let Some(escaped) = self.bump() else {
                        return Err(self.error("unterminated escape in IRI"));
                    };
                    iri.push(escaped);
                }
                other => iri.push(other),
            }
        }
        if let Some(base) = &self.base {
            if !iri.contains(':') && !iri.starts_with('#') {
                iri = format!("{base}{iri}");
            }
        }
        Ok(iri)
    }

    fn parse_subject(&mut self) -> Result<NodeId, String> {
        self.skip_ws_comments();
        match self.peek() {
            Some('[') => {
                let blank = self.fresh_blank();
                self.bump();
                self.parse_predicate_object_list(&blank)?;
                self.skip_ws_comments();
                if self.bump() != Some(']') {
                    return Err(self.error("expected `]` closing the blank node property list"));
                }
                Ok(blank)
            }
            Some('(') => {
                let items = self.parse_collection()?;
                match items {
                    Some(node) => Ok(node),
                    None => Err(self.error("the empty collection is not a valid subject")),
                }
            }
            Some('<') => Ok(NodeId::Iri(self.parse_iri_ref()?)),
            Some('_') if self.starts_with("_:") => {
                self.advance_chars(2);
                Ok(NodeId::Blank(self.parse_blank_label()?))
            }
            Some(_) => {
                let (prefix, local) = self.parse_prefixed_name()?;
                Ok(NodeId::Iri(self.resolve_prefix(&prefix, &local)?))
            }
            None => Err(self.error("expected a subject")),
        }
    }

    fn parse_blank_label(&mut self) -> Result<String, String> {
        let mut label = String::new();
        while let Some(character) = self.peek() {
            if character.is_whitespace()
                || matches!(character, '.' | ';' | ',' | '[' | ']' | '(' | ')')
            {
                break;
            }
            label.push(character);
            self.bump();
        }
        if label.is_empty() {
            return Err(self.error("expected a blank node label"));
        }
        Ok(label)
    }

    fn fresh_blank(&mut self) -> NodeId {
        let label = format!("b{}", self.blank_counter);
        self.blank_counter += 1;
        NodeId::Blank(label)
    }

    fn parse_predicate_object_list(&mut self, subject: &NodeId) -> Result<(), String> {
        loop {
            self.skip_ws_comments();
            if matches!(self.peek(), None | Some('.') | Some(']') | Some(')')) {
                return Ok(());
            }
            let predicate = self.parse_predicate()?;
            loop {
                self.skip_ws_comments();
                let object = self.parse_object()?;
                self.graph.add(subject.clone(), &predicate, object);
                self.skip_ws_comments();
                if self.peek() == Some(',') {
                    self.bump();
                    continue;
                }
                break;
            }
            self.skip_ws_comments();
            if self.peek() == Some(';') {
                self.bump();
                continue;
            }
            return Ok(());
        }
    }

    fn parse_predicate(&mut self) -> Result<String, String> {
        self.skip_ws_comments();
        if self.starts_with("a") {
            let after = self.rest()[1..].chars().next();
            if after.is_none_or(|character| {
                character.is_whitespace() || matches!(character, '<' | '[' | '"' | '\'')
            }) {
                self.bump();
                return Ok(format!("{RDF}type"));
            }
        }
        match self.peek() {
            Some('<') => self.parse_iri_ref(),
            Some(_) => {
                let (prefix, local) = self.parse_prefixed_name()?;
                self.resolve_prefix(&prefix, &local)
            }
            None => Err(self.error("expected a predicate")),
        }
    }

    fn parse_object(&mut self) -> Result<RdfValue, String> {
        self.skip_ws_comments();
        match self.peek() {
            Some('<') => Ok(RdfValue::Node(NodeId::Iri(self.parse_iri_ref()?))),
            Some('[') => {
                let blank = self.fresh_blank();
                self.bump();
                self.parse_predicate_object_list(&blank)?;
                self.skip_ws_comments();
                if self.bump() != Some(']') {
                    return Err(self.error("expected `]` closing the blank node property list"));
                }
                Ok(RdfValue::Node(blank))
            }
            Some('(') => match self.parse_collection()? {
                Some(node) => Ok(RdfValue::Node(node)),
                None => Ok(RdfValue::Node(NodeId::Iri(format!("{RDF}nil")))),
            },
            Some('"') | Some('\'') => self.parse_literal(),
            Some('_') if self.starts_with("_:") => {
                self.advance_chars(2);
                Ok(RdfValue::Node(NodeId::Blank(self.parse_blank_label()?)))
            }
            Some(character) if character.is_ascii_digit() || matches!(character, '+' | '-') => {
                self.parse_numeric_literal()
            }
            Some(_) => {
                let token = self.peek_token();
                if token == "true" || token == "false" {
                    self.advance_token(&token);
                    return Ok(RdfValue::Literal(Literal::with_datatype(
                        token,
                        format!("{XSD}boolean"),
                    )));
                }
                let (prefix, local) = self.parse_prefixed_name()?;
                Ok(RdfValue::Node(NodeId::Iri(
                    self.resolve_prefix(&prefix, &local)?,
                )))
            }
            None => Err(self.error("expected an object")),
        }
    }

    fn parse_collection(&mut self) -> Result<Option<NodeId>, String> {
        if self.bump() != Some('(') {
            return Err(self.error("expected `(`"));
        }
        self.skip_ws_comments();
        if self.peek() == Some(')') {
            self.bump();
            return Ok(None);
        }
        let head = self.fresh_blank();
        let mut current = head.clone();
        loop {
            self.skip_ws_comments();
            if self.peek() == Some(')') {
                self.bump();
                break;
            }
            let item = self.parse_object()?;
            self.graph
                .add(current.clone(), &format!("{RDF}first"), item);
            self.skip_ws_comments();
            if self.peek() == Some(')') {
                self.graph
                    .add_iri(current, &format!("{RDF}rest"), &format!("{RDF}nil"));
                self.bump();
                break;
            }
            let next = self.fresh_blank();
            self.graph.add(
                current.clone(),
                &format!("{RDF}rest"),
                RdfValue::Node(next.clone()),
            );
            current = next;
        }
        Ok(Some(head))
    }

    fn parse_literal(&mut self) -> Result<RdfValue, String> {
        let quote = self
            .bump()
            .ok_or_else(|| self.error("expected a literal"))?;
        let triple = self.starts_with(&format!("{quote}{quote}"));
        if triple {
            self.bump();
            self.bump();
        }
        let mut value = String::new();
        loop {
            let Some(character) = self.bump() else {
                return Err(self.error("unterminated string literal"));
            };
            if character == quote {
                if triple {
                    if self.starts_with(&format!("{quote}{quote}")) {
                        self.bump();
                        self.bump();
                        break;
                    }
                    value.push(character);
                    continue;
                }
                break;
            }
            if character == '\\' {
                let Some(escaped) = self.bump() else {
                    return Err(self.error("unterminated escape in literal"));
                };
                match escaped {
                    'n' => value.push('\n'),
                    'r' => value.push('\r'),
                    't' => value.push('\t'),
                    'b' => value.push('\u{0008}'),
                    'f' => value.push('\u{000C}'),
                    '"' => value.push('"'),
                    '\'' => value.push('\''),
                    '\\' => value.push('\\'),
                    'u' => value.push(self.parse_unicode(4)?),
                    'U' => value.push(self.parse_unicode(8)?),
                    other => value.push(other),
                }
                continue;
            }
            value.push(character);
        }
        let mut literal = Literal::new(value);
        if self.peek() == Some('@') {
            self.bump();
            let mut language = String::new();
            while let Some(character) = self.peek() {
                if character.is_ascii_alphanumeric() || character == '-' {
                    language.push(character);
                    self.bump();
                } else {
                    break;
                }
            }
            if language.is_empty() {
                return Err(self.error("expected a language tag after `@`"));
            }
            literal.language = Some(language);
        } else if self.starts_with("^^") {
            self.advance_chars(2);
            let datatype = match self.peek() {
                Some('<') => self.parse_iri_ref()?,
                Some(_) => {
                    let (prefix, local) = self.parse_prefixed_name()?;
                    self.resolve_prefix(&prefix, &local)?
                }
                None => return Err(self.error("expected a datatype after `^^`")),
            };
            literal.datatype = Some(datatype);
        }
        Ok(RdfValue::Literal(literal))
    }

    fn parse_unicode(&mut self, digits: usize) -> Result<char, String> {
        let mut hex = String::new();
        for _ in 0..digits {
            let Some(character) = self.bump() else {
                return Err(self.error("unterminated unicode escape"));
            };
            hex.push(character);
        }
        u32::from_str_radix(&hex, 16)
            .ok()
            .and_then(char::from_u32)
            .ok_or_else(|| self.error(format!("invalid unicode escape `\\u{hex}`")))
    }

    fn parse_numeric_literal(&mut self) -> Result<RdfValue, String> {
        let mut token = String::new();
        while let Some(character) = self.peek() {
            if character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.' | 'e' | 'E')
            {
                token.push(character);
                self.bump();
            } else {
                break;
            }
        }
        let datatype = if token.contains('e') || token.contains('E') {
            format!("{XSD}double")
        } else if token.contains('.') {
            format!("{XSD}decimal")
        } else {
            format!("{XSD}integer")
        };
        Ok(RdfValue::Literal(Literal::with_datatype(token, datatype)))
    }

    fn peek_token(&self) -> String {
        self.rest()
            .chars()
            .take_while(|character| {
                !character.is_whitespace()
                    && !matches!(
                        character,
                        '<' | '>' | '"' | '\'' | ';' | ',' | '[' | ']' | '(' | ')' | '.'
                    )
            })
            .collect()
    }

    fn advance_token(&mut self, token: &str) {
        for _ in token.chars() {
            self.bump();
        }
    }

    fn parse_prefixed_name(&mut self) -> Result<(String, String), String> {
        let mut name = String::new();
        while let Some(character) = self.peek() {
            if character.is_whitespace()
                || matches!(
                    character,
                    '<' | '>' | '"' | '\'' | ';' | ',' | '[' | ']' | '(' | ')' | '.'
                )
            {
                break;
            }
            name.push(character);
            self.bump();
        }
        let Some((prefix, local)) = name.split_once(':') else {
            return Err(self.error(format!("expected a prefixed name, got `{name}`")));
        };
        Ok((prefix.to_string(), local.to_string()))
    }

    fn resolve_prefix(&self, prefix: &str, local: &str) -> Result<String, String> {
        let Some(iri) = self.prefixes.get(prefix) else {
            return Err(self.error(format!("unknown prefix `{prefix}:`")));
        };
        Ok(format!("{iri}{local}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_prefixes_triples_literals_and_blank_nodes() {
        let graph = Graph::parse(
            "@prefix ex: <https://example.org/> .\n\
             @prefix xsd: <http://www.w3.org/2001/XMLSchema#> .\n\
             ex:a a ex:Thing ; ex:label \"Hello\"@en ; ex:count 3 ;\n\
               ex:child [ ex:name \"Kid\" ] .\n",
        )
        .expect("the Turtle reads");
        let a = NodeId::Iri("https://example.org/a".to_string());
        assert_eq!(
            graph.first_literal(&a, &format!("{RDFS}label")),
            Some("Hello")
        );
        assert_eq!(
            graph.subjects_with_type("https://example.org/Thing"),
            vec![a.clone()]
        );
        let child = graph.objects(&a, "https://example.org/child");
        assert_eq!(child.len(), 1);
        assert!(matches!(child[0], RdfValue::Node(NodeId::Blank(_))));
    }

    #[test]
    fn serializes_and_reads_back() {
        let mut graph = Graph::new();
        graph.add_prefix("ex", "https://example.org/");
        graph.add_prefix("rdf", RDF);
        let subject = NodeId::Iri("https://example.org/a".to_string());
        graph.add_iri(&subject, &format!("{RDF}type"), "https://example.org/Thing");
        graph.add_literal(
            &subject,
            "https://example.org/label",
            Literal::with_language("Grüße", "de"),
        );
        let text = graph.serialize();
        let back = Graph::parse(&text).expect("the serialized graph reads");
        assert_eq!(back.triples, graph.triples);
    }

    #[test]
    fn reads_collections_into_rdf_lists() {
        let graph = Graph::parse(
            "@prefix sh: <http://www.w3.org/ns/shacl#> .\n\
             @prefix ex: <https://example.org/> .\n\
             ex:s sh:in ( \"a\" \"b\" ) .\n",
        )
        .expect("the list reads");
        let subject = NodeId::Iri("https://example.org/s".to_string());
        let head = graph.first(&subject, &format!("{SH}in")).expect("in list");
        let RdfValue::Node(NodeId::Blank(label)) = head else {
            panic!("the list head is a blank node");
        };
        assert_eq!(
            graph.first_literal(&NodeId::Blank(label.clone()), &format!("{RDF}first")),
            Some("a")
        );
    }

    #[test]
    fn rejects_an_unknown_prefix() {
        let error = Graph::parse("nope:a nope:b nope:c .").expect_err("unknown prefix");
        assert!(error.contains("unknown prefix"), "{error}");
    }
}
