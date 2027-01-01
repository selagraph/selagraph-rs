# selagraph-wasm — the browser bundle of the Selagraph engine

The browser, edge and notebook bundle of the Selagraph engine: the same Rust
engine (`selagraph/selagraph-rs`), compiled for `wasm32-unknown-unknown`
through its C ABI (`selagraph-ffi`), exposed as a documented ES module with
TypeScript declarations. No rule of the language is re-implemented in
JavaScript — the module loads `selagraph.wasm` and calls the engine's C ABI
verbs, which return JSON.

This directory holds the engine-side artifacts of the browser entry of the
`selagraph` npm package, `selagraph/browser` (the export map in
`package.json` mirrors the layout); the package's node entry lives in
`selagraph/selagraph-ts`. The directory is marked private: it is never
published on its own and no npm publication runs here.

## Files

| File | What it is |
|---|---|
| `browser.mjs` | The ESM module (pure web APIs; no Node imports). Exports `loadEngine`, `createEngine`, `TARGETS`, `ABI_VERSION`, `readCString`, `writeCString`. |
| `browser.d.ts` | TypeScript declarations for the module and every result shape. |
| `test/browser.test.mjs` | Node tests of every verb and the full conformance suite in memory. |
| `test/browser.test.html` | The browser smoke page: loads the module and wasm in a browser and runs the suite and the rich verbs. |
| `test/browser-smoke.mjs` | Drives `browser.test.html` in headless Chrome over a local HTTP server. |
| `test/support.mjs` | Shared helpers: locate the wasm, read the conformance suite. |
| `selagraph.wasm` | The built wasm (not committed): `cargo build -p selagraph-ffi --target wasm32-unknown-unknown --release`. |

## Build and test

```sh
# 1. Build the wasm
cargo build -p selagraph-ffi --target wasm32-unknown-unknown --release

# 2. Run the Node tests (all verbs + the conformance suite in memory)
SELAGRAPH_WASM=target/wasm32-unknown-unknown/release/selagraph.wasm \
  node --test selagraph-wasm/test/*.test.mjs

# 3. Run the conformance suite and the rich verbs in a browser (headless Chrome)
SELAGRAPH_WASM=target/wasm32-unknown-unknown/release/selagraph.wasm \
  node selagraph-wasm/test/browser-smoke.mjs
```

`SELAGRAPH_WASM` names the built module; when it is unset the tests look for
`selagraph-wasm/selagraph.wasm` and then
`target/wasm32-unknown-unknown/release/selagraph.wasm`. `CHROME_BIN` names the
browser for the smoke test; otherwise `google-chrome`, `google-chrome-stable`,
`chromium` and the macOS Chrome application are tried.

## Usage

### Browser (ES module)

```js
import { loadEngine, TARGETS } from "selagraph/browser";

const engine = await loadEngine("/wasm/selagraph.wasm");

engine.version();                       // "0.0.21"
engine.abiVersion();                    // 1 (SELAGRAPH_ABI_VERSION)
const parsed = engine.parseJson(source); // { ok: true, graph } | { ok: false, diagnostics }
const checked = engine.check(source);    // { ok: true, diagnostics: [] } | { ok: false, diagnostics }
const imported = engine.importLml(lmlText);   // canonical LML interchange report
const exported = engine.exportLml(source);    // { ok, output, fixed_point }
const profile = engine.profileInfo("selm");   // manifest, model and capabilities
const outcomes = engine.evaluatorCheck(lmlText, { query: "check" });
const live = engine.diagnostics(source); // parse recovery + static check + evaluation
const evaluated = engine.evaluate(source, { limits: { steps: 1000 } });
const projected = engine.project(source, "html"); // { ok: true, output } | { ok: false, diagnostics }
const epub = engine.project(source, "epub"); // { ok: true, output: null, output_hex } — binary target
const diff = engine.diff(base, source);  // { ok: true, equal, diff } | { ok: false, diagnostics }
const merged = engine.merge(base, ours, theirs, "ours"); // { ok: true, conflicts, text, document }
const reviewed = engine.review(null, source); // { ok: true, reviews } — or review(base, source)
const converted = engine.convert("# Title\n\nBody.\n", "markdown"); // { ok: true, text, losses, diagnostics }
const rendered = engine.render(source, "html", { theme: "dark", highlight: true });
const protectedDoc = engine.protect(source, { holder: "alice", keys: { alice: "…" } });
const verified = engine.verifyChain(source); // { ok: true, anchors }
const locked = engine.lock(source);      // { ok: true, lock, entries }
const formatted = engine.fmt(source);             // { ok: true, text } | { ok: false, diagnostics }
const matrix = engine.matrix(source);             // { ok: true, matrix: [{type, model, projection, target, served, diagnostic?, reason?}] }
const roundTrip = engine.roundTrip(source);       // { ok: true, lossless, differences }
const described = engine.describe("rice.sample"); // { ok: true, description }
const available = engine.types();                 // { ok: true, types }
const materialized = engine.materialize(source, "json"); // { ok: true, instances: [{path, type, text}] }
```

