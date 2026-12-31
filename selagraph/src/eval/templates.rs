//! Templates and views (Extension 4).
//!
//! A template is a typed model constructor: `template name(parameters) ->
//! type { body }` declares parameters, a result type and a body whose slots
//! fill the result node. A view binds a type to its default projection:
//! `view <type> { show: <projection> }`.
//!
//! [`Templates`] is the registry a document declares; the evaluator builds it
//! from the document graph ([`Templates::from_document`]) and resolves a call
//! against it ([`call_template`]). A call evaluates its arguments, binds the
//! parameters, checks the arity and the parameter types (`SG-Type-011`), checks
//! the named slots against the vocabulary where the result type is loaded
//! (`SG-Type-012`), evaluates the body and yields a node of the result type.
//!
//! The body of a template is a content block or an expression. Its slot lines
//! are expressions: `term: c.designation` evaluates `c.designation` in the
//! scope of the parameters. A text value that is a plain phrase (it does not
//! parse as an expression, or names no bound parameter) stays literal; a node
//! value carrying a `text` slot (a text record such as a designation) fills
//! the slot with its text.

use std::collections::BTreeMap;

use super::evaluate_content;
use super::expr::{self, Argument, Context, TraceKind};
use super::is_message_value;
use crate::core::{Diagnostic, Document, Node, Value};

/// A template declaration: `template name(parameters) -> type { body }`.
#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    /// The name of the template.
    pub name: String,
    /// The declared parameters, in order.
    pub parameters: Vec<Parameter>,
    /// The result type value (`iso-standard.term`).
    pub result_type: String,
    /// Whether the result type is written as a list (`[iso-standard.term]`).
    pub result_is_list: bool,
    /// The declaration node: its slots are the body slots and its content the
    /// body content.
    pub declaration: Node,
}

/// A parameter of a template.
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    /// The name of the parameter.
    pub name: String,
    /// The type of the parameter, where declared.
    pub type_name: Option<String>,
    /// The default value text, where declared.
    pub default: Option<String>,
}

impl Parameter {
    /// Whether the parameter is the block parameter (`content`).
    pub fn is_content(&self) -> bool {
        self.type_name.as_deref() == Some("content")
    }
}

/// A view declaration: `view <type> { show: <projection> }`.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// The type value the view binds.
    pub type_value: String,
    /// The projection the `show:` declaration names.
    pub show: String,
}

/// The templates and views a document declares, by template name and by type
/// value.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Templates {
    /// The templates, by name.
    pub templates: BTreeMap<String, Template>,
    /// The views, by the type value they bind.
    pub views: BTreeMap<String, View>,
}

impl Templates {
    /// Read the `template` and `view` declarations of a document and of its
    /// loaded model profiles. A document-local declaration overrides a model
    /// declaration of the same name or type.
    pub fn from_document(document: &Document) -> Self {
        let mut templates = Templates::default();
        collect_model_declarations(document, &mut templates);
        collect_declarations(&document.root, &mut templates);
        templates
    }

    /// The template declared under `name`.
    pub fn template(&self, name: &str) -> Option<&Template> {
        self.templates.get(name)
    }

    /// The view declared for the type value `type_value`.
    pub fn view(&self, type_value: &str) -> Option<&View> {
        self.views.get(type_value)
    }
}

fn collect_model_declarations(document: &Document, out: &mut Templates) {
    let vocabulary = &document.vocabulary;
    for module in vocabulary.modules.values() {
        for profile in &module.profiles {
            for declaration in &profile.templates {
                if let Some(template) = template_from_decl(vocabulary, &module.name, declaration) {
                    out.templates
                        .entry(template.name.clone())
                        .or_insert(template);
                }
            }
            for view in &profile.views {
                let type_value = vocabulary.qualify_type_name(&module.name, &view.type_value);
                out.views.entry(type_value.clone()).or_insert(View {
                    type_value,
                    show: view.show.clone(),
                });
            }
        }
    }
}

/// Build the template registry entry for a template a model profile declares,
/// qualifying its parameter and result types in the declaring module and
/// reading its body through the document template parser.
fn template_from_decl(
    vocabulary: &crate::lml::Vocabulary,
    module: &str,
    declaration: &crate::lml::TemplateDecl,
) -> Option<Template> {
    let parameters: Vec<String> = declaration
        .params
        .iter()
        .map(|parameter| {
            let mut text = parameter.name.clone();
            if let Some(type_name) = &parameter.type_name {
                text.push_str(&format!(
                    ": {}",
                    vocabulary.qualify_type_name(module, type_name)
                ));
            }
            if let Some(default) = &parameter.default {
                text.push_str(&format!(" = {default}"));
            }
            text
        })
        .collect();
    let returns = declaration
        .returns
        .as_deref()
        .map(|name| vocabulary.qualify_type_name(module, name))
        .unwrap_or_else(|| "node".to_string());
    let head = format!(
        "template {}({}) -> {}",
        declaration.name,
        parameters.join(", "),
        returns
    );
    let mut declaration_node =
        crate::parser::parse_model_template_declaration(&head, &declaration.body)?;
    declaration_node.span = None;
    declaration_node.type_span = None;
    declaration_node.slot_spans.clear();
    declaration_node.content_spans.clear();
    template_from_node(&declaration_node)
}

