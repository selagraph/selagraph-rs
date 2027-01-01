# The Selagraph language server

`selagraph lsp` is the engine's language server (Selagraph G5, *The
toolchain*), speaking the Language Server Protocol over stdin and stdout. It
runs on the same engine as the command line: the sealed parser artifact, the
formatter, the model imports and the static checks. A diagnostic in the
editor is a diagnostic of the engine, and no rule of Selagraph is
reimplemented in the server or in an editor extension.

The server is implemented in `selagraph-cli/src/lsp.rs`; the protocol-level
tests are the `lsp_*` tests of `selagraph-cli/tests/cli.rs` and the unit tests
of `lsp.rs`.

## Capabilities

`initialize` advertises and the server serves:

| Capability | LSP method | What it returns |
|---|---|---|
| `textDocumentSync: 1` | `textDocument/didOpen`, `didChange`, `didClose` | Diagnostics of the engine, published with `textDocument/publishDiagnostics` (with the document version when the client sends one) |
| `documentFormattingProvider` | `textDocument/formatting` | The canonical form of the engine as one whole-document edit |
| `documentRangeFormattingProvider` | `textDocument/rangeFormatting` | The same canonical-form edit (the formatter is document-wide) |
| `hoverProvider` | `textDocument/hover` | The type value and class (with documentation, deprecation, slots, enum values), the slot of the enclosing type, or the node of a `#id` reference |
| `definitionProvider` | `textDocument/definition` | A type value to its class declaration in the imported model file; an `id:`, `#id` or `[[id]]` identifier to its declaration; a template name to its `template` declaration |
| `referencesProvider` | `textDocument/references` | Every occurrence of the identifier, type value or template name under the cursor, in the document and the workspace documents (`context.includeDeclaration` includes or excludes the declarations) |
| `completionProvider` | `textDocument/completion` | The type values of the loaded vocabulary after `type:`, the slots of the type at the cursor, and the structural keys |
| `documentSymbolProvider` | `textDocument/documentSymbol` | The sections of the document, nested by heading depth |
| `workspaceSymbolProvider` | `workspace/symbol` | The sections, typed blocks with an identifier or title, template declarations and `[[id]]` anchors of the open documents and the `.sel` files under the workspace roots, filtered by a case-insensitive `query` |
| `semanticTokensProvider` | `textDocument/semanticTokens/full` | Semantic tokens of the document under the legend below (code fences carry no tokens) |
| `inlayHintProvider` | `textDocument/inlayHint` | The class of a `type:` declaration at the end of its line and the declared type of each typed slot (`: String`, `: String[]`); filtered by `params.range` |
| `documentLinkProvider` | `textDocument/documentLink` | A link from the module import path of `use <module> from "<path>"` to the model file, and from the path of `include "<path>"` to the included file (`resolveProvider: false`) |
| `renameProvider` | `textDocument/rename` | Renames an identifier and every reference to it (`id:`, `#id`, `[[id]]`) |
| `codeActionProvider` | `textDocument/codeAction` | The suggestions of the context's diagnostics (the heading-depth quick fix `SG-Lex-008`) and a `source.fixAll` formatting action |
| — | `shutdown`, `exit` | Shut down and exit |

The workspace roots of `workspace/symbol` and `workspace`-wide references are
read from `params.rootUri`, `params.rootPath` and
`params.workspaceFolders[].uri` of `initialize`. Workspace scans walk `.sel`
files (skipping dot directories, `target` and `node_modules`, at most 2000
files and 2 MiB per file). Open buffers are always searched from their
in-memory text, so unsaved edits are visible to references and symbols.

### Semantic token legend

`tokenTypes`, in index order:

```
namespace, type, class, property, variable, keyword, string, number, comment, function, operator
```

`tokenModifiers`, in bit order:

```
declaration (1), definition (2), readonly (4), deprecated (8), defaultLibrary (16)
```

