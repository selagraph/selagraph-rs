//! Syntax highlighting of code blocks for the HTML projection
//! (selagraph/selagraph#72).
//!
//! [`highlight`] tokenizes the text of a `code` or `pseudocode` node by its
//! `surface` (`ruby`, `python`, `javascript`, `rust`, `json`, `yaml`, `sh`,
//! `sel`, with the usual short names) into escaped `<span class="tok-…">`
//! tokens. A surface no highlighter knows returns `None`, and the projection
//! falls back to plain escaped code.
//!
//! The tokenizer is a deterministic character scanner — no regular expression
//! backtracks, no panics on malformed input (an unterminated string or comment
//! runs to the end of its line or the end of the text), and every character is
//! HTML-escaped before it is written, so a code block can never inject markup.
//!
//! The token classes are `tok-keyword`, `tok-literal`, `tok-string`,
//! `tok-number`, `tok-comment`, `tok-key`, `tok-name`, `tok-operator` and
//! `tok-punctuation`.

use super::html_escape;

/// The languages the built-in highlighter tokenizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Language {
    Ruby,
    Python,
    JavaScript,
    Rust,
    Json,
    Yaml,
    Sh,
    Sel,
}

struct Spec {
    language: Language,
    keywords: &'static [&'static str],
    literals: &'static [&'static str],
    line_comment: Option<&'static str>,
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static [char],
    triple_quotes: bool,
    char_literals: bool,
    multiline_quotes: bool,
    json_keys: bool,
    yaml_keys: bool,
    sel_refs: bool,
    shell_vars: bool,
    ruby_vars: bool,
}

impl Spec {
    fn is_keyword(&self, word: &str) -> bool {
        self.keywords.contains(&word)
    }

    fn is_literal(&self, word: &str) -> bool {
        self.literals.contains(&word)
    }

    fn name_char(&self, character: char, next: Option<char>) -> bool {
        if character.is_alphanumeric() || character == '_' {
            return true;
        }
        match self.language {
            Language::Ruby => matches!(character, '?' | '!') && next != Some('='),
            Language::Sel => matches!(character, '-' | '.'),
            _ => false,
        }
    }
}

