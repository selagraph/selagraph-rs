# Trust and content provenance

Engine-repository notes for the provenance feature
(selagraph/selagraph-rs#151). The public trust page of the website
(`selagraph/selagraph.github.io`) should summarize these points and link to
this document and to `selagraph help provenance`; no website changes are made
from this repository.

## What a provenance manifest is

A provenance manifest is a signed JSON record emitted with a built document or
projection. `selagraph provenance create <file> --target <t> --out
<projection> --manifest <manifest.json>` writes the projection and the
manifest together; `selagraph project --target <t> --provenance
<manifest.json> [--sign-key <key.pem>]` writes the same manifest beside a
projection printed to standard output.

```json
{
  "schema": "https://www.selagraph.org/ns/provenance/manifest/v1",
  "kind": "selagraph.provenance.manifest",
  "manifest_version": "1.0",
  "source": {
    "pid": "urn:selagraph:document:sha3-256:…",
    "hash": {"algorithm": "sha3-256", "value": "…"},
    "canonical": "graph",
    "declared_id": "…",
    "path": "document.sel"
  },
  "components": [
    {"id": "scope", "path": "document.#scope", "type": "…",
     "hash": {"algorithm": "sha3-256", "value": "…"}}
  ],
  "projection": {
    "target": "html",
    "media_type": "text/html; charset=utf-8",
    "byte_length": 1234,
    "hash": {"algorithm": "sha3-256", "value": "…"}
  },
  "generated": {
    "timestamp": "2027-01-01T12:00:00Z",
    "engine": {"name": "selagraph", "version": "0.0.21"}
  },
  "ai_disclosure": {
    "used": true,
    "models": ["example-model"],
    "purpose": "drafting",
    "human_reviewed": true
  },
  "signature": {
    "algorithm": "ml-dsa",
    "key_id": "<sha3-256 fingerprint of the public key>",
    "value": "<hex signature>",
    "signed": "manifest-canonical-json"
  },
  "compatibility": { "niso_trace_mpp": {…}, "c2pa": {…} }
}
```

* **Source PID and hash.** `source.hash` is the SHA3-256 digest of the
  canonical serialization of the document graph (`selagraph::canonical`), so
  formatting and slot order do not change it. `source.pid` derives from it:
  `urn:selagraph:document:sha3-256:<hex>`. A declared identifier (root `id`,
  `identifier`, `docnumber`) is kept as `source.declared_id`.
* **Components and clause IDs.** Every node of the graph carrying an `id`
  (clauses, sections, tables, figures, …) and the document root is listed with
  its identifier, path, type value and the SHA3-256 digest of its canonical
  node serialization. A changed clause changes its component hash and the
  source hash.
* **Generation.** RFC 3339 UTC timestamp (explicit `--timestamp` for
  reproducible builds; otherwise the current time) and the engine name and
  version.
* **Signature.** ML-DSA through the Extension 7 crypto boundary
  (`security::sign_message_with`). The signature covers the canonical JSON of
  the manifest with object members sorted at every depth and without the
  `signature` member. `signature.key_id` is the SHA3-256 fingerprint of the
  public key. Without `--sign-key` the manifest is unsigned and
  `signature` is absent.
* **AI-use disclosure.** Optional: `used`, `models`, `purpose`,
  `human_reviewed`. It is covered by the signature; it is absent when not
  declared.

## Verification

API:

```rust
use selagraph::provenance::{verify_manifest, VerifyOptions};

let report = verify_manifest(
    &manifest_json,
    &VerifyOptions {
        projection: Some(projection_bytes),
        source_canonical: Some(selagraph::canonical::canonical(&evaluated_document)),
        public_key: Some(public_key_pem),
    },
);
assert!(report.valid);
```

CLI:

```sh
selagraph provenance verify manifest.json \
  --projection out.html \
  --document document.sel \
  --public-key public.pem
```

The report is `{valid, signature_verified, checks}` where each check names
what it verified (`manifest_shape`, `projection_hash`, `source_hash`,
`signature_present`, `signature`). The command exits 1 when any check fails.
Without `--public-key` the hashes are checked and `signature_verified` is
`null`.

`selagraph::security::generate_signing_key()` produces an ML-DSA key pair for
tests and tooling (native builds).

## Compatibility mapping

Every manifest embeds `compatibility`, the machine-readable mapping returned
by `selagraph::provenance::compatibility_mapping()`.

### NISO TRACE Minimum Provenance Payload (MPP)

The NISO TRACE Minimum Provenance Payload (first outputs expected 2027) is
represented by the source identity, content hash, component identifiers,
timestamp, tool version, signature and optional AI disclosure:

| MPP concept | Manifest member |
|---|---|
| source identity | `source.pid` |
| source content hash | `source.hash` |
| declared identifier | `source.declared_id` |
| component identifiers | `components[].id` |
| component hashes | `components[].hash` |
| generation timestamp | `generated.timestamp` |
| tool / engine version | `generated.engine` |
| output media type | `projection.media_type` |
| output content hash | `projection.hash` |
| signature | `signature` |
| AI-use disclosure | `ai_disclosure` |

### C2PA-style content credential

A C2PA-style content credential (claim plus assertions) maps to:

| C2PA concept | Manifest member |
|---|---|
| claim generator | `generated.engine.name` / `generated.engine.version` |
| claim generator info | `generated.engine` |
| `c2pa.hash.data` assertion | `projection.hash` |
| `c2pa.hash.data` media type | `projection.media_type` |
| actions assertion | `source.pid` → `projection.target` |
| training-mining / AI disclosure | `ai_disclosure` |
| signature, algorithm, key id | `signature`, `signature.algorithm`, `signature.key_id` |

This is a compatibility mapping, not a C2PA JUMBF container: the manifest is
plain JSON and the hashes and signatures verify with the engine's API and CLI.

## Trust notes and limits

* **Key custody is the caller's.** A valid signature proves possession of the
  private key at signing time. Verify against a public key you trust; a
  manifest is not automatically trusted because it carries a signature.
* **Timestamps are self-reported.** No RFC 3161 timestamp authority is
  contacted. For an attested timestamp, record `generated.timestamp` in a
  trusted ledger.
* **Hash algorithm.** SHA3-256 throughout; no algorithm selector is accepted
  that would allow a weaker digest.
* **Verification is offline.** No network access, no revocation lookup.
* **Unsigned manifests** still carry the source, component and projection
  hashes and can be used for integrity checking against a trusted manifest
  copy; they offer no origin authentication.
* **Protected content.** A manifest of a default projection never reveals
  protected content: the manifest hashes the projection bytes after the
  default safety view, and component hashes are digests, not content.
* **AI disclosure** is descriptive metadata supplied by the producer. The
  engine records it and signs it; it cannot verify whether the declaration is
  truthful.
