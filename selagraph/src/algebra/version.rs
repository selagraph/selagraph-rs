//! Versions and version schemes (Extension 6, *Versions*; Extension 9,
//! *Versions*).
//!
//! A version is a version string parsed by a declarative version scheme. Two
//! versions of the same scheme compare by their components; versions of
//! different schemes do not order. The built-in scheme is `semver` (Semantic
//! Versioning 2.0.0): `MAJOR.MINOR.PATCH` with an optional pre-release and
//! build metadata. A document or model may declare further schemes as
//! `version.scheme` (or `versionian.version-scheme`) nodes with an identifier,
//! a pattern and an order of comparison:
//!
//! ```text
//! {
//! type: version.scheme
//! id: release
//! pattern: "major.minor.patch"
//! order: [minor, major, patch]
//! }
//! ```
//!
//! The pattern names the components of the version string; the order names
//! the order in which the components compare.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::core::{Document, Node, Value};

/// The version schemes the engine knows by default, in registration order.
pub const VERSION_SCHEMES: &[&str] = &["semver"];

/// Whether `scheme` is a built-in version scheme.
pub fn is_known_scheme(scheme: &str) -> bool {
    VERSION_SCHEMES.contains(&scheme.trim())
}

/// The built-in version schemes as the register message lists them.
pub fn register_listing() -> String {
    VERSION_SCHEMES.join(", ")
}

/// A version error: an unknown scheme or a string that does not parse under
/// its scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionError {
    /// The scheme is not a registered version scheme.
    UnknownScheme(String),
    /// The version string does not parse under the scheme.
    Invalid {
        /// The scheme the version declares.
        scheme: String,
        /// The version string.
        value: String,
        /// Why the string does not parse.
        reason: String,
    },
}

/// A pre-release identifier of a semantic version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreReleaseIdentifier {
    /// A numeric identifier (`1`, `2`).
    Numeric(u64),
    /// An alphanumeric identifier (`alpha`, `rc.1`'s `rc`).
    Alphanumeric(String),
}

impl Ord for PreReleaseIdentifier {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (PreReleaseIdentifier::Numeric(left), PreReleaseIdentifier::Numeric(right)) => {
                left.cmp(right)
            }
            (PreReleaseIdentifier::Numeric(_), PreReleaseIdentifier::Alphanumeric(_)) => {
                Ordering::Less
            }
            (PreReleaseIdentifier::Alphanumeric(_), PreReleaseIdentifier::Numeric(_)) => {
                Ordering::Greater
            }
            (
                PreReleaseIdentifier::Alphanumeric(left),
                PreReleaseIdentifier::Alphanumeric(right),
            ) => left.cmp(right),
        }
    }
}

impl PartialOrd for PreReleaseIdentifier {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The parsed components of a semantic version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Semver {
    /// The major version.
    pub major: u64,
    /// The minor version.
    pub minor: u64,
    /// The patch version.
    pub patch: u64,
    /// The pre-release identifiers, in order.
    pub pre_release: Vec<PreReleaseIdentifier>,
    /// The build metadata identifiers, in order (ignored for precedence).
    pub build: Vec<String>,
}

impl Semver {
    /// Parse a semantic version string.
    pub fn parse(text: &str) -> Result<Semver, String> {
        let (main, build) = match text.split_once('+') {
            Some((main, build)) => (main, Some(build)),
            None => (text, None),
        };
        if let Some(build) = build {
            if build.is_empty() || !valid_identifiers(build) {
                return Err(
                    "the build metadata is not a dot-separated list of identifiers".to_string(),
                );
            }
        }
        let (core, pre_release) = match main.split_once('-') {
            Some((core, pre_release)) => (core, Some(pre_release)),
            None => (main, None),
        };
        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() != 3 {
            return Err("a semantic version has three components, `MAJOR.MINOR.PATCH`".to_string());
        }
        let mut numbers = [0u64; 3];
        for (index, part) in parts.iter().enumerate() {
            if part.is_empty() || !part.chars().all(|character| character.is_ascii_digit()) {
                return Err(format!("the component `{part}` is not a number"));
            }
            if part.len() > 1 && part.starts_with('0') {
                return Err(format!("the component `{part}` has a leading zero"));
            }
            numbers[index] = part
                .parse::<u64>()
                .map_err(|_| format!("the component `{part}` is out of range"))?;
        }
        let mut pre = Vec::new();
        if let Some(pre_release) = pre_release {
            if pre_release.is_empty() || !valid_identifiers(pre_release) {
                return Err(
                    "the pre-release is not a dot-separated list of identifiers".to_string()
                );
            }
            for identifier in pre_release.split('.') {
                let numeric = identifier
                    .chars()
                    .all(|character| character.is_ascii_digit());
                if numeric {
                    if identifier.len() > 1 && identifier.starts_with('0') {
                        return Err(format!(
                            "the pre-release identifier `{identifier}` has a leading zero"
                        ));
                    }
                    let number = identifier.parse::<u64>().map_err(|_| {
                        format!("the pre-release identifier `{identifier}` is out of range")
                    })?;
                    pre.push(PreReleaseIdentifier::Numeric(number));
                } else {
                    pre.push(PreReleaseIdentifier::Alphanumeric(identifier.to_string()));
                }
            }
        }
        let build = match build {
            Some(build) => build.split('.').map(str::to_string).collect(),
            None => Vec::new(),
        };
        Ok(Semver {
            major: numbers[0],
            minor: numbers[1],
            patch: numbers[2],
            pre_release: pre,
            build,
        })
    }