fn spec_for(surface: &str) -> Option<Spec> {
    let surface = surface.trim().to_ascii_lowercase();
    let spec = match surface.as_str() {
        "ruby" | "rb" => Spec {
            language: Language::Ruby,
            keywords: &[
                "alias",
                "and",
                "begin",
                "break",
                "case",
                "class",
                "def",
                "defined?",
                "do",
                "else",
                "elsif",
                "end",
                "ensure",
                "for",
                "if",
                "in",
                "module",
                "next",
                "not",
                "or",
                "redo",
                "rescue",
                "retry",
                "return",
                "self",
                "super",
                "then",
                "undef",
                "unless",
                "until",
                "when",
                "while",
                "yield",
                "require",
                "require_relative",
                "attr_reader",
                "attr_writer",
                "attr_accessor",
            ],
            literals: &["true", "false", "nil"],
            line_comment: Some("#"),
            block_comment: None,
            quotes: &['\'', '"', '`'],
            triple_quotes: false,
            char_literals: false,
            multiline_quotes: true,
            json_keys: false,
            yaml_keys: false,
            sel_refs: false,
            shell_vars: false,
            ruby_vars: true,
        },
        "python" | "py" => Spec {
            language: Language::Python,
            keywords: &[
                "and", "as", "assert", "async", "await", "break", "case", "class", "continue",
                "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if",
                "import", "in", "is", "lambda", "match", "nonlocal", "not", "or", "pass", "raise",
                "return", "try", "while", "with", "yield",
            ],
            literals: &["True", "False", "None"],
            line_comment: Some("#"),
            block_comment: None,
            quotes: &['\'', '"'],
            triple_quotes: true,
            char_literals: false,
            multiline_quotes: false,
            json_keys: false,
            yaml_keys: false,
            sel_refs: false,
            shell_vars: false,
            ruby_vars: false,
        },
        "javascript" | "js" | "typescript" | "ts" => Spec {
            language: Language::JavaScript,
            keywords: &[
                "async",
                "await",
                "break",
                "case",
                "catch",
                "class",
                "const",
                "continue",
                "debugger",
                "default",
                "delete",
                "do",
                "else",
                "export",
                "extends",
                "finally",
                "for",
                "from",
                "function",
                "get",
                "if",
                "import",
                "in",
                "instanceof",
                "let",
                "new",
                "of",
                "return",
                "set",
                "static",
                "super",
                "switch",
                "this",
                "throw",
                "try",
                "typeof",
                "var",
                "void",
                "while",
                "yield",
            ],
            literals: &["true", "false", "null", "undefined", "NaN", "Infinity"],
            line_comment: Some("//"),
            block_comment: Some(("/*", "*/")),
            quotes: &['\'', '"', '`'],
            triple_quotes: false,
            char_literals: false,
            multiline_quotes: false,
            json_keys: false,
            yaml_keys: false,
            sel_refs: false,
            shell_vars: false,
            ruby_vars: false,
        },
        "rust" | "rs" => Spec {
            language: Language::Rust,
            keywords: &[
                "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else",
                "enum", "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
                "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
                "trait", "type", "union", "unsafe", "use", "where", "while",
            ],
            literals: &["true", "false"],
            line_comment: Some("//"),
            block_comment: Some(("/*", "*/")),
            quotes: &['"'],
            triple_quotes: false,
            char_literals: true,
            multiline_quotes: true,
            json_keys: false,
            yaml_keys: false,
            sel_refs: false,
            shell_vars: false,
            ruby_vars: false,
        },
        "json" => Spec {
            language: Language::Json,
            keywords: &[],
            literals: &["true", "false", "null"],
            line_comment: None,
            block_comment: None,
            quotes: &['"'],
            triple_quotes: false,
            char_literals: false,
            multiline_quotes: false,
            json_keys: true,
            yaml_keys: false,
            sel_refs: false,
            shell_vars: false,
            ruby_vars: false,
        },
        "yaml" | "yml" => Spec {
            language: Language::Yaml,
            keywords: &[],
            literals: &["true", "false", "null", "yes", "no", "on", "off"],
            line_comment: Some("#"),
            block_comment: None,
            quotes: &['\'', '"'],
            triple_quotes: false,
            char_literals: false,
            multiline_quotes: false,
            json_keys: false,
            yaml_keys: true,
            sel_refs: false,
            shell_vars: false,
            ruby_vars: false,
        },
        "sh" | "bash" | "shell" | "zsh" => Spec {
            language: Language::Sh,
            keywords: &[
                "case", "declare", "do", "done", "elif", "else", "esac", "eval", "exec", "exit",
                "export", "fi", "for", "function", "if", "in", "local", "readonly", "return",
                "select", "set", "shift", "source", "then", "trap", "unset", "until", "while",
            ],
            literals: &["true", "false"],
            line_comment: Some("#"),
            block_comment: None,
            quotes: &['\'', '"'],
            triple_quotes: false,
            char_literals: false,
            multiline_quotes: false,
            json_keys: false,
            yaml_keys: false,
            sel_refs: false,
            shell_vars: true,
            ruby_vars: false,
        },
        "sel" | "selagraph" => Spec {
            language: Language::Sel,
            keywords: &[
                "use",
                "from",
                "include",
                "as",
                "template",
                "rule",
                "view",
                "let",
                "assert",
                "if",
                "else",
                "match",
                "then",
                "for",
                "repeat",
                "in",
                "where",
                "not",
                "and",
                "or",
                "type",
                "id",
                "locale",
                "parent",
                "root",
                "this",
                "self",
                "sections",
                "modules",
                "types",
                "document",
                "output",
                "numbering",
                "toc",
            ],
            literals: &["true", "false", "nil"],
            line_comment: Some("//"),
            block_comment: None,
            quotes: &['"'],
            triple_quotes: false,
            char_literals: false,
            multiline_quotes: false,
            json_keys: false,
            yaml_keys: false,
            sel_refs: true,
            shell_vars: false,
            ruby_vars: false,
        },
        _ => return None,
    };
    Some(spec)
}

