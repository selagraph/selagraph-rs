# Selagraph-rs

The Selagraph reference implementation, written once in Rust.

[![CI](https://github.com/selagraph/selagraph-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/selagraph/selagraph-rs/actions/workflows/ci.yml)
[![Rustdoc](https://github.com/selagraph/selagraph-rs/actions/workflows/docs.yml/badge.svg)](https://selagraph.github.io/selagraph-rs/)
[![License](https://img.shields.io/github/license/selagraph/selagraph-rs.svg)](https://github.com/selagraph/selagraph-rs/blob/main/LICENSE)

## Purpose

Selagraph is a model graph authoring language: a document is a *programmable
model graph* — the text model, LutaML models and imported models (Relaton,
glossarist, pubid, CHAM) as nodes of one graph — computed by a pure evaluator
and projected and flattened into every output form. The normative specification
is the Core and Extension series at
[selagraph.org/docs](https://www.selagraph.org/docs/), published from
[selagraph/docs](https://github.com/selagraph/docs). This repository is the
engine that specification describes.

**Rust-first.** The language is implemented once, here. Every runtime — Ruby,
Python, TypeScript — binds to this engine through `selagraph-ffi` (the C ABI)
or its WebAssembly build, and no runtime re-implements a rule of the language.

**One conformance suite.** [selagraph/testsuite](https://github.com/selagraph/testsuite)
is the suite every runtime runs, as the `testsuite/` submodule of this
repository (686 cases on main; the 0.0.20 release ships the 508-case suite).
A runtime conforms to a clause when every case of that clause passes.

## The organization

| Repository | What it is |
|---|---|
| `selagraph/selagraph-rs` | this engine: the Rust workspace and the PARG grammar |
| `selagraph/testsuite` | the single conformance suite every runtime runs (R8) |
| `selagraph/docs` | the specification series (Metanorma) and the sample corpus |
| `selagraph/selagraph` | the design statement and the reference corpus, the engine issues |
| `selagraph/selagraph.github.io` | the website |
| [selagraph-ruby](https://github.com/selagraph/selagraph-ruby), [selagraph-py](https://github.com/selagraph/selagraph-py), [selagraph-ts](https://github.com/selagraph/selagraph-ts) | the runtime bindings — Ruby, Python and TypeScript, each bound to `selagraph-ffi` or its WebAssembly build |

## Architecture

```
      selagraph/grammar/*.parg ──parsanol──▶ sealed artifact
                                      │
                 selagraph (engine)   ▼
   ┌────────────────────────────────────────────────────┐
   │ core        the model graph: nodes, values, diags  │
   │ parser      reads a document through the artifact  │
   │ eval        expressions, rules, assertions; pure   │
   │ projections projections and flattening             │
   └────────────────────────────────────────────────────┘
        │                    │                    │
  selagraph-ffi        selagraph-cli        selagraph-wasm
   (C ABI cdylib)     (binaries; WASI)     (browser bundle)
        │
  selagraph-ruby · selagraph-py · selagraph-ts
```

- **Parser** — the Selagraph grammar in PARG, compiled by
  [parsanol](https://github.com/parsanol/parsanol-rs) to the sealed artifact the
  parser loads. R7, *Grammar reference*, states the grammar;
  `selagraph/grammar/` holds its source — `edition-4/` is the baseline carried
  from ceradoc-rs, `selagraph.parg` the edition-5 grammar and
  `selagraph.artifact.json` its sealed artifact.
- **Model import** — `use <module> from "<path>"` loads a model file: a
  plain LutaML LML schema (`.lml`) or a Selagraph model file (`.selm`: LutaML
  LML plus the Selagraph model extension). A named `use <module>` resolves
  through the lockfile pin, the local registry (`SELAGRAPH_REGISTRY` /
  `--registry`, then a project-local `registry/` directory) and the remote
  registry (`SELAGRAPH_REGISTRY_URL` / `--registry-url`) with a
  content-addressed cache, index checksum and transparency verification and
  offline fallback (see [docs/registry.md](docs/registry.md)). The LML layer is parsed by
  [lutaml-rs](https://github.com/lutaml/lutaml-rs) — no hand-rolled LML parser
  lives here. The Selagraph model extension (document-profile `profile`
  blocks, `region` blocks, `///` documentation comments and `@since` /
  `@deprecated` annotations) is parsed by `selagraph::model`, with a typed
  AST, source spans and diagnostics (`SG-Model-004`, `SG-Model-005`). Schema
  imports derive an LML model from XML Schema (XSD), RELAX NG (`.rng` and
  `.rnc`), JSON Schema, EXPRESS (`.expr`, `.exp`) and UML/XMI (`.xmi`,
  `.uml`), then compile it through lutaml-rs.
- **Evaluator** — expressions, paths and predicates, contexts, introspection,
  rules, assertions, limits; pure (Core II).
- **Templates and views** — the typed model constructors of Extension 4 and the
  view as default projection.
- **Projections and flattening** — declared mappings to JSON, YAML, XML, CSV,
  text, TOML, LML, URN, RDF, the formula targets (MathML, LaTeX, OMML,
  OpenMath), the domain targets (CML, SKOS, RXL), the diagram sources
  (`mermaid`, `plantuml`), GML (`gml`), the HTML/PDF/SVG targets and the
  accessible EPUB 3 target (Extension 3, R4). The R4 visual targets `ps` and
  `png` render diagram nodes (PostScript pages and a PNG image, alongside the
  diagram model's `Diagram::to_svg` embedded in the document `svg` target);
  `cgm`, `emf`, `wmf`, `apng`, `mng` and `jng` remain recognised and diagnosed
  as unsupported targets under the documented R4 amendment
  (`docs/projections.md`). `selagraph matrix` rows carry `served` and, for an
  unserved target, `diagnostic` (`SG-Unresolved-006`) and `reason`.

## Usage

```rust
use selagraph::parser;

let document = parser::parse("~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
let _ = document; // the document is the model graph of Selagraph Core 0
```

```sh
cargo run -p selagraph-cli -- --help
cargo run -p selagraph-cli -- --version
```

### The command line

`selagraph <verb> [args]`; `selagraph help <verb>` (or `<verb> --help`) prints
the usage page of a verb. `selagraph --version` prints the engine release
version and `selagraph --abi-version` the C ABI major (`SELAGRAPH_ABI_VERSION`).

| Verb | What it does |
|---|---|
| `check [--format text\|json\|sarif] [--watch] <file...>` | validate documents against their loaded models; `json` prints one `{file, code, path, slot, value, message, span}` object per line, `sarif` a SARIF 2.1.0 document, `--watch` re-checks on change |
| `fmt [--check] [--diff] <file...>` | write the canonical form; `--check` verifies it (exit 1 when it differs), `--diff` prints a unified diff |
| `diff <left> <right> [--format text\|json] [--canonical]` | semantic diff of two documents (Extension 10); `json` and `--canonical` print the canonical diff form; exit 0 when equal, 1 when they differ |
| `merge <base> <ours> <theirs> [--out <file>] [--format text\|json] [--policy ours\|theirs\|both]` | three-way merge (Extension 10); a clean merge prints or writes the merged document (exit 0), a conflict reports both sides and writes nothing (exit 1) |
| `review <file> [--format text\|json]` | list the review annotations of a document and validate their resolution states (`SG-Diff-003`) |
| `evaluate <file>` | evaluate a document and print its graph JSON |
| `materialize <file> --to <target>` | project a document through a model's mappings |
| `render <file> --target <t> [--out <dir>] [--watch]` | render a document to a target |
| `matrix <file>` | print the projection matrix of the loaded models |
| `a11y <file> [--target html\|svg\|pdf\|epub\|all] [--format text\|json\|acr]` | automated WCAG 2.2 AA checks for HTML/SVG, structural PDF/UA-2 checks, EPUB 3 accessibility checks and the ACR artifact |
| `l10n <xliff\|import\|mf2\|guide>` | XLIFF 2.2 export/import with stable segment ids, MessageFormat 2 bundles and the localization guide |
| `provenance <create\|verify>` | signed content provenance manifests (source PID/hash, component ids, timestamp, engine version, AI disclosure, NISO TRACE / C2PA compatibility) |
| `round-trip <file>` | report the differences of the canonical round trip |
| `lock <file>` | resolve model imports and write `selagraph.lock` |
| `registry <resolve\|verify\|cache\|info> [args]` | resolve a model through the lockfile/local/remote registry, verify the index and transparency record, inspect the content-addressed cache |
| `test --conformance <dir> [--class <class>]` | run the conformance suite (R8); `--class` runs one conformance class (`reader`, `evaluator`, `validator`, `projector` or `engine`, the default: every case) |
| `lsp [--root <dir>]... [--audit-log <file>]` | the language server over stdin and stdout; `--root` confines document paths and imports; `--audit-log` writes JSON-lines audit records |
| `mcp [--root <dir>]... [--audit-log <file>]` | the Model Context Protocol server over stdio (tools, resources, prompts; `--root` confines paths and imports; `--audit-log` writes JSON-lines audit records) |
| `repl [file]` | evaluate expressions interactively (`.type <name>`, `.load <file>`, `.doc`, `.help`, `.quit`) |
| `explain <file> [--expr <e> \| --slot <p>]` | print the evaluation trace: every step, rule/template application and value |
| `new <dir> [--model]` | scaffold a project: `document.sel`, `selagraph.lock`, and with `--model` a sample LML model |
| `completions <bash\|zsh\|fish>` | print a shell completion script |
| `help [verb]` | print the general help or a verb's usage page |

`--root <dir>` is a global CLI option (repeatable): when given, the document
path, its base directory and every declared import, data and include path must
resolve inside the named roots (`SG-Confine-001` otherwise). With no root the
CLI is unrestricted, the documented default.

The global registry options `--registry <dir>`, `--registry-url <url>`,
`--registry-cache <dir>` and `--offline` override `SELAGRAPH_REGISTRY`,
`SELAGRAPH_REGISTRY_URL`, `SELAGRAPH_REGISTRY_CACHE` and `SELAGRAPH_OFFLINE`
for the process; the lookup order, content-addressed cache, checksum and
transparency verification, offline fallback and the C ABI/MCP surfaces are in
[docs/registry.md](docs/registry.md).

Examples:

```sh
selagraph new project && selagraph check project/document.sel
selagraph fmt --diff --check project/document.sel
selagraph repl project/document.sel
printf 'count(sections)\n.type rice.sample\n.quit\n' | selagraph repl project/document.sel
selagraph explain project/document.sel --expr 'count(sections)'
selagraph completions zsh > _selagraph
```

### Accessibility, localization and provenance

* **Accessibility.** `selagraph a11y document.sel --target all --format acr`
  prints the Accessibility Conformance Report (committed example:
  [docs/accessibility-acr.md](docs/accessibility-acr.md); the accessibility
  gate publishes the generated `accessibility-acr.md` artifact). The SVG projection
  carries `role="img"`, `aria-labelledby`, `lang` and `<title>`/`<desc>` when
  the document declares `output { svg { accessible: true } }`; the default SVG
  bytes stay opt-in for the R8 conformance-suite pins (the recorded default
  decision and owner sign-off note are in
  [docs/accessibility.md](docs/accessibility.md)). The PDF projection is
  tagged PDF 2.0 with embedded Type 3 subset fonts and `/ToUnicode` maps,
  `Table`/`TR`/`TH`/`TD` table structure, `Figure`/`Formula` `/Alt`
  alternative text, pagination artifacts, `struct tree`, `MarkInfo`, `Lang`
  and XMP `pdfuaid:part 2`; its per-document measured gaps are recorded in
  the report. The `epub` target produces an accessible EPUB 3 package with
  the EPUB Accessibility 1.1 schema metadata and a navigation document. The
  pinned external validation gate ([scripts/a11y-gate.py](scripts/a11y-gate.py),
  workflow `.github/workflows/a11y.yml`) runs veraPDF 1.30.4 (PDF/UA-2 `ua2`
  profile) and epubcheck 5.4.0; details in
  [docs/accessibility.md](docs/accessibility.md).
* **Localization.** `selagraph l10n xliff` exports XLIFF 2.2 with stable
  unit/segment ids, multi-segment sentence splitting, inline markup as
  `<ph>` placeholders with `dataRef` sources, and path/slot/locale/segments/
  inline notes; `selagraph l10n import` applies translations back and
  reconstructs the inline markup; `selagraph l10n mf2 --locale <tag>` prints
  a MessageFormat 2 bundle (inline markup escaped); `selagraph l10n guide`
  prints the generated localization guide (committed copy:
  [docs/localization-guide.md](docs/localization-guide.md); the accessibility
  gate publishes the generated `localization-guide.md` artifact).
* **Provenance.** `selagraph provenance create document.sel --target html
  --out out.html --manifest manifest.json --sign-key key.pem` emits a signed
  manifest; `selagraph provenance verify manifest.json --projection out.html
  --document document.sel --public-key public.pem` verifies it. The NISO TRACE
  MPP and C2PA-style compatibility mapping and trust notes are in
  [docs/trust.md](docs/trust.md).
* **Security.** The published threat model is
  [THREAT-MODEL.md](THREAT-MODEL.md); the advisory process is in
  [SECURITY.md](SECURITY.md). `--root` imposes path confinement on the CLI,
  MCP and LSP; `--audit-log` writes JSON-lines audit records for MCP and LSP
  calls and policy decisions.

### The MCP server

`selagraph mcp` speaks JSON-RPC 2.0 over stdin and stdout (one JSON message
per line, the MCP stdio transport). It negotiates the protocol version from the
advertised list (`2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`,
newest first: a supported requested version is answered as requested, any
other version is answered with the latest supported version instead of being
echoed), declares the `tools`, `resources` and `prompts` capabilities, and
returns server instructions from `initialize`. The server is stateless and
never writes files. It serves `initialize`,
`notifications/initialized`, `ping`, `tools/list`, `tools/call`,
`resources/list`, `resources/templates/list`, `resources/read`,
`prompts/list`, `prompts/get`, `shutdown` and `exit`.

The tools expose every engine verb applicable to a tool call. Every tool has a
JSON Schema `inputSchema` and `outputSchema`, `title`, annotations
(`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`), and
returns its result both as `structuredContent` and as the same JSON in a text
content block:

| Tool | Result |
|---|---|
| `selagraph_parse` | the model graph JSON and the parse diagnostics |
| `selagraph_check` | the diagnostics of parsing, static checking and evaluation |
| `selagraph_fmt` | the canonical form, whether it changed, a unified diff and `check` mode |
| `selagraph_diff` | the canonical semantic diff of two documents (Extension 10) |
| `selagraph_merge` | a three-way merge: merged text and graph, or the unresolved conflicts (`SG-Diff-002`) |
| `selagraph_review` | the review annotations (and optional baseline diff, `SG-Diff-003`) |
| `selagraph_evaluate` | the evaluated graph JSON |
| `selagraph_materialize` | model instances written through the model's own wire mapping (`json`, `yaml`, `xml`, `toml`, `key_value`) |
| `selagraph_project` | the projected output of a target (`json` by default) |
| `selagraph_render` | a rendered target with theme/highlight, source map, streaming chunks and a security view |
| `selagraph_convert` | a conversion between Selagraph, AsciiDoc/Markdown/reStructuredText/CHAM/Pandoc JSON, NISO STS, JATS 1.4, DITA, S1000D, iiRDS, AAS JSON, LinkML, SHACL, OWL/Turtle and XLIFF 2.2, with the loss report and round trip |
| `selagraph_matrix` | the projection matrix rows |
| `selagraph_round_trip` | the loss report of the canonical round trip |
| `selagraph_lock` | the resolved lockfile text and entries (read-only), with optional `registry`, `registry_url`, `cache_dir` and `offline` |
| `selagraph_registry` | model registry lookup, transparency/model verification, cache inspection and effective configuration (`action`: resolve, verify, cache, info) |
| `selagraph_test` | the conformance suite report (`dir` or in-memory `files`, optional `class`) |
| `selagraph_protect` | the Extension 7 protection pipeline result (classifications, anchors, muted, protected) |
| `selagraph_verify_chain` | the chain-anchor verification statuses |
| `selagraph_describe` | `model.describe(<type>)` and the class's JSON Schema |
| `selagraph_types` | the available type values and loaded modules (`types.available`) |

Every document tool takes `file` or `text` (and an optional `base` directory
for model imports); `diff` and `merge` take nested `left`/`right` and
`base`/`ours`/`theirs` source objects; diagnostics carry the same `{file, code,
path, slot, value, constraint, message, suggestion, span}` shape as `check
--format json`.

Resources serve the specification index (`selagraph://docs/index`) and every
specification entry (`selagraph://docs/<id>`, the Core, Extensions, R1–R8 and
G1–G5), the built-in models and type values (`selagraph://models`,
`selagraph://models/<module>`, `selagraph://types`, and the template
`selagraph://types/{type}` with `model.describe` and JSON Schema), and the
shipped diagnostic catalogues (`selagraph://diagnostics` and the template
`selagraph://diagnostics/{code}`). Prompts provide the common workflows
`validate`, `fix`, `project`, `convert`, `protect` and `review`, each with
arguments (such as `file`, `target`, `from`, `to`, `holder`, `baseline`).

`selagraph mcp --root <dir>` (repeatable) confines `file`, `base`, `dir` and
every declared model-import and include path (scanned recursively) to the
named directories; a path outside them is refused before the engine reads it.
The discovery manifest is `server.json` at the repository root (MCP Registry
schema `2025-12-11`, name `io.github.selagraph/selagraph`).

```sh
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}' \
  '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"selagraph_describe","arguments":{"type":"rice.sample"}}}' \
  '{"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri":"selagraph://docs/core-1"}}' \
  '{"jsonrpc":"2.0","id":5,"method":"prompts/get","params":{"name":"validate","arguments":{"file":"doc.sel"}}}' \
  '{"jsonrpc":"2.0","id":6,"method":"shutdown"}' \
  '{"jsonrpc":"2.0","method":"exit"}' | selagraph mcp
```

### The language server

`selagraph lsp` is the engine's Language Server Protocol server over stdin and
stdout. It serves diagnostics, formatting and range formatting, hover,
definition, references, completion, document symbols, workspace symbols,
rename, code actions, semantic tokens (full), inlay hints and document links
for model imports and includes; the capability list, the semantic token
legend, the inlay-hint and link rules and the editor notes are in
[docs/lsp.md](docs/lsp.md). The protocol-level tests are the `lsp_*` tests of
`selagraph-cli/tests/cli.rs`; the server runs on the same engine as the
command line and no rule of Selagraph is reimplemented in an editor.

### Installation

- **curl install script** (verifies the release checksum and, with `cosign`,
  the keyless Sigstore signature):

  ```sh
  curl -fsSL https://raw.githubusercontent.com/selagraph/selagraph-rs/main/install.sh | sh
  ```

- **Homebrew**: `brew tap selagraph/tap && brew install selagraph`
  (formula: `packaging/homebrew/Formula/selagraph.rb`, regenerated per
  release).
- **Docker**: `docker build -t selagraph .` (or
  `docker run --rm ghcr.io/selagraph/selagraph --version`); the image carries
  the CLI and the wasm builds (`Dockerfile`).
- **cargo**: `cargo install selagraph-cli`.
- **GitHub Action** `selagraph/action-check` runs `selagraph check --format
  sarif` and uploads the SARIF report (`action-check/README.md`).
- **Supply chain**: releases attach a CycloneDX SBOM, keyless Sigstore
  signatures, build-provenance and SBOM attestations; the verification
  commands, the `0.0.21` exercise evidence
  ([scripts/verify-release.py](scripts/verify-release.py), workflow
  `.github/workflows/release-verify.yml`) and the release workflow coverage
  are in [docs/distribution.md](docs/distribution.md).

The C ABI (`selagraph-ffi`, header `selagraph-ffi/include/selagraph.h`):

```c
char *result = selagraph_parse("~~ Scope\ntype: iso-standard.section.scope\n");
/* {"ok":true} — or {"ok":false,"diagnostics":[{"code":"SG-Lex-001",…}]} when it does not read */
selagraph_string_free(result);
```

### C ABI compatibility (Edition 1.0)

The C ABI major is `SELAGRAPH_ABI_VERSION` in
[`selagraph-ffi/include/selagraph.h`](selagraph-ffi/include/selagraph.h), an
integer constant that is `1` for the ABI of Edition 1.0. It is independent of
the engine release version `selagraph_version()`, which follows the crate
release and may change in any 1.x revision without an ABI change. The library
reports the major it implements with `unsigned int selagraph_abi_version(void)`;
a binding compares it with the macro and refuses a library whose major differs.
`selagraph --abi-version` prints the same major.

| ABI major | Edition | Policy |
|---|---|---|
| `1` | Edition 1.0 | additive in 1.x |

The compatibility rules for a fixed `SELAGRAPH_ABI_VERSION` are:

| Change | Effect on the ABI major |
|---|---|
| add an export, a JSON result field or a diagnostic field | unchanged (additive; a caller ignores a field it does not know) |
| remove or rename an export or a field, change a parameter or return type, or change the meaning of an existing field or result | increments `SELAGRAPH_ABI_VERSION`: a new ABI major, with the runtime bindings updated in the same release |
| change the engine release version (`selagraph_version()`) | unchanged: the release version is independent of the ABI major |

The ownership rule is stable: a returned string is freed with
`selagraph_string_free`, and the string returned by `selagraph_version()` is
static and never freed. The exports of the WebAssembly build follow the same
version and rules. `selagraph_project` and `selagraph_render` share one output
shape: text projections return `{"ok":true,"output":"…"}`, and a binary target
(`epub`) returns `{"ok":true,"output":null,"output_hex":"…"}` with the
lowercase hex of the bytes.

`selagraph-ffi/build.rs` reads the header macro and the tests assert it equals
`selagraph::ABI_VERSION` and the value `selagraph_abi_version()` returns; a
regression test pins every ABI 1.x export declared by the header.

The policy is Selagraph P1, *The C ABI*, in `selagraph/docs`
(`sources/policy/document.adoc`); the release-side procedure is in
[docs/RELEASE-RUNBOOK.md](docs/RELEASE-RUNBOOK.md).

## Canonical LML, profiles and Primmel delegation

Canonical LML 1.0 (RS 3001/3010) is the interchange interface. The LML core
parser and canonical formatter stay in [`lutaml-rs`](https://github.com/lutaml/lutaml-rs)
(coordination: lutaml/lutaml-rs#205); Selagraph does not hand-roll a parser.
The engine adds:

- **Canonical LML interchange** (`selagraph::canonical_lml`) — parse through
  `lutaml-rs`, construct coverage (classes, attributes including defaults,
  render-nil and cardinality, enums including `member_fields`/`from_table`,
  data types, primitives, associations, operations, constraints, instances,
  collections, templates, namespaces, XML/key-value mappings, views, grammar
  lenses, include/require, `string_format`), structured diagnostics with source
  spans (`SG-Lml-001`, `SG-Lml-002`), canonical fixed-point verification, and
  the canonical LML serializer for a model graph (`export`, the LML interchange
  API and `selagraph_export_lml`); `project --target lml` keeps its
  legacy-compatible instance-text output.
- **Canonical LML profiles** (`selagraph::profile`, `selagraph::selm_profile`)
  — a profile model is a canonical LML model in its own namespace; a profile
  manifest is a canonical LML instance of `<prefix>::Profile` (`name`,
  `version`, `namespace`, `uri`, `evaluator`, `constructs`); documents declare
  the `namespace` and `require "<profile>/<version>"`. Built-in profiles:
  `selm` (`https://www.selagraph.org/ns/selm#`) and `primmel`
  (`urn:primmel:vocab:`); both are also built-in model modules (`use selm`,
  `use primmel`) exposing the published profile model classes, fields and
  enums to `types.available` and `model.describe`. The `.selm` authoring lens compiles to `selm::*`
  canonical LML instances and back without semantic loss; foreign profiles are
  preserved losslessly and their semantics are refused (`SG-Profile-003`), a
  malformed manifest is `SG-Profile-001`, and a requirement the manifest
  version does not satisfy is `SG-Profile-002`. The conformance runner
  executes the canonical LML interchange cases (`kind: canonical`, profile
  manifests, capability outcomes and the `interchange` document).
- **Primmel embedding** (`selagraph::primmel`) — the canonical LML Primmel
  profile model is embedded as a built-in external model library (`use
  primmel`, or `use primmel from "…primmel.lml"`), so its classes appear in
  the vocabulary, `types.available` and `model.describe`. Primmel-only
  constructs are preserved with provenance; executable constructs report
  `SG-Profile-004` and are delegated, never reimplemented or fabricated.
  Lockfile pins carry the profile, edition and source hash.
- **Evaluator adapter** (`selagraph::evaluator`) — delegates `check`,
  `coverage`, `verdict` and `evaluate` on canonical LML to an external Primmel
  kernel (configured by `SELAGRAPH_PRIMMEL_EVALUATOR` or `SELAGRAPH_EVALUATOR`,
  or a `primmel` executable on `PATH`) over the versioned
  `selagraph-evaluator/1` JSON protocol. When unavailable the outcome is
  explicitly degraded (`SG-Evaluator-001`) with no fabricated verdict;
  `SG-Evaluator-002` reports evaluator failures and `SG-Evaluator-003` path
  confinement violations.
- **Surface** — CLI verbs `import`, `export`, `profile
  list|info|validate|model|manifest`, `evaluator check|coverage|verdict|evaluate`;
  C ABI `selagraph_import_lml`, `selagraph_export_lml`,
  `selagraph_lml_round_trip`, `selagraph_profile_info`,
  `selagraph_profile_validate`, `selagraph_evaluator_check`; the same verbs in
  the wasm browser entry (`selagraph-wasm/browser.mjs`, `browser.d.ts`); MCP
  tools `selagraph_import_lml`, `selagraph_export_lml`,
  `selagraph_profile_info`, `selagraph_profile_validate`,
  `selagraph_evaluator_check` and resources `selagraph://profiles`,
  `selagraph://profiles/<profile>`, `selagraph://profiles/<profile>/model`.

Runtime parity: every runtime (Python, Ruby, TypeScript) binds the C ABI /
wasm surface above, so canonical LML import/export, profile inspection and
validation and evaluator delegation behave identically across runtimes; no
runtime re-implements LML parsing, profile validation or Primmel semantics.

## Layout

- `selagraph/` — the engine crate (`core`, `parser`, `eval`, `projections`) and
  its grammar (`selagraph/grammar/`; `edition-4/` the baseline).
- `selagraph-ffi/` — the C ABI cdylib and its header (`include/selagraph.h`).
- `selagraph-cli/` — the `selagraph` command line (G5, *The toolchain*); it
  also builds for `wasm32-wasip1` for sandboxed runners.
- `selagraph-wasm/` — the browser bundle: `browser.mjs` (ESM), `browser.d.ts`
  (TypeScript declarations), the `selagraph/browser` npm export map, and the
  Node and browser tests that run the conformance suite in memory.
- `testsuite/` — the submodule of selagraph/testsuite.
- `install.sh`, `Dockerfile`, `action-check/`, `packaging/homebrew/` — the
  distribution channels (the curl installer, the CLI + wasm image, the
  reusable `selagraph/action-check` GitHub Action, the Homebrew formula).
- `benchmarks/` — the published performance report (`report.md`,
  `report.json`, `history.json`, `incumbent.json`) and its methodology;
  `scripts/bench-report.py`, `scripts/bench-incumbent.py` and
  `selagraph/examples/bench_report.rs` produce it.
- `docs/` — the language server capability reference (`docs/lsp.md`),
  distribution and supply chain (`docs/distribution.md`) and the release
  runbook (`docs/RELEASE-RUNBOOK.md`).
- `scripts/validate-workflows.py`, `scripts/tests/` — workflow validation and
  the tests of the install script, the action, the formula generator, the
  benchmark comparison and the engine-pin tooling.
- `deny.toml`, `typos.toml`, `release-plz.toml`, `.pre-commit-config.yaml`,
  `.githooks/pre-commit` — the gates and the processes.

## Development

### Native prerequisites (enprot)

The security layer delegates cryptography to the native `enprot` crate. On
every native target enprot links Botan 3, and on Unix its `vendored-rnp`
feature compiles librnp (and its own Botan) from source through `rnp-src`.
`cargo build` and `cargo test` therefore need a C/C++ toolchain, `cmake`,
`python3`, `git` and `pkg-config`, plus the Botan stack:

- **Linux and macOS** — `botan-sys` discovers Botan 3 through pkg-config
  (`botan-3`): install a Botan 3 development package (`brew install botan
  pkgconf` on macOS), or build the pinned minimal Botan the CI uses into
  `target/ci-stack`:

  ```sh
  bash scripts/ci/prepare-botan-src.sh
  bash scripts/ci/install-botan.sh
  source target/ci-env.sh
  ```

  `vendored-rnp` builds librnp and its Botan automatically under `target/`.
  For faster first builds set `BOTAN_CONFIGURE_AMALGAMATION=1` and
  `BOTAN_CONFIGURE_ENABLE_MODULES="$(cat scripts/ci/botan-modules)"`;
  `prepare-botan-src.sh` does this for you and wraps `configure.py` with
  `--minimized-build` (the script exports it in `target/ci-env.sh`). Without
  the minimized module list the full Botan build takes tens of minutes; with
  it and amalgamation it takes a couple of minutes.
- **Windows** — enprot's `vendored-rnp` is an MSYS2-gcc build and not ready
  on MSVC, so Windows links a static MSVC stack. Build it (Botan, json-c,
  zlib, bzip2, librnp) into `target/ci-stack` and load the environment with:

  ```powershell
  pwsh scripts/ci/install-windows.ps1
  . .\target\ci-env.ps1
  ```

  It needs the Visual Studio Build Tools, Python and CMake.
- **WebAssembly** (`wasm32-unknown-unknown`, `wasm32-wasip1`) excludes enprot
  — no native stack is needed. Extension 7's protection pipeline uses a
  pure-Rust cryptography backend (AES-256-GCM, AES-256-SIV, AES-256-GCM-SIV,
  Argon2id, scrypt, PBKDF2, SHA3, ML-DSA, Ed25519 and the composite
  construction); its key material uses the `selagraph-secret-v1:` /
  `selagraph-public-v1:` envelopes documented in the engine's `security`
  module instead of native PEM keys.

CI runs the same setup through `.github/actions/setup-enprot-stack` and
caches the result.

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --all-targets -- -D warnings
cargo fmt --all -- --check
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
cargo bench --no-run
python3 testsuite/tools/validate.py

# the browser bundle (Node and headless Chrome) and the WASI CLI
cargo build -p selagraph-ffi --target wasm32-unknown-unknown --release
SELAGRAPH_WASM=target/wasm32-unknown-unknown/release/selagraph.wasm \
  node --test selagraph-wasm/test/*.test.mjs
SELAGRAPH_WASM=target/wasm32-unknown-unknown/release/selagraph.wasm \
  node selagraph-wasm/test/browser-smoke.mjs
cargo build -p selagraph-cli --target wasm32-wasip1 --release
wasmtime run --dir .::/suite target/wasm32-wasip1/release/selagraph.wasm \
  test --conformance /suite/testsuite
```

### Benchmarks, fuzzing and property tests

- **Benchmarks** — `selagraph/benches/benchmarks.rs` (Criterion): parsing the
  conformance samples and `rice.sel` when the reference corpus is beside the
  checkout, evaluating the samples, projecting every target, and the language
  server's format/diagnose path.

  ```sh
  cargo bench --no-run                        # benches compile (CI)
  cargo bench                                 # the full run
  cargo bench --bench benchmarks -- --test    # one-pass smoke run (CI)
  cargo bench -- --save-baseline main         # record a baseline
  cargo bench -- --baseline main              # compare against it (writes `new`)
  python3 scripts/bench-compare.py --baseline main --current new
  ```

  `scripts/bench-compare.py` reads two Criterion baselines and fails when a
  benchmark's mean regresses past `--threshold` (default 2.0x, ignoring means
  under `--min-time`). CI compiles the benchmarks and runs the one-pass smoke;
  it does not hold a machine-specific baseline.

- **Performance report** — `selagraph/examples/bench_report.rs` measures
  parse/evaluate/project/LSP timings over the 21 syntax-v2 samples and
  `rice.sel`; `scripts/bench-report.py` records the commit, hardware, memory
  (peak RSS), methodology, history and the baseline comparison (threshold
  1.5x, `--enforce`), and `scripts/bench-incumbent.py` compares against
  Asciidoctor and Metanorma (installed in CI from Ruby 3.2) on the equivalent
  AsciiDoc of `rice.sel`. The published report is
  [`benchmarks/report.md`](benchmarks/report.md) (+
  [`report.json`](benchmarks/report.json),
  [`history.json`](benchmarks/history.json),
  [`incumbent.json`](benchmarks/incumbent.json); methodology in
  [benchmarks/README.md](benchmarks/README.md)); the benchmark workflow
  refreshes it from its pinned runner and uploads the `benchmark-report`
  artifact on every run.
  `.github/workflows/benchmark.yml` runs it weekly and on pull requests on a
  pinned `ubuntu-22.04` runner and toolchain, posts the report to the job
  summary and uploads it as the `benchmark-report` artifact;
  `scripts/check-bench-report.py` checks the published report is complete
  and up to date with the latest release (run in CI on every PR and on every
  generated report).

  ```sh
  cargo build --release -p selagraph --example bench_report
  cargo build --release -p selagraph-cli --bin selagraph
  python3 scripts/bench-report.py --update-history
  python3 scripts/bench-incumbent.py --iterations 5 --out benchmarks/incumbent.json
  ```

- **Property tests** — `selagraph/tests/properties.rs` (proptest, part of
  `cargo test --workspace`): `parse(format(x)) == parse(x)` and idempotent
  formatting for documents from a syntax-v2 generator, deterministic
  projections, an exhaustive `loss_report`, equal `canonical` for equal graphs,
  message selection always returning a string, and arbitrary text never
  panicking.
- **Fuzzing** — the `cargo-fuzz` targets under `fuzz/` (`parser`, `expr`,
  `eval`, `schema`, `message`) and the deterministic fuzz smoke
  `selagraph/tests/fuzz_smoke.rs`, which CI runs with a fixed iteration count.
  See [fuzz/README.md](fuzz/README.md).
- **Performance budget** — `selagraph/tests/performance.rs` asserts generous
  debug-build time budgets (10 s per operation, overridable with
  `SELAGRAPH_PERF_BUDGET_SECS`) so a pathological regression fails without
  flaking on a loaded shared runner.

The gates of `ci.yml` mirror the parsanol-rs stack: typos, pre-flight, security
(`cargo-audit`, `cargo-deny`), format and lint, rustdoc, `cargo-machete`, a
publish dry run, a multi-platform test matrix with MSRV and beta, the C ABI
smoke, the suite gate, the benchmark compile and smoke, the fuzz smoke,
distribution and workflow checks (workflow validation, `actionlint`,
install-script and action tests, Homebrew formula, benchmark and engine-parity
tooling tests), the cross-runtime engine parity report and coverage. Releases
go through `release-plz` on `main` (conventional commits); a pull request
labelled `auto-merge`, approved and green, merges itself. See
[CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md).

- **Distribution and supply chain** — `docs/distribution.md` documents the
  install paths (curl script, Homebrew tap, Docker image, `action-check`
  GitHub Action) and the release SBOM, signatures and attestations.
- **Release runbook** — `docs/RELEASE-RUNBOOK.md` documents the engine
  release, the automated cross-runtime engine-pin pull requests
  (`.github/workflows/engine-pin.yml`), the parity check
  (`.github/workflows/engine-parity.yml`, `.github/engine-parity.json`,
  `scripts/engine-parity.py`) and the manual fallback.

## Status

The 0.0.20 engine implements the edition-5 language end to end: the parser
reads the sealed grammar artifact, LML and schema import runs through
lutaml-rs, the evaluator covers expressions, rules, templates and views, the
projections and flattening serve every target, the security pipeline (including
its pure-Rust WebAssembly cryptography backend) is implemented, and the
conformance runner runs the 686-case suite on main (the 0.0.20 release ships
the 508-case suite). The Ruby, Python and TypeScript
runtimes bind the same engine through `selagraph-ffi` or its WebAssembly build;
no runtime re-implements a rule of the language.

- [x] Parser: the edition-5 grammar and its sealed artifact — selagraph/selagraph#16
- [x] LML and schema import through lutaml-rs — selagraph/selagraph#17
- [x] Canonical LML 1.0 exchange, Selagraph and Primmel canonical LML profiles, the evaluator adapter and the CLI/C ABI/wasm/MCP surface — selagraph/selagraph#38, selagraph/selagraph-rs#161–#165
- [x] Evaluator — selagraph/selagraph#18
- [x] Templates and views — selagraph/selagraph#19
- [x] Projections and flattening — selagraph/selagraph#20
- [x] The conformance runner over the suite — selagraph/selagraph#21
- [ ] `rice.sel` as a model fill-in — selagraph/selagraph#22

The umbrella is selagraph/selagraph#15.