### Change verbs (Extension 10)

`diff(base, source)` returns `{ ok: true, equal, diff }` where `diff` is the
canonical diff list (each `{kind, target, …}`), or `{ ok: false, diagnostics }`
when a document does not parse or the root types differ (`SG-Diff-004`).

`merge(base, ours, theirs, policy?)` returns `{ ok: true, conflicts, text,
document }` for a clean or policy-resolved merge (`policy` is `"ours"`,
`"theirs"` or `"both"`; `conflicts` carries each conflict's both sides and
resolution, `document` is the canonical graph object); unresolved conflicts
return `{ ok: false, diagnostics, conflicts }` with one `SG-Diff-002`
diagnostic per unresolved conflict.

`review(base, source)` lists the review annotations of `source` as
`{ ok: true, reviews }`; when a baseline `base` is also given the result
carries `equal` and `diff` from `base` to `source`. Pass `null` as `base` to
review one document. A state outside `open`, `accepted`, `rejected`,
`resolved` is `SG-Diff-003` (`{ ok: false, diagnostics, reviews }`).

### Convert and render (Extensions 2 and 3)

`convert(source, from, to?)` converts between the surfaces `sel`, `asciidoc`
(`adoc`), `markdown` (`md`), `rst`, `cham` and `pandoc-json` (`pandoc`); `to` defaults to
`sel`. It returns `{ ok: true, text, losses, diagnostics }`.

`render(source, target, options?)` takes the options of `selagraph render` as
a JS object: `theme` (`default`, `light`, `dark`, `print`), `highlight`
(boolean), `stream` (boolean; adds `chunks: [{event, path, span, chunk}]`),
`source_map` (boolean; adds `source_map`, cannot be combined with `stream`),
`locale` (localizes diagnostics: `en`, `ja`, `fr`), and the security view
options `view` (`full`, `protected`, `sanitized`), `holder`, `capabilities`,
`keys`, `now`. It returns `{ ok: true, output, losses }` (`output` is the
projected text when the bytes are valid UTF-8 — the sample PDF projections are
ASCII — and otherwise `output` is `null` with `output_hex` holding the
lower-case hex of the bytes) or `{ ok: false, diagnostics }`; unknown options
return
`{ ok: false, error }`.

`project(source, target)` uses the same output shape as `render`: the
projected text in `output` when the bytes are valid UTF-8, and `output: null`
with `output_hex` for a binary target such as `epub`. A binary projection is
never returned as a null result — `project` and `render` agree byte for byte.

### Security and lock (Extensions 1 and 7)

`protect(source, options?)` runs the protection pipeline and returns
`{ ok: true, target, output, classifications, anchors, muted, protected }`;
`verifyChain(source, options?)` (alias `verify_chain`) returns `{ ok: true,
anchors }`. The options are `holder`, `capabilities` (an object of role to
holder or holders, or an array of `role=holder` strings), `keys` (key name to
key material), `now` and (for `protect`) `target`. On the wasm build the full
protection pipeline runs on the pure-Rust cryptographic backend: content
encryption and decryption (AES-256-GCM, AES-256-SIV, AES-256-GCM-SIV and their
deterministic modes), key derivation, the three materialization views, muted
content by content address, and chain anchor signing and verification.
Passphrases work as on native targets; signing key material uses the
single-line `selagraph-secret-v1:<algorithm>:<base64>` and
`selagraph-public-v1:<algorithm>:<base64>` envelopes (algorithm `ml-dsa` or
`composite-ed25519-ml-dsa`) rather than native PEM keys. A secret envelope's
public key is derived deterministically from its payload, so a secret envelope
also serves wherever a verification key is named. See the engine's `security`
module (`wasm_backend.rs`) for the exact payload layout. Content ciphertexts
and PHC extfields are byte-compatible with the native build; keys are not
interchangeable between the PEM and the envelope forms.