/// Highlight `code` as the given `surface`, returning escaped HTML with
/// `<span class="tok-…">` tokens; `None` when no highlighter serves the
/// surface (the caller renders the plain escaped code).
pub(crate) fn highlight(code: &str, surface: &str) -> Option<String> {
    let spec = spec_for(surface)?;
    Some(tokenize(code, &spec))
}

fn tokenize(code: &str, spec: &Spec) -> String {
    let chars: Vec<char> = code.chars().collect();
    let mut out = String::with_capacity(code.len() * 2);
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if character.is_whitespace() {
            let start = index;
            while index < chars.len() && chars[index].is_whitespace() {
                index += 1;
            }
            out.push_str(&html_escape(
                &chars[start..index].iter().collect::<String>(),
            ));
            continue;
        }
        if spec.sel_refs && character == '#' {
            let start = index;
            index += 1;
            while index < chars.len() && name_char_basic(chars[index]) {
                index += 1;
            }
            push(&mut out, "tok-key", &chars[start..index]);
            continue;
        }
        if let Some((open, close)) = spec.block_comment {
            if starts_with(&chars, index, open) {
                let start = index;
                index += open.chars().count();
                while index < chars.len() && !starts_with(&chars, index, close) {
                    index += 1;
                }
                if index < chars.len() {
                    index += close.chars().count();
                }
                push(
                    &mut out,
                    "tok-comment",
                    &chars[start..index.min(chars.len())],
                );
                continue;
            }
        }
        if let Some(marker) = spec.line_comment {
            if starts_with(&chars, index, marker) {
                let start = index;
                while index < chars.len() && chars[index] != '\n' {
                    index += 1;
                }
                push(&mut out, "tok-comment", &chars[start..index]);
                continue;
            }
        }
        if spec.char_literals && character == '\'' {
            if let Some(end) = scan_char_literal(&chars, index) {
                push(&mut out, "tok-string", &chars[index..end]);
                index = end;
                continue;
            }
        }
        if let Some(end) = scan_string(&chars, index, spec) {
            let text: String = chars[index..end].iter().collect();
            let class = if is_key_followed_by_colon(&chars, end, spec) {
                "tok-key"
            } else {
                "tok-string"
            };
            out.push_str(&format!(
                "<span class=\"{class}\">{}</span>",
                html_escape(&text)
            ));
            index = end;
            continue;
        }
        if spec.shell_vars && character == '$' {
            if let Some(end) = scan_shell_variable(&chars, index) {
                push(&mut out, "tok-key", &chars[index..end]);
                index = end;
                continue;
            }
        }
        if spec.ruby_vars && (character == '@' || character == '$') {
            let start = index;
            while index < chars.len()
                && (chars[index] == '@' || chars[index] == '$')
                && index - start < 2
            {
                index += 1;
            }
            while index < chars.len() && spec.name_char(chars[index], chars.get(index + 1).copied())
            {
                index += 1;
            }
            if index > start {
                push(&mut out, "tok-name", &chars[start..index]);
                continue;
            }
        }
        if character.is_ascii_digit() {
            let start = index;
            index += 1;
            while index < chars.len() {
                let next = chars[index];
                let previous = chars[index - 1];
                if (next.is_ascii_alphanumeric() || next == '_' || next == '.')
                    || (matches!(next, '+' | '-') && matches!(previous, 'e' | 'E'))
                {
                    index += 1;
                } else {
                    break;
                }
            }
            push(&mut out, "tok-number", &chars[start..index]);
            continue;
        }
        if character.is_alphabetic() || character == '_' {
            let start = index;
            index += 1;
            while index < chars.len() && spec.name_char(chars[index], chars.get(index + 1).copied())
            {
                index += 1;
            }
            let word: String = chars[start..index].iter().collect();
            let class = if spec.is_keyword(&word) {
                "tok-keyword"
            } else if spec.is_literal(&word) {
                "tok-literal"
            } else if is_key_followed_by_colon(&chars, index, spec) {
                "tok-key"
            } else {
                "tok-name"
            };
            out.push_str(&format!(
                "<span class=\"{class}\">{}</span>",
                html_escape(&word)
            ));
            continue;
        }
        if is_operator(character) {
            let start = index;
            while index < chars.len() && is_operator(chars[index]) {
                index += 1;
            }
            push(&mut out, "tok-operator", &chars[start..index]);
            continue;
        }
        let text = character.to_string();
        if is_punctuation(character) {
            out.push_str(&format!(
                "<span class=\"tok-punctuation\">{}</span>",
                html_escape(&text)
            ));
        } else {
            out.push_str(&html_escape(&text));
        }
        index += 1;
    }
    out
}