fn collect_declarations(node: &Node, out: &mut Templates) {
    for value in &node.content {
        let Value::Node(child) = value else {
            continue;
        };
        match child.type_value.as_str() {
            "template" => {
                if let Some(template) = template_from_node(child) {
                    out.templates.insert(template.name.clone(), template);
                }
            }
            "view" => {
                if let Some(view) = view_from_node(child) {
                    out.views.insert(view.type_value.clone(), view);
                }
            }
            _ => {}
        }
        collect_declarations(child, out);
    }
}

fn head_of(node: &Node) -> Option<&str> {
    match node.slots.get("head") {
        Some(Value::Text(head)) => Some(head.as_str()),
        _ => None,
    }
}

/// Read a `template name(parameters) -> type` declaration head.
fn template_from_node(node: &Node) -> Option<Template> {
    let head = head_of(node)?;
    let rest = head.strip_prefix("template")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_start();
    let open = rest.find('(')?;
    let name = rest[..open].trim();
    if name.is_empty() {
        return None;
    }
    let close = matching_paren(rest, open)?;
    let parameters = parse_parameters(&rest[open + 1..close]);
    let after = rest[close + 1..].trim();
    let (result_is_list, result_type) = match after.strip_prefix("->") {
        Some(result) => {
            let result = result.trim();
            match result
                .strip_prefix('[')
                .and_then(|inner| inner.strip_suffix(']'))
            {
                Some(inner) => (true, inner.trim().to_string()),
                None => (false, result.to_string()),
            }
        }
        None => (false, String::new()),
    };
    let result_type = if result_type.is_empty() {
        "node".to_string()
    } else {
        result_type
    };
    Some(Template {
        name: name.to_string(),
        parameters,
        result_type,
        result_is_list,
        declaration: node.clone(),
    })
}

/// Read a `view <type>` declaration head and its `show:` slot.
fn view_from_node(node: &Node) -> Option<View> {
    let head = head_of(node)?;
    let rest = head.strip_prefix("view")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let type_value = rest.trim();
    if type_value.is_empty() {
        return None;
    }
    let show = match node.slots.get("show") {
        Some(Value::Text(show)) => show.clone(),
        _ => String::new(),
    };
    Some(View {
        type_value: type_value.to_string(),
        show,
    })
}

/// The index of the `)` matching the `(` at `open`, respecting nested
/// parentheses and quoted strings.
fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_quotes = false;
    for (offset, character) in text[open..].char_indices() {
        match character {
            '"' => in_quotes = !in_quotes,
            '(' if !in_quotes => depth += 1,
            ')' if !in_quotes => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_parameters(text: &str) -> Vec<Parameter> {
    let mut parameters = Vec::new();
    for part in split_top_level(text) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (declaration, default) = split_default(part);
        let (name, type_name) = match declaration.split_once(':') {
            Some((name, type_name)) => (name.trim(), Some(type_name.trim().to_string())),
            None => (declaration.trim(), None),
        };
        if name.is_empty() {
            continue;
        }
        parameters.push(Parameter {
            name: name.to_string(),
            type_name: type_name.filter(|type_name| !type_name.is_empty()),
            default: default.map(|default| default.trim().to_string()),
        });
    }
    parameters
}

/// Split a parameter declaration from its `= default` at depth zero.
fn split_default(part: &str) -> (&str, Option<&str>) {
    let bytes = part.as_bytes();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => in_quotes = !in_quotes,
            b'[' | b'{' | b'(' if !in_quotes => depth += 1,
            b']' | b'}' | b')' if !in_quotes => depth = depth.saturating_sub(1),
            b'=' if !in_quotes && depth == 0 => {
                if bytes.get(index + 1) == Some(&b'=') {
                    index += 2;
                    continue;
                }
                let default = &part[index + 1..];
                return (&part[..index], Some(default));
            }
            _ => {}
        }
        index += 1;
    }
    (part, None)
}

