//! A minimal XML reader for XML data blocks and XSD schemas.

use std::collections::BTreeMap;

/// A node of an element's mixed content, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlNode {
    /// Character data directly inside the element.
    Text(String),
    /// A child element.
    Element(Element),
}

/// An XML element: its name, attributes, text and child elements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// The qualified name (`xs:element`, `sample`).
    pub name: String,
    /// The attributes, by name.
    pub attributes: BTreeMap<String, String>,
    /// The character data directly inside the element.
    pub text: String,
    /// The child elements, in document order.
    pub children: Vec<Element>,
    /// The mixed content (text and child elements) in document order.
    pub nodes: Vec<XmlNode>,
}

impl Element {
    /// The local name: the part of the name after the namespace prefix
    /// (`xs:element` → `element`).
    pub fn local_name(&self) -> &str {
        local_name(&self.name)
    }

    /// The trimmed character data of the element.
    pub fn text(&self) -> &str {
        self.text.trim()
    }

    /// The first child element carrying the local name `name`.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children
            .iter()
            .find(|child| child.local_name() == name)
    }

    /// The value of the attribute `name` (by qualified or local name).
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.get(name).map(String::as_str).or_else(|| {
            self.attributes
                .iter()
                .find(|(key, _)| local_name(key) == name)
                .map(|(_, value)| value.as_str())
        })
    }
}

/// The local name of a qualified XML name (`xs:element` → `element`).
pub fn local_name(name: &str) -> &str {
    name.rsplit_once(':')
        .map(|(_, local)| local)
        .unwrap_or(name)
}

/// Parse an XML document into its root element.
pub fn parse(input: &str) -> Result<Element, String> {
    let mut parser = Parser { input, position: 0 };
    parser.skip_misc()?;
    let element = parser.parse_element()?;
    parser.skip_misc()?;
    if !parser.rest().trim().is_empty() {
        return Err("unexpected text after the root element".to_string());
    }
    Ok(element)
}

struct Parser<'a> {
    input: &'a str,
    position: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.input[self.position..]
    }

    fn skip_whitespace(&mut self) {
        while let Some(character) = self.rest().chars().next() {
            if character.is_whitespace() {
                self.position += character.len_utf8();
            } else {
                break;
            }
        }
    }

    /// Skip whitespace, processing instructions, comments and a doctype.
    fn skip_misc(&mut self) -> Result<(), String> {
        loop {
            self.skip_whitespace();
            let rest = self.rest();
            if rest.starts_with("<?") {
                let end = rest
                    .find("?>")
                    .ok_or_else(|| "unterminated processing instruction".to_string())?;
                self.position += end + 2;
            } else if rest.starts_with("<!--") {
                let end = rest
                    .find("-->")
                    .ok_or_else(|| "unterminated comment".to_string())?;
                self.position += end + 3;
            } else if rest.starts_with("<!DOCTYPE") {
                let end = rest
                    .find('>')
                    .ok_or_else(|| "unterminated doctype".to_string())?;
                self.position += end + 1;
            } else {
                break;
            }
        }
        Ok(())
    }

    fn parse_element(&mut self) -> Result<Element, String> {
        self.skip_misc()?;
        let rest = self.rest();
        if !rest.starts_with('<') {
            return Err("expected an element".to_string());
        }
        let close = rest
            .find('>')
            .ok_or_else(|| "unterminated start tag".to_string())?;
        let mut tag = &rest[1..close];
        let self_closing = tag.ends_with('/');
        if self_closing {
            tag = &tag[..tag.len() - 1];
        }
        let tag = tag.trim();
        if tag.is_empty() || tag.starts_with('/') || tag.starts_with('!') || tag.starts_with('?') {
            return Err(format!("unexpected markup `<{tag}>`"));
        }
        let (name, attributes_text) = match tag.find(char::is_whitespace) {
            Some(index) => (&tag[..index], tag[index..].trim()),
            None => (tag, ""),
        };
        let attributes = parse_attributes(attributes_text)?;
        self.position += close + 1;
        let mut element = Element {
            name: name.to_string(),
            attributes,
            text: String::new(),
            children: Vec::new(),
            nodes: Vec::new(),
        };
        if self_closing {
            return Ok(element);
        }
        loop {
            if self.position >= self.input.len() {
                return Err(format!("the element `<{name}>` is not closed"));
            }
            let rest = self.rest();
            if let Some(after) = rest.strip_prefix("</") {
                let end = after
                    .find('>')
                    .ok_or_else(|| "unterminated end tag".to_string())?;
                let close_name = after[..end].trim();
                if close_name != name {
                    return Err(format!("`<{name}>` is closed by `</{close_name}>`"));
                }
                self.position += 2 + end + 1;
                break;
            }
            if rest.starts_with("<!--") {
                let end = rest
                    .find("-->")
                    .ok_or_else(|| "unterminated comment".to_string())?;
                self.position += end + 3;
                continue;
            }
            if let Some(after) = rest.strip_prefix("<![CDATA[") {
                let end = after
                    .find("]]>")
                    .ok_or_else(|| "unterminated CDATA section".to_string())?;
                let text = &after[..end];
                element.text.push_str(text);
                element.nodes.push(XmlNode::Text(text.to_string()));
                self.position += "<![CDATA[".len() + end + 3;
                continue;
            }
            if rest.starts_with('<') {
                let child = self.parse_element()?;
                element.nodes.push(XmlNode::Element(child.clone()));
                element.children.push(child);
                continue;
            }
            let end = rest.find('<').unwrap_or(rest.len());
            let text = decode_entities(&rest[..end]);
            element.text.push_str(&text);
            element.nodes.push(XmlNode::Text(text));
            self.position += end;
        }
        Ok(element)
    }
}