    /// The precedence of two semantic versions (Semantic Versioning 2.0.0).
    fn precedence(&self, other: &Semver) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(
                || match (self.pre_release.is_empty(), other.pre_release.is_empty()) {
                    (true, true) => Ordering::Equal,
                    (true, false) => Ordering::Greater,
                    (false, true) => Ordering::Less,
                    (false, false) => self.pre_release.cmp(&other.pre_release),
                },
            )
    }
}

fn valid_identifiers(text: &str) -> bool {
    text.split('.').all(|identifier| {
        !identifier.is_empty()
            && identifier
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
    })
}

/// A token of a version-scheme pattern: literal text or a component capture.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PatternToken {
    Literal(String),
    Component(String),
}

/// A declarative version scheme: an identifier, a pattern naming its
/// components and the order in which the components compare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionScheme {
    /// The identifier of the scheme (`semver`, `release`, …).
    pub id: String,
    /// The pattern of the version string (`major.minor.patch`).
    pub pattern: String,
    /// The order in which the components compare; empty follows the pattern.
    pub order: Vec<String>,
    /// The components of the pattern, in pattern order.
    components: Vec<String>,
    /// The pattern tokens.
    tokens: Vec<PatternToken>,
}

/// An invalid version-scheme declaration: the slot at fault and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionSchemeError {
    /// The slot of the declaration at fault (`id`, `pattern` or `order`).
    pub slot: &'static str,
    /// The value at fault, where there is one.
    pub value: Option<String>,
    /// Why the declaration is invalid.
    pub message: String,
}