/// Split on top-level commas, respecting brackets, braces, parentheses and
/// quoted strings.
fn split_top_level(text: &str) -> Vec<String> {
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
            '(' | '[' | '{' if !in_quotes => {
                depth += 1;
                current.push(character);
            }
            ')' | ']' | '}' if !in_quotes => {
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
}

/// Call a template: bind the arguments to the parameters, bind the call's
/// brace body to the block (`content`) parameter where one is supplied, check
/// the arguments, evaluate the body and yield a node of the result type (or a
/// list of nodes where the result type is a list).
///
/// Where the context carries a trace sink, the call is recorded with its
/// result (or the diagnostic it failed with).
pub fn call_template(
    template: &Template,
    arguments: &[Argument],
    values: &[Value],
    context: &Context<'_>,
    block: Option<&str>,
) -> Result<Value, Diagnostic> {
    let result = call_template_inner(template, arguments, values, context, block);
    if context.is_traced() {
        let label = format!("template {}", template.name);
        match &result {
            Ok(value) => context.record(
                TraceKind::Template,
                label,
                Some(expr::render_trace_value(value)),
                None,
            ),
            Err(diagnostic) => {
                context.record(TraceKind::Template, label, None, Some(diagnostic.clone()))
            }
        }
    }
    result
}

fn call_template_inner(
    template: &Template,
    arguments: &[Argument],
    values: &[Value],
    context: &Context<'_>,
    block: Option<&str>,
) -> Result<Value, Diagnostic> {
    if context.depth >= context.limits.depth {
        return Err(context.depth_exceeded("template", &template.name));
    }
    context.tick()?;
    let bindings = bind_template_arguments(template, arguments, values, context, block)?;
    evaluate_template_body(template, bindings, context)
}

/// Bind the call's arguments to the template's parameters and check them:
/// the arity, the parameter types and the body slots.
fn bind_template_arguments(
    template: &Template,
    arguments: &[Argument],
    values: &[Value],
    context: &Context<'_>,
    block: Option<&str>,
) -> Result<BTreeMap<String, Value>, Diagnostic> {
    let mut bindings = bind_parameters(template, arguments, values, context)?;
    if let Some(block) = block {
        match template
            .parameters
            .iter()
            .find(|parameter| parameter.is_content())
        {
            Some(parameter) => {
                bindings.insert(
                    parameter.name.clone(),
                    Value::Text(block.trim().to_string()),
                );
            }
            None => {
                return Err(Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Type-011".to_string(),
                    path: String::new(),
                    slot: None,
                    value: Some(template.name.clone()),
                    message: format!(
                        "the template `{}` declares no block parameter",
                        template.name
                    ),
                    span: template.declaration.span,
                })
            }
        }
    }
    for parameter in &template.parameters {
        if let Some(value) = bindings.get(&parameter.name) {
            check_argument_type(template, parameter, value, context)?;
        }
    }
    check_body_slots(template, context)?;
    Ok(bindings)
}

/// Evaluate a template body in the scope of its bound parameters and build
/// the result node (or list of nodes).
fn evaluate_template_body(
    template: &Template,
    bindings: BTreeMap<String, Value>,
    context: &Context<'_>,
) -> Result<Value, Diagnostic> {
    let mut inner = context.clone();
    for (name, value) in bindings {
        inner.bindings.insert(name, value);
    }
    inner.depth = context.depth + 1;
    let mut result = Node::new(template.result_type.clone());
    for (key, value) in template.body_entries() {
        let evaluated = evaluate_body_value(&value, &inner)?;
        result.slots.insert(key, unbox_text_node(evaluated));
    }
    let mut errors = Vec::new();
    let content = template.declaration.content.clone();
    result.content = evaluate_content(
        &result.type_value,
        content,
        &template.declaration.content_spans,
        &inner,
        &mut errors,
        None,
    );
    if let Some(diagnostic) = errors.into_iter().next() {
        return Err(diagnostic);
    }
    if template.result_is_list {
        Ok(Value::List(result.content))
    } else {
        Ok(Value::Node(Box::new(result)))
    }
}

impl Template {
    /// The body slot entries of the template: the declaration slots except
    /// `head`, then an `id` and a `locale` declaration, where the body carries
    /// them.
    pub fn body_entries(&self) -> Vec<(String, Value)> {
        let mut entries: Vec<(String, Value)> = self
            .declaration
            .slots
            .iter()
            .filter(|(key, _)| key.as_str() != "head")
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        if let Some(id) = &self.declaration.id {
            entries.push(("id".to_string(), Value::Text(id.clone())));
        }
        if let Some(locale) = &self.declaration.locale {
            entries.push(("locale".to_string(), Value::Text(locale.clone())));
        }
        entries
    }
}