fn parse_attributes(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut attributes = BTreeMap::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let Some(equals) = rest.find('=') else {
            return Err(format!("malformed attribute list `{text}`"));
        };
        let name = rest[..equals].trim();
        if name.is_empty() {
            return Err(format!("malformed attribute list `{text}`"));
        }
        rest = rest[equals + 1..].trim_start();
        let Some(quote) = rest.chars().next() else {
            return Err(format!("malformed attribute list `{text}`"));
        };
        if quote != '"' && quote != '\'' {
            return Err(format!("malformed attribute list `{text}`"));
        }
        rest = &rest[quote.len_utf8()..];
        let Some(end) = rest.find(quote) else {
            return Err(format!("malformed attribute list `{text}`"));
        };
        attributes.insert(name.to_string(), decode_entities(&rest[..end]));
        rest = rest[end + quote.len_utf8()..].trim_start();
    }
    Ok(attributes)
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let after = &rest[index..];
        if let Some(end) = after.find(';') {
            let entity = &after[1..end];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    let numeric = entity
                        .strip_prefix("#x")
                        .or_else(|| entity.strip_prefix("#X"))
                        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                        .or_else(|| entity.strip_prefix('#').and_then(|dec| dec.parse().ok()));
                    numeric.and_then(char::from_u32)
                }
            };
            if let Some(character) = decoded {
                out.push(character);
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &after[1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_element_reads_its_children_and_text() {
        let element = parse("<sample><mass>2.5 µg</mass><moisture>15 %</moisture></sample>")
            .expect("the XML reads");
        assert_eq!(element.local_name(), "sample");
        assert_eq!(element.child("mass").map(Element::text), Some("2.5 µg"));
        assert_eq!(element.child("moisture").map(Element::text), Some("15 %"));
    }

    #[test]
    fn a_prefixed_schema_reads_its_attributes() {
        let element =
            parse(r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema"><xs:element name="sample"/></xs:schema>"#)
                .expect("the schema reads");
        assert_eq!(element.local_name(), "schema");
        let declared = element.child("element").expect("the element declaration");
        assert_eq!(declared.attribute("name"), Some("sample"));
    }

    #[test]
    fn an_unclosed_element_is_an_error() {
        assert!(parse("<sample><mass>2.5 µg</mass>").is_err());
    }
}
