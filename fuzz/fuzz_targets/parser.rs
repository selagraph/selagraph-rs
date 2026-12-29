#![no_main]

//! Fuzz target `parser`: `parse_recovering` over arbitrary bytes.
//!
//! The bytes are read lossily as UTF-8, so invalid sequences exercise the
//! replacement-character path as well. A source that reads is checked
//! statically and serialized canonically, and a clean parse is formatted.

use libfuzzer_sys::fuzz_target;

use selagraph::parser::{parse_recovering, ParseOptions};

fuzz_target!(|data: &[u8]| {
    let source = String::from_utf8_lossy(data);
    let options = ParseOptions::default();
    if let Ok(output) = parse_recovering(&source, &options) {
        let document = &output.document;
        let _ = selagraph::canonical::canonical(document);
        let _ = selagraph::check::check(document);
        let _ = selagraph::inline::inlines(document);
        if output.diagnostics.is_empty() {
            let _ = selagraph::fmt::format(&source);
        }
    }
});
