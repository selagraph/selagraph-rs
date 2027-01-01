#![no_main]

//! Fuzz target `interop` (selagraph/selagraph-rs#152): the surface
//! conversions between Selagraph and AsciiDoc, Markdown, reStructuredText,
//! CHAM and Pandoc JSON, and the round-trip reports.

use libfuzzer_sys::fuzz_target;

use selagraph::interop::{convert, round_trip, Surface};

const SURFACES: &[Surface] = &[
    Surface::Sel,
    Surface::AsciiDoc,
    Surface::Markdown,
    Surface::Rst,
    Surface::Cham,
    Surface::PandocJson,
];

fuzz_target!(|data: &[u8]| {
    let source = String::from_utf8_lossy(data);
    for &from in SURFACES {
        for &to in &[Surface::Sel, Surface::AsciiDoc, Surface::Markdown, Surface::Rst, Surface::Cham] {
            if from == to {
                continue;
            }
            let _ = convert(&source, from, to);
        }
        // The round trip of a Selagraph input back through an export surface.
        if from == Surface::Sel {
            if let Ok((document, _diagnostics)) =
                selagraph::interop::read_sel(&source, None)
            {
                for &to in &[Surface::AsciiDoc, Surface::Markdown, Surface::Rst, Surface::Cham] {
                    if let Ok(exported) = convert(&source, Surface::Sel, to) {
                        if let Ok(back) = convert(&exported.text, to, Surface::Sel) {
                            let _ = round_trip(&document, to);
                            let _ = back.losses.len();
                        }
                    }
                }
            }
        }
    }
    let _ = selagraph::interop::pandoc::parse(&source);
});
