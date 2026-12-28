# The Selagraph grammar

The grammar of the native syntax is written in PARG and compiled by parsanol
into the sealed artifact the parser loads. R7, *Grammar reference*, states the
grammar in EBNF; this directory holds the source a parser is built from.

## `selagraph.parg`

The edition-5 grammar (syntax v2): the block layer (`document` entry) and the
inline layer (`inline` entry). It has two kinds of rule:

- the line-oriented block constructs — the document title, headings (titled,
  untitled, and the over-deep diagnostic), anchors, declarations and every
  value form, brace blocks, groups and their one-line forms, code fences,
  tables, lists, statement lines and paragraphs;
- the inline layer — inline constructs beginning with `type:`, interpolations
  and the text between them.

`selagraph.artifact.json` is the sealed artifact compiled from it; the engine
embeds that artifact (`selagraph::grammar::ARTIFACT`) and verifies its
checksum when it loads. Never edit the artifact by hand.

To recompile the artifact after changing the grammar:

```sh
cargo run -p selagraph --example compile_grammar
```

The test `grammar::tests::the_artifact_matches_its_source` fails when the
checked-in artifact is stale.

## `edition-4/`

The baseline, carried from ceradoc-rs at commit `f455194` of
`ceradoc/ceradoc-rs` (`ceradoc-selagraph.parg`, its bindings and its sealed
artifact). It is the edition-4 spoke — the grammar the `ceradoc` gem reads
today, derived from the `rice.sel` corpus — and not the edition-5 language.
It is kept for reference only.

Tracked in selagraph/selagraph#16.
