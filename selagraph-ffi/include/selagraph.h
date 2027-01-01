#ifndef SELAGRAPH_H
#define SELAGRAPH_H

#include <stddef.h>

/* The C ABI of the Selagraph engine — the one engine every runtime binds to.
 *
 * A result string is JSON. Free every string the engine returns with
 * selagraph_string_free; the version string is static and is never freed.
 *
 * PROJECTION OUTPUT. A text projection result is {"ok":true,"output":"…"}.
 * A binary projection target (`epub`) returns {"ok":true,"output":null,
 * "output_hex":"…"} with the lowercase hex of the bytes; `selagraph_project`
 * and `selagraph_render` share this shape.
 *
 * THE ABI VERSION. `SELAGRAPH_ABI_VERSION` is the major version of the C ABI,
 * independent of the engine release `selagraph_version()`. It is 1 for the
 * ABI of Edition 1.0 and is bumped only by an incompatible change. Within a
 * fixed major every change is additive: an export keeps its symbol, its
 * parameter types and its return type; a result keeps the name, type and
 * meaning of every existing field; and new exports, fields and diagnostic
 * fields may be added (a caller ignores what it does not know). Removing or
 * renaming an export or field, changing a parameter or return type, or
 * changing the meaning of an existing field is incompatible and requires a
 * new ABI major. The full policy is in README.md and docs/RELEASE-RUNBOOK.md.
 *
 * Relative model imports (`use m from "models/m.lml"`) resolve against the
 * working directory; on a target without a filesystem (the wasm build) it is
 * the virtual file map installed with selagraph_install_files.
 */

/* The major version of the C ABI. Bumped only on an incompatible ABI change. */
#define SELAGRAPH_ABI_VERSION 1

