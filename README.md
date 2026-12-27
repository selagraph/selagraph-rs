# selagraph-rs

The Selagraph reference implementation, written once in Rust.

Selagraph is a model graph authoring language: a document is a *programmable
model graph* — the text model, LutaML models and imported models (Relaton,
glossarist, pubid, CHAM) as nodes of one graph — computed by a pure evaluator
and projected and flattened into every output form. The normative specification
is the Core and Extension series at
[selagraph.org/docs](https://www.selagraph.org/docs/), published from
[selagraph/docs](https://github.com/selagraph/docs). This repository is the
engine that specification describes, owned by the language and versioned with
it.

## Layering

- **Parser** — the Selagraph grammar in PARG, compiled by
  [parsanol](https://github.com/parsanol/parsanol-rs) to the sealed artifact the
  parser loads. R7, *Grammar reference*, states the grammar; `grammar/` holds
  its source.
- **Model import** — `use <module> from "<path>.lml"` and the schema imports
  (JSON Schema, XSD, RELAX NG) delegate to
  [lutaml-rs](https://github.com/lutaml/lutaml-rs). No LML or schema parsing
  logic lives here.
- **Evaluator** — expressions, paths and predicates, contexts, introspection,
  rules, assertions, limits; pure (Core II).
- **Templates and views** — the typed model constructors of Extension 4 and the
  view as default projection.
- **Projections and flattening** — declared mappings to JSON, YAML, XML, CSV,
  text and the HTML/PDF/SVG targets (Extension 3).
- **Bindings** — Ruby, Python and TypeScript from the one engine.

Ceradoc is a consumer of this crate: its Selagraph spoke becomes an adapter
over the engine. The work it carried (ceradoc/ceradoc-rs#33,
ceradoc/ceradoc-ruby#630) migrates here as it lands.

## Layout

- `crates/selagraph-core` — the model graph: nodes, values, diagnostics.
- `crates/selagraph-parser` — the parser over the sealed artifact.
- `crates/selagraph-eval` — the evaluator.
- `crates/selagraph-projections` — projections and flattening.
- `crates/selagraph-cli` — the `selagraph` command line (G5, *The toolchain*).
- `grammar/` — the PARG grammar source and the edition-4 baseline it starts
  from.

## Status

A skeleton: the crates compile, each states the issue that fills it, and every
verb and entry point reports a single stable diagnostic until its issue lands.
Nothing parses, evaluates or projects yet.

- [ ] Parser: the edition-5 grammar and its sealed artifact — selagraph/selagraph#16
- [ ] LML and schema import through lutaml-rs — selagraph/selagraph#17
- [ ] Evaluator — selagraph/selagraph#18
- [ ] Templates and views — selagraph/selagraph#19
- [ ] Projections and flattening — selagraph/selagraph#20
- [ ] Conformance suite over the sample corpus — selagraph/selagraph#21
- [ ] `rice.sel` as a model fill-in — selagraph/selagraph#22

The umbrella is selagraph/selagraph#15.

## Building

```sh
cargo build --workspace
cargo test --workspace
cargo run -p selagraph-cli -- --help
```

`cargo build` needs the Rust toolchain only; parsanol and lutaml-rs are added
with the parser and the model import, not before.
