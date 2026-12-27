# The Selagraph grammar

The grammar of the native syntax is written in PARG and compiled by parsanol
into the sealed artifact the parser loads. R7, *Grammar reference*, states the
grammar in EBNF; this directory holds the source a parser is built from.

## `edition-4/`

The baseline, carried from ceradoc-rs at commit `f455194` of
`ceradoc/ceradoc-rs` (`grammar/ceradoc-selagraph.parg`, its bindings and its
sealed artifact). It is the edition-4 spoke — the grammar the `ceradoc` gem
reads today, derived from the `rice.sel` corpus — and not the edition-5
language. It is here to be ported, not to be used as is.

## `selagraph.parg`

The edition-5 grammar, to be written from the edition-4 baseline and R7:
no preamble marker; headings with a title, an untitled heading and
`title-from:`; `nesting: delimiters | indentation`; the value forms
(`key: phrase`, `key: [list]`, `key: {map}`, `key: = expr`, `key: |`,
`key { group }`); slot-first components; inline constructs beginning with
`type:`; localized values and `locale`; predicates `where` and `[? … ]`;
pipelines `|>`; `match` and `if`.

Tracked in selagraph/selagraph#16. The edition-5 forms that do not exist in
the edition-4 baseline are listed in Core I, *The language*.