#ifdef __cplusplus
extern "C" {
#endif

/* The major version of the C ABI the library implements: the value of
 * SELAGRAPH_ABI_VERSION the library was compiled with. A caller compares it
 * with the header macro and refuses a library whose major differs. */
unsigned int selagraph_abi_version(void);

/* The version of the engine, as the workspace declares it. This is the
 * release version, a different value from the ABI major: it may change in any
 * 1.x revision without an ABI change. */
const char *selagraph_version(void);

/* Parse a Selagraph document.
 *
 * Returns {"ok":true} when the document reads, {"ok":false,"diagnostics":[…]}
 * when it does not, and null when `source` is null or not valid UTF-8.
 * Free the result with selagraph_string_free. */
char *selagraph_parse(const char *source);

/* Parse a Selagraph document and return its model graph as JSON.
 *
 * Returns {"ok":true,"graph":{…}} when the document reads,
 * {"ok":false,"diagnostics":[…]} when it does not, and null when `source` is
 * null or not valid UTF-8. Free the result with selagraph_string_free. */
char *selagraph_parse_json(const char *source);

/* Check a Selagraph document: read it and evaluate its assertions.
 *
 * Returns {"ok":true,"diagnostics":[]} when the document is well-formed,
 * {"ok":false,"diagnostics":[…]} otherwise, and null when `source` is null or
 * not valid UTF-8. Free the result with selagraph_string_free. */
char *selagraph_check(const char *source);

/* Evaluate a Selagraph document; returns the evaluated model graph as JSON:
 * {"ok":true,"graph":{…}} or {"ok":false,"diagnostics":[…]}.
 *
 * `options_json` is optional: NULL evaluates with the engine defaults.
 * Otherwise it is a JSON object with the optional fields:
 *   "limits": {"steps": N, "iterations": N, "depth": N, "output": N}
 *       — the evaluator's baseline budgets (Core II); a `limits { … }` node of
 *       the document overrides the fields it names;
 *   "inputs": {"name": <JSON value>, …}
 *       — external input bindings in scope before the document's own `let`
 *       bindings (null, boolean, number, string, array and object become the
 *       corresponding model values; JSON objects are maps).
 * A locale is not an evaluation option: the document's own `locale` selects
 * message localization, and diagnostics carry locale-neutral fields.
 * Returns {"ok":false,"error":"…"} when `options_json` is not a JSON object
 * of recognized options (or a field has the wrong type). */
char *selagraph_evaluate(const char *source, const char *options_json);

/* Project a Selagraph document to a projection target (see `selagraph_render`
 * for the served targets, including the binary `epub`).
 *
 * Returns {"ok":true,"output":"…"} when the projected bytes are valid UTF-8,
 * {"ok":true,"output":null,"output_hex":"…"} with the lowercase hex of the
 * bytes when they are not (a binary target such as `epub`), or
 * {"ok":false,"diagnostics":[…]} when the document does not parse or evaluate
 * or the target is unknown (SG-Unresolved-006); null when `source` or `target`
 * is null or not valid UTF-8. Free the result with selagraph_string_free. */
char *selagraph_project(const char *source, const char *target);

/* Format a Selagraph document in its canonical form (Core II, Normalizations).
 *
 * Returns {"ok":true,"text":"…"} — the canonical text — or
 * {"ok":false,"diagnostics":[…]} when the document does not parse, and null
 * when `source` is null or not valid UTF-8. Free the result with
 * selagraph_string_free. */
char *selagraph_fmt(const char *source);

/* Run the conformance suite in `suite_dir` (Selagraph R8).
 *
 * Returns {"ok":true,"passed":N,"failed":M,
 * "failures":[{"id":"…","clause":"…","message":"…"}]} when the directory is a
 * suite, {"ok":false,"error":"…"} when it is not, and null when `suite_dir` is
 * null or not valid UTF-8. Free the result with selagraph_string_free. */
char *selagraph_test(const char *suite_dir);

/* Run a conformance suite given in memory: `files_json` is a JSON object
 * mapping each suite-relative path to the text of the file (the runtimes
 * whose target has no filesystem). Returns the same JSON result as
 * selagraph_test, and null when `files_json` is null or not valid UTF-8. */
char *selagraph_test_files(const char *files_json);

/* Install a virtual file map for targets without a filesystem: `files_json`
 * is a JSON object mapping each path (relative to the working directory) to
 * the text of the file. Relative model imports, schemas and collection members
 * resolve to the installed files; an empty object clears the map. Returns
 * {"ok":true,"files":N} or {"ok":false,"error":"…"}; null when `files_json`
 * is null or not valid UTF-8. Free the result with selagraph_string_free. */
char *selagraph_install_files(const char *files_json);

/* Report the live diagnostics of a document: parse it with recovery, run the
 * static check and evaluate it, collecting every diagnostic in document
 * order. Returns {"ok":true,"diagnostics":[]} when clean,
 * {"ok":false,"diagnostics":[…]} otherwise, and null when `source` is null or
 * not valid UTF-8. The static check and evaluation run only when parsing
 * reports no diagnostic. */
char *selagraph_diagnostics(const char *source);

/* Generate the projection matrix of a document from the projection
 * declarations of its loaded models (Selagraph R4): returns
 * {"ok":true,"matrix":[{"type","model","projection","target","served",
 * "diagnostic","reason"},…]} (an empty
 * array when the models declare no projection), {"ok":false,"diagnostics":[…]},
 * and null when `source` is null or not valid UTF-8. */
char *selagraph_matrix(const char *source);

/* Round-trip a document through its canonical form: returns
 * {"ok":true,"lossless":true,"differences":[]} when the canonical form
 * preserves the graph, {"ok":true,"lossless":false,"differences":[…paths]}
 * for a lossy round trip, {"ok":false,"diagnostics":[…]} when the document
 * does not parse, and null when `source` is null or not valid UTF-8. */
char *selagraph_round_trip(const char *source);

/* Describe a type value in a machine-readable form (the shape of the
 * evaluator's model.describe(<type>)). `source` is the document whose resolved
 * vocabulary answers the query; pass NULL to query the vocabulary of the
 * built-in modules. Returns {"ok":true,"description":{…}} or
 * {"ok":false,"diagnostics":[…]} when `source` does not parse, and null when
 * `type_value` is null or not valid UTF-8 (or `source` is not null and not
 * valid UTF-8). */
char *selagraph_describe(const char *type_value, const char *source);

/* List the type values a document has available (types.available): the type
 * values its nodes carry, then those of its resolved vocabulary. Pass NULL as
 * `source` to list the type values of the built-in modules. Returns
 * {"ok":true,"types":[…]} or {"ok":false,"diagnostics":[…]}; null when
 * `source` is not null and not valid UTF-8. */
char *selagraph_types(const char *source);

/* Materialize the typed nodes of a document into the classes of its imported
 * models and write each through the model's own wire mapping. `format` names
 * a wire format (`json`, `yaml`, `xml`, `toml`). Returns
 * {"ok":true,"instances":[{"path","type","text"}]} or
 * {"ok":false,"diagnostics":[…]}, and null when `source` or `format` is null
 * or not valid UTF-8. */
char *selagraph_materialize(const char *source, const char *format);

/* Semantic diff of two Selagraph documents (Extension 10, *The diff*): nodes
 * are matched by identity, slots by name, and every change is one operation in
 * the canonical order of Extension 10.
 *
 * Returns {"ok":true,"equal":true,"diff":[]} when the graphs are equal,
 * {"ok":true,"equal":false,"diff":[{…}, …]} where `diff` is the canonical
 * diff list (`kind`, `target` and the operation's fields: `type` for
 * node-added, `slot`/`from`/`to` for slot-changed), {"ok":false,
 * "diagnostics":[…]} when a document does not parse or the graphs do not
 * share a root type (SG-Diff-004), and NULL when `base` or `source` is NULL
 * or not valid UTF-8. Free the result with selagraph_string_free. */
char *selagraph_diff(const char *base, const char *source);

/* Three-way merge of `ours` and `theirs` against a common `base` (Extension
 * 10, *Three-way merge*).
 *
 * `policy` is optional: NULL or "" leaves conflicts unresolved; "ours",
 * "theirs" or "both" resolves each conflict with our value, their value or
 * both values (a slot conflict becomes the list of both values, a content
 * conflict their concatenation, a removal conflict keeps the changed node).
 * An unknown policy returns {"ok":false,"error":"…"}.
 *
 * A clean or policy-resolved merge returns {"ok":true,"conflicts":[{id,
 * target, slot, ours, theirs, resolution}, …],"text":"…","document":{…}} —
 * the conflicts (resolved ones carry the policy name, others null), the
 * graph's text projection and the merged graph as the canonical graph JSON
 * object. Unresolved conflicts return {"ok":false,"diagnostics":[…SG-Diff-002
 * …],"conflicts":[{…}]} (one diagnostic per unresolved conflict naming both
 * sides; no merged document). A document that does not parse or a side whose
 * root type differs from the base (SG-Diff-004) returns {"ok":false,
 * "diagnostics":[…]}.
 *
 * Returns NULL when `base`, `ours`, `theirs` or a non-NULL `policy` is NULL
 * or not valid UTF-8. Free the result with selagraph_string_free. */
char *selagraph_merge(const char *base, const char *ours, const char *theirs,
                      const char *policy);

/* List the review annotations of a document (Extension 10, *Review
 * annotation*).
 *
 * `source` is the reviewed document; `base` is an optional baseline document.
 * When both are given, the result also carries the semantic diff from `base`
 * to `source` (`equal` and `diff`, as selagraph_diff reports it). When
 * `source` is NULL and `base` is not, `base` is reviewed alone with no diff.
 * Both NULL returns NULL.
 *
 * Returns {"ok":true,"reviews":[{path, reviewer, date, target, state, text},
 * …]} (a missing field is null), with `equal` and `diff` when a baseline was
 * given; {"ok":false,"diagnostics":[…],"reviews":[…]} when a review
 * annotation's state is missing or outside open, accepted, rejected, resolved
 * (SG-Diff-003), or when a document does not parse or the baseline and the
 * source do not share a root type (SG-Diff-004); NULL when a non-NULL
 * argument is not valid UTF-8. Free the result with selagraph_string_free. */
char *selagraph_review(const char *base, const char *source);

/* Convert a document between surfaces (Extension 2, *Surfaces and data*).
 *
 * `from_surface` and `to_surface` name a surface: "sel", "asciidoc" ("adoc"),
 * "markdown" ("md"), "rst", "cham", "pandoc-json" ("pandoc"), "niso-sts",
 * "jats", "dita", "s1000d", "iirds", "aas-json" ("aas"), "linkml", "shacl",
 * "owl" ("turtle") or "xliff". Importing (any surface to sel) produces a
 * Selagraph document; projecting (sel to any export surface) projects the
 * model graph back to the surface.
 * `to_surface` may be NULL or "" to default to "sel". An unknown surface
 * returns {"ok":false,"error":"…"}.
 *
 * Returns {"ok":true,"text":"…","losses":[{"path","reason"}, …],
 * "diagnostics":[…]} — the converted text, the loss report of the conversion
 * and any diagnostics the source parse recovered from — or {"ok":false,
 * "diagnostics":[…]} when the conversion fails; NULL when `source` or
 * `from_surface` (or a non-NULL `to_surface`) is NULL or not valid UTF-8.
 * Free the result with selagraph_string_free. */
char *selagraph_convert(const char *source, const char *from_surface,
                        const char *to_surface);

/* Render a document to a projection target with the options of `selagraph
 * render`.
 *
 * `target` names a projection target (json, yaml, xml, csv, text, jsonld,
 * html, pdf, svg, epub, toml, lml, urn, rdf, mathml, latex, omml, openmath,
 * cml, skos, rxl, niso-sts, jats, dita, s1000d, iirds, aas-json, linkml,
 * shacl, owl, xliff, mermaid, plantuml, gml). `epub` is a binary target: the
 * result carries "output":null with "output_hex". `options_json` is optional
 * (NULL for defaults); otherwise it is a JSON object with any of:
 *   "theme": "default"|"light"|"dark"|"print"  — the html stylesheet;
 *   "highlight": bool                          — html syntax highlighting;
 *   "stream": bool                             — stream the projection; the
 *       result also carries "chunks": [{event, path, span, chunk}, …];
 *   "source_map": bool                         — include "source_map" (the
 *       shape SourceMap::to_json writes); cannot be combined with "stream";
 *   "locale": "<tag>"                          — localize diagnostics in the
 *       en/ja/fr message catalogue (engine messages otherwise);
 *   "view": "full"|"protected"|"sanitized"     — security materialization
 *       view (any of view/holder/capabilities/keys/now makes the view
 *       explicit and defaults it to "protected", as the CLI does);
 *   "holder": "<name>", "capabilities": {"role": "holder" | ["holder", …]} or
 *       ["role=holder", …], "keys": {"name": "material"}, "now": "<instant>".
 * Unknown options or malformed values return {"ok":false,"error":"…"}.
 *
 * Returns {"ok":true,"output":"…","losses":[{"path","reason"}, …]} — the
 * projected output text when the bytes are valid UTF-8 (otherwise "output"
 * is null and "output_hex" is the lowercase hex of the bytes) and the loss
 * report
 * (empty for a lossless target) — with "source_map" or "chunks" where
 * requested; {"ok":false,"diagnostics":[…]} when the document does not parse
 * or evaluate, the target is unknown (SG-Unresolved-006) or a view fails;
 * NULL when `source`, `target` or a non-NULL `options_json` is NULL or not
 * valid UTF-8. Free the result with selagraph_string_free. */
char *selagraph_render(const char *source, const char *target,
                       const char *options_json);

/* Protect a document (Extension 7): classify its nodes, encrypt protected
 * content, mute muted content into the declared store and sign its chain
 * anchors.
 *
 * `options_json` is optional (NULL for defaults); otherwise a JSON object
 * with any of "holder", "capabilities" (an object of role to holder or
 * holders, or an array of "role=holder" strings), "keys" (an object of key
 * name to key material), "now" (ISO date or RFC 3339 instant) and "target"
 * (the projection target of the protected document, "json" by default).
 * Unknown options return {"ok":false,"error":"…"}.
 *
 * Returns {"ok":true,"target":"…","output":"…","classifications":{path:
 * level},"anchors":[{id, path, ok, reason}, …],"muted":{path: address},
 * "protected":[path, …]} where "output" is the protected document projected
 * to `target` (output text when the bytes are valid UTF-8, else "output"
 * null and "output_hex" set); {"ok":false,
 * "diagnostics":[…]} when the document does not parse or evaluate, a security
 * declaration fails validation, key material is missing (SG-Security-011) or
 * the target is unknown; NULL when `source` or a non-NULL `options_json` is
 * NULL or not valid UTF-8. WebAssembly targets run the same pipeline with a
 * pure-Rust cryptographic backend (key envelopes are documented in the
 * engine's security module). Free the result with selagraph_string_free. */
char *selagraph_protect(const char *source, const char *options_json);

/* Verify the chain anchors of a document (Extension 7): parents, signer,
 * payload hash, signature and monotonic timestamps.
 *
 * `options_json` is optional (NULL for defaults); otherwise a JSON object
 * with any of "holder", "capabilities", "keys" and "now", as selagraph_protect
 * documents. Unknown options return {"ok":false,"error":"…"}.
 *
 * Returns {"ok":true,"anchors":[{id, path, ok, reason}, …]} (empty when the
 * document carries no chain anchor) or {"ok":false,"diagnostics":[…SG-
 * Security-007…]} when an anchor fails verification; NULL when `source` or a
 * non-NULL `options_json` is NULL or not valid UTF-8. WebAssembly targets
 * verify with the same pure-Rust backend. Free the result with
 * selagraph_string_free. */
char *selagraph_verify_chain(const char *source, const char *options_json);

/* Resolve the model imports of a document into the lockfile content the CLI
 * `selagraph lock` verb would write, in memory (no file is written).
 *
 * The existing selagraph.lock in the working directory (the installed virtual
 * file map on wasm) is read when present and its entries verified against the
 * resolved models; the new entries are rendered as the deterministic lockfile
 * text. Returns {"ok":true,"lock":"<yaml>","entries":{<module>:{version,
 * location, checksum}, …}} or {"ok":false,"diagnostics":[…]} when the
 * document does not parse, a model does not resolve or verify (SG-Model-*,
 * SG-IO-*) or the existing lockfile is malformed (SG-IO-003); NULL when
 * `source` is NULL or not valid UTF-8. Free the result with
 * selagraph_string_free. */
char *selagraph_lock(const char *source);

/* Resolve the model imports of a document into lockfile content with the
 * registry options of `options_json`, without writing any file.
 *
 * `options_json` is optional (NULL for the environment configuration) or a
 * JSON object with any of "registry" (local registry directory),
 * "registry_url" (remote registry base URL), "cache_dir" (content-addressed
 * cache directory) and "offline" (boolean). Returns the same shape as
 * selagraph_lock; {"ok":false,"error":"…"} for an unknown or ill-typed
 * option; NULL when `source` or a non-NULL `options_json` is NULL or not
 * valid UTF-8. */
char *selagraph_lock_options(const char *source, const char *options_json);

/* Remote/default model registry lookup, content-addressed cache and
 * transparency verification (selagraph/selagraph-rs#186).
 *
 * selagraph_registry_resolve resolves one model through the lockfile pin,
 * the local registry (SELAGRAPH_REGISTRY / "registry"), the project-local
 * registry/ directory beside "base" and the remote registry
 * (SELAGRAPH_REGISTRY_URL / "registry_url"), verifying the SHA3-256 checksum
 * against the index and checking the registry transparency record. The
 * request is a JSON object with the required "module" string, optional
 * "constraint", "base" and the registry options; the result is
 * {"ok":true,"module":"…","version":"…","location":"…","checksum":"…",
 * "path":"…","source":"…","transparency":"…","cached":false,…} or
 * {"ok":false,"diagnostics":[…]}.
 *
 * selagraph_registry_verify verifies the registry index, its transparency
 * record and (where "module" is named) the model checksum; the result is
 * {"ok":true,"verification":{…}} or {"ok":false,"diagnostics":[…]}.
 *
 * selagraph_registry_cache lists the content-addressed cache entries and
 * registry indexes and reports corrupt entries: {"ok":true,"cache":{…}}.
 *
 * Every request returns {"ok":false,"error":"…"} for an unknown or ill-typed
 * field and NULL when a required string argument is NULL or not valid UTF-8.
 * Free every result with selagraph_string_free. */
char *selagraph_registry_resolve(const char *request_json);
char *selagraph_registry_verify(const char *request_json);
char *selagraph_registry_cache(const char *request_json);

/* Canonical LML 1.0 interchange, canonical LML profiles and the external
 * evaluator boundary (selagraph/selagraph-rs#161-#165).
 *
 * selagraph_import_lml parses canonical LML text through lutaml-rs and returns
 * the canonical interchange report {ok, canonical, is_canonical, fixed_point,
 * coverage, requires, namespaces, diagnostics}; selagraph_export_lml exports a
 * Selagraph document to canonical LML text {ok, output, fixed_point};
 * selagraph_lml_round_trip verifies load -> dump -> load {ok, canonical,
 * fixed_point, graph_preserved}. selagraph_profile_info inspects a built-in
 * profile (selm, primmel) and returns {ok, profile, manifest_lml, model_lml,
 * capabilities, diagnostics}; selagraph_profile_validate validates a profile
 * manifest or profile-aware canonical LML document. selagraph_evaluator_check
 * delegates check/coverage/verdict/evaluate to the external Primmel evaluator
 * (configured by SELAGRAPH_PRIMMEL_EVALUATOR or SELAGRAPH_EVALUATOR); its
 * options_json is optional and names query, provider, subject and roots, and
 * the outcome carries the degraded diagnostic SG-Evaluator-001 when the
 * evaluator is unavailable. Every function returns null when a required string
 * argument is null or not valid UTF-8; free every result with
 * selagraph_string_free. */
char *selagraph_import_lml(const char *source);
char *selagraph_export_lml(const char *source);
char *selagraph_lml_round_trip(const char *source);
char *selagraph_profile_info(const char *name);
char *selagraph_profile_validate(const char *source);
char *selagraph_evaluator_check(const char *source, const char *options_json);

/* Free a string the engine returned. Null is admitted. */
void selagraph_string_free(char *text);

/* Allocate `len` bytes of engine memory; free with selagraph_free(ptr, len). */
unsigned char *selagraph_alloc(size_t len);
void selagraph_free(unsigned char *ptr, size_t len);

#ifdef __cplusplus
}
#endif

#endif /* SELAGRAPH_H */
