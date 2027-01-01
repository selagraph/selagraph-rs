// The browser bundle of the Selagraph engine — the `selagraph/browser` entry.
//
// The engine is written once in Rust (selagraph/selagraph-rs). Its C ABI,
// `selagraph-ffi`, is compiled for `wasm32-unknown-unknown` and attached to
// every engine release as `selagraph.wasm`; this module instantiates that wasm
// and exposes its verbs as a JavaScript API. Nothing here implements a rule of
// the language: the module writes NUL-terminated strings into the engine's
// linear memory, calls the C ABI verbs and parses the JSON they return.
//
// Pure web APIs only (WebAssembly, TextEncoder/TextDecoder, fetch) — no Node
// imports — so the same module runs in the browser and in `node --test`. In
// Node, pass the wasm bytes (a Uint8Array or ArrayBuffer) to `loadEngine`; in a
// browser, pass the URL of `selagraph.wasm` (or nothing when the wasm sits
// beside this module).

/** The C ABI major version this bundle binds (`SELAGRAPH_ABI_VERSION` of
 * selagraph-ffi/include/selagraph.h); a wasm of a different ABI major is
 * refused at load. */
export const ABI_VERSION = 1;

/** The projection targets the engine serves (selagraph::projections::TARGETS).
 * `epub` and `png` are binary targets: `project` and `render` return their
 * bytes as `output_hex`. */
export const TARGETS = [
  "json",
  "yaml",
  "xml",
  "csv",
  "text",
  "jsonld",
  "html",
  "pdf",
  "svg",
  "epub",
  "toml",
  "lml",
  "urn",
  "rdf",
  "mathml",
  "latex",
  "omml",
  "openmath",
  "cml",
  "skos",
  "rxl",
  "niso-sts",
  "jats",
  "dita",
  "s1000d",
  "iirds",
  "aas-json",
  "linkml",
  "shacl",
  "owl",
  "xliff",
  "mermaid",
  "plantuml",
  "gml",
  "ps",
  "png",
];

const encoder = new TextEncoder();
const decoder = new TextDecoder();

// The release wasm is the raw wasm32 build of the C ABI. The wasm-bindgen
// runtime linked into it by its dependencies leaves a handful of imports in
// the module; the C ABI entry points never call them, but the module cannot
// be instantiated without an import object. These stubs satisfy the wasm
// linker; getRandomValues is wired to the engine's memory in case the
// getrandom backend is ever reached.
function wasmImports(memoryRef) {
  const noop = () => {};
  return {
    __wbindgen_placeholder__: {
      __wbindgen_describe: noop,
      __wbindgen_describe_generic_import: noop,
      __wbindgen_object_drop_ref: noop,
      __wbg___wbindgen_jspi_spawn_poll_b93e9cecfa386611: noop,
      __wbg_new_faf1c9a2329cf89c: () => ({}),
      __wbg_push_21a3ecbc3ed077b5: () => 0,
      __wbg_Error_562e9416b3d784fb: () => new Error("selagraph: engine error"),
      __wbg_getRandomValues_2dd18d196cda08aa: (ptr, len) => {
        if (!memoryRef.memory) return;
        const view = new Uint8Array(memoryRef.memory.buffer, ptr >>> 0, len >>> 0);
        globalThis.crypto.getRandomValues(view);
      },
      __wbg___wbindgen_string_get_79aced79d7fa0b56: noop,
      __wbg___wbindgen_throw_a69a1cfc42edeaa0: () => {
        throw new Error("selagraph: engine error");
      },
    },
    __wbindgen_externref_xform__: {
      __wbindgen_externref_statics_end: () => 0,
      __wbindgen_externref_table_set_null: noop,
      __wbindgen_externref_table_grow: () => 0,
    },
  };
}

/** Read a NUL-terminated UTF-8 string from the engine's linear memory. */
export function readCString(memory, ptr) {
  const view = new Uint8Array(memory.buffer);
  let end = ptr;
  while (end < view.length && view[end] !== 0) end += 1;
  if (end >= view.length) throw new Error("selagraph: unterminated string in wasm memory");
  return decoder.decode(view.subarray(ptr, end));
}