fn name_char_basic(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '-' | '.')
}

fn is_operator(character: char) -> bool {
    matches!(
        character,
        '+' | '-' | '*' | '/' | '%' | '=' | '<' | '>' | '!' | '&' | '|' | '^' | '~' | '?'
    )
}

fn is_punctuation(character: char) -> bool {
    matches!(
        character,
        '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | ':' | '.' | '\\' | '\'' | '"' | '`'
    )
}

fn starts_with(chars: &[char], index: usize, text: &str) -> bool {
    let expected: Vec<char> = text.chars().collect();
    chars
        .get(index..)
        .is_some_and(|rest| rest.starts_with(&expected))
}

fn push(out: &mut String, class: &str, chars: &[char]) {
    let text: String = chars.iter().collect();
    out.push_str(&format!(
        "<span class=\"{class}\">{}</span>",
        html_escape(&text)
    ));
}

/// A Rust character literal `'a'`, `'\n'`, `'\u{1F600}'`; `None` when the
/// apostrophe begins a lifetime (`'a`) instead.
fn scan_char_literal(chars: &[char], start: usize) -> Option<usize> {
    let mut cursor = start + 1;
    let first = *chars.get(cursor)?;
    if first == '\n' || first == '\'' {
        return None;
    }
    if first == '\\' {
        cursor += 1;
        while cursor < chars.len() && cursor - start <= 12 {
            if chars[cursor] == '\'' {
                return Some(cursor + 1);
            }
            if chars[cursor] == '\n' {
                return None;
            }
            if chars[cursor] == '\\' {
                return None;
            }
            cursor += 1;
        }
        return None;
    }
    cursor += 1;
    (chars.get(cursor) == Some(&'\'')).then_some(cursor + 1)
}

/// The end of the string token starting at `start`, when one starts there.
fn scan_string(chars: &[char], start: usize, spec: &Spec) -> Option<usize> {
    let character = *chars.get(start)?;
    if spec.triple_quotes
        && matches!(character, '"' | '\'')
        && chars.get(start + 1) == Some(&character)
        && chars.get(start + 2) == Some(&character)
    {
        let mut cursor = start + 3;
        while cursor < chars.len() {
            if chars[cursor] == character
                && chars.get(cursor + 1) == Some(&character)
                && chars.get(cursor + 2) == Some(&character)
            {
                return Some(cursor + 3);
            }
            cursor += 1;
        }
        return Some(chars.len());
    }
    if !spec.quotes.contains(&character) {
        return None;
    }
    let multiline = spec.multiline_quotes || character == '`';
    let mut cursor = start + 1;
    while cursor < chars.len() {
        let current = chars[cursor];
        if current == '\\' {
            cursor += 2;
            continue;
        }
        if current == character {
            return Some(cursor + 1);
        }
        if current == '\n' && !multiline {
            return Some(cursor);
        }
        cursor += 1;
    }
    Some(chars.len())
}

fn scan_shell_variable(chars: &[char], start: usize) -> Option<usize> {
    let next = *chars.get(start + 1)?;
    if next == '{' {
        let mut cursor = start + 2;
        while cursor < chars.len() && chars[cursor] != '}' && chars[cursor] != '\n' {
            cursor += 1;
        }
        if chars.get(cursor) == Some(&'}') {
            cursor += 1;
        }
        return Some(cursor);
    }
    if next.is_alphanumeric() || matches!(next, '_' | '?' | '#' | '@' | '*' | '!' | '$' | '-') {
        let mut cursor = start + 2;
        while cursor < chars.len() && (chars[cursor].is_alphanumeric() || chars[cursor] == '_') {
            cursor += 1;
        }
        return Some(cursor);
    }
    None
}

