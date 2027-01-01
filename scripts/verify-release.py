#!/usr/bin/env python3
"""Verify the complete release supply chain of a Selagraph release
(selagraph/selagraph-rs#185).

For a release version it examines both release tags of the repository
(`selagraph-cli-v<version>` and `selagraph-v<version>`) and verifies, from
the published assets:

* **asset inventory** — every expected archive, checksum sidecar, SBOM,
  signature bundle and crate is attached to the release, with the digest
  GitHub records matching the downloaded file;
* **checksums** — `SHA256SUMS` (and the per-asset `.sha256` sidecars) match
  the downloaded files;
* **keyless Sigstore signatures** — every `.bundle` verifies with
  `cosign verify-blob` against the repository's GitHub OIDC identity;
* **build provenance and SBOM attestations** — `gh attestation verify`
  verifies every archive / wasm build / crate, and the CycloneDX SBOM
  predicate verifies on an attested subject;
* **SBOM content** — CycloneDX JSON with a non-empty component list.

It is a reproducible workflow test: run it locally against a published
release, and the `Release Verification` workflow (`.github/workflows/
release-verify.yml`) runs it on every published release and on demand.

```sh
python3 scripts/verify-release.py --version 0.0.21 --out release-verification.json
```
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_REPO = "selagraph/selagraph-rs"
SCHEMA = "selagraph-release-verification/1"
CLI_TARGETS = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-gnu",
    "x86_64-unknown-linux-musl",
    "x86_64-pc-windows-msvc",
]
IDENTITY_REGEXP = "^https://github.com/selagraph/selagraph-rs/"
OIDC_ISSUER = "https://token.actions.githubusercontent.com"
SBOM_PREDICATE = "https://cyclonedx.org/bom"


def archive_name(target):
    return f"selagraph-{target}.zip" if target.endswith("windows-msvc") else f"selagraph-{target}.tar.gz"


def cli_expected_assets(version):
    assets = ["SHA256SUMS", "SHA256SUMS.bundle", "selagraph-cli.cdx.json", "selagraph-cli.cdx.json.bundle"]
    for target in CLI_TARGETS:
        assets.append(archive_name(target))
        assets.append(f"selagraph-{target}.sha256")
    return sorted(assets)


def engine_expected_assets(version):
    return sorted(
        [
            "SHA256SUMS",
            "SHA256SUMS.bundle",
            "selagraph.wasm",
            "selagraph.wasm.sha256",
            "selagraph-cli.wasm",
            "selagraph-cli.wasm.sha256",
            "selagraph-wasm.cdx.json",
            "selagraph-wasm.cdx.json.bundle",
            "selagraph-rs.cdx.json",
            "selagraph-rs.cdx.json.bundle",
            f"selagraph-{version}.crate",
            f"selagraph-{version}.crate.bundle",
            f"selagraph-cli-{version}.crate",
            f"selagraph-cli-{version}.crate.bundle",
        ]
    )


def parse_sha256sums(text):
    """Parse `SHA256SUMS` (or a `sha256sum` sidecar) into {name: digest}."""
    digests = {}
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        parts = line.split()
        if len(parts) < 2:
            continue
        digest = parts[0].lower()
        name = parts[-1].lstrip("*").lstrip("./")
        digests[name] = digest
    return digests


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def check_checksums(workdir, sums_name="SHA256SUMS", expected_names=None):
    """Verify every file named in `sums_name` exists and matches its digest;
    optionally require every `expected_names` entry to be listed."""
    sums_path = workdir / sums_name
    if not sums_path.is_file():
        return {"file": sums_name, "verified": 0, "failures": [f"{sums_name} is missing"], "ok": False}
    digests = parse_sha256sums(sums_path.read_text(encoding="utf-8"))
    failures = []
    verified = 0
    for name, digest in sorted(digests.items()):
        path = workdir / name
        if not path.is_file():
            failures.append(f"{name}: listed in {sums_name} but not downloaded")
            continue
        actual = sha256_file(path)
        if actual != digest:
            failures.append(f"{name}: sha256 {actual} != {digest} in {sums_name}")
        else:
            verified += 1
    if expected_names:
        for name in expected_names:
            if name not in digests:
                failures.append(f"{name}: not listed in {sums_name}")
    return {"file": sums_name, "verified": verified, "failures": failures, "ok": not failures}


def sidecar_target(sidecar):
    """Resolve the asset a `.sha256` sidecar checksums: `foo.sha256` checksums
    `foo`, while the CLI's `selagraph-<target>.sha256` checksums the archive
    `selagraph-<target>.tar.gz` / `.zip`."""
    stem = sidecar.name[: -len(".sha256")]
    for candidate in (stem, f"{stem}.tar.gz", f"{stem}.zip"):
        if (sidecar.parent / candidate).is_file():
            return candidate
    for target in CLI_TARGETS:
        if stem == f"selagraph-{target}":
            return archive_name(target)
    return stem


def check_sidecars(workdir):
    failures = []
    verified = 0
    for sidecar in sorted(workdir.glob("*.sha256")):
        target_name = sidecar_target(sidecar)
        target = workdir / target_name
        if not target.is_file():
            failures.append(f"{sidecar.name}: target {target_name} is missing")
            continue
        digests = parse_sha256sums(sidecar.read_text(encoding="utf-8"))
        digest = digests.get(target_name) or digests.get(sidecar.name) or digests.get(sidecar.name[: -len(".sha256")])
        if digest is None:
            # A sidecar may hold only the hex digest.
            candidate = sidecar.read_text(encoding="utf-8").strip().split()[0].lower()
            digest = candidate
        actual = sha256_file(target)
        if actual != digest:
            failures.append(f"{target_name}: sha256 {actual} != {digest} in {sidecar.name}")
        else:
            verified += 1
    return {"verified": verified, "failures": failures, "ok": not failures}


def check_sbom(path):
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        return {"file": path.name, "ok": False, "failures": [f"{path.name}: {error}"]}
    failures = []
    if payload.get("bomFormat") != "CycloneDX":
        failures.append(f"{path.name}: bomFormat is {payload.get('bomFormat')!r}, not CycloneDX")
    if not payload.get("specVersion"):
        failures.append(f"{path.name}: no specVersion")
    components = payload.get("components") or []
    if not components:
        failures.append(f"{path.name}: no components")
    return {
        "file": path.name,
        "bom_format": payload.get("bomFormat"),
        "spec_version": payload.get("specVersion"),
        "components": len(components),
        "ok": not failures,
        "failures": failures,
    }


def run(command, cwd=None, timeout=600):
    return subprocess.run(
        [str(part) for part in command],
        cwd=cwd,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=timeout,
        check=False,
    )


def gh_json(args):
    completed = run(["gh"] + args)
    if completed.returncode != 0:
        raise RuntimeError(completed.stderr.decode("utf-8", "replace").strip())
    return json.loads(completed.stdout.decode("utf-8"))


def verify_cosign(workdir, bundles, cosign_bin):
    if cosign_bin is None:
        return {
            "available": False,
            "reason": "cosign is not installed",
            "bundles": [],
            "failures": ["cosign is not installed"],
            "ok": False,
        }
    results = []
    failures = []
    for bundle in bundles:
        bundle_path = workdir / bundle
        base = bundle[: -len(".bundle")] if bundle.endswith(".bundle") else bundle
        base_path = workdir / base
        if not bundle_path.is_file():
            failures.append(f"{bundle}: bundle is missing")
            continue
        if not base_path.is_file():
            failures.append(f"{base}: signed file is missing")
            continue
        completed = run(
            [
                cosign_bin,
                "verify-blob",
                "--bundle",
                bundle_path,
                "--certificate-identity-regexp",
                IDENTITY_REGEXP,
                "--certificate-oidc-issuer",
                OIDC_ISSUER,
                base_path,
            ]
        )
        ok = completed.returncode == 0
        results.append({"bundle": bundle, "subject": base, "ok": ok})
        if not ok:
            failures.append(
                f"{bundle}: {completed.stderr.decode('utf-8', 'replace').strip()[-300:]}"
            )
    return {"available": True, "bundles": results, "failures": failures, "ok": not failures}


def verify_attestations(workdir, subjects, sbom_subject, sbom_path, gh_bin="gh"):
    results = []
    failures = []
    for subject in subjects:
        path = workdir / subject
        if not path.is_file():
            failures.append(f"attestation subject {subject} is missing")
            continue
        completed = run([gh_bin, "attestation", "verify", path, "--repo", DEFAULT_REPO])
        ok = completed.returncode == 0
        results.append({"subject": subject, "kind": "provenance", "ok": ok})
        if not ok:
            failures.append(
                f"{subject}: provenance attestation failed: "
                + completed.stderr.decode("utf-8", "replace").strip()[-300:]
            )
    sbom_ok = None
    if sbom_subject and (workdir / sbom_subject).is_file() and (workdir / sbom_path).is_file():
        completed = run(
            [
                gh_bin,
                "attestation",
                "verify",
                workdir / sbom_subject,
                "--repo",
                DEFAULT_REPO,
                "--predicate-type",
                SBOM_PREDICATE,
            ]
        )
        sbom_ok = completed.returncode == 0
        results.append({"subject": sbom_subject, "kind": "sbom", "predicate": SBOM_PREDICATE, "ok": sbom_ok})
        if not sbom_ok:
            failures.append(
                f"{sbom_subject}: SBOM attestation failed: "
                + completed.stderr.decode("utf-8", "replace").strip()[-300:]
            )
    elif sbom_subject:
        failures.append(f"SBOM attestation subject {sbom_subject} or SBOM {sbom_path} is missing")
    return {"subjects": results, "failures": failures, "ok": not failures}


def verify_release(version, tag, workdir, repo=DEFAULT_REPO, cosign_bin="cosign", skip_cosign=False, skip_attestations=False):
    """Verify one release tag into `workdir`; returns its result dict."""
    workdir.mkdir(parents=True, exist_ok=True)
    is_cli = tag.startswith("selagraph-cli-v")
    expected = cli_expected_assets(version) if is_cli else engine_expected_assets(version)
    failures = []
    try:
        release = gh_json(["release", "view", tag, "--repo", repo, "--json", "tagName,assets,url,publishedAt"])
    except RuntimeError as error:
        return {"tag": tag, "ok": False, "failures": [f"release {tag} not found: {error}"]}
    assets = {asset["name"]: asset for asset in release.get("assets", [])}
    missing = [name for name in expected if name not in assets]
    if missing:
        failures.append("missing release asset(s): " + ", ".join(missing))
    # Download everything expected that is present.
    present = [name for name in expected if name in assets]
    if present:
        patterns = []
        for name in present:
            patterns.extend(["--pattern", name])
        completed = run(
            ["gh", "release", "download", tag, "--repo", repo, "--dir", workdir] + patterns,
            timeout=1800,
        )
        if completed.returncode != 0:
            failures.append(
                "gh release download failed: " + completed.stderr.decode("utf-8", "replace").strip()[-300:]
            )
    # GitHub's recorded asset digests must match the downloaded bytes.
    digest_failures = []
    checked_digests = 0
    for name in present:
        recorded = (assets.get(name) or {}).get("digest") or ""
        if not recorded.startswith("sha256:"):
            continue
        path = workdir / name
        if not path.is_file():
            continue
        actual = sha256_file(path)
        checked_digests += 1
        if actual != recorded.split(":", 1)[1]:
            digest_failures.append(f"{name}: GitHub digest {recorded} != downloaded {actual}")
    failures.extend(digest_failures)

    sums = check_checksums(workdir, "SHA256SUMS")
    sidecars = check_sidecars(workdir)
    failures.extend(sums["failures"])
    failures.extend(sidecars["failures"])
    sboms = [check_sbom(workdir / name) for name in present if name.endswith(".cdx.json")]
    for sbom in sboms:
        failures.extend(sbom["failures"])

    if is_cli:
        bundles = [name for name in present if name.endswith(".bundle")]
        subjects = [archive_name(target) for target in CLI_TARGETS if archive_name(target) in present]
        sbom_subject = subjects[0] if subjects else None
        sbom_name = "selagraph-cli.cdx.json"
    else:
        bundles = [name for name in present if name.endswith(".bundle")]
        subjects = [name for name in ("selagraph.wasm", "selagraph-cli.wasm") if name in present]
        subjects += [
            name
            for name in (f"selagraph-{version}.crate", f"selagraph-cli-{version}.crate")
            if name in present
        ]
        sbom_subject = "selagraph.wasm" if "selagraph.wasm" in present else None
        sbom_name = "selagraph-wasm.cdx.json"

    if skip_cosign:
        cosign = {"skipped": True, "ok": True, "failures": []}
    else:
        cosign = verify_cosign(workdir, bundles, shutil.which(cosign_bin) or (cosign_bin if Path(cosign_bin).is_file() else None))
        failures.extend(cosign["failures"])
    if skip_attestations:
        attestations = {"skipped": True, "ok": True, "failures": []}
    else:
        attestations = verify_attestations(workdir, subjects, sbom_subject, sbom_name)
        failures.extend(attestations["failures"])

    return {
        "tag": tag,
        "url": release.get("url"),
        "published_at": release.get("publishedAt"),
        "expected_assets": expected,
        "assets_present": sorted(assets),
        "missing_assets": missing,
        "github_digests_verified": checked_digests,
        "checksums": sums,
        "sidecars": sidecars,
        "sboms": sboms,
        "cosign": cosign,
        "attestations": attestations,
        "ok": not failures,
        "failures": failures,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True, help="release version (without the v), e.g. 0.0.21")
    parser.add_argument("--repo", default=DEFAULT_REPO)
    parser.add_argument("--workdir", type=Path, default=None)
    parser.add_argument("--out", type=Path, default=None)
    parser.add_argument("--cosign-bin", default="cosign")
    parser.add_argument("--skip-cosign", action="store_true")
    parser.add_argument("--skip-attestations", action="store_true")
    args = parser.parse_args()
    version = args.version.lstrip("v")
    base = args.workdir or Path(tempfile.mkdtemp(prefix=f"selagraph-release-{version}-"))
    base.mkdir(parents=True, exist_ok=True)
    tags = [f"selagraph-cli-v{version}", f"selagraph-v{version}"]
    releases = []
    for tag in tags:
        workdir = base / tag
        print(f"verify-release: verifying {tag} …", file=sys.stderr)
        releases.append(
            verify_release(
                version,
                tag,
                workdir,
                repo=args.repo,
                cosign_bin=args.cosign_bin,
                skip_cosign=args.skip_cosign,
                skip_attestations=args.skip_attestations,
            )
        )
    failures = [
        f"{release['tag']}: {failure}"
        for release in releases
        for failure in release.get("failures", [])
    ]
    report = {
        "schema": SCHEMA,
        "generated_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "version": version,
        "repo": args.repo,
        "releases": releases,
        "passed": not failures,
        "failures": failures,
    }
    text = json.dumps(report, indent=2) + "\n"
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(text, encoding="utf-8")
    else:
        (base / "release-verification.json").write_text(text, encoding="utf-8")
    print(
        "verify-release: "
        + ("PASS" if report["passed"] else f"FAIL ({len(failures)} problem(s))")
        + f" for {version} (workdir {base})"
    )
    for failure in failures:
        print(f"verify-release: {failure}", file=sys.stderr)
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