/// Bind the call's arguments to the template's parameters: positional
/// arguments fill the parameters in order, named arguments by name, and a
/// parameter with a default takes its default where no argument supplies it.
fn bind_parameters(
    template: &Template,
    arguments: &[Argument],
    values: &[Value],
    context: &Context<'_>,
) -> Result<BTreeMap<String, Value>, Diagnostic> {
    let parameters = &template.parameters;
    if values.len() > parameters.len() {
        return Err(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Type-011".to_string(),
            path: String::new(),
            slot: None,
            value: Some(template.name.clone()),
            message: format!(
                "the template `{}` takes {} parameter(s), got {} argument(s)",
                template.name,
                parameters.len(),
                values.len()
            ),
            span: template.declaration.span,
        });
    }
    let mut bindings = BTreeMap::new();
    let mut positional = 0usize;
    for (index, value) in values.iter().enumerate() {
        let name = arguments
            .get(index)
            .and_then(|argument| argument.name.as_ref());
        match name {
            Some(name) => {
                if !parameters.iter().any(|parameter| &parameter.name == name) {
                    return Err(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Type-011".to_string(),
                        path: String::new(),
                        slot: Some(name.clone()),
                        value: Some(template.name.clone()),
                        message: format!(
                            "the template `{}` has no parameter `{name}`",
                            template.name
                        ),
                        span: template.declaration.span,
                    });
                }
                bindings.insert(name.clone(), value.clone());
            }
            None => {
                while positional < parameters.len()
                    && bindings.contains_key(&parameters[positional].name)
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
                        value: Some(template.name.clone()),
                        message: format!(
                            "the template `{}` takes {} parameter(s), got {} argument(s)",
                            template.name,
                            parameters.len(),
                            values.len()
                        ),
                        span: template.declaration.span,
                    });
                }
                bindings.insert(parameters[positional].name.clone(), value.clone());
                positional += 1;
            }
        }
    }
    for parameter in parameters {
        if bindings.contains_key(&parameter.name) {
            continue;
        }
        if let Some(default) = &parameter.default {
            bindings.insert(parameter.name.clone(), evaluate_default(default, context));
        } else if parameter.is_content() {
            bindings.insert(parameter.name.clone(), Value::Text(String::new()));
        } else {
            return Err(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Type-011".to_string(),
                path: String::new(),
                slot: Some(parameter.name.clone()),
                value: Some(template.name.clone()),
                message: format!(
                    "the template `{}` is missing the parameter `{}`",
                    template.name, parameter.name
                ),
                span: template
                    .declaration
                    .slot_spans
                    .get(&parameter.name)
                    .copied()
                    .or(template.declaration.span),
            });
        }
    }
    Ok(bindings)
}

/// Evaluate a parameter default: a quoted string, a literal number, boolean or
/// nil, or an expression.
fn evaluate_default(text: &str, context: &Context<'_>) -> Value {
    let trimmed = text.trim();
    if let Some(inner) = trimmed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    {
        return Value::Text(inner.to_string());
    }
    match trimmed {
        "true" => return Value::Boolean(true),
        "false" => return Value::Boolean(false),
        "nil" => return Value::Nil,
        _ => {}
    }
    if let Ok(number) = trimmed.parse::<f64>() {
        if number.is_finite() {
            return Value::Number(number);
        }
    }
    match expr::parse(trimmed) {
        Ok(expression) => expression
            .evaluate(context)
            .unwrap_or(Value::Text(trimmed.to_string())),
        Err(_) => Value::Text(trimmed.to_string()),
    }
}

fn type_error(
    template: &Template,
    parameter: &Parameter,
    required: &str,
    value: &Value,
) -> Diagnostic {
    let found = match value {
        Value::Node(node) => format!("a node of type `{}`", node.type_value),
        other => expr::describe_value(other).to_string(),
    };
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-Type-011".to_string(),
        path: String::new(),
        slot: Some(parameter.name.clone()),
        value: Some(required.to_string()),
        message: format!(
            "the parameter `{}` of the template `{}` requires `{required}`, got {found}",
            parameter.name, template.name
        ),
        span: template.declaration.span,
    }
}

fn check_argument_type(
    template: &Template,
    parameter: &Parameter,
    value: &Value,
    context: &Context<'_>,
) -> Result<(), Diagnostic> {
    let Some(type_name) = parameter.type_name.as_deref() else {
        return Ok(());
    };
    let type_name = type_name.trim();
    if type_name.is_empty() || matches!(type_name, "content" | "any" | "value") {
        return Ok(());
    }
    if let Some(inner) = type_name
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
    {
        let Value::List(items) = value else {
            return Err(type_error(template, parameter, type_name, value));
        };
        for item in items {
            check_value_type(template, parameter, inner.trim(), item, context)?;
        }
        return Ok(());
    }
    check_value_type(template, parameter, type_name, value, context)
}

