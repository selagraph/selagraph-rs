# Security Policy

## Supported versions

| Version | Supported          |
| ------- | ------------------ |
| 0.0.x   | :white_check_mark: |

## Reporting a vulnerability

**Do not** open a public issue for a security vulnerability. Report it to
<security@ribose.com> with a description, steps to reproduce and the potential
impact. Initial response within 48 hours; status within 7 days.

## Threat model

The published threat model is [THREAT-MODEL.md](THREAT-MODEL.md). It covers
untrusted documents, includes and imports (path confinement `--root`), the
model registry and lockfile pinning, the Extension 7 crypto boundary, and the
MCP and LSP servers (confinement defaults, the JSON-lines audit log).

## Security advisory process

1. **Intake.** Report vulnerabilities privately to <security@ribose.com> (do
   not open a public issue). A report should carry a description, a
   reproduction, the affected versions and the potential impact.
2. **Acknowledgement and triage.** Initial response within 48 hours; a
   severity assessment and status within 7 days. The maintainers confirm the
   affected versions and the fix scope.
3. **Fix and coordinated disclosure.** A fix is developed on a private branch
   and released through the repository's release workflow as a patch version
   (the maintainers decide the version; no version is guessed). A GitHub
   Security Advisory (GHSA) is prepared for the fix; where a CVE identifier is
   warranted, it is requested through the Ribose CNA.
4. **Publication.** The GHSA and the release notes are published together,
   naming the affected and patched versions, the impact and any mitigations.
   Reporters are credited unless they ask otherwise.
5. **Out of scope / informational.** Reports on code paths that need an
   explicit caller-supplied secret to be leaked, on the documented
   unrestricted default of `--root`, or on self-reported manifest timestamps
   are handled as hardening notes rather than advisories.
6. **Supported versions.** Fixes are issued for the current `0.0.x` line; see
   the table above.

## Security considerations

Selagraph evaluates documents, so it treats a document as untrusted input:

- **Pure evaluation.** Evaluation is a pure function of the document, the
  loaded models, the declared inputs and the options (Core II). The engine does
  no I/O, reads no clock and draws no randomness during evaluation.
- **Budgets and limits.** A document declares the limits on steps, iterations,
  depth and output; an exceeded budget is a diagnostic (Core II, *Limits*).
- **No key reads during evaluation.** A key is an input option, never a file,
  a device or a network read (Extension 7).
- **Sealed artifacts.** The grammar is compiled once into a sealed artifact
  with a checksum; the artifact is loaded, never the grammar source.
- **Pinned models.** A lockfile pins every resolved model by version, location
  and checksum (Extension 1), and a checksum mismatch is a diagnostic.
- **Path confinement.** `--root <dir>` (global CLI option, `selagraph mcp
  --root`, `selagraph lsp --root`) confines the document path, its base
  directory and every declared import, data and include path to the named
  roots; a path outside them is the diagnostic `SG-Confine-001` and is
  refused before the engine reads it. Confinement is opt-in and unrestricted
  by default; use a root for untrusted documents.
- **Audit log.** `selagraph mcp --audit-log <file>` and `selagraph lsp
  --audit-log <file>` append one JSON object per line (RFC 3339 timestamp,
  server, event, method/tool, policy decision and reason) for every call and
  path-policy decision.
- **Provenance.** Built projections can carry a signed provenance manifest
  (source PID and SHA3-256 hash, component hashes, projection hash, timestamp,
  engine version, optional AI disclosure, ML-DSA signature); verify it with
  `selagraph provenance verify` or `selagraph::provenance::verify_manifest`.
- **Fuzzing.** The parser, expression, evaluator, schema, message, security,
  projection and interop entry points are fuzzed (`fuzz/`) and exercised by
  the deterministic fuzz smoke test in CI.

## Verifying release artifacts

Every release publishes a CycloneDX SBOM, SHA-256 checksums, keyless Sigstore
signatures of the checksums and SBOM, and GitHub build-provenance and SBOM
attestations. Verify a download before running it:

```sh
sha256sum -c SHA256SUMS --ignore-missing
cosign verify-blob --bundle SHA256SUMS.bundle \
  --certificate-identity-regexp '^https://github.com/selagraph/selagraph-rs/' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  SHA256SUMS
gh attestation verify selagraph-x86_64-unknown-linux-gnu.tar.gz \
  --repo selagraph/selagraph-rs
```

The install script (`install.sh`) performs the checksum verification and,
when `cosign` is installed, the signature verification automatically. The
full supply-chain description is in [docs/distribution.md](docs/distribution.md).
