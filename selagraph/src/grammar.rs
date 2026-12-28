//! The Selagraph grammar and its sealed artifact.
//!
//! `grammar/selagraph.parg` is the source of the grammar (Selagraph R7,
//! *Grammar reference*); `grammar/selagraph.artifact.json` is the sealed
//! artifact parsanol compiles from it. The engine loads the artifact, never
//! the source: [`ARTIFACT`] is embedded in the crate and verified against its
//! checksum when loaded.
//!
//! `compile` compiles and seals a grammar source; the `compile_grammar`
//! example writes the artifact and the test `the_artifact_matches_its_source`
//! fails when the checked-in artifact is stale.

use std::sync::OnceLock;

use parsanol::parg::PargArtifact;

/// The grammar source of the edition-5 grammar.
pub const SOURCE: &str = include_str!("../grammar/selagraph.parg");

/// The sealed artifact of the edition-5 grammar.
pub const ARTIFACT: &str = include_str!("../grammar/selagraph.artifact.json");

/// Compile a PARG grammar source to its sealed artifact JSON text.
///
/// The text is the compact JSON envelope parsanol produces, ending in a
/// newline, carrying the canonical `checksum` that [`PargArtifact::from_json`]
/// verifies on load.
pub fn compile(source: &str) -> Result<String, String> {
    let envelope = parsanol::parg::frontend::envelope::compile_source(source)?;
    let mut text = serde_json::to_string(&envelope).map_err(|error| error.to_string())?;
    text.push('\n');
    Ok(text)
}

/// The embedded artifact, loaded and checksum-verified once.
pub fn artifact() -> Result<&'static PargArtifact, String> {
    static PARSED: OnceLock<Result<PargArtifact, String>> = OnceLock::new();
    match PARSED
        .get_or_init(|| PargArtifact::from_json(ARTIFACT).map_err(|error| error.to_string()))
    {
        Ok(artifact) => Ok(artifact),
        Err(error) => Err(error.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_artifact_verifies_its_checksum() {
        let artifact = artifact().expect("the embedded artifact verifies");
        let entries = artifact.entry_names();
        assert!(entries.contains(&"document"), "entries: {entries:?}");
        assert!(entries.contains(&"inline"), "entries: {entries:?}");
    }

    #[test]
    fn the_artifact_matches_its_source() {
        let compiled = compile(SOURCE).expect("the grammar compiles");
        assert_eq!(
            compiled, ARTIFACT,
            "the checked-in artifact is stale: run `cargo run -p selagraph --example compile_grammar`"
        );
    }
}
