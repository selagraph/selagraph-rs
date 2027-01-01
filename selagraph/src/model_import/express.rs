//! EXPRESS schema import (Extension 1, *Schema import*; ISO 10303-11).
//!
//! An EXPRESS schema is read into the derived model: every `ENTITY` becomes
//! a class, its explicit attributes become slots (with `OPTIONAL`,
//! `LIST`/`SET`/`BAG`/`ARRAY` cardinality and entity-typed references
//! preserved), `SUBTYPE OF` becomes a class parent, and `ENUMERATION`
//! definitions become LML enums. Constructs the LML model has no equivalent
//! for — `SELECT` types, `DERIVE`, `INVERSE`, `UNIQUE`, `WHERE`, functions,
//! procedures, rules and schema references — are recorded as annotations on
//! the derived class (Extension 1, *Schema import*, SHALL 3).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::*;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Num(String),
    Punct(char),
    Eof,
}

#[derive(Debug, Clone)]
struct Token {
    tok: Tok,
    line: usize,
    column: usize,
}

fn express_error(location: &str, token: &Token, message: &str) -> Vec<Diagnostic> {
    vec![schema_diagnostic(
        location,
        format!(
            "the EXPRESS schema does not load at line {}, column {}: {message}",
            token.line, token.column
        ),
    )]
}

