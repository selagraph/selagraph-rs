/* C ABI smoke: compile against include/selagraph.h and link libselagraph. */
#include <stdio.h>
#include <string.h>
#include "selagraph.h"

int main(int argc, char **argv) {
    if (argc > 1 && strcmp(argv[1], "--version") == 0) {
        printf("%s\n", selagraph_version());
        return 0;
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

    return ok && diagnosed && graphed && checked_ok && evaluated_ok && projected_ok ? 0 : 1;
}