fn component_name_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn parse_pattern(pattern: &str) -> Result<(Vec<PatternToken>, Vec<String>), VersionSchemeError> {
    let text = pattern.trim();
    if text.is_empty() {
        return Err(VersionSchemeError {
            slot: "pattern",
            value: Some(pattern.to_string()),
            message: "a version scheme pattern is empty".to_string(),
        });
    }
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut components: Vec<String> = Vec::new();
    if text.contains('{') {
        let mut index = 0usize;
        let mut literal = String::new();
        while index < chars.len() {
            match chars[index] {
                '{' => {
                    if !literal.is_empty() {
                        tokens.push(PatternToken::Literal(std::mem::take(&mut literal)));
                    }
                    index += 1;
                    let start = index;
                    while index < chars.len() && chars[index] != '}' {
                        index += 1;
                    }
                    if index >= chars.len() {
                        return Err(VersionSchemeError {
                            slot: "pattern",
                            value: Some(text.to_string()),
                            message: "the pattern has an unclosed `{`".to_string(),
                        });
                    }
                    let name: String = chars[start..index].iter().collect();
                    let name = name.trim().to_string();
                    if name.is_empty() || !name.chars().all(component_name_char) {
                        return Err(VersionSchemeError {
                            slot: "pattern",
                            value: Some(name.clone()),
                            message: format!("`{name}` is not a component name"),
                        });
                    }
                    if name.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                        return Err(VersionSchemeError {
                            slot: "pattern",
                            value: Some(name.clone()),
                            message: format!("`{name}` is not a component name"),
                        });
                    }
                    if components.contains(&name) {
                        return Err(VersionSchemeError {
                            slot: "pattern",
                            value: Some(name.clone()),
                            message: format!("the component `{name}` is named twice"),
                        });
                    }
                    components.push(name.clone());
                    tokens.push(PatternToken::Component(name));
                    index += 1;
                }
                '}' => {
                    return Err(VersionSchemeError {
                        slot: "pattern",
                        value: Some(text.to_string()),
                        message: "the pattern has a `}` without `{`".to_string(),
                    });
                }
                character => {
                    literal.push(character);
                    index += 1;
                }
            }
        }
        if !literal.is_empty() {
            tokens.push(PatternToken::Literal(literal));
        }
    } else {
        let mut index = 0usize;
        let mut literal = String::new();
        while index < chars.len() {
            let character = chars[index];
            if character.is_alphabetic() || character == '_' {
                if !literal.is_empty() {
                    tokens.push(PatternToken::Literal(std::mem::take(&mut literal)));
                }
                let start = index;
                while index < chars.len() && component_name_char(chars[index]) {
                    index += 1;
                }
                let name: String = chars[start..index].iter().collect();
                if components.contains(&name) {
                    return Err(VersionSchemeError {
                        slot: "pattern",
                        value: Some(name.clone()),
                        message: format!("the component `{name}` is named twice"),
                    });
                }
                components.push(name.clone());
                tokens.push(PatternToken::Component(name));
            } else {
                literal.push(character);
                index += 1;
            }
        }
        if !literal.is_empty() {
            tokens.push(PatternToken::Literal(literal));
        }
    }
    if components.is_empty() {
        return Err(VersionSchemeError {
            slot: "pattern",
            value: Some(text.to_string()),
            message: "the pattern names no component".to_string(),
        });
    }
    let mut previous_component = false;
    for token in &tokens {
        match token {
            PatternToken::Component(_) if previous_component => {
                return Err(VersionSchemeError {
                    slot: "pattern",
                    value: Some(text.to_string()),
                    message: "two components are adjacent with no separator between them"
                        .to_string(),
                });
            }
            PatternToken::Component(_) => previous_component = true,
            PatternToken::Literal(_) => previous_component = false,
        }
    }
    Ok((tokens, components))
}

impl VersionScheme {
    /// Define a version scheme of `id`, `pattern` and comparison `order`.
    pub fn new(
        id: &str,
        pattern: &str,
        order: &[String],
    ) -> Result<VersionScheme, VersionSchemeError> {
        let id = id.trim();
        if id.is_empty() {
            return Err(VersionSchemeError {
                slot: "id",
                value: Some(id.to_string()),
                message: "a version scheme has no `id`".to_string(),
            });
        }
        if !id
            .chars()
            .all(|character| character.is_alphanumeric() || matches!(character, '_' | '-' | '.'))
        {
            return Err(VersionSchemeError {
                slot: "id",
                value: Some(id.to_string()),
                message: format!("`{id}` is not a version scheme identifier"),
            });
        }
        let (tokens, components) = parse_pattern(pattern)?;
        let mut seen = Vec::new();
        for name in order {
            if !components.contains(name) {
                return Err(VersionSchemeError {
                    slot: "order",
                    value: Some(name.clone()),
                    message: format!(
                        "the order names `{name}`, which is not a component of the pattern"
                    ),
                });
            }
            if seen.contains(name) {
                return Err(VersionSchemeError {
                    slot: "order",
                    value: Some(name.clone()),
                    message: format!("the order names `{name}` twice"),
                });
            }
            seen.push(name.clone());
        }
        Ok(VersionScheme {
            id: id.to_string(),
            pattern: pattern.trim().to_string(),
            order: order.to_vec(),
            components,
            tokens,
        })
    }

