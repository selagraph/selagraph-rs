#ifndef SELAGRAPH_H
#define SELAGRAPH_H

/* The C ABI of the Selagraph engine — the one engine every runtime binds to.
 *
 * A result string is JSON. Free every string the engine returns with
 * selagraph_string_free; the version string is static and is never freed.
 *
 * Relative model imports (`use m from "models/m.lml"`) resolve against the
 * working directory; on a target without a filesystem (the wasm build) it is
 * the virtual file map installed with selagraph_install_files.
 */

#ifdef __cplusplus
extern "C" {
#endif

/* The version of the engine, as the workspace declares it. */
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

/* Evaluate a Selagraph document; returns the evaluated graph as JSON:
 * {"ok":true,"graph":{…}} or {"ok":false,"diagnostics":[…]}. `options_json`
 * is reserved for the evaluation options; pass NULL. */
char *selagraph_evaluate(const char *source, const char *options_json);

/* Project a Selagraph document to a target (`json` today): returns
 * {"ok":true,"output":"…"} or {"ok":false,"diagnostics":[…]}. */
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
 * {"ok":true,"matrix":[{"type","model","projection","target"},…]} (an empty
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

/* Free a string the engine returned. Null is admitted. */
void selagraph_string_free(char *text);

/* Allocate `len` bytes of engine memory; free with selagraph_free(ptr, len). */
unsigned char *selagraph_alloc(size_t len);
void selagraph_free(unsigned char *ptr, size_t len);

#ifdef __cplusplus
}
#endif

#endif /* SELAGRAPH_H */