fn check_value_type(
    template: &Template,
    parameter: &Parameter,
    type_name: &str,
    value: &Value,
    context: &Context<'_>,
) -> Result<(), Diagnostic> {
    let matches =
        match type_name {
            "string" | "text" | "String" | "Text" => matches!(value, Value::Text(_)),
            "number" | "integer" | "int" | "float" | "Number" | "Integer" => {
                matches!(value, Value::Number(_))
            }
            "quantity" | "Quantity" => matches!(value, Value::Quantity(_)),
            "boolean" | "bool" | "Boolean" => matches!(value, Value::Boolean(_)),
            "nil" | "null" => matches!(value, Value::Nil),
            "content" | "any" | "value" => true,
            _ => match value {
                Value::Node(node) => {
                    // A subclass satisfies a parameter typed by its superclass
                    // (Extension 4, *A subclass argument*): the type value is
                    // checked directly and through the superclass chain.
                    let vocabulary = &context.document.vocabulary;
                    node.type_value == type_name
                        || node.type_value.starts_with(&format!("{type_name}."))
                        || vocabulary.is_subtype(&node.type_value, type_name)
                        || node.type_value.split_once('.').is_some_and(|(module, _)| {
                            vocabulary.resolve_type_name(module, type_name).is_some_and(
                                |expected| vocabulary.is_subtype(&node.type_value, &expected),
                            )
                        })
                }
                _ => false,
            },
        };
    if matches {
        Ok(())
    } else {
        Err(type_error(template, parameter, type_name, value))
    }
}

/// Check the body slots of a template against the loaded vocabulary: a slot
/// the result type does not declare is `SG-Type-012`. Where the result type
/// names no loaded class the check is skipped.
fn check_body_slots(template: &Template, context: &Context<'_>) -> Result<(), Diagnostic> {
    let Some(class) = context.document.vocabulary.class(&template.result_type) else {
        return Ok(());
    };
    for (key, _) in template.body_entries() {
        if !class.slots.contains_key(&key) {
            return Err(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Type-012".to_string(),
                path: String::new(),
                slot: Some(key.clone()),
                value: Some(template.result_type.clone()),
                message: format!(
                    "the template `{}` fills `{key}`, which is not a slot of `{}`",
                    template.name, template.result_type
                ),
                span: template
                    .declaration
                    .slot_spans
                    .get(&key)
                    .copied()
                    .or(template.declaration.span),
            });
        }
    }
    Ok(())
}

/// Evaluate a template body value in the scope of the parameters.
fn evaluate_body_value(value: &Value, context: &Context<'_>) -> Result<Value, Diagnostic> {
    if is_message_value(value) {
        return crate::message::resolve(value, &context.locale, context);
    }
    match value {
        Value::Expression(text) => expr::parse(text)?.evaluate(context),
        Value::Text(text) => evaluate_text_expression(text, context),
        Value::List(items) => {
            let mut out = Vec::new();
            for item in items {
                out.push(evaluate_body_value(item, context)?);
            }
            Ok(Value::List(out))
        }
        Value::Map(map) => {
            let mut out = BTreeMap::new();
            for (key, value) in map {
                out.insert(key.clone(), evaluate_body_value(value, context)?);
            }
            Ok(Value::Map(out))
        }
        other => Ok(other.clone()),
    }
}

/// A template body slot value written as text is an expression when it parses
/// as one and names a bound parameter (or evaluates cleanly); a plain phrase
/// stays literal text.
fn evaluate_text_expression(text: &str, context: &Context<'_>) -> Result<Value, Diagnostic> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Value::Text(text.to_string()));
    }
    let expression = match expr::parse(trimmed) {
        Ok(expression) => expression,
        Err(_) => return Ok(Value::Text(text.to_string())),
    };
    match expression.evaluate(context) {
        Ok(value) => Ok(value),
        Err(diagnostic)
            if diagnostic.code == "SG-Unresolved-002" && !uses_binding(&expression, context) =>
        {
            Ok(Value::Text(text.to_string()))
        }
        Err(diagnostic) => Err(diagnostic),
    }
}

/// Whether an expression names a bound parameter.
fn uses_binding(expression: &expr::Expr, context: &Context<'_>) -> bool {
    use expr::Expr;
    match expression {
        Expr::Name(name) => context.bindings.contains_key(name),
        Expr::Number(_)
        | Expr::Quantity(_)
        | Expr::Temporal(_)
        | Expr::Interval(_)
        | Expr::Text(_)
        | Expr::Boolean(_)
        | Expr::Nil
        | Expr::Reference(_) => false,
        Expr::List(items) => items.iter().any(|item| uses_binding(item, context)),
        Expr::Step { target, .. } => uses_binding(target, context),
        Expr::Index { target, index } => {
            uses_binding(target, context) || uses_binding(index, context)
        }
        Expr::Predicate { target, predicate } | Expr::Where { target, predicate } => {
            uses_binding(target, context) || uses_binding(predicate, context)
        }
        Expr::Call { callee, args, .. } => {
            uses_binding(callee, context)
                || args
                    .iter()
                    .any(|argument| uses_binding(&argument.value, context))
        }
        Expr::Unary { operand, .. } => uses_binding(operand, context),
        Expr::Binary { left, right, .. } => {
            uses_binding(left, context) || uses_binding(right, context)
        }
        Expr::Pipeline { value, operation } => {
            uses_binding(value, context) || uses_binding(operation, context)
        }
        Expr::If {
            condition,
            then,
            otherwise,
        } => {
            uses_binding(condition, context)
                || uses_binding(then, context)
                || uses_binding(otherwise, context)
        }
        Expr::Match {
            value,
            arms,
            otherwise,
        } => {
            uses_binding(value, context)
                || arms.iter().any(|arm| uses_binding(&arm.result, context))
                || otherwise
                    .as_ref()
                    .is_some_and(|otherwise| uses_binding(otherwise, context))
        }
        Expr::Lambda { body, .. } => uses_binding(body, context),
    }
}

