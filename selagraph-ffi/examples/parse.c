/* C ABI smoke: compile against include/selagraph.h and link libselagraph. */
#include <stdio.h>
#include <string.h>
#include "selagraph.h"

int main(int argc, char **argv) {
    if (argc > 1 && strcmp(argv[1], "--version") == 0) {
        printf("%s\n", selagraph_version());
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "--abi-version") == 0) {
        if ((unsigned int)SELAGRAPH_ABI_VERSION != selagraph_abi_version()) {
            fprintf(stderr, "header ABI %d != library ABI %u\n",
                    SELAGRAPH_ABI_VERSION, selagraph_abi_version());
            return 1;
        }
        printf("%u\n", selagraph_abi_version());
        return 0;
    }
    if ((unsigned int)SELAGRAPH_ABI_VERSION != selagraph_abi_version()) {
        fprintf(stderr, "header ABI %d != library ABI %u\n",
                SELAGRAPH_ABI_VERSION, selagraph_abi_version());
        return 1;
    }
    char *result = selagraph_parse("~~ Scope\ntype: iso-standard.section.scope\n");
    if (result == NULL) {
        return 1;
    }
    printf("%s\n", result);
    int ok = strstr(result, "\"ok\":true") != NULL;
    selagraph_string_free(result);

    char *broken = selagraph_parse("{\ntype: note\n");
    if (broken == NULL) {
        return 1;
    }
    printf("%s\n", broken);
    int diagnosed = strstr(broken, "\"code\":\"SG-Lex-002\"") != NULL;
    selagraph_string_free(broken);

    char *graph = selagraph_parse_json("~~ Scope\ntype: iso-standard.section.scope\n");
    if (graph == NULL) {
        return 1;
    }
    printf("%s\n", graph);
    int graphed = strstr(graph, "\"graph\":") != NULL;
    selagraph_string_free(graph);

    char *checked = selagraph_check("~~ Scope\ntype: iso-standard.section.scope\n");
    if (checked == NULL) {
        return 1;
    }
    printf("%s\n", checked);
    int checked_ok = strstr(checked, "\"diagnostics\":[]") != NULL;
    selagraph_string_free(checked);

    char *evaluated = selagraph_evaluate("~~ Scope\ntype: iso-standard.section.scope\n", NULL);
    if (evaluated == NULL) {
        return 1;
    }
    printf("%s\n", evaluated);
    int evaluated_ok = strstr(evaluated, "\"graph\":") != NULL;
    selagraph_string_free(evaluated);

    char *projected = selagraph_project("~~ Scope\ntype: iso-standard.section.scope\n", "json");
    if (projected == NULL) {
        return 1;
    }
    printf("%s\n", projected);
    int projected_ok = strstr(projected, "\"output\":") != NULL;
    selagraph_string_free(projected);

    /* A binary projection target (`epub`) returns the lowercase hex of the
     * bytes: {"ok":true,"output":null,"output_hex":"…"}, never NULL. */
    char *epub = selagraph_project("~~ Scope\ntype: iso-standard.section.scope\n", "epub");
    if (epub == NULL) {
        return 1;
    }
    printf("%s\n", epub);
    int epub_ok = strstr(epub, "\"ok\":true") != NULL &&
                  strstr(epub, "\"output\":null") != NULL &&
                  strstr(epub, "\"output_hex\":\"504b0304") != NULL;
    selagraph_string_free(epub);

    char *formatted = selagraph_fmt("~~   Scope\ntype:iso-standard.section.scope\n");
    if (formatted == NULL) {
        return 1;
    }
    printf("%s\n", formatted);
    int formatted_ok = strstr(formatted, "\"text\":") != NULL;
    selagraph_string_free(formatted);

    /* The testsuite submodule is checked out for the test gate; the C ABI
     * smoke job may run without it, so accept either a report or the
     * not-a-suite error. */
    char *tested = selagraph_test("testsuite");
    if (tested == NULL) {
        return 1;
    }
    printf("%s\n", tested);
    int tested_ok = strstr(tested, "\"ok\":") != NULL;
    selagraph_string_free(tested);

    char *evaluated_options = selagraph_evaluate(
        "~~ Scope\ntype: iso-standard.section.scope\n\nvalue: = name\n",
        "{\"inputs\":{\"name\":\"World\"}}");
    if (evaluated_options == NULL) {
        return 1;
    }
    printf("%s\n", evaluated_options);
    int evaluated_options_ok = strstr(evaluated_options, "World") != NULL;
    selagraph_string_free(evaluated_options);

    char *diffed = selagraph_diff(
        "{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n",
        "{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n");
    if (diffed == NULL) {
        return 1;
    }
    printf("%s\n", diffed);
    int diffed_ok = strstr(diffed, "\"slot-changed\"") != NULL;
    selagraph_string_free(diffed);

    char *merged = selagraph_merge(
        "{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n",
        "{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n",
        "{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n", NULL);
    if (merged == NULL) {
        return 1;
    }
    printf("%s\n", merged);
    int merged_ok = strstr(merged, "\"ok\":true") != NULL &&
                    strstr(merged, "normative") != NULL;
    selagraph_string_free(merged);

    char *conflicted = selagraph_merge(
        "{\ntype: probe.clause\nid: clause-7\nobligation: recommended\n}\n",
        "{\ntype: probe.clause\nid: clause-7\nobligation: normative\n}\n",
        "{\ntype: probe.clause\nid: clause-7\nobligation: may\n}\n", NULL);
    if (conflicted == NULL) {
        return 1;
    }
    printf("%s\n", conflicted);
    int conflicted_ok = strstr(conflicted, "\"SG-Diff-002\"") != NULL;
    selagraph_string_free(conflicted);

    char *reviewed = selagraph_review(
        NULL,
        "review(name: ISO, date: 20170101) {\n  target: #change-1\n  state: open\n  text: A note.\n}\n");
    if (reviewed == NULL) {
        return 1;
    }
    printf("%s\n", reviewed);
    int reviewed_ok = strstr(reviewed, "\"reviews\"") != NULL &&
                      strstr(reviewed, "ISO") != NULL;
    selagraph_string_free(reviewed);

    char *converted = selagraph_convert("# Title\n\nBody.\n", "markdown", NULL);
    if (converted == NULL) {
        return 1;
    }
    printf("%s\n", converted);
    int converted_ok = strstr(converted, "\"ok\":true") != NULL &&
                       strstr(converted, "\"text\":") != NULL;
    selagraph_string_free(converted);

    char *rendered = selagraph_render(
        "~~ Scope\ntype: iso-standard.section.scope\n", "html", "{\"theme\":\"dark\"}");
    if (rendered == NULL) {
        return 1;
    }
    printf("%s\n", rendered);
    int rendered_ok = strstr(rendered, "\"ok\":true") != NULL &&
                      strstr(rendered, "<style") != NULL;
    selagraph_string_free(rendered);

    char *streamed = selagraph_render(
        "~~ Scope\ntype: iso-standard.section.scope\n", "html", "{\"stream\":true}");
    if (streamed == NULL) {
        return 1;
    }
    printf("%s\n", streamed);
    int streamed_ok = strstr(streamed, "\"chunks\"") != NULL;
    selagraph_string_free(streamed);

    char *protected_doc = selagraph_protect(
        "{\ntype: draft-note\nid: note-1\nsecurity.muted: true\n\nMuted note.\n}\n", NULL);
    if (protected_doc == NULL) {
        return 1;
    }
    printf("%s\n", protected_doc);
    int protected_ok = strstr(protected_doc, "\"muted\"") != NULL &&
                       strstr(protected_doc, "\"ok\":true") != NULL;
    selagraph_string_free(protected_doc);

    char *verified = selagraph_verify_chain(
        "~~ Scope\ntype: iso-standard.section.scope\n", NULL);
    if (verified == NULL) {
        return 1;
    }
    printf("%s\n", verified);
    int verified_ok = strstr(verified, "\"anchors\":[]") != NULL;
    selagraph_string_free(verified);

    char *locked = selagraph_lock("~~ Scope\ntype: iso-standard.section.scope\n");
    if (locked == NULL) {
        return 1;
    }
    printf("%s\n", locked);
    int locked_ok = strstr(locked, "\"lock\":") != NULL &&
                    strstr(locked, "\"ok\":true") != NULL;
    selagraph_string_free(locked);

    if (selagraph_diff(NULL, "~~ Scope\n") != NULL ||
        selagraph_lock(NULL) != NULL) {
        return 1;
    }

    return ok && diagnosed && graphed && checked_ok && evaluated_ok && projected_ok &&
                   epub_ok && formatted_ok && tested_ok && evaluated_options_ok && diffed_ok &&
                   merged_ok && conflicted_ok && reviewed_ok && converted_ok &&
                   rendered_ok && streamed_ok && protected_ok && verified_ok && locked_ok
               ? 0
               : 1;
}