fn tokenize_express(text: &str, location: &str) -> Result<Vec<Token>, Vec<Diagnostic>> {
    let characters: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    let mut line = 1usize;
    let mut column = 1usize;
    while index < characters.len() {
        let character = characters[index];
        if character.is_whitespace() {
            if character == '\n' {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
            index += 1;
            continue;
        }
        if character == '(' && index + 1 < characters.len() && characters[index + 1] == '*' {
            let start_line = line;
            let start_column = column;
            index += 2;
            column += 2;
            let mut depth = 1usize;
            while index < characters.len() && depth > 0 {
                if characters[index] == '('
                    && index + 1 < characters.len()
                    && characters[index + 1] == '*'
                {
                    depth += 1;
                    index += 2;
                    column += 2;
                } else if characters[index] == '*'
                    && index + 1 < characters.len()
                    && characters[index + 1] == ')'
                {
                    depth -= 1;
                    index += 2;
                    column += 2;
                } else {
                    if characters[index] == '\n' {
                        line += 1;
                        column = 1;
                    } else {
                        column += 1;
                    }
                    index += 1;
                }
            }
            if depth > 0 {
                return Err(vec![schema_diagnostic(
                    location,
                    format!(
                        "the EXPRESS schema has an unterminated comment at line {start_line}, column {start_column}"
                    ),
                )]);
            }
            continue;
        }
        if character == '-' && index + 1 < characters.len() && characters[index + 1] == '-' {
            while index < characters.len() && characters[index] != '\n' {
                index += 1;
                column += 1;
            }
            continue;
        }
        if character == '\'' {
            let start_line = line;
            let start_column = column;
            index += 1;
            column += 1;
            let mut value = String::new();
            let mut closed = false;
            while index < characters.len() {
                if characters[index] == '\'' {
                    if index + 1 < characters.len() && characters[index + 1] == '\'' {
                        value.push('\'');
                        index += 2;
                        column += 2;
                        continue;
                    }
                    index += 1;
                    column += 1;
                    closed = true;
                    break;
                }
                if characters[index] == '\n' {
                    line += 1;
                    column = 1;
                } else {
                    column += 1;
                }
                value.push(characters[index]);
                index += 1;
            }
            if !closed {
                return Err(vec![schema_diagnostic(
                    location,
                    format!(
                        "the EXPRESS schema has an unterminated string at line {start_line}, column {start_column}"
                    ),
                )]);
            }
            tokens.push(Token {
                tok: Tok::Str(value),
                line: start_line,
                column: start_column,
            });
            continue;
        }
        if character.is_ascii_digit() {
            let start_line = line;
            let start_column = column;
            let mut number = String::new();
            while index < characters.len()
                && (characters[index].is_ascii_digit()
                    || characters[index] == '.'
                    || characters[index] == 'e'
                    || characters[index] == 'E'
                    || ((characters[index] == '+' || characters[index] == '-')
                        && (number.ends_with('e') || number.ends_with('E'))))
            {
                number.push(characters[index]);
                index += 1;
                column += 1;
            }
            tokens.push(Token {
                tok: Tok::Num(number),
                line: start_line,
                column: start_column,
            });
            continue;
        }
        if character.is_ascii_alphabetic() || character == '_' {
            let start_line = line;
            let start_column = column;
            let mut name = String::new();
            while index < characters.len()
                && (characters[index].is_ascii_alphanumeric() || characters[index] == '_')
            {
                name.push(characters[index]);
                index += 1;
                column += 1;
            }
            tokens.push(Token {
                tok: Tok::Ident(name),
                line: start_line,
                column: start_column,
            });
            continue;
        }
        tokens.push(Token {
            tok: Tok::Punct(character),
            line,
            column,
        });
        index += 1;
        column += 1;
    }
    tokens.push(Token {
        tok: Tok::Eof,
        line,
        column,
    });
    Ok(tokens)
}

/// An attribute type as EXPRESS writes it.
#[derive(Debug, Clone, PartialEq)]
enum ExpressType {
    Scalar(String),
    Named(String),
    Collection {
        collection: bool,
        required: bool,
        element: Box<ExpressType>,
        bounds: SlotBounds,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum AliasKind {
    Scalar(String),
    Named(String),
    Collection {
        collection: bool,
        required: bool,
        element: Box<ExpressType>,
        bounds: SlotBounds,
    },
    Enum(String),
    Select,
}

#[derive(Debug, Clone)]
struct EntityDecl {
    name: String,
    parent: Option<String>,
    is_abstract: bool,
    slots: Vec<DerivedSlot>,
    annotations: Vec<String>,
    description: Option<String>,
}

struct ExpressParser {
    tokens: Vec<Token>,
    position: usize,
    location: String,
    aliases: BTreeMap<String, AliasKind>,
    alias_annotations: BTreeMap<String, Vec<String>>,
    entities: Vec<EntityDecl>,
    entity_names: BTreeMap<String, String>,
    enums: Vec<DerivedEnum>,
    enum_names: BTreeMap<String, String>,
    annotations: Vec<String>,
    used_names: BTreeSet<String>,
}

impl ExpressParser {
    fn peek(&self) -> &Token {
        &self.tokens[self.position.min(self.tokens.len() - 1)]
    }

    fn peek_tok(&self) -> &Tok {
        &self.peek().tok
    }

    fn advance(&mut self) -> Token {
        let token = self.peek().clone();
        if self.position + 1 < self.tokens.len() {
            self.position += 1;
        }
        token
    }

    fn peek_keyword(&self, keyword: &str) -> bool {
        matches!(self.peek_tok(), Tok::Ident(name) if name.eq_ignore_ascii_case(keyword))
    }

    fn consume_keyword(&mut self, keyword: &str) -> bool {
        if self.peek_keyword(keyword) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect_keyword(&mut self, keyword: &str) -> Result<Token, Vec<Diagnostic>> {
        if self.peek_keyword(keyword) {
            Ok(self.advance())
        } else {
            Err(express_error(
                &self.location,
                self.peek(),
                &format!("expected `{keyword}`"),
            ))
        }
    }

    fn peek_punct(&self, character: char) -> bool {
        matches!(self.peek_tok(), Tok::Punct(current) if *current == character)
    }

    fn consume_punct(&mut self, character: char) -> bool {
        if self.peek_punct(character) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect_punct(&mut self, character: char) -> Result<Token, Vec<Diagnostic>> {
        if self.peek_punct(character) {
            Ok(self.advance())
        } else {
            Err(express_error(
                &self.location,
                self.peek(),
                &format!("expected `{character}`"),
            ))
        }
    }

    fn ident(&mut self, what: &str) -> Result<String, Vec<Diagnostic>> {
        let token = self.peek().clone();
        match token.tok.clone() {
            Tok::Ident(name) => {
                self.advance();
                Ok(name)
            }
            _ => Err(express_error(
                &self.location,
                &token,
                &format!("expected {what}"),
            )),
        }
    }

    fn skip_to_semicolon(&mut self) {
        while !matches!(self.peek_tok(), Tok::Eof) {
            let token = self.advance();
            if token.tok == Tok::Punct(';') {
                break;
            }
        }
    }

    fn skip_balanced(&mut self, open: char, close: char) {
        if !self.consume_punct(open) {
            return;
        }
        let mut depth = 1usize;
        while depth > 0 && !matches!(self.peek_tok(), Tok::Eof) {
            let token = self.advance();
            if token.tok == Tok::Punct(open) {
                depth += 1;
            } else if token.tok == Tok::Punct(close) {
                depth -= 1;
            }
        }
    }

    fn parse_schema(&mut self) -> Result<(), Vec<Diagnostic>> {
        let has_schema = if self.consume_keyword("SCHEMA") {
            let _name = self.ident("a schema name")?;
            self.expect_punct(';')?;
            true
        } else {
            false
        };
        loop {
            if matches!(self.peek_tok(), Tok::Eof) {
                if has_schema {
                    return Err(express_error(
                        &self.location,
                        self.peek(),
                        "expected `END_SCHEMA;`",
                    ));
                }
                break;
            }
            if self.peek_keyword("END_SCHEMA") {
                self.advance();
                self.expect_punct(';')?;
                break;
            }
            if self.peek_keyword("TYPE") {
                self.parse_type_decl()?;
            } else if self.peek_keyword("ENTITY") {
                self.parse_entity_decl()?;
            } else if self.peek_keyword("FUNCTION") {
                self.skip_block_unit("FUNCTION", "END_FUNCTION")?;
                self.annotations
                    .push("the EXPRESS function has no LML equivalent".to_string());
            } else if self.peek_keyword("PROCEDURE") {
                self.skip_block_unit("PROCEDURE", "END_PROCEDURE")?;
                self.annotations
                    .push("the EXPRESS procedure has no LML equivalent".to_string());
            } else if self.peek_keyword("RULE") {
                self.skip_block_unit("RULE", "END_RULE")?;
                self.annotations
                    .push("the EXPRESS rule has no LML equivalent".to_string());
            } else if self.peek_keyword("CONSTANT") {
                self.skip_block_unit("CONSTANT", "END_CONSTANT")?;
                self.annotations
                    .push("the EXPRESS constant block has no LML equivalent".to_string());
            } else if self.peek_keyword("USE") || self.peek_keyword("REFERENCE") {
                let keyword = if self.peek_keyword("USE") {
                    "USE"
                } else {
                    "REFERENCE"
                };
                self.advance();
                let _ = self.consume_keyword("FROM");
                let target = match self.peek_tok().clone() {
                    Tok::Ident(name) => {
                        self.advance();
                        name
                    }
                    _ => String::new(),
                };
                self.skip_to_semicolon();
                self.annotations.push(format!(
                    "the EXPRESS `{keyword} FROM {target}` has no LML equivalent"
                ));
            } else if self.peek_keyword("SCHEMA") {
                self.advance();
                let _ = self.ident("a schema name");
                self.skip_to_semicolon();
                self.annotations
                    .push("the nested EXPRESS schema has no LML equivalent".to_string());
            } else {
                return Err(express_error(
                    &self.location,
                    self.peek(),
                    "expected a declaration (`TYPE`, `ENTITY`, `FUNCTION`, `RULE`, `CONSTANT`, `USE`, `REFERENCE` or `END_SCHEMA`)",
                ));
            }
        }
        Ok(())
    }

    fn skip_block_unit(&mut self, start: &str, end: &str) -> Result<(), Vec<Diagnostic>> {
        self.expect_keyword(start)?;
        loop {
            if matches!(self.peek_tok(), Tok::Eof) {
                return Err(express_error(
                    &self.location,
                    self.peek(),
                    &format!("expected `{end};`"),
                ));
            }
            if self.peek_keyword(end) {
                self.advance();
                self.expect_punct(';')?;
                return Ok(());
            }
            self.advance();
        }
    }

    fn parse_type_decl(&mut self) -> Result<(), Vec<Diagnostic>> {
        self.expect_keyword("TYPE")?;
        let name = self.ident("a type name")?;
        self.expect_punct('=')?;
        if self.peek_keyword("EXTENSIBLE") || self.peek_keyword("ENUMERATION") {
            let _ = self.consume_keyword("EXTENSIBLE");
            if self.consume_keyword("ENUMERATION") {
                let _ = self.consume_keyword("OF");
                self.expect_punct('(')?;
                let mut values = Vec::new();
                loop {
                    let value = self.ident("an enumeration value")?;
                    values.push(value);
                    if self.consume_punct(',') {
                        continue;
                    }
                    break;
                }
                self.expect_punct(')')?;
                let enum_name = self.unique_name(&name);
                self.enum_names.insert(name.clone(), enum_name.clone());
                self.aliases
                    .insert(name.clone(), AliasKind::Enum(enum_name.clone()));
                self.enums.push(DerivedEnum {
                    name: enum_name,
                    description: None,
                    values,
                });
                self.skip_to_semicolon();
                self.finish_type_decl(&name)?;
                return Ok(());
            }
        }
        if self.consume_keyword("SELECT") {
            self.skip_balanced('(', ')');
            self.aliases.insert(name.clone(), AliasKind::Select);
            self.alias_annotations
                .entry(name.clone())
                .or_default()
                .push(format!(
                    "the SELECT type `{name}` has no LML equivalent; slots of it are `String`"
                ));
            self.skip_to_semicolon();
            self.finish_type_decl(&name)?;
            return Ok(());
        }
        let type_spec = self.parse_type_spec()?;
        self.aliases.insert(
            name.clone(),
            match type_spec {
                ExpressType::Scalar(scalar) => AliasKind::Scalar(scalar),
                ExpressType::Named(named) => AliasKind::Named(named),
                ExpressType::Collection {
                    collection,
                    required,
                    element,
                    bounds,
                } => AliasKind::Collection {
                    collection,
                    required,
                    element,
                    bounds,
                },
            },
        );
        self.consume_punct(';');
        self.finish_type_decl(&name)?;
        Ok(())
    }

    fn finish_type_decl(&mut self, name: &str) -> Result<(), Vec<Diagnostic>> {
        let mut saw_where = false;
        loop {
            if matches!(self.peek_tok(), Tok::Eof) {
                return Err(express_error(
                    &self.location,
                    self.peek(),
                    &format!("expected `END_TYPE;` for `{name}`"),
                ));
            }
            if self.peek_keyword("END_TYPE") {
                self.advance();
                self.expect_punct(';')?;
                break;
            }
            if self.consume_keyword("WHERE") {
                saw_where = true;
                continue;
            }
            self.advance();
        }
        if saw_where {
            self.alias_annotations
                .entry(name.to_string())
                .or_default()
                .push(format!(
                    "the type `{name}` declares a WHERE rule, which has no LML equivalent"
                ));
        }
        Ok(())
    }

    fn parse_type_spec(&mut self) -> Result<ExpressType, Vec<Diagnostic>> {
        let token = self.peek().clone();
        if let Tok::Ident(keyword) = token.tok.clone() {
            let upper = keyword.to_ascii_uppercase();
            match upper.as_str() {
                "LIST" | "SET" | "BAG" | "ARRAY" => {
                    self.advance();
                    let mut lower = 0u32;
                    let mut upper: Option<u32> = None;
                    if self.consume_punct('[') {
                        if let Tok::Num(value) = self.peek_tok().clone() {
                            self.advance();
                            lower = value.parse().unwrap_or(0);
                        }
                        self.consume_punct(':');
                        if matches!(self.peek_tok(), Tok::Punct('?')) {
                            self.advance();
                        } else if let Tok::Num(value) = self.peek_tok().clone() {
                            self.advance();
                            upper = value.parse::<u32>().ok();
                        }
                        self.expect_punct(']')?;
                    }
                    let _ = self.consume_keyword("OF");
                    let unique = self.consume_keyword("UNIQUE");
                    let element = self.parse_type_spec()?;
                    let collection = upper.map(|upper| upper > 1).unwrap_or(true);
                    let required = lower > 0;
                    let bounds = SlotBounds {
                        min_items: Some(lower as u64),
                        max_items: upper.map(|upper| upper as u64),
                        unique_items: unique,
                        ..Default::default()
                    };
                    return Ok(ExpressType::Collection {
                        collection,
                        required,
                        element: Box::new(element),
                        bounds,
                    });
                }
                "OPTIONAL" => {
                    self.advance();
                    return self.parse_type_spec();
                }
                "INTEGER" => {
                    self.advance();
                    return Ok(ExpressType::Scalar("Integer".to_string()));
                }
                "REAL" | "NUMBER" => {
                    self.advance();
                    return Ok(ExpressType::Scalar("Number".to_string()));
                }
                "BOOLEAN" | "LOGICAL" => {
                    self.advance();
                    return Ok(ExpressType::Scalar("Boolean".to_string()));
                }
                "STRING" | "BINARY" | "GENERIC" | "GENERIC_ENTITY" => {
                    self.advance();
                    if self.consume_punct('(') {
                        let mut depth = 1usize;
                        while depth > 0 && !matches!(self.peek_tok(), Tok::Eof) {
                            let token = self.advance();
                            if token.tok == Tok::Punct('(') {
                                depth += 1;
                            } else if token.tok == Tok::Punct(')') {
                                depth -= 1;
                            }
                        }
                        if upper == "STRING" {
                            self.annotations.push(
                                "the EXPRESS STRING length facet has no LML equivalent".to_string(),
                            );
                        }
                    }
                    return Ok(ExpressType::Scalar("String".to_string()));
                }
                _ => {
                    self.advance();
                    return Ok(ExpressType::Named(keyword));
                }
            }
        }
        Err(express_error(&self.location, &token, "expected a type"))
    }

    fn parse_entity_decl(&mut self) -> Result<(), Vec<Diagnostic>> {
        self.expect_keyword("ENTITY")?;
        let name = self.ident("an entity name")?;
        let mut parent = None;
        let mut is_abstract = false;
        let mut annotations = Vec::new();
        let mut subtype_parents = Vec::new();
        // Header clauses until `;`.
        while !self.consume_punct(';') {
            if matches!(self.peek_tok(), Tok::Eof) {
                return Err(express_error(
                    &self.location,
                    self.peek(),
                    &format!("expected `;` after the header of `{name}`"),
                ));
            }
            if self.consume_keyword("ABSTRACT") {
                is_abstract = true;
                continue;
            }
            if self.consume_keyword("SUBTYPE") {
                let _ = self.consume_keyword("OF");
                self.expect_punct('(')?;
                loop {
                    let value = self.ident("a supertype name")?;
                    subtype_parents.push(value);
                    if self.consume_punct(',') {
                        continue;
                    }
                    break;
                }
                self.expect_punct(')')?;
                continue;
            }
            if self.peek_keyword("SUPERTYPE") || self.peek_keyword("ENTITY") {
                let keyword = if self.peek_keyword("SUPERTYPE") {
                    "SUPERTYPE"
                } else {
                    "ENTITY"
                };
                self.advance();
                if self.consume_keyword("OF") {
                    self.skip_balanced('(', ')');
                }
                annotations.push(format!(
                    "the entity `{name}` declares a `{keyword}` clause, which has no LML equivalent"
                ));
                continue;
            }
            // Skip any remaining header token.
            self.advance();
        }
        if let Some(first) = subtype_parents.first() {
            parent = Some(first.clone());
            for extra in subtype_parents.iter().skip(1) {
                annotations.push(format!(
                    "the entity `{name}` has the additional supertype `{extra}`, which has no LML equivalent"
                ));
            }
        }
        let mut slots = Vec::new();
        let mut section = String::new();
        loop {
            if matches!(self.peek_tok(), Tok::Eof) {
                return Err(express_error(
                    &self.location,
                    self.peek(),
                    &format!("expected `END_ENTITY;` for `{name}`"),
                ));
            }
            if self.peek_keyword("END_ENTITY") {
                self.advance();
                self.expect_punct(';')?;
                break;
            }
            let mut switched = false;
            for keyword in ["DERIVE", "INVERSE", "UNIQUE", "WHERE"] {
                if self.peek_keyword(keyword) {
                    self.advance();
                    if section != keyword {
                        annotations.push(format!(
                            "the entity `{name}` declares {keyword} clauses, which have no LML equivalent"
                        ));
                    }
                    section = keyword.to_string();
                    switched = true;
                    break;
                }
            }
            if switched {
                continue;
            }
            if !section.is_empty() {
                self.skip_to_semicolon();
                continue;
            }
            let before = self.position;
            self.parse_entity_attribute(&name, &mut slots, &mut annotations)?;
            if self.position == before {
                return Err(express_error(
                    &self.location,
                    self.peek(),
                    &format!("unexpected token in the body of entity `{name}`"),
                ));
            }
        }
        self.entities.push(EntityDecl {
            name,
            parent,
            is_abstract,
            slots,
            annotations,
            description: None,
        });
        Ok(())
    }

    fn parse_entity_attribute(
        &mut self,
        entity: &str,
        slots: &mut Vec<DerivedSlot>,
        annotations: &mut Vec<String>,
    ) -> Result<(), Vec<Diagnostic>> {
        if !matches!(self.peek_tok(), Tok::Ident(_)) {
            return Err(express_error(
                &self.location,
                self.peek(),
                &format!("expected an attribute declaration in entity `{entity}`"),
            ));
        }
        // A redeclared attribute: `SELF\Super.attr : type;`.
        if self.peek_keyword("SELF") {
            let next = self.tokens.get(self.position + 1).map(|token| &token.tok);
            if matches!(next, Some(Tok::Punct('\\'))) {
                self.advance();
                let mut name = String::new();
                while !matches!(self.peek_tok(), Tok::Punct(':') | Tok::Eof) {
                    let token = self.advance();
                    if let Tok::Ident(part) = token.tok {
                        name = part;
                    }
                }
                self.consume_punct(':');
                let _ = self.parse_type_spec();
                self.consume_punct(';');
                annotations.push(format!(
                    "the redeclared attribute `{name}` of `{entity}` has no LML equivalent"
                ));
                return Ok(());
            }
        }
        let mut names = Vec::new();
        loop {
            let name = self.ident("an attribute name")?;
            names.push(name);
            if self.consume_punct(',') {
                continue;
            }
            break;
        }
        self.expect_punct(':')?;
        let optional = self.consume_keyword("OPTIONAL");
        let type_spec = self.parse_type_spec()?;
        self.expect_punct(';')?;
        let mut resolved = self.resolve_express_type(&type_spec, annotations);
        if optional {
            resolved.required = false;
        }
        for name in names {
            let slot_name = sanitize_slot_name(&name);
            if slot_name != name {
                push_unique(
                    annotations,
                    format!("the attribute `{name}` was renamed to `{slot_name}` for LML"),
                );
            }
            let slot = DerivedSlot {
                name: slot_name,
                type_name: resolved.type_name.clone(),
                required: resolved.required,
                collection: resolved.collection,
                pattern: None,
                values: resolved.values.clone(),
                default: None,
                description: None,
                bounds: resolved.bounds.clone(),
                const_value: None,
            };
            push_or_merge_slot(slots, slot);
        }
        Ok(())
    }

    fn resolve_express_type(
        &mut self,
        type_spec: &ExpressType,
        annotations: &mut Vec<String>,
    ) -> ResolvedExpressType {
        match type_spec {
            ExpressType::Scalar(scalar) => ResolvedExpressType {
                type_name: scalar.clone(),
                required: true,
                collection: false,
                values: Vec::new(),
                bounds: SlotBounds::default(),
            },
            ExpressType::Named(named) => {
                self.resolve_named(named, annotations, &mut BTreeSet::new())
            }
            ExpressType::Collection {
                collection,
                required,
                element,
                bounds,
            } => {
                let mut inner = self.resolve_express_type(element, annotations);
                inner.collection |= *collection;
                inner.required = *required;
                merge_bounds(&mut inner.bounds, bounds);
                inner
            }
        }
    }

    fn resolve_named(
        &mut self,
        name: &str,
        annotations: &mut Vec<String>,
        visiting: &mut BTreeSet<String>,
    ) -> ResolvedExpressType {
        if let Some(annotations_for_name) = self.alias_annotations.get(name) {
            for annotation in annotations_for_name {
                push_unique(annotations, annotation.clone());
            }
        }
        if !visiting.insert(name.to_string()) {
            return ResolvedExpressType {
                type_name: "String".to_string(),
                required: true,
                collection: false,
                values: Vec::new(),
                bounds: SlotBounds::default(),
            };
        }
        let result = match self.aliases.get(name).cloned() {
            Some(AliasKind::Scalar(scalar)) => ResolvedExpressType {
                type_name: scalar,
                required: true,
                collection: false,
                values: Vec::new(),
                bounds: SlotBounds::default(),
            },
            Some(AliasKind::Enum(enum_name)) => ResolvedExpressType {
                type_name: enum_name,
                required: true,
                collection: false,
                values: Vec::new(),
                bounds: SlotBounds::default(),
            },
            Some(AliasKind::Select) => ResolvedExpressType {
                type_name: "String".to_string(),
                required: true,
                collection: false,
                values: Vec::new(),
                bounds: SlotBounds::default(),
            },
            Some(AliasKind::Named(named)) => self.resolve_named(&named, annotations, visiting),
            Some(AliasKind::Collection {
                collection,
                required,
                element,
                bounds: alias_bounds,
            }) => {
                let mut inner = match element.as_ref() {
                    ExpressType::Scalar(scalar) => ResolvedExpressType {
                        type_name: scalar.clone(),
                        required: true,
                        collection: false,
                        values: Vec::new(),
                        bounds: SlotBounds::default(),
                    },
                    ExpressType::Named(named) => self.resolve_named(named, annotations, visiting),
                    ExpressType::Collection {
                        collection,
                        required,
                        element,
                        bounds,
                    } => {
                        let mut inner = match element.as_ref() {
                            ExpressType::Scalar(scalar) => ResolvedExpressType {
                                type_name: scalar.clone(),
                                required: true,
                                collection: false,
                                values: Vec::new(),
                                bounds: SlotBounds::default(),
                            },
                            ExpressType::Named(named) => {
                                self.resolve_named(named, annotations, visiting)
                            }
                            _ => ResolvedExpressType::string(),
                        };
                        inner.collection |= *collection;
                        inner.required = *required;
                        merge_bounds(&mut inner.bounds, bounds);
                        inner
                    }
                };
                inner.collection |= collection;
                inner.required = required;
                merge_bounds(&mut inner.bounds, &alias_bounds);
                inner
            }
            None => {
                let upper = name.to_ascii_uppercase();
                let scalar = match upper.as_str() {
                    "INTEGER" => Some("Integer"),
                    "REAL" | "NUMBER" => Some("Number"),
                    "BOOLEAN" | "LOGICAL" => Some("Boolean"),
                    "STRING" | "BINARY" | "GENERIC" => Some("String"),
                    _ => None,
                };
                if let Some(scalar) = scalar {
                    ResolvedExpressType {
                        type_name: scalar.to_string(),
                        required: true,
                        collection: false,
                        values: Vec::new(),
                        bounds: SlotBounds::default(),
                    }
                } else {
                    let class_name = self
                        .entity_names
                        .get(name)
                        .cloned()
                        .unwrap_or_else(|| self.sanitize_type_name(name));
                    ResolvedExpressType {
                        type_name: class_name,
                        required: true,
                        collection: false,
                        values: Vec::new(),
                        bounds: SlotBounds::default(),
                    }
                }
            }
        };
        visiting.remove(name);
        result
    }

    fn sanitize_type_name(&self, name: &str) -> String {
        self.entity_names
            .get(name)
            .cloned()
            .unwrap_or_else(|| sanitize_name(name, "Value"))
    }

    fn unique_name(&mut self, name: &str) -> String {
        let base = sanitize_name(name, "Model");
        if self.used_names.insert(base.clone()) {
            return base;
        }
        for index in 2.. {
            let candidate = format!("{base}_{index}");
            if self.used_names.insert(candidate.clone()) {
                return candidate;
            }
        }
        unreachable!("the loop returns a unique name")
    }
}

#[derive(Debug, Clone, Default)]
struct ResolvedExpressType {
    type_name: String,
    required: bool,
    collection: bool,
    values: Vec<String>,
    bounds: SlotBounds,
}

impl ResolvedExpressType {
    fn string() -> Self {
        ResolvedExpressType {
            type_name: "String".to_string(),
            required: true,
            collection: false,
            values: Vec::new(),
            bounds: SlotBounds::default(),
        }
    }
}

pub(super) fn derive_express(
    location: &str,
    text: &str,
    _path: Option<&Path>,
    _dependencies: &mut Vec<PathBuf>,
) -> Result<DerivedModel, Vec<Diagnostic>> {
    let tokens = tokenize_express(text, location)?;
    let mut parser = ExpressParser {
        tokens,
        position: 0,
        location: location.to_string(),
        aliases: BTreeMap::new(),
        alias_annotations: BTreeMap::new(),
        entities: Vec::new(),
        entity_names: BTreeMap::new(),
        enums: Vec::new(),
        enum_names: BTreeMap::new(),
        annotations: Vec::new(),
        used_names: BTreeSet::new(),
    };
    parser.parse_schema()?;
    if parser.entities.is_empty() && parser.enums.is_empty() {
        return Err(vec![schema_diagnostic(
            location,
            "the EXPRESS schema declares no entity or type to derive a class from".to_string(),
        )]);
    }
    // Assign each entity its class name, resolving case-insensitive
    // references (`ATTR : Quantity` for `ENTITY Quantity`).
    let entity_list: Vec<String> = parser
        .entities
        .iter()
        .map(|entity| entity.name.clone())
        .collect();
    let mut class_names = BTreeMap::new();
    for name in &entity_list {
        let class_name = parser.unique_name(name);
        class_names.insert(name.clone(), class_name.clone());
        parser.entity_names.insert(name.clone(), class_name);
    }
    for name in entity_list.clone() {
        let class_name = class_names.get(&name).cloned().unwrap_or_default();
        if let Some(entity) = parser.entities.iter().find(|entity| entity.name == name) {
            parser
                .entity_names
                .insert(entity.name.to_ascii_lowercase(), class_name.clone());
        }
    }
    // Resolve entity-typed attribute names (case-insensitive) now that every
    // entity class name is known.
    let mut classes = Vec::new();
    for entity in &parser.entities {
        let class_name = class_names
            .get(&entity.name)
            .cloned()
            .unwrap_or_else(|| sanitize_name(&entity.name, "Entity"));
        let parent = entity.parent.as_ref().map(|parent| {
            class_names
                .get(parent)
                .cloned()
                .unwrap_or_else(|| sanitize_name(parent, "Entity"))
        });
        let slots = entity
            .slots
            .iter()
            .map(|slot| {
                let type_name = entity_type_name(&slot.type_name, &class_names, &parser.enum_names);
                DerivedSlot {
                    type_name,
                    ..slot.clone()
                }
            })
            .collect();
        classes.push(DerivedClass {
            name: class_name,
            parent,
            description: entity.description.clone(),
            annotations: entity.annotations.clone(),
            slots,
            is_abstract: entity.is_abstract,
            closed: false,
        });
    }
    // Report slot types that name neither a scalar, a derived class nor an
    // enum of the schema.
    let known_class_names: BTreeSet<String> = class_names.values().cloned().collect();
    let known_enum_names: BTreeSet<String> = parser.enum_names.values().cloned().collect();
    for class in &mut classes {
        for slot in &class.slots {
            let known_scalar = matches!(
                slot.type_name.as_str(),
                "String" | "Integer" | "Number" | "Boolean"
            );
            if !known_scalar
                && !known_class_names.contains(&slot.type_name)
                && !known_enum_names.contains(&slot.type_name)
            {
                let annotation = format!(
                    "the type `{}` of attribute `{}` resolves to no declaration in the schema",
                    slot.type_name, slot.name
                );
                push_unique(&mut class.annotations, annotation);
            }
        }
    }
    let schema_annotations = parser.annotations.clone();
    if let Some(first) = classes.first_mut() {
        for annotation in schema_annotations {
            push_unique(&mut first.annotations, annotation);
        }
    }
    Ok(DerivedModel {
        uri: None,
        classes,
        enums: parser.enums.clone(),
    })
}

/// Resolve an entity name in a slot type to its class name across EXPRESS's
/// case-insensitive identifiers, and an enum name to its rendered enum name.
fn entity_type_name(
    type_name: &str,
    class_names: &BTreeMap<String, String>,
    enum_names: &BTreeMap<String, String>,
) -> String {
    for (name, class_name) in class_names {
        if name.eq_ignore_ascii_case(type_name) {
            return class_name.clone();
        }
    }
    for (name, enum_name) in enum_names {
        if name.eq_ignore_ascii_case(type_name) {
            return enum_name.clone();
        }
    }
    type_name.to_string()
}