/// A node value that carries a `text` slot fills the slot with that text.
fn unbox_text_node(value: Value) -> Value {
    if let Value::Node(node) = &value {
        if let Some(Value::Text(text)) = node.slots.get("text") {
            return Value::Text(text.clone());
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMPLATING: &str = "\
use glossarist
use iso-standard

template term-entry(c: glossarist.concept) -> iso-standard.term {
  term: c.designation
  definition: c.definition
}

view iso-standard.term {
  show: term-entry
}

~~ Terms
type: iso-standard.section.terms

{ term-entry(#paddy) }
{ term-entry(#husked-rice) }

{
type: glossarist.concept
id: paddy
designation { text: paddy, locale: \"en\", status: preferred }
definition {
  text: rice in the husk
  source: #iso7301
}
}

{
type: glossarist.concept
id: husked-rice
designation { text: husked rice, locale: \"en\", status: preferred }
definition {
  text: rice after removal of the husk
  source: #iso7301
}
}
";

    fn document_from(source: &str) -> Document {
        crate::parser::parse(source).expect("the document parses")
    }

    #[test]
    fn a_template_declaration_is_registered_with_its_parameters_and_type() {
        let document = document_from(TEMPLATING);
        let templates = Templates::from_document(&document);
        let template = templates
            .template("term-entry")
            .expect("the template is registered");
        assert_eq!(template.name, "term-entry");
        assert_eq!(template.parameters.len(), 1);
        assert_eq!(template.parameters[0].name, "c");
        assert_eq!(
            template.parameters[0].type_name.as_deref(),
            Some("glossarist.concept")
        );
        assert_eq!(template.result_type, "iso-standard.term");
        assert!(!template.result_is_list);
    }

    #[test]
    fn a_view_is_registered_with_its_show_projection() {
        let document = document_from(TEMPLATING);
        let templates = Templates::from_document(&document);
        let view = templates
            .view("iso-standard.term")
            .expect("the view is registered");
        assert_eq!(view.type_value, "iso-standard.term");
        assert_eq!(view.show, "term-entry");
    }

    #[test]
    fn a_list_result_type_and_defaults_are_read() {
        let document = document_from(
            "template note(text: string, kind: string = \"note\") -> [iso-standard.note] {\n  text: text\n}\n",
        );
        let templates = Templates::from_document(&document);
        let template = templates
            .template("note")
            .expect("the template is registered");
        assert!(template.result_is_list);
        assert_eq!(template.result_type, "iso-standard.note");
        assert_eq!(template.parameters.len(), 2);
        assert_eq!(template.parameters[1].default.as_deref(), Some("\"note\""));
    }

    #[test]
    fn a_template_call_yields_a_node_of_the_result_type() {
        let document = document_from(TEMPLATING);
        let value = crate::eval::evaluate_expression(&document, "term-entry(#paddy)")
            .expect("the call evaluates");
        let Value::Node(node) = value else {
            panic!("expected a node, got {value:?}");
        };
        assert_eq!(node.type_value, "iso-standard.term");
        assert_eq!(
            node.slots.get("term"),
            Some(&Value::Text("paddy".to_string()))
        );
        assert_eq!(
            node.slots.get("definition"),
            Some(&Value::Text("rice in the husk".to_string()))
        );
    }

    #[test]
    fn a_template_call_fills_a_slot_in_an_expression_value() {
        let document = document_from(
            "\
template term-entry(c: glossarist.concept) -> iso-standard.term {
  term: c.designation
}

~~ Scope
type: iso-standard.section.scope
subject: = term-entry(#paddy)

{
type: glossarist.concept
id: paddy
designation { text: paddy }
}
",
        );
        let evaluated = crate::eval::evaluate(&document).expect("the document evaluates");
        let section = evaluated
            .root
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.type_value == "iso-standard.section.scope" => Some(node),
                _ => None,
            })
            .expect("the section is in the graph");
        let Some(Value::Node(node)) = section.slots.get("subject") else {
            panic!(
                "expected a node slot, got {:?}",
                section.slots.get("subject")
            );
        };
        assert_eq!(node.type_value, "iso-standard.term");
        assert_eq!(
            node.slots.get("term"),
            Some(&Value::Text("paddy".to_string()))
        );
    }

    #[test]
    fn an_unknown_template_call_is_sg_unresolved_010() {
        let document = document_from(TEMPLATING);
        let error = crate::eval::evaluate_expression(&document, "nosuch(#paddy)").unwrap_err();
        assert_eq!(error[0].code, "SG-Unresolved-010");
    }

    #[test]
    fn a_missing_argument_is_sg_type_011() {
        let document = document_from(TEMPLATING);
        let error = crate::eval::evaluate_expression(&document, "term-entry()").unwrap_err();
        assert_eq!(error[0].code, "SG-Type-011");
        assert_eq!(error[0].slot.as_deref(), Some("c"));
        assert!(error[0].message.contains("term-entry"));
    }

    #[test]
    fn a_surplus_argument_is_sg_type_011() {
        let document = document_from(TEMPLATING);
        let error =
            crate::eval::evaluate_expression(&document, "term-entry(#paddy, #paddy)").unwrap_err();
        assert_eq!(error[0].code, "SG-Type-011");
        assert!(error[0].message.contains("1 parameter"));
    }

    #[test]
    fn an_argument_of_the_wrong_type_is_sg_type_011() {
        let document = document_from(TEMPLATING);
        let error = crate::eval::evaluate_expression(&document, "term-entry(42)").unwrap_err();
        assert_eq!(error[0].code, "SG-Type-011");
        assert_eq!(error[0].slot.as_deref(), Some("c"));
        assert!(error[0].message.contains("glossarist.concept"));
        assert!(error[0].message.contains("a number"));
    }

    #[test]
    fn a_body_slot_the_result_type_does_not_declare_is_sg_type_012() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "selagraph-templates-{}-{unique}",
            std::process::id()
        ));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(
            models.join("m.lml"),
            "lml \"1.0\"\n\nmodels M {\n  class Term {\n    attribute term, String\n    attribute definition, String\n  }\n\n  class Concept {\n    attribute designation, String\n  }\n}\n",
        )
        .expect("the model file is written");
        let source = "\
use m from \"models/m.lml\"

template entry(c: m.concept) -> m.term {
  term: c.designation
  nosuch: c.designation
}

{
type: m.concept
id: paddy
designation: paddy
}
";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let error = crate::eval::evaluate_expression(&document, "entry(#paddy)").unwrap_err();
        assert_eq!(error[0].code, "SG-Type-012");
        assert_eq!(error[0].slot.as_deref(), Some("nosuch"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_template_that_fills_declared_slots_passes_the_vocabulary_check() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "selagraph-templates-ok-{}-{unique}",
            std::process::id()
        ));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(
            models.join("m.lml"),
            "lml \"1.0\"\n\nmodels M {\n  class Term {\n    attribute term, String\n    attribute definition, String\n  }\n\n  class Concept {\n    attribute designation, String\n  }\n}\n",
        )
        .expect("the model file is written");
        let source = "\
use m from \"models/m.lml\"

template entry(c: m.concept) -> m.term {
  term: c.designation
}

{
type: m.concept
id: paddy
designation: paddy
}
";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let value = crate::eval::evaluate_expression(&document, "entry(#paddy)")
            .expect("the template call evaluates");
        let Value::Node(node) = value else {
            panic!("expected a node, got {value:?}");
        };
        assert_eq!(node.type_value, "m.term");
        assert_eq!(
            node.slots.get("term"),
            Some(&Value::Text("paddy".to_string()))
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_recursive_template_is_bound_by_the_depth_budget() {
        // The default depth bound is 64; in an unoptimized build that many
        // recursive template frames need more stack than the test harness's
        // default thread allows. Run it on a thread with the stack the
        // conformance runner reserves for the same reason.
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(8 * 1024 * 1024)
                .spawn_scoped(scope, || {
                    let document =
                        document_from("template loop(x) -> demo.node {\n  { loop(x) }\n}\n");
                    let error = crate::eval::evaluate_expression(&document, "loop(1)").unwrap_err();
                    assert_eq!(error[0].code, "SG-Eval-003");
                    assert!(error[0].message.contains("loop"));
                })
                .expect("the test thread starts")
                .join()
                .expect("the depth bound is reported");
        });
    }

    #[test]
    fn evaluating_the_templating_sample_splices_the_term_nodes() {
        let document = document_from(TEMPLATING);
        let evaluated = crate::eval::evaluate(&document).expect("the document evaluates");
        let section = evaluated
            .root
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.type_value == "iso-standard.section.terms" => Some(node),
                _ => None,
            })
            .expect("the terms section is in the graph");
        let terms: Vec<&Node> = section
            .content
            .iter()
            .filter_map(|value| match value {
                Value::Node(node) if node.type_value == "iso-standard.term" => Some(node.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(
            terms.len(),
            2,
            "one term node per call: {:?}",
            section.content
        );
        assert_eq!(
            terms[0].slots.get("term"),
            Some(&Value::Text("paddy".to_string()))
        );
        assert_eq!(
            terms[0].slots.get("definition"),
            Some(&Value::Text("rice in the husk".to_string()))
        );
        assert_eq!(
            terms[1].slots.get("term"),
            Some(&Value::Text("husked rice".to_string()))
        );
        assert_eq!(
            terms[1].slots.get("definition"),
            Some(&Value::Text("rice after removal of the husk".to_string()))
        );
    }

    #[test]
    fn a_node_value_renders_its_text_contents() {
        let document = document_from(TEMPLATING);
        let designation = crate::eval::evaluate_expression(&document, "#paddy.designation")
            .expect("the step selects the designation");
        assert_eq!(crate::eval::render_value(&designation), "paddy");
        let term = crate::eval::evaluate_expression(&document, "term-entry(#paddy)")
            .expect("the call evaluates");
        assert_eq!(crate::eval::render_value(&term), "rice in the husk paddy");
    }

    #[test]
    fn an_inline_interpolation_splices_the_template_node_between_its_text() {
        let document = document_from(&format!(
            "{TEMPLATING}\nThe {{ term-entry(#paddy) }} term.\n"
        ));
        let evaluated = crate::eval::evaluate(&document).expect("the document evaluates");
        let section = evaluated
            .root
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.type_value == "iso-standard.section.terms" => Some(node),
                _ => None,
            })
            .expect("the terms section is in the graph");
        let spliced: Vec<String> = section
            .content
            .iter()
            .skip(4)
            .map(crate::eval::render_value)
            .collect();
        assert_eq!(
            spliced,
            vec![
                "The ".to_string(),
                "rice in the husk paddy".to_string(),
                " term.".to_string()
            ]
        );
    }

    #[test]
    fn the_template_sample_evaluates_its_assertion() {
        let source = "\
use glossarist
use iso-standard

template term-entry(c: glossarist.concept) -> iso-standard.term {
  term: c.designation
  definition: c.definition
}

~~ Terms
type: iso-standard.section.terms

{ term-entry(#paddy) }

assert count(sections[? type ~= \"*.section.terms\"]) == 1

{
type: glossarist.concept
id: paddy
designation { text: paddy, locale: \"en\", status: preferred }
definition {
  text: rice in the husk
  source: #iso7301
}
}
";
        let document = document_from(source);
        crate::eval::evaluate(&document).expect("the template sample evaluates");
    }

    #[test]
    fn a_template_body_expression_in_a_loop_splices_its_nodes() {
        let document = document_from(
            "\
template entry(c: glossarist.concept) -> iso-standard.term {
  term: c.designation
}

template entries(cs: [glossarist.concept]) -> [iso-standard.term] {
  for c in cs {
    { entry(c) }
  }
}

{
type: glossarist.concept
id: paddy
designation: paddy
}

~~ Terms
type: iso-standard.section.terms

call: = entries([#paddy])
",
        );
        let evaluated = crate::eval::evaluate(&document).expect("the document evaluates");
        let section = evaluated
            .root
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.type_value == "iso-standard.section.terms" => Some(node),
                _ => None,
            })
            .expect("the terms section is in the graph");
        let Value::List(items) = section.slots.get("call").unwrap() else {
            panic!("expected a list, got {:?}", section.slots.get("call"));
        };
        assert_eq!(items.len(), 1);
        let Value::Node(term) = &items[0] else {
            panic!("expected a node, got {:?}", items[0]);
        };
        assert_eq!(term.type_value, "iso-standard.term");
        assert_eq!(
            term.slots.get("term"),
            Some(&Value::Text("paddy".to_string()))
        );
    }

    #[test]
    fn a_call_body_fills_the_block_parameter() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\ntemplate callout(kind: string, body: content) -> iso-standard.admonition {\n  kind: kind\n  body: body\n}\n\n{ callout(\"warning\") { Do not exceed the stated dose. } }\n",
        );
        let evaluated = crate::eval::evaluate(&document).expect("the document evaluates");
        let admonition = evaluated
            .root
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.type_value == "iso-standard.section.scope" => {
                    node.content.iter().find_map(|value| match value {
                        Value::Node(node) if node.type_value == "iso-standard.admonition" => {
                            Some(node)
                        }
                        _ => None,
                    })
                }
                _ => None,
            })
            .expect("the call result is spliced as a node");
        assert_eq!(
            admonition.slots.get("kind"),
            Some(&Value::Text("warning".to_string()))
        );
        assert_eq!(
            admonition.slots.get("body"),
            Some(&Value::Text("Do not exceed the stated dose.".to_string()))
        );
    }

    #[test]
    fn content_on_a_template_with_no_block_parameter_is_sg_type_011() {
        let document = document_from(TEMPLATING);
        let error = crate::eval::evaluate_expression(&document, "term-entry(#paddy) { extra }")
            .unwrap_err();
        assert_eq!(error[0].code, "SG-Type-011");
        assert!(error[0].message.contains("term-entry"));
        assert!(error[0].message.contains("block parameter"));
    }
}