    /// The components of the pattern, in pattern order.
    pub fn components(&self) -> &[String] {
        &self.components
    }

    fn comparison_order(&self) -> Vec<String> {
        if self.order.is_empty() {
            return self.components.clone();
        }
        let mut order = self.order.clone();
        for component in &self.components {
            if !order.contains(component) {
                order.push(component.clone());
            }
        }
        order
    }

    /// Parse `value` under this scheme.
    pub fn parse(&self, value: &str) -> Result<Version, String> {
        let text = value.trim();
        if text.is_empty() {
            return Err("the version string is empty".to_string());
        }
        let mut position = 0usize;
        let mut fields: Vec<(String, String)> = Vec::with_capacity(self.components.len());
        for (index, token) in self.tokens.iter().enumerate() {
            match token {
                PatternToken::Literal(literal) => {
                    if !text[position..].starts_with(literal.as_str()) {
                        return Err(format!(
                            "expected `{literal}` at character {}",
                            text[..position].chars().count() + 1
                        ));
                    }
                    position += literal.len();
                }
                PatternToken::Component(name) => {
                    let terminator = match self.tokens.get(index + 1) {
                        Some(PatternToken::Literal(literal)) if !literal.is_empty() => {
                            Some(literal.as_str())
                        }
                        _ => None,
                    };
                    let rest = &text[position..];
                    let captured = match terminator {
                        Some(terminator) => {
                            let Some(offset) = rest.find(terminator) else {
                                return Err(format!(
                                    "the component `{name}` is not followed by `{terminator}`"
                                ));
                            };
                            if offset == 0 {
                                return Err(format!("the component `{name}` is empty"));
                            }
                            let captured = rest[..offset].to_string();
                            position += offset;
                            captured
                        }
                        None => {
                            if rest.is_empty() {
                                return Err(format!("the component `{name}` is missing"));
                            }
                            let captured = rest.to_string();
                            position = text.len();
                            captured
                        }
                    };
                    if captured.chars().any(char::is_whitespace) {
                        return Err(format!(
                            "the component `{name}` contains whitespace (`{captured}`)"
                        ));
                    }
                    fields.push((name.clone(), captured));
                }
            }
        }
        if position != text.len() {
            return Err(format!("unexpected trailing text `{}`", &text[position..]));
        }
        Ok(Version {
            scheme: self.id.clone(),
            value: text.to_string(),
            components: VersionComponents::Declared {
                fields,
                order: self.comparison_order(),
            },
        })
    }
}

/// The parsed components of a version under its scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionComponents {
    /// The components of a semantic version.
    Semver(Semver),
    /// The fields of a version parsed by a declarative scheme, and the order
    /// in which they compare.
    Declared {
        /// The component name and value pairs, in pattern order.
        fields: Vec<(String, String)>,
        /// The component names in comparison order.
        order: Vec<String>,
    },
}

/// A version: a version string parsed under its scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// The identifier of the scheme (`semver`).
    pub scheme: String,
    /// The version string as written.
    pub value: String,
    /// The parsed components.
    pub components: VersionComponents,
}

fn compare_scalar(left: &str, right: &str) -> Ordering {
    match (left.parse::<i128>(), right.parse::<i128>()) {
        (Ok(left), Ok(right)) => left.cmp(&right),
        _ => left.cmp(right),
    }
}

fn field_value<'a>(fields: &'a [(String, String)], name: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(field, _)| field == name)
        .map(|(_, value)| value.as_str())
}

impl Version {
    /// Parse `value` under `scheme`, using the built-in schemes only.
    pub fn parse(scheme: &str, value: &str) -> Result<Version, VersionError> {
        VersionRegistry::builtin().parse(scheme, value)
    }

    /// Parse `value` under `scheme`, resolving the scheme through `registry`
    /// (the built-in schemes and the schemes the document declares).
    pub fn parse_in(
        registry: &VersionRegistry,
        scheme: &str,
        value: &str,
    ) -> Result<Version, VersionError> {
        registry.parse(scheme, value)
    }

    /// The version as written.
    pub fn render(&self) -> String {
        self.value.clone()
    }