/** Write a NUL-terminated UTF-8 string into the engine's linear memory. */
export function writeCString(exports, text) {
  const bytes = encoder.encode(text);
  const length = bytes.length + 1;
  const ptr = exports.selagraph_alloc(length);
  if (!ptr) throw new Error("selagraph: could not allocate wasm memory");
  const view = new Uint8Array(exports.memory.buffer, ptr, length);
  view.set(bytes);
  view[bytes.length] = 0;
  return { ptr, length };
}

/**
 * Call one C ABI verb: marshal each non-null source string into the engine's
 * memory, invoke the entry point, free the inputs, read and free the returned
 * JSON string and parse it.
 */
function invoker(exports) {
  const { memory, selagraph_alloc, selagraph_free, selagraph_string_free } = exports;
  return function invoke(handler, sources) {
    const written = sources.map((source) =>
      source == null ? null : writeCString({ memory, selagraph_alloc }, String(source))
    );
    let outPtr = 0;
    try {
      outPtr = handler(...written.map((item) => (item ? item.ptr : 0)));
    } finally {
      for (const item of written) {
        if (item) selagraph_free(item.ptr, item.length);
      }
    }
    if (!outPtr) throw new Error("selagraph: the engine refused the input");
    let json;
    try {
      json = readCString(memory, outPtr);
    } finally {
      selagraph_string_free(outPtr);
    }
    return JSON.parse(json);
  };
}

/**
 * Build the engine object over an instantiated wasm module's exports.
 *
 * Every verb returns the engine's JSON result parsed into an object; the
 * verbs are the snake_case names of the C ABI (`parse_json`, `round_trip`,
 * `test_files`, `install_files`, `verify_chain`) and their camelCase aliases
 * (`parseJson`, `roundTrip`, `testFiles`, `installFiles`, `verifyChain`).
 */
export function createEngine(exports) {
  const { memory, selagraph_version } = exports;
  const invoke = invoker(exports);

  function version() {
    return readCString(memory, selagraph_version());
  }
  function abiVersion() {
    if (typeof exports.selagraph_abi_version !== "function") {
      throw new Error("selagraph: the engine wasm has no selagraph_abi_version export");
    }
    return exports.selagraph_abi_version();
  }
  function parse(source) {
    return invoke(exports.selagraph_parse, [source]);
  }
  function parseJson(source) {
    return invoke(exports.selagraph_parse_json, [source]);
  }
  function check(source) {
    return invoke(exports.selagraph_check, [source]);
  }
  function diagnostics(source) {
    return invoke(exports.selagraph_diagnostics, [source]);
  }
  function evaluate(source, options) {
    return invoke(exports.selagraph_evaluate, [source, optionsJson(options)]);
  }
  function project(source, target) {
    return invoke(exports.selagraph_project, [source, target]);
  }
  function diff(base, source) {
    return invoke(exports.selagraph_diff, [base, source]);
  }
  function merge(base, ours, theirs, policy) {
    return invoke(exports.selagraph_merge, [
      base,
      ours,
      theirs,
      policy == null ? null : String(policy),
    ]);
  }
  function review(base, source) {
    return invoke(exports.selagraph_review, [
      base == null ? null : base,
      source == null ? null : source,
    ]);
  }
  function convert(source, from, to) {
    return invoke(exports.selagraph_convert, [
      source,
      from,
      to == null ? null : to,
    ]);
  }
  function render(source, target, options) {
    return invoke(exports.selagraph_render, [
      source,
      target,
      optionsJson(options),
    ]);
  }
  function protect(source, options) {
    return invoke(exports.selagraph_protect, [source, optionsJson(options)]);
  }
  function verifyChain(source, options) {
    return invoke(exports.selagraph_verify_chain, [source, optionsJson(options)]);
  }
  function lock(source) {
    return invoke(exports.selagraph_lock, [source]);
  }
  function fmt(source) {
    return invoke(exports.selagraph_fmt, [source]);
  }
  function matrix(source) {
    return invoke(exports.selagraph_matrix, [source]);
  }
  function roundTrip(source) {
    return invoke(exports.selagraph_round_trip, [source]);
  }
  function describe(type, source) {
    return invoke(exports.selagraph_describe, [type, source == null ? null : source]);
  }
  function types(source) {
    return invoke(exports.selagraph_types, [source == null ? null : source]);
  }
  function materialize(source, format) {
    return invoke(exports.selagraph_materialize, [source, format]);
  }
  function importLml(source) {
    return invoke(exports.selagraph_import_lml, [source]);
  }
  function exportLml(source) {
    return invoke(exports.selagraph_export_lml, [source]);
  }
  function lmlRoundTrip(source) {
    return invoke(exports.selagraph_lml_round_trip, [source]);
  }
  function profileInfo(name) {
    return invoke(exports.selagraph_profile_info, [name]);
  }
  function profileValidate(source) {
    return invoke(exports.selagraph_profile_validate, [source]);
  }
  function evaluatorCheck(source, options) {
    return invoke(exports.selagraph_evaluator_check, [
      source,
      optionsJson(options),
    ]);
  }
  function installFiles(files) {
    return invoke(exports.selagraph_install_files, [
      typeof files === "string" ? files : JSON.stringify(files),
    ]);
  }
  function testFiles(files) {
    return invoke(exports.selagraph_test_files, [
      typeof files === "string" ? files : JSON.stringify(files),
    ]);
  }

  return {
    version,
    abiVersion,
    abi_version: abiVersion,
    parse,
    parseJson,
    parse_json: parseJson,
    check,
    diagnostics,
    evaluate,
    project,
    diff,
    merge,
    review,
    convert,
    render,
    protect,
    verifyChain,
    verify_chain: verifyChain,
    lock,
    fmt,
    matrix,
    roundTrip,
    round_trip: roundTrip,
    describe,
    types,
    materialize,
    importLml,
    import_lml: importLml,
    exportLml,
    export_lml: exportLml,
    lmlRoundTrip,
    lml_round_trip: lmlRoundTrip,
    profileInfo,
    profile_info: profileInfo,
    profileValidate,
    profile_validate: profileValidate,
    evaluatorCheck,
    evaluator_check: evaluatorCheck,
    installFiles,
    install_files: installFiles,
    testFiles,
    test_files: testFiles,
  };
}

