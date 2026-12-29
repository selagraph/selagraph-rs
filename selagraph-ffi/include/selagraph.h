#ifndef SELAGRAPH_H
#define SELAGRAPH_H

/* The C ABI of the Selagraph engine — the one engine every runtime binds to.
 *
 * A result string is JSON. Free every string the engine returns with
 * selagraph_string_free; the version string is static and is never freed.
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

/* Free a string the engine returned. Null is admitted. */
void selagraph_string_free(char *text);

/* Allocate `len` bytes of engine memory; free with selagraph_free(ptr, len). */
unsigned char *selagraph_alloc(size_t len);
void selagraph_free(unsigned char *ptr, size_t len);

#ifdef __cplusplus
}
#endif

#endif /* SELAGRAPH_H */
