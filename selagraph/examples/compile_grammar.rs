//! Compile `grammar/selagraph.parg` into its sealed artifact.
//!
//! ```sh
//! cargo run -p selagraph --example compile_grammar
//! ```
//!
//! Writes `grammar/selagraph.artifact.json` from `grammar/selagraph.parg`.
//! The test `grammar::tests::the_artifact_matches_its_source` fails when the
//! checked-in artifact is stale.

use std::path::PathBuf;

fn main() -> Result<(), String> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("grammar");
    let source_path = dir.join("selagraph.parg");
    let artifact_path = dir.join("selagraph.artifact.json");
    let source = std::fs::read_to_string(&source_path)
        .map_err(|error| format!("{}: {error}", source_path.display()))?;
    let artifact = selagraph::grammar::compile(&source)?;
    std::fs::write(&artifact_path, artifact)
        .map_err(|error| format!("{}: {error}", artifact_path.display()))?;
    println!("wrote {}", artifact_path.display());
    Ok(())
}