    /// Order two versions of the same scheme by their components; two
    /// versions of different schemes do not order (`None`).
    pub fn compare(&self, other: &Version) -> Option<Ordering> {
        if self.scheme != other.scheme {
            return None;
        }
        match (&self.components, &other.components) {
            (VersionComponents::Semver(left), VersionComponents::Semver(right)) => {
                Some(left.precedence(right))
            }
            (
                VersionComponents::Declared {
                    fields: left,
                    order: left_order,
                },
                VersionComponents::Declared {
                    fields: right,
                    order: right_order,
                },
            ) => {
                let order = if left_order.is_empty() {
                    right_order
                } else {
                    left_order
                };
                for name in order {
                    let left_value = field_value(left, name);
                    let right_value = field_value(right, name);
                    let ordering = match (left_value, right_value) {
                        (Some(left), Some(right)) => compare_scalar(left, right),
                        (None, None) => Ordering::Equal,
                        (None, Some(_)) => Ordering::Less,
                        (Some(_), None) => Ordering::Greater,
                    };
                    if ordering != Ordering::Equal {
                        return Some(ordering);
                    }
                }
                Some(Ordering::Equal)
            }
            _ => None,
        }
    }
}

/// A registry of version schemes: the built-in `semver` scheme and the
/// schemes the document declares.
#[derive(Debug, Clone)]
pub struct VersionRegistry {
    schemes: BTreeMap<String, VersionScheme>,
}

impl Default for VersionRegistry {
    fn default() -> Self {
        VersionRegistry::builtin()
    }
}

impl VersionRegistry {
    /// The built-in registry: `semver`.
    pub fn builtin() -> Self {
        let mut registry = VersionRegistry {
            schemes: BTreeMap::new(),
        };
        if let Ok(semver) = VersionScheme::new(
            "semver",
            "major.minor.patch",
            &[
                "major".to_string(),
                "minor".to_string(),
                "patch".to_string(),
            ],
        ) {
            registry.register(semver);
        }
        registry
    }

    /// The built-in schemes and the schemes the document declares.
    pub fn from_document(document: &Document) -> Self {
        let mut registry = VersionRegistry::builtin();
        for node in scheme_nodes(document) {
            if let Ok(scheme) = VersionScheme::from_node(node) {
                registry.register(scheme);
            }
        }
        registry
    }

    /// Register a scheme; a later scheme of the same identifier replaces it.
    pub fn register(&mut self, scheme: VersionScheme) {
        self.schemes.insert(scheme.id.clone(), scheme);
    }

