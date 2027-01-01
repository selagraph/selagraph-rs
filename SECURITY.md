# Security Policy

## Supported versions

| Version | Supported          |
| ------- | ------------------ |
| 0.0.x   | :white_check_mark: |

## Reporting a vulnerability

**Do not** open a public issue for a security vulnerability. Report it to
<security@ribose.com> with a description, steps to reproduce and the potential
impact. Initial response within 48 hours; status within 7 days.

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