/** Serialize options for a C ABI verb: null when absent, JSON text otherwise. */
function optionsJson(options) {
  if (options == null) return null;
  return typeof options === "string" ? options : JSON.stringify(options);
}

async function compileWasm(source) {
  if (typeof WebAssembly.Module === "function" && source instanceof WebAssembly.Module) {
    return source;
  }
  if (
    typeof source === "string" ||
    (typeof URL === "function" && source instanceof URL) ||
    (typeof Request === "function" && source instanceof Request)
  ) {
    const response = await fetch(source);
    if (!response.ok) throw new Error(`could not fetch the engine wasm (${response.status})`);
    return WebAssembly.compile(await response.arrayBuffer());
  }
  if (typeof Response === "function" && source instanceof Response) {
    return WebAssembly.compile(await source.arrayBuffer());
  }
  if (source instanceof ArrayBuffer || ArrayBuffer.isView(source)) {
    return WebAssembly.compile(source);
  }
  throw new TypeError("selagraph: unsupported wasm source");
}

/**
 * Instantiate the Selagraph engine wasm and return the engine object.
 *
 * `source` is the URL of `selagraph.wasm` (the default is `selagraph.wasm`
 * beside this module), a `Response`, a `WebAssembly.Module`, or the wasm bytes
 * as an `ArrayBuffer` or typed array (the Node form). The module is compiled
 * and instantiated once per call.
 */
export async function loadEngine(source = new URL("./selagraph.wasm", import.meta.url)) {
  const module = await compileWasm(source);
  const memoryRef = { memory: null };
  const instance = await WebAssembly.instantiate(module, wasmImports(memoryRef));
  memoryRef.memory = instance.exports.memory;
  const engine = createEngine(instance.exports);
  const abi = engine.abiVersion();
  if (abi !== ABI_VERSION) {
    throw new Error(
      `selagraph: the engine wasm implements C ABI ${abi}, but this bundle binds C ABI ${ABI_VERSION}`
    );
  }
  return engine;
}
