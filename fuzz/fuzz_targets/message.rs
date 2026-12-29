#![no_main]

//! Fuzz target `message`: the message parser and the message resolver.
//!
//! A message that parses is resolved in every locale the CLDR plural rules
//! cover (and a locale with no rule), over an empty document: the selectors
//! of the message are literals or slot names, so a resolution either yields
//! the selected text or a diagnostic — it never panics.

use libfuzzer_sys::fuzz_target;

use selagraph::core::{Document, Node, Value};
use selagraph::eval::expr;
use selagraph::message;
use selagraph::Vocabulary;

fuzz_target!(|data: &[u8]| {
    let source = String::from_utf8_lossy(data);
    if message::parse(&source).is_err() {
        return;
    }
    let document = Document {
        root: Node::new("document"),
        vocabulary: Vocabulary::default(),
    };
    let context = expr::Context::new(&document);
    for locale in ["en", "fr", "ja", "ru", "pl", "ar", "zh-Hans", "xx"] {
        let _ = message::resolve(&Value::Text(source.to_string()), locale, &context);
    }
});