| Construct | Token type | Modifiers |
|---|---|---|
| Module name of `use <module> from …`, module segment of `type: <module>.<class>` | `namespace` | `declaration` on `use`, `declaration` on `type:` |
| Class path of a `type:` value | `type` | `declaration` |
| Heading title | `class` | `declaration` |
| Heading tilde run (`~~` … `~~~~~~`) | `keyword` | `declaration` |
| Structural keys (`type`, `id`, `nesting`, `title-from`, `title`, `locale`, `version`, `alias`, `insert`) and `use`/`from`/`include`/`as`/`template`/`true`/`false`/`null` | `keyword` | `declaration` on keys |
| Slot keys of a declaration | `property` | `declaration` |
| `id:` value and `[[id]]` anchor | `variable` | `declaration` + `definition` (`id:`), `declaration` (`[[id]]`) |
| `#id` reference, `#alias`, `#anchor` | `variable` | `readonly` |
| Slot after `#id.slot` | `property` | — |
| Template declaration name | `function` | `declaration` + `definition` |
| Quoted string value and import paths | `string` | — |
| Numbers (`2.5`, `-1`, `0.1`) | `number` | — |
| `//` comment line | `comment` | — |
| `{` / `}` lines | `operator` | — |

Token positions and lengths are UTF-16 code units, delta-encoded in the
standard five-integer groups (`deltaLine`, `deltaStartChar`, `length`,
`tokenType`, `tokenModifiers`).

### Inlay hints

`textDocument/inlayHint` returns `kind: 1` (Type) hints with `paddingLeft`:
the class of a `type:` value looks up in the loaded vocabulary
(`class Sample`), and a slot declaration of a typed scope shows the slot's
declared model type (`: String`, `: String[]` for a collection). Hints whose
line is outside `params.range` are omitted. The hint labels come from the
loaded model; an unresolvable type or unknown slot gets no hint.

### Document links

`textDocument/documentLink` resolves the quoted path of
`use <module>[@<version>] from "<path>"` and `include "<path>"` relative to
the document's directory (normalizing `.` and `..` lexically) and returns
`target: file://…` with a tooltip (`Model import \`<module>\`` or
`Include \`<path>\``). The link range covers the path inside the quotes.

## Editor integration

### VS Code

The extension lives in [`selagraph/vscode-selagraph`](https://github.com/selagraph/vscode-selagraph)
(a separate repository, not part of this one). It starts
`<selagraph.enginePath> lsp` with `vscode-languageclient`, so the new
capabilities are negotiated from the server's `initialize` response without
client-side rule code. Its `README.md` capability list should be updated from
the table above (references, semantic tokens, inlay hints, document links,
workspace symbols) and its smoke test extended to assert the capabilities;
the protocol-level client smoke test in this repository is
`lsp_serves_references_semantic_tokens_inlay_hints_links_and_workspace_symbols`
in `selagraph-cli/tests/cli.rs`, which drives the real binary over framed
JSON-RPC exactly as a client does.

For a local extension build:

```sh
cargo build -p selagraph-cli
# set selagraph.enginePath to /abs/path/to/target/debug/selagraph in VS Code
```

### G5 capability list

G5 (*The toolchain*) is published from `selagraph/docs`, outside this
repository. The editor-support section of G5 should list the same capability
set as the table above:

- diagnostics (push via `didOpen`/`didChange`, cleared on `didClose`);
- formatting and range formatting;
- hover, definition, references, completion, document symbols, workspace symbols;
- rename, code actions;
- semantic tokens (full), inlay hints, document links (model imports and includes).

## Test coverage

- Unit tests in `selagraph-cli/src/lsp.rs`: the source outline and declaration
  columns, the document cache (hit/miss/eviction/invalidation), locale
  selection, formatting diagnostics, hover documentation and deprecation,
  semantic tokens (types, slots, references, anchors, comments, numbers),
  inlay hints and range filtering, document links (model imports and
  includes), references (identifiers, type values, templates, across open
  documents), workspace symbols (sections, templates, anchors, query
  filtering, workspace roots), UTF-16 position round trips and the latency
  budget.
- Integration tests in `selagraph-cli/tests/cli.rs`: `initialize`,
  diagnostics, formatting, shutdown and the full capability set over
  stdin/stdout JSON-RPC.