    /// The scheme registered under `id` (matched case-insensitively after an
    /// exact match).
    pub fn get(&self, id: &str) -> Option<&VersionScheme> {
        let id = id.trim();
        self.schemes.get(id).or_else(|| {
            self.schemes
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(id))
                .map(|(_, scheme)| scheme)
        })
    }

    /// Whether `id` is a registered scheme.
    pub fn is_known(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    /// The registered schemes as the register message lists them.
    pub fn listing(&self) -> String {
        self.schemes
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Parse `value` under `scheme`.
    pub fn parse(&self, scheme: &str, value: &str) -> Result<Version, VersionError> {
        let id = scheme.trim();
        let Some(definition) = self.get(id) else {
            return Err(VersionError::UnknownScheme(id.to_string()));
        };
        let trimmed = value.trim();
        if definition.id.eq_ignore_ascii_case("semver") {
            return Semver::parse(trimmed)
                .map(|components| Version {
                    scheme: definition.id.clone(),
                    value: trimmed.to_string(),
                    components: VersionComponents::Semver(components),
                })
                .map_err(|reason| VersionError::Invalid {
                    scheme: definition.id.clone(),
                    value: trimmed.to_string(),
                    reason,
                });
        }
        definition
            .parse(trimmed)
            .map_err(|reason| VersionError::Invalid {
                scheme: definition.id.clone(),
                value: trimmed.to_string(),
                reason,
            })
    }
}

/// Whether `node` declares a version scheme (`version.scheme`,
/// `versionian.version-scheme` or a `*.version-scheme`).
pub fn is_scheme_node(node: &Node) -> bool {
    let type_value = node.type_value.trim();
    if matches!(
        type_value,
        "version.scheme"
            | "versionian.version-scheme"
            | "version.version-scheme"
            | "version-scheme"
    ) || type_value.ends_with(".version-scheme")
    {
        return true;
    }
    match type_value.rsplit_once('.') {
        Some((module, leaf)) => leaf == "scheme" && matches!(module, "version" | "versionian"),
        None => false,
    }
}

/// The identifier a version scheme node declares: its `id` or its `id` slot.
pub fn scheme_node_id(node: &Node) -> Option<String> {
    if let Some(id) = &node.id {
        if !id.trim().is_empty() {
            return Some(id.trim().to_string());
        }
    }
    match node.slots.get("id") {
        Some(Value::Text(id)) if !id.trim().is_empty() => Some(id.trim().to_string()),
        Some(Value::Number(number)) => Some(number.to_string()),
        _ => None,
    }
}

/// The pattern a version scheme node declares.
pub fn scheme_node_pattern(node: &Node) -> Option<String> {
    match node.slots.get("pattern") {
        Some(Value::Text(pattern)) => Some(pattern.clone()),
        Some(Value::Number(number)) => Some(number.to_string()),
        _ => None,
    }
}

/// The comparison order a version scheme node declares.
pub fn scheme_node_order(node: &Node) -> Vec<String> {
    match node.slots.get("order") {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::Text(name) => Some(name.trim().to_string()),
                Value::Number(number) => Some(number.to_string()),
                _ => None,
            })
            .filter(|name| !name.is_empty())
            .collect(),
        Some(Value::Text(text)) => text
            .split(|character: char| character == ',' || character.is_whitespace())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

impl VersionScheme {
    /// Read a version scheme from a `version.scheme` node: its `id`, its
    /// `pattern` and its `order`.
    pub fn from_node(node: &Node) -> Result<VersionScheme, VersionSchemeError> {
        let id = scheme_node_id(node).ok_or_else(|| VersionSchemeError {
            slot: "id",
            value: None,
            message: "a version scheme has no `id`".to_string(),
        })?;
        let pattern = scheme_node_pattern(node).ok_or_else(|| VersionSchemeError {
            slot: "pattern",
            value: None,
            message: format!("the version scheme `{id}` has no `pattern`"),
        })?;
        let order = scheme_node_order(node);
        VersionScheme::new(&id, &pattern, &order)
    }
}

/// Every version-scheme node of the document, in graph order.
pub fn scheme_nodes(document: &Document) -> Vec<&Node> {
    fn collect<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
        if is_scheme_node(node) {
            out.push(node);
        }
        for value in node.slots.values() {
            collect_in_value(value, out);
        }
        for value in &node.content {
            collect_in_value(value, out);
        }
    }
    fn collect_in_value<'a>(value: &'a Value, out: &mut Vec<&'a Node>) {
        match value {
            Value::Node(node) => collect(node, out),
            Value::List(items) => {
                for item in items {
                    collect_in_value(item, out);
                }
            }
            Value::Map(map) => {
                for item in map.values() {
                    collect_in_value(item, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    collect(&document.root, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_components() {
        let old = Version::parse("semver", "1.2.3").unwrap();
        let new = Version::parse("semver", "1.3.0").unwrap();
        assert_eq!(old.compare(&new), Some(Ordering::Less));
        assert_eq!(old.compare(&old), Some(Ordering::Equal));
        assert_eq!(old.render(), "1.2.3");
    }

    #[test]
    fn a_prerelease_precedes_its_release() {
        let pre = Version::parse("semver", "1.0.0-alpha").unwrap();
        let alpha = Version::parse("semver", "1.0.0-alpha.1").unwrap();
        let release = Version::parse("semver", "1.0.0").unwrap();
        assert_eq!(pre.compare(&alpha), Some(Ordering::Less));
        assert_eq!(alpha.compare(&release), Some(Ordering::Less));
        let build = Version::parse("semver", "1.0.0+build.5").unwrap();
        assert_eq!(release.compare(&build), Some(Ordering::Equal));
        assert_ne!(release, build, "the build metadata is part of the content");
    }

    #[test]
    fn a_version_string_that_does_not_parse_is_a_diagnostic() {
        assert!(matches!(
            Version::parse("semver", "one.two.three"),
            Err(VersionError::Invalid { .. })
        ));
        assert!(matches!(
            Version::parse("semver", "1.2"),
            Err(VersionError::Invalid { .. })
        ));
        assert!(matches!(
            Version::parse("semver", "01.2.3"),
            Err(VersionError::Invalid { .. })
        ));
    }

    #[test]
    fn an_unknown_scheme_is_an_unknown_scheme_error() {
        assert_eq!(
            Version::parse("nosuch", "1.2.3"),
            Err(VersionError::UnknownScheme("nosuch".to_string()))
        );
        assert!(register_listing().contains("semver"));
    }

    #[test]
    fn versions_of_different_schemes_do_not_order() {
        let left = Version {
            scheme: "a".to_string(),
            value: "1.0.0".to_string(),
            components: VersionComponents::Semver(Semver::parse("1.0.0").unwrap()),
        };
        let right = Version {
            scheme: "b".to_string(),
            value: "1.0.0".to_string(),
            components: VersionComponents::Semver(Semver::parse("1.0.0").unwrap()),
        };
        assert_eq!(left.compare(&right), None);
    }

    #[test]
    fn a_declared_scheme_parses_and_compares_by_its_order() {
        let scheme = VersionScheme::new(
            "release",
            "major.minor.patch",
            &[
                "minor".to_string(),
                "major".to_string(),
                "patch".to_string(),
            ],
        )
        .unwrap();
        assert_eq!(scheme.components(), ["major", "minor", "patch"]);
        let mut registry = VersionRegistry::builtin();
        registry.register(scheme);
        assert!(registry.listing().contains("release"));
        let first = Version::parse_in(&registry, "release", "1.2.3").unwrap();
        let second = Version::parse_in(&registry, "release", "2.1.9").unwrap();
        assert_eq!(first.compare(&second), Some(Ordering::Greater));
        assert_eq!(
            Version::parse_in(&registry, "release", "1.2").unwrap_err(),
            VersionError::Invalid {
                scheme: "release".to_string(),
                value: "1.2".to_string(),
                reason: "the component `minor` is not followed by `.`".to_string(),
            }
        );
        let braced = VersionScheme::new(
            "v",
            "v{major}.{minor}",
            &["major".to_string(), "minor".to_string()],
        )
        .unwrap();
        assert_eq!(braced.parse("v1.2").unwrap().render(), "v1.2");
        assert!(braced.parse("1.2").is_err());
    }

    #[test]
    fn an_invalid_scheme_declaration_names_its_slot() {
        let missing = VersionScheme::new("", "major.minor", &[]).unwrap_err();
        assert_eq!(missing.slot, "id");
        let empty = VersionScheme::new("x", "", &[]).unwrap_err();
        assert_eq!(empty.slot, "pattern");
        let adjacent = VersionScheme::new("x", "{major}{minor}", &[]).unwrap_err();
        assert_eq!(adjacent.slot, "pattern");
        let bad_order = VersionScheme::new(
            "x",
            "major.minor",
            &["major".to_string(), "patch".to_string()],
        )
        .unwrap_err();
        assert_eq!(bad_order.slot, "order");
    }

    #[test]
    fn a_document_declares_its_version_schemes() {
        let document = crate::parser::parse(
            "{\ntype: version.scheme\nid: release\npattern: \"major.minor.patch\"\norder: [minor, major, patch]\n}\n",
        )
        .unwrap();
        let nodes = scheme_nodes(&document);
        assert_eq!(nodes.len(), 1);
        let scheme = VersionScheme::from_node(nodes[0]).unwrap();
        assert_eq!(scheme.id, "release");
        let registry = VersionRegistry::from_document(&document);
        assert!(registry.is_known("release"));
        let low = registry.parse("release", "1.2.0").unwrap();
        let high = registry.parse("release", "1.10.0").unwrap();
        assert_eq!(low.compare(&high), Some(Ordering::Less));
    }
}