/// Whether the token that ends at `end` is a JSON or YAML key: the next
/// non-space character is `:`.
fn is_key_followed_by_colon(chars: &[char], end: usize, spec: &Spec) -> bool {
    if !spec.json_keys && !spec.yaml_keys {
        return false;
    }
    let mut cursor = end;
    while cursor < chars.len() && matches!(chars[cursor], ' ' | '\t') {
        cursor += 1;
    }
    if chars.get(cursor) != Some(&':') {
        return false;
    }
    if spec.yaml_keys {
        // A YAML key's colon ends the scalar: a space, newline or the end of
        // the text follows (`key: value`), not `::` or `:=`.
        matches!(chars.get(cursor + 1), None | Some(' ' | '\t' | '\n' | '\r'))
    } else {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_surfaces_have_no_highlighter() {
        assert!(highlight("x = 1", "cobol").is_none());
        assert!(highlight("x = 1", "").is_none());
    }

    #[test]
    fn ruby_keywords_strings_and_numbers_are_tokenized() {
        let html = highlight(
            "def greet(name)\n  puts \"hi <#{name}>\" # note\n  42\nend",
            "ruby",
        )
        .expect("ruby is highlighted");
        assert!(
            html.contains("<span class=\"tok-keyword\">def</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"tok-name\">greet</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"tok-string\">&quot;hi &lt;#{name}&gt;&quot;</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"tok-comment\"># note</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"tok-number\">42</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"tok-keyword\">end</span>"),
            "{html}"
        );
        assert!(!html.contains("<#{name}>"), "markup is escaped: {html}");
    }

    #[test]
    fn python_triple_quoted_strings_stay_one_token() {
        let html = highlight(
            "def f():\n    \"\"\"line one\n    line two\"\"\"\n    return None\n",
            "python",
        )
        .expect("python is highlighted");
        assert!(
            html.contains("<span class=\"tok-string\">&quot;&quot;&quot;line one\n    line two&quot;&quot;&quot;</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"tok-keyword\">return</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"tok-literal\">None</span>"),
            "{html}"
        );
    }

    #[test]
    fn json_keys_and_strings_differ() {
        let html = highlight("{\"name\": \"grain\", \"count\": 3, \"ok\": true}", "json")
            .expect("json is highlighted");
        assert!(
            html.contains("<span class=\"tok-key\">&quot;name&quot;</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"tok-string\">&quot;grain&quot;</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"tok-number\">3</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"tok-literal\">true</span>"),
            "{html}"
        );
    }

    #[test]
    fn yaml_keys_are_tokenized() {
        let html = highlight("name: grain\ncount: 3\n", "yaml").expect("yaml is highlighted");
        assert!(
            html.contains("<span class=\"tok-key\">name</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"tok-name\">grain</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"tok-number\">3</span>"),
            "{html}"
        );
    }

    #[test]
    fn every_named_surface_highlights_and_escapes() {
        let source = "if x < 3 { return \"<tag>\" } // <done>";
        for surface in [
            "ruby",
            "python",
            "javascript",
            "rust",
            "json",
            "yaml",
            "sh",
            "sel",
        ] {
            let html = highlight(source, surface).expect("the surface is highlighted");
            assert!(
                !html.contains("<tag>") && !html.contains("<done>"),
                "{surface} leaves markup unescaped: {html}"
            );
            assert!(html.contains("<span class=\"tok-"), "{surface}: {html}");
        }
    }

    #[test]
    fn unterminated_strings_and_comments_do_not_panic() {
        for (surface, source) in [
            ("ruby", "\"never closed"),
            ("python", "\"\"\"never closed"),
            ("javascript", "/* never closed"),
            ("rust", "'x"),
            ("json", "\"key\": "),
            ("yaml", "# never closed"),
            ("sh", "${never"),
            ("sel", "// never closed"),
        ] {
            let first = highlight(source, surface).expect("the surface is highlighted");
            let second = highlight(source, surface).expect("the surface is highlighted");
            assert_eq!(first, second, "{surface} is deterministic");
        }
    }
}