`lock(source)` resolves the document's model imports — against the installed
file map on wasm — and returns `{ ok: true, lock, entries }`, the deterministic
lockfile text and entries the CLI `selagraph lock` would write, computed in
memory without writing a file (`{ ok: false, diagnostics }` when an import
cannot resolve or verify).

`loadEngine(source)` accepts the URL of `selagraph.wasm` (the default is
`selagraph.wasm` beside the module), a `Response`, a `WebAssembly.Module`, or
the wasm bytes as an `ArrayBuffer` or typed array. `TARGETS` lists the 36
projection targets the engine serves — the engine's
`selagraph::projections::TARGETS`: `json`, `yaml`, `xml`, `csv`, `text`,
`jsonld`, `html`, `pdf`, `svg`, `epub`, `toml`, `lml`, `urn`, `rdf`, `mathml`,
`latex`, `omml`, `openmath`, `cml`, `skos`, `rxl`, `niso-sts`, `jats`, `dita`,
`s1000d`, `iirds`, `aas-json`, `linkml`, `shacl`, `owl`, `xliff`, `mermaid`,
`plantuml`, `gml`, `ps`, `png`. `epub` and `png` are binary targets:
`project` and `render` return their bytes as `output_hex`. The Node test
compares `TARGETS` with `selagraph/src/projections.rs`.

### ABI version

`ABI_VERSION` (`1`, the C ABI major of Edition 1.0) is the
`SELAGRAPH_ABI_VERSION` macro of `selagraph-ffi/include/selagraph.h`;
`engine.abiVersion()` reports the major the instantiated wasm implements and
`loadEngine` refuses a wasm whose ABI major differs. The ABI major is
independent of `engine.version()` (the engine release). The compatibility
policy is in the repository `README.md` and `docs/RELEASE-RUNBOOK.md`.

### Node

Node has no `fetch` for `file:` URLs: pass the wasm bytes.

```js
import { readFileSync } from "node:fs";
import { loadEngine } from "selagraph/browser";

const engine = await loadEngine(readFileSync("selagraph.wasm"));
```

### Model imports in a browser or edge runtime

There is no filesystem on `wasm32-unknown-unknown`. Install the model (and
schema) files the document imports as a virtual file map with `installFiles`;
relative `use <module> from "…"` imports then resolve to the installed files:

```js
engine.installFiles({
  "models/rice.lml": readLmlText,
});
const described = engine.describe("rice.sample", source); // the document's vocabulary
const matrix = engine.matrix(source);                     // the loaded models' projections
engine.installFiles({});                                  // clear the map
```

`installFiles` also takes the map already serialized as a JSON string. The map
is process-wide and replaced on every call; an empty object clears it.

### The conformance suite in memory

`testFiles(files)` runs the conformance suite (Selagraph R8) given as a map of
suite-relative path to file text — `{"cases/…/clause.yaml": "cases:\n  …",
"schemas/sample.schema.json": "…"}` — and returns
`{ ok: true, passed, failed, failures }` or `{ ok: false, error }` when the map
is not a suite. Both the Node test and the browser smoke page run the full
`testsuite/` this way.

### Verb names

The module exposes each verb under the snake_case name of the C ABI and its
camelCase alias: `parse_json` / `parseJson`, `round_trip` / `roundTrip`,
`test_files` / `testFiles`, `install_files` / `installFiles`,
`verify_chain` / `verifyChain` (`diff`, `merge`, `review`, `convert`,
`render`, `protect` and `lock` are one word). Options objects (and the JSON
text of one) are passed to `evaluate`, `render`, `protect` and `verifyChain`.

## The C ABI behind the module

