# Model registry lookup, cache and verification

A `use <module>` declaration without `from` resolves a model through the
registry (Extension 1, *The model registry and the lockfile*). This document
describes the lookup order, the local and remote registry sources, the
content-addressed cache, checksum and transparency verification, the offline
fallback and the CLI, C ABI and MCP surfaces (selagraph/selagraph-rs#186).

The registry layout follows `selagraph-models`:

```
<registry>/index.yaml
<registry>/transparency.yaml
<registry>/<module>/<version>/model.selm
```

`index.yaml` records, for every model version, its module, version, the
SHA3-256 checksum of its model bytes (`sha3-256:` and 64 lowercase hex
characters), its path, its namespace and a description. `transparency.yaml`
is the append-only hash-chained ledger of the published versions: each record
carries `seq`, `module`, `version`, `checksum`, `path`, `prev` and
`record_hash`, where `record_hash` is the SHA3-256 of the canonical JSON of
`{seq, module, version, checksum, path, prev}` (keys sorted, no whitespace,
UTF-8), and `head` is the last record hash. The chain from `genesis` through
every record to `head` is verified, and the ledger must match the index
exactly.

## Lookup order

1. **Explicit `from "<path>"`** — a local model file relative to the document;
   no registry is consulted. A lockfile entry, when present, still verifies
   the checksum and version constraint.
2. **Built-in modules** — `use selm`, `use primmel` and the other registered
   built-ins resolve before a remote lookup. A local registry directory that
   contains the module shadows the built-in as before.
3. **Lockfile pin** — `selagraph.lock` beside the document pins every
   resolved model by `version`, `location` and `checksum`. A locked entry
   resolves its version and checksum without consulting the remote index;
   its bytes come from the first available source:
   1. the recorded `location` when it is a readable local path;
   2. a local registry directory (explicit or project-local) that carries the
      locked version — its bytes must match the lockfile checksum;
   3. the content-addressed cache, looked up by the lockfile checksum
      (offline-capable, no network, no directory);
   4. the recorded `location` URL when online; the bytes are verified against
      the lockfile checksum and cached;
   5. the remote registry index of `SELAGRAPH_REGISTRY_URL` when online, where
      the index entry must agree with the lockfile version and checksum.
   A locked version that does not satisfy the `use` constraint is
   `SG-Model-003`. A locked model whose bytes disagree with the lockfile
   checksum is `SG-Model-002`.
4. **Explicit local registry** — `SELAGRAPH_REGISTRY` or `--registry <dir>`
   (CLI). When the directory carries `index.yaml`, the index is authoritative
   and the model bytes are verified against the indexed checksum; a
   `transparency.yaml` beside it is verified against the index. Without an
   index the directory is scanned for `<module>/<version>/model.selm` as
   before.
5. **Project-local registry** — `registry/` beside the document, when that
   directory exists, with the same index/transparency rules.
6. **Remote registry** — the base URL named by `SELAGRAPH_REGISTRY_URL` or
   `--registry-url <url>`. The engine fetches `<base>/index.yaml`, fetches
   `<base>/transparency.yaml` when the base serves it and verifies the chain
   against the index, resolves the version constraint to the latest admitted
   version, fetches the model at the index entry's path
   (`<base>/<module>/<version>/model.selm`), verifies its SHA3-256 against the
   index checksum, and stores it in the content-addressed cache. The compiled
   default base URL is unset (`DEFAULT_REGISTRY_URL = None`) until the owner
   pins the canonical base URL; with no `SELAGRAPH_REGISTRY_URL` or
   `--registry-url`, no remote request is made.

A module absent from a source falls through to the next source; a version
constraint that the module exists for but no version satisfies is
`SG-Model-003` and does not fall through.

## Environment and options

| Environment variable | Option | Meaning |
|---|---|---|
| `SELAGRAPH_REGISTRY` | `--registry <dir>` | local registry directory |
| `SELAGRAPH_REGISTRY_URL` | `--registry-url <url>` | remote registry base URL (http or https) |
| `SELAGRAPH_REGISTRY_CACHE` | `--registry-cache <dir>` | content-addressed cache directory |
| `SELAGRAPH_OFFLINE` (`1`, `true`, `yes`, `on`) | `--offline` | disable network access |

The command-line options are global: they are accepted before or after the
verb and override the environment variables for the process. With no
`SELAGRAPH_REGISTRY_CACHE` the cache directory is the user cache directory:
`$XDG_CACHE_HOME/selagraph`, `~/Library/Caches/selagraph` on macOS,
`%LOCALAPPDATA%\selagraph\cache` on Windows, and `~/.cache/selagraph`
elsewhere.

## Content-addressed cache

Verified model bytes are stored at:

```
<cache>/sha3-256/<hex>
```

where `<hex>` is the 64 lowercase hex digits of the verified checksum. The
file name is the content address: a cache read hashes the bytes and refuses a
file that does not hash to its name (`SG-Model-002`, fail closed). The
registry index and transparency record are cached per base URL under:

```
<cache>/registries/<sha3-256-of-base-url>/
  base.txt
  index.yaml
  transparency.yaml
```

The index cache is written only after the index parses and its transparency
record verifies (where served). Model bytes are written only after their
checksum verifies; a mismatch is never cached.

## Offline fallback

* A locked model resolves from the content-addressed cache without any network
  or registry directory.
* When the remote index cannot be fetched, the cached index (and cached
  transparency record) is used; when a model fetch fails, the cached model is
  used. This offline fallback is automatic.
* With `--offline` / `SELAGRAPH_OFFLINE=1` no request is made; resolution uses
  the lockfile, local registries and cache only.
* When no cached copy exists the failure is `SG-IO-002` and names the URL, the
  model, offline mode where set, and the cache path that has no copy.
* WebAssembly builds have no network transport: a remote lookup returns a
  clear diagnostic and the lockfile, local registry and cache remain the
  offline path.

## Verification and diagnostics

| Condition | Diagnostic |
|---|---|
| module not in any configured registry / remote index | `SG-Model-001` |
| model bytes, index checksum, cache content or transparency record disagree | `SG-Model-002` |
| no version satisfies the constraint | `SG-Model-003` |
| registry index, model or URL cannot be fetched or read | `SG-IO-002` |

The per-model SHA3-256 checksum is the load gate: the model is verified
against the index (and the lockfile where one pins it) before it is loaded or
cached. When the remote base serves a transparency record it is verified
against the index (hash chain from genesis to head, record hashes, exact match
with the index entries); a mismatch fails closed with `SG-Model-002`. A
missing transparency record (`404`) is reported as `absent` and does not
fail the lookup; a fetch that fails while the index was served is reported as
`not-checked`.

## Surfaces

### CLI

```sh
selagraph registry resolve <module[@constraint]> [--base <dir>]
selagraph registry verify [module[@constraint]] [--base <dir>]
selagraph registry cache
selagraph registry info
```

* `resolve` prints the JSON resolution report (`module`, `version`,
  `location`, `checksum`, `path`, `source`, `transparency`, `cached`,
  `offline`, `registry`).
* `verify` prints `{ok, verification:{registry, entries, transparency,
  transparency_head, index_checksum, from_cache, module, version, checksum,
  cached}}`. For a local registry every indexed model file is verified; for a
  remote registry the index and transparency are verified and, where a module
  is named, the model is fetched and verified.
* `cache` prints the cache entries, cached registry indexes, total size and
  corrupt checksums.
* `info` prints the effective configuration.

`selagraph lock <file>` accepts the same global registry options and records
the resolved version, location and checksum. A remotely resolved model's
`location` is its URL; a locally resolved model's `location` is its file
path. `selagraph check` accepts the global options and verifies the lockfile
pins before loading.

### C ABI

The FFI host functions (`selagraph-ffi/include/selagraph.h`):

* `selagraph_lock_options(source, options_json)` — lockfile content in memory
  with optional `"registry"`, `"registry_url"`, `"cache_dir"` and `"offline"`.
* `selagraph_registry_resolve(request_json)` — request `{module, constraint?,
  base?, registry?, registry_url?, cache_dir?, offline?}`; returns the
  resolution JSON or `{"ok":false,"diagnostics":[…]}`.
* `selagraph_registry_verify(request_json)` — request `{module?,
  constraint?, base?, …}`; returns `{ok:true, verification:{…}}` or
  diagnostics.
* `selagraph_registry_cache(request_json)` — optional `{cache_dir?}`; returns
  `{ok, cache:{…}}`.

### MCP

The `selagraph_registry` tool takes `action` (`resolve`, `verify`, `cache`,
`info`), optional `module`, `constraint`, `base` and the registry options
(`registry`, `registry_url`, `cache_dir`, `offline`). `registry` and
`cache_dir` are confined to `--root` when the server has a root. The
`selagraph_lock` tool accepts the same registry options for the call.

## Validation of the expanded registry

The expanded registry and its fixtures live in `selagraph/selagraph-models`
(its own release gate is `tests/verify_registry.py`). Verified with the engine
built from this tree (0.0.21) against the sibling `selagraph-models` registry
tree (`feat/followup-models`, commit `fd9fe65`):

* `selagraph registry verify --registry .../registry` reports 36 index entries
  (including the 33 models and aliases), 36 transparency records and the
  verified head `sha3-256:d1576fef…` — the index checksum and the whole
  transparency chain match the registry's own `tools/transparency.py`.
* `python3 tests/verify_registry.py --cli .../selagraph` reports **0
  problems**: 36 registry entries (2 profile models), 27 R5 catalogue rows, 3
  compliance-kit rows, 36 transparency records, 36 fixtures, 4 canonical LML
  documents and 73 engine checks.
* `cham.sel` and `primmel.sel` both pass `selagraph check` with the registry
  index: the CHAM fixture's `kind: commentary` and marker/annotation targets
  resolve against the published CHAM model (`AnnotationKind` carries
  `commentary`, and the implicit `annotation-1` id resolves `overrides`), and
  the Primmel fixture uses `primmel.profile` and `primmel.subject` (not an
  executable Primmel construct), so no `SG-Profile-004` delegation diagnostic
  is expected. The earlier 0.0.19 failures were registry fixture/model
  mismatches, not engine regressions.

Needed changes in `selagraph/selagraph-models` (not edited here): update
`docs/registry-lookup.md`'s *Engine follow-up* section, which still says the
engine has no remote fetch — the engine now implements steps 1–5 of the
agreed lookup order (via `SELAGRAPH_REGISTRY_URL` / `--registry-url`); pin the
canonical default base URL (the engine's `DEFAULT_REGISTRY_URL` stays `None`
until the owner pins it); and, if releases sign the transparency record,
publish the detached signature alongside `registry/transparency.yaml`.
