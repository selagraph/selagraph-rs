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
| `browser.mjs` | The ESM module (pure web APIs; no Node imports). Exports `loadEngine`, `createEngine`, `TARGETS`, `readCString`, `writeCString`. |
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

engine.version();                       // "0.0.9"
const parsed = engine.parseJson(source); // { ok: true, graph } | { ok: false, diagnostics }
const checked = engine.check(source);    // { ok: true, diagnostics: [] } | { ok: false, diagnostics }
const live = engine.diagnostics(source); // parse recovery + static check + evaluation
const evaluated = engine.evaluate(source);
const projected = engine.project(source, "html"); // { ok: true, output } | { ok: false, diagnostics }
const formatted = engine.fmt(source);             // { ok: true, text } | { ok: false, diagnostics }
const matrix = engine.matrix(source);             // { ok: true, matrix: [{type, model, projection, target}] }
const roundTrip = engine.roundTrip(source);       // { ok: true, lossless, differences }
const described = engine.describe("rice.sample"); // { ok: true, description }
const available = engine.types();                 // { ok: true, types }
const materialized = engine.materialize(source, "json"); // { ok: true, instances: [{path, type, text}] }
```

`loadEngine(source)` accepts the URL of `selagraph.wasm` (the default is
`selagraph.wasm` beside the module), a `Response`, a `WebAssembly.Module`, or
the wasm bytes as an `ArrayBuffer` or typed array. `TARGETS` lists the
projection targets the engine serves (`json`, `yaml`, `xml`, `csv`, `text`,
`jsonld`, `html`, `pdf`, `svg`).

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
`test_files` / `testFiles`, `install_files` / `installFiles`.

## The C ABI behind the module

The module calls the `selagraph-ffi` C ABI (`selagraph-ffi/include/selagraph.h`).
`selagraph.wasm` keeps every existing export unchanged (the site playground's
sha256-pinned consumption path still reads `selagraph_version`,
`selagraph_parse`, `selagraph_parse_json`, `selagraph_check`,
`selagraph_evaluate`, `selagraph_project`, `selagraph_fmt`, `selagraph_test`,
`selagraph_test_files`, the allocator and the free functions); the bundle adds:

| Export | Result |
|---|---|
| `selagraph_diagnostics(source)` | live diagnostics: parse recovery, then static check and evaluation when parsing is clean |
| `selagraph_matrix(source)` | `{"ok":true,"matrix":[…]}`, R4 projection matrix |
| `selagraph_round_trip(source)` | `{"ok":true,"lossless":bool,"differences":[…]}` |
| `selagraph_describe(type, source)` | `{"ok":true,"description":{…}}` — the shape of `model.describe(<type>)`; `source` may be NULL for the built-in vocabulary |
| `selagraph_types(source)` | `{"ok":true,"types":[…]}` — `types.available`; `source` may be NULL for the built-in vocabulary |
| `selagraph_materialize(source, format)` | `{"ok":true,"instances":[{"path","type","text"}]}` |
| `selagraph_install_files(files_json)` | installs the virtual file map (`{"ok":true,"files":N}`) |

Every result is a JSON object; an engine failure is `{"ok":false,"diagnostics":[…]}`.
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
