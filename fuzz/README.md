# Fuzz targets

The `cargo-fuzz` targets of the Selagraph engine (`selagraph/selagraph-rs#74`).
Each target asserts one thing: no input panics and no input hangs — every
evaluation is bounded by explicit budgets.

| Target | Entry points |
|---|---|
| `parser` | `parser::parse_recovering`, the canonical serializer, the static checker, the inline reader and (on a clean parse) `fmt::format` |
| `expr` | `eval::expr::parse` (the expression parser and the quantity literal lexer) and the expression evaluator with small budgets |
| `eval` | `parser::parse_recovering` then `eval::evaluate_with_limits` with small budgets, every projection and every loss report |
| `schema` | `data::schema::validate_json_schema`, `data::schema::validate_xsd` and `data::xml::parse` |
| `message` | `message::parse` and `message::resolve` across the CLDR plural locales |
| `security` | `security::classify`, `validate`, `default_view`, `verify_chain`, `protect`, `project_view`; path-confinement declaration scanning; provenance manifest creation and verification |
| `projections` | every projection target, source maps, the accessibility checks (`a11y`), the XLIFF/MF2 localization interchange and signed provenance manifests |
| `interop` | surface conversions (AsciiDoc, Markdown, reStructuredText, CHAM, Pandoc JSON) in both directions, `read_sel` and the round-trip report |

The engine has no standalone date parser — dates are text values — so the
message and quantity parsers are covered by the `message` and `expr` targets.

`eval` does not evaluate a document that declares its own `limits` node: the
document's budgets override the base limits (Core II, *Purity, determinism and
budgets*), so such an input could run an arbitrary loop count.

## Running

The fuzz targets are a separate Cargo workspace and need nightly Rust and
[`cargo-fuzz`](https://github.com/rust-fuzz/cargo-fuzz):

```sh
cargo install cargo-fuzz
cd fuzz

# Seed the parser and evaluator corpora with the conformance samples.
mkdir -p corpus/parser corpus/eval
cp ../testsuite/samples/*.sel corpus/parser/
cp ../testsuite/samples/*.sel corpus/eval/

cargo +nightly fuzz run parser -- -runs=10000 -max_len=4096 -timeout=10
cargo +nightly fuzz run expr -- -runs=10000 -max_len=1024 -timeout=10
cargo +nightly fuzz run eval -- -runs=10000 -max_len=4096 -timeout=10
cargo +nightly fuzz run schema -- -runs=10000 -max_len=4096 -timeout=10
cargo +nightly fuzz run message -- -runs=10000 -max_len=1024 -timeout=10
cargo +nightly fuzz run security -- -runs=10000 -max_len=4096 -timeout=10
cargo +nightly fuzz run projections -- -runs=10000 -max_len=4096 -timeout=10
cargo +nightly fuzz run interop -- -runs=10000 -max_len=4096 -timeout=10
```

CI also runs every target for a bounded time in the `fuzz-targets` job
(`cargo fuzz run <target> -- -runs=2000 -max_total_time=60 -timeout=10`).

A crash writes its reproducer to `fuzz/artifacts/<target>/`; replay it with
`cargo +nightly fuzz run <target> artifacts/<target>/<file>`.

## The deterministic CI smoke run

CI does not need nightly or `cargo-fuzz`: `selagraph/tests/fuzz_smoke.rs` is a
deterministic, dependency-free mutator (SplitMix64, fixed seed) that mutates
the same sample corpus and the expression, message, schema and surface corpora
and runs the same entry points (including the security boundary, the
accessibility reports, the localization interchange and the interop surfaces),
with a fixed iteration count
(`SELAGRAPH_FUZZ_ROUNDS`, default 4 rounds per corpus entry; the CI fuzz job
sets 16). It is part of `cargo test --workspace`:

```sh
cargo test -p selagraph --test fuzz_smoke
SELAGRAPH_FUZZ_ROUNDS=64 cargo test -p selagraph --test fuzz_smoke
```