The module calls the `selagraph-ffi` C ABI (`selagraph-ffi/include/selagraph.h`).
`selagraph.wasm` keeps every existing export unchanged (the site playground's
sha256-pinned consumption path still reads `selagraph_version`,
`selagraph_abi_version`, `selagraph_parse`, `selagraph_parse_json`,
`selagraph_check`, `selagraph_evaluate`, `selagraph_project`, `selagraph_fmt`,
`selagraph_test`, `selagraph_test_files`, the allocator and the free
functions); the bundle adds:

| Export | Result |
|---|---|
| `selagraph_abi_version()` | the C ABI major (`1`), compared with `SELAGRAPH_ABI_VERSION` by the bundle |
| `selagraph_diagnostics(source)` | live diagnostics: parse recovery, then static check and evaluation when parsing is clean |
| `selagraph_matrix(source)` | `{"ok":true,"matrix":[…]}`, R4 projection matrix |
| `selagraph_round_trip(source)` | `{"ok":true,"lossless":bool,"differences":[…]}` |
| `selagraph_describe(type, source)` | `{"ok":true,"description":{…}}` — the shape of `model.describe(<type>)`; `source` may be NULL for the built-in vocabulary |
| `selagraph_types(source)` | `{"ok":true,"types":[…]}` — `types.available`; `source` may be NULL for the built-in vocabulary |
| `selagraph_materialize(source, format)` | `{"ok":true,"instances":[{"path","type","text"}]}` |
| `selagraph_install_files(files_json)` | installs the virtual file map (`{"ok":true,"files":N}`) |
| `selagraph_diff(base, source)` | `{"ok":true,"equal":bool,"diff":[…]}` — the semantic diff (Extension 10) |
| `selagraph_merge(base, ours, theirs, policy)` | `{"ok":true,"conflicts":[…],"text":"…","document":{…}}` or `{"ok":false,"diagnostics":[…],"conflicts":[…]}` |
| `selagraph_review(base, source)` | `{"ok":true,"reviews":[…]}`, with `equal`/`diff` when a baseline is given |
| `selagraph_convert(source, from_surface, to_surface)` | `{"ok":true,"text":"…","losses":[…],"diagnostics":[…]}` |
| `selagraph_render(source, target, options_json)` | `{"ok":true,"output":"…","losses":[…]}`, with `source_map` or `chunks`; bytes that are not UTF-8 use `output_hex` |
| `selagraph_project(source, target)` | `{"ok":true,"output":"…"}` or, for a binary target (`epub`), `{"ok":true,"output":null,"output_hex":"…"}` |
| `selagraph_protect(source, options_json)` | `{"ok":true,"target","output","classifications","anchors","muted","protected"}` |
| `selagraph_verify_chain(source, options_json)` | `{"ok":true,"anchors":[{"id","path","ok","reason"}]}` |
| `selagraph_lock(source)` | `{"ok":true,"lock":"<yaml>","entries":{…}}` — lockfile content computed in memory |

Every result is a JSON object; an engine failure is `{"ok":false,"diagnostics":[…]}`.
A malformed argument (an unknown surface, merge policy, render option or
evaluation option) is `{"ok":false,"error":"…"}`. `selagraph_evaluate` accepts
the optional `options_json` object `{"limits":{…},"inputs":{…}}`; `render`,
`protect` and `verify_chain` document their options in
`selagraph-ffi/include/selagraph.h`.
Relative model imports resolve against the working directory (the installed
files on wasm).

## WASI build of the command line

`selagraph-cli` compiles for `wasm32-wasip1` and runs in a sandboxed runner
such as wasmtime — `parse`, `check`, `fmt`, `project`, `evaluate`, `matrix`,
`round-trip`, `materialize`, `render`, `lock`, `test --conformance` and `lsp`:

```sh
cargo build -p selagraph-cli --target wasm32-wasip1 --release

wasmtime run --dir .::/suite \
  target/wasm32-wasip1/release/selagraph.wasm \
  test --conformance /suite/testsuite
```

The `Release Wasm` workflow attaches both `selagraph.wasm` (the browser C ABI
build) and `selagraph-cli.wasm` (the WASI command line) with their SHA-256
checksums to every `selagraph-v*` release.
