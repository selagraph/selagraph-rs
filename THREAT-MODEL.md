# Selagraph Threat Model

This is the published threat model of the Selagraph engine
(`selagraph/selagraph-rs`, selagraph/selagraph-rs#152). It covers untrusted
documents, includes and imports, the model registry and lockfile, the
cryptographic boundary of Extension 7, and the MCP and LSP servers. It names
the controls the engine enforces today, the documented defaults, and the
residual risks.

## Scope and assets

| Asset | Why it matters |
|---|---|
| The host filesystem | A document names model imports, data files and includes; the engine reads them |
| Content confidentiality | Protected content of Extension 7 must not reach an output without a capability |
| Integrity of signed content | Chain anchors and provenance manifests carry signatures |
| Key material | Passphrases and keys are explicit inputs; never read by the engine on its own |
| The user's editor / agent session | MCP and LSP serve tools over stdio to a host that trusts their output |
| Build and release artifacts | Reproducible projections, manifests and the published crates |

## Trust boundaries

```
 untrusted document text ──▶ parser (sealed artifact) ──▶ graph
                                       │
                        model imports / data / includes   ── path confinement (--root)
                                       ▼
                        pure evaluator (no I/O, no clock, no randomness)
                                       ▼
                        projections · a11y checks · localization · provenance
                                       ▼
                 CLI · MCP (stdio) · LSP (stdio) · FFI · WASM
```

1. **Document text is untrusted.** A Selagraph document may come from a third
   party, an upload, an LLM, or a collection member.
2. **Declared paths are untrusted.** `use … from "…"`, `data … from "…"` and
   `include "…"` reach the filesystem.
3. **Model files and registry entries are untrusted** unless pinned by the
   lockfile and checksum.
4. **The host session is trusted** (CLI invoker, MCP client, LSP client). The
   servers speak stdio only and perform no network I/O.
5. **Key material is supplied explicitly** by the caller (`--key`, a security
   option, a signing key file argument). Evaluation never reads keys.

## Threats and controls

### 1. Untrusted documents

| Threat | Control |
|---|---|
| Parser panic or hang on malformed input | Sealed grammar artifact loaded, never the grammar source; recovery produces diagnostics (`SG-Lex-*`); deterministic fuzz smoke and libFuzzer targets (`parser`, `expr`, `eval`, `schema`, `message`, `security`, `projections`, `interop`) |
| Unbounded evaluation (infinite loops, runaway templates) | Pure evaluation with declared budgets (`limits { steps, iterations, depth, output }`); an exceeded budget is a diagnostic; the fuzz/eval targets use small budgets and skip documents that declare their own limits |
| I/O, clock or randomness during evaluation | Evaluation is a pure function of the document, the loaded models, the declared inputs and the options; no filesystem, clock or RNG access |
| Injection into outputs (HTML/XSS, XML, SVG, PDF strings, EPUB, XLIFF) | Every text and attribute value is escaped by the projection (`&`, `<`, `>`, `"` in HTML/SVG; XML escaping in XLIFF/EPUB/XMP; PDF literal escaping); `raw` blocks are passed through only when their `target` names the output and are an explicit authoring decision |
| Resource exhaustion through large documents | Inputs are bounded by the caller; the deterministic fuzz smoke truncates inputs (4 KiB); evaluation budgets cap work |
| Media without alternative text | `SG-IO-005` is reported for a media node without a non-empty `alt` |
| Hidden content leaking through projections | Default projection safety materializes the default view: protected, stored and muted content is never emitted by a plain projection (`has_protective_declarations`, `SG-Security-*`) |

Residual risk: a document can still consume memory proportional to its input;
callers reading documents from untrusted sources should bound file size and
run with budgets.

### 2. Includes and imports (path traversal)

The engine reads paths a document declares relative to the document's base
directory (or absolute, if written so). An untrusted document can otherwise
name `/etc/passwd`, traverse with `..`, or point through a symlink.

**Path confinement** is the control: `selagraph::confine::PathConfinement`, a
set of allowed root directories shared by the CLI, the MCP server and the LSP.

* **Default: unrestricted.** No root means every path is allowed (the
  historical, local-tool behaviour). This default is documented in
  `selagraph --help`, `selagraph help mcp`, `selagraph help lsp`, and the
  README.
* **Opt-in:** `--root <dir>` (repeatable) on the CLI (global, before the
  verb), on `selagraph mcp`, and on `selagraph lsp`. Use a root whenever the
  document is untrusted.
* **Enforcement:** a path is resolved before the check — canonicalized where
  it exists (so a symlink cannot escape a root) and lexically normalized
  otherwise (so `..` cannot climb out). Every declared `use … from`,
  `data … from` and `include "…"` path is scanned lexically (outside fenced
  code blocks) and recursively (referenced files are read and scanned, to a
  fixed depth of 16). A refusal is the diagnostic `SG-Confine-001`; in the
  MCP server it is a tool error and a `denied` audit record; in the LSP it is
  a published diagnostic and a `denied` audit record.
* **Where it applies:** CLI path reads and the global `--root` option; MCP
  `file`, `base`, `dir` and declared references; LSP document URIs and
  declared references; the external evaluator has its own `--root` check
  (`SG-Evaluator-003`).
* **Residual risk:** confinement applies to paths the engine reads itself.
  Model files that are inside a root are still untrusted content and are
  parsed as data. A raw HTML/SVG block is author content and is not
  sanitized. There is no OS sandbox; pair `--root` with process isolation
  where the document is fully hostile.

### 3. Model registry and lockfile pinning

* `use <module>` and `use <module> from "<path>"` resolve through the model
  registry: a lockfile pin first, then a local directory (`SELAGRAPH_REGISTRY`
  / `--registry`, and a project-local `registry/` beside the document), and
  last the remote registry (`SELAGRAPH_REGISTRY_URL` / `--registry-url`). No
  network fetch happens unless a remote registry URL is configured (the
  compiled default URL is unset until the owner pins it) and the lookup is not
  offline (`SELAGRAPH_OFFLINE=1` / `--offline`).
* A remote lookup fetches `<base>/index.yaml`, verifies the optional
  `<base>/transparency.yaml` hash chain against the index, fetches the model,
  verifies its SHA3-256 against the index (and lockfile) checksum before load
  or caching, and caches the verified bytes by content address
  (`sha3-256:<hex>`). A checksum or transparency mismatch is `SG-Model-002`
  and fails closed; a fetch failure falls back to the cached index and model,
  and a corrupt cache file is refused. HTTPS/HTTP is the transport; a
  non-HTTP(S) registry URL is refused.
* A remote registry base URL is trusted input from the operator (environment,
  option or the MCP tool arguments, where `registry` and `cache_dir` are
  confined to `--root`). A hostile document cannot choose the URL; it can only
  name a module, whose bytes remain checksum-verified.
* `selagraph lock <file>` resolves the imports and writes `selagraph.lock`,
  pinning every resolved model by version, location and checksum
  (Extension 1). A subsequent parse verifies the resolved model against the
  lockfile; a checksum or version mismatch is a diagnostic, so a swapped
  model file is refused.
* The lockfile is part of the document's trust root: review it like a
  dependency lockfile. A lockfile is only as trustworthy as the location it
  pins (a model inside the hostile document's own directory is still attacker
  controlled); use a registry directory you control or a confinement root
  that excludes the model directory.
* A lockfile does not protect against a model whose *content* is malicious
  but matches its pinned checksum.

### 4. Cryptographic boundary (Extension 7)

* **Native:** `enprot` (Botan, librnp, RustCrypto AES-GCM-SIV) implements
  content encryption (`aes-256-gcm`, `aes-256-siv`, `aes-256-gcm-siv`), key
  derivation (`argon2id`, `scrypt`, `pbkdf2`), hashing (`sha3-256`,
  `sha3-512`) and signatures (`ml-dsa`, `composite-ed25519-ml-dsa`).
* **WebAssembly:** a pure-Rust backend implements the same ciphers and
  signature algorithms with the same encodings so anchors and ciphertexts are
  compatible across targets. Key *material envelopes* differ on WebAssembly
  (`selagraph-secret-v1:…` / `selagraph-public-v1:…`); a native PEM key does
  not parse there and vice versa.
* **Keys are explicit inputs.** No algorithm reads a key file, a device or
  the network; `SecurityOptions::keys`, `--key name=material`, and
  `--sign-key <file>` (read by the CLI at the caller's request) are the only
  key sources. Signing needs private key material; verification uses the
  public key and reports the SHA3-256 fingerprint (`key_id`).
* **Signatures bind what they sign.** Chain anchors sign the parent hashes,
  signer id, timestamp and payload hash; provenance manifests sign the
  canonical JSON of the whole manifest except the signature (source PID and
  hash, component hashes, projection hash, timestamp, engine version and AI
  disclosure). Tampering with any field or with the signed bytes makes
  verification fail.
* **Deterministic encryption** (`aes-256-siv`, `aes-256-gcm-siv`) requires a
  synthetic IV and is identical for identical plaintext; use only where the
  content is not secret by frequency analysis.
* **Non-goals:** the engine does not manage key custody, revocation,
  timestamps (RFC 3161 TSA) or hardware tokens. A signature proves possession
  of the key at signing time; the trust in a key id is the caller's.

### 5. MCP and LSP servers

| Threat | Control |
|---|---|
| Arbitrary file read through a tool's `file` / `base` / `dir` | Shared `PathConfinement` with `--root`; refused before the engine reads (`SG-Confine-001`, tool error `ok:false`) |
| Import/include escape from an allowed document | Recursive declaration scan against the roots |
| Server writing files | MCP and LSP never write files except the opt-in `--audit-log <file>`; no network I/O; stdio transport only |
| Missing accountability | `--audit-log <file>` writes one JSON object per line for every call, request and path-policy decision (`timestamp`, `server`, `event`, `method`/`tool`, `policy.decision`, reason) |
| Untrusted LSP URIs | `file://` URIs and declared references are checked against `--root`; a denied document gets a published `SG-Confine-001` diagnostic and is never parsed |
| Protocol confusion / oversized messages | JSON-RPC 2.0 validation (protocol version, unknown method, JSON object arguments); LSP parses one Content-Length framed message at a time |
| Server trusting host-supplied content | The MCP/LSP host is trusted; tool output in `structuredContent` is JSON data, not instructions, and a host must treat document-derived strings as data |

Residual risk: the stdio transport has no authentication — it inherits the
trust of the process that spawned the server. Do not expose an MCP/LSP stdio
server to untrusted clients. With no `--root`, path confinement is
unrestricted, by documented default.

### 6. Supply chain and build

`cargo-audit` and `cargo-deny` (licences, advisories) run in CI, the dependency
set is locked in `Cargo.lock`, `cargo-machete` keeps unused dependencies out,
the fuzz targets and the deterministic fuzz smoke run in CI (the cargo-fuzz
targets for a bounded time), and the release workflow is the only publisher.

## Reporting and advisories

Report vulnerabilities privately to <security@ribose.com>; see
[SECURITY.md](SECURITY.md) for the advisory process. Do not open a public
issue for a vulnerability.
