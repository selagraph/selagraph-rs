#!/usr/bin/env python3
"""The reproducible accessibility validation gate (selagraph/selagraph-rs#181).

Generates the HTML, SVG, PDF and EPUB projections of a demo document, runs
the engine's automated accessibility checks (recording the measured gaps per
target), writes the ACR artifact, and validates the PDF and EPUB with the
pinned external validators:

* veraPDF 1.30.4 with the `ua2` (PDF/UA-2) flavour;
* epubcheck 5.4.0;
* DAISY ACE when an `ace` executable is on PATH or `--ace-bin` names it.

The script fails (exit 1) when an in-process check fails, when veraPDF or
epubcheck reports a failure, or when a required validator is not supplied.
`--allow-missing-validators` records an unavailable validator instead (for
environments without Java); CI always installs the pinned validators.

```sh
python3 scripts/a11y-gate.py --selagraph-bin target/release/selagraph \
  --verapdf-bin /tmp/verapdf/verapdf \
  --epubcheck-jar /tmp/epubcheck/epubcheck.jar \
  --out a11y-gate.json --acr-out docs/accessibility-acr.md
```
"""

from __future__ import annotations

import argparse
import json
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_DOCUMENT = REPO_ROOT / "scripts" / "fixtures" / "a11y-demo.sel"
VERAPDF_VERSION = "1.30.4"
EPUBCHECK_VERSION = "5.4.0"
TARGETS = ("html", "svg", "pdf", "epub")


def run(command, timeout=600):
    completed = subprocess.run(
        [str(part) for part in command],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=timeout,
        check=False,
    )
    return completed


def find_verapdf(explicit):
    if explicit and Path(explicit).is_file():
        return str(explicit)
    found = shutil.which("verapdf")
    if found:
        return found
    candidate = Path.home() / "verapdf" / "verapdf"
    if candidate.is_file():
        return str(candidate)
    return None


def find_epubcheck_jar(explicit):
    if explicit and Path(explicit).is_file():
        return str(explicit)
    return None


def find_ace(explicit):
    if explicit and Path(explicit).is_file():
        return str(explicit)
    return shutil.which("ace")


def verapdf_compliant(stdout):
    """Whether every validation result of the veraPDF JSON report is compliant."""
    try:
        payload = json.loads(stdout)
    except json.JSONDecodeError:
        return None
    results = []

    def walk(node):
        if isinstance(node, dict):
            for key, value in node.items():
                if key == "compliant" and isinstance(value, bool):
                    results.append(value)
                walk(value)
        elif isinstance(node, list):
            for item in node:
                walk(item)

    walk(payload)
    if not results:
        return None
    return all(results)


def run_verapdf(binary, pdf_path, workdir, report_path):
    if binary is None:
        return {
            "name": "verapdf",
            "version": VERAPDF_VERSION,
            "profile": "ua2",
            "available": False,
            "reason": "veraPDF is not installed (pass --verapdf-bin)",
        }
    completed = run([binary, "--format", "json", "--flavour", "ua2", pdf_path])
    output = completed.stdout.decode("utf-8", "replace")
    report_path.write_text(output, encoding="utf-8")
    compliant = verapdf_compliant(output)
    return {
        "name": "verapdf",
        "version": VERAPDF_VERSION,
        "profile": "ua2",
        "available": True,
        "exit_code": completed.returncode,
        "compliant": compliant,
        "passed": compliant is True,
        "report": str(report_path),
        "stderr": completed.stderr.decode("utf-8", "replace").strip()[-2000:],
    }


def run_epubcheck(java, jar, epub_path, report_path):
    if jar is None:
        return {
            "name": "epubcheck",
            "version": EPUBCHECK_VERSION,
            "available": False,
            "reason": "epubcheck is not installed (pass --epubcheck-jar)",
        }
    completed = run([java, "-jar", jar, epub_path])
    output = completed.stdout.decode("utf-8", "replace") + completed.stderr.decode(
        "utf-8", "replace"
    )
    report_path.write_text(output, encoding="utf-8")
    return {
        "name": "epubcheck",
        "version": EPUBCHECK_VERSION,
        "available": True,
        "exit_code": completed.returncode,
        "passed": completed.returncode == 0,
        "report": str(report_path),
        "tail": output.strip().splitlines()[-8:],
    }


def run_ace(binary, epub_path, workdir):
    if binary is None:
        return {
            "name": "ace",
            "available": False,
            "reason": "DAISY ACE is not installed (pass --ace-bin or install @daisy/ace)",
        }
    outdir = workdir / "ace"
    outdir.mkdir(parents=True, exist_ok=True)
    completed = run([binary, "--json", "--outdir", str(outdir), str(epub_path)])
    report_file = outdir / "report.json"
    passed = completed.returncode == 0 and report_file.is_file()
    return {
        "name": "ace",
        "available": True,
        "exit_code": completed.returncode,
        "passed": passed,
        "report": str(report_file) if report_file.is_file() else None,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--document", type=Path, default=DEFAULT_DOCUMENT)
    parser.add_argument("--selagraph-bin", type=Path, default=REPO_ROOT / "target" / "release" / "selagraph")
    parser.add_argument("--workdir", type=Path, default=None)
    parser.add_argument("--verapdf-bin", default=None)
    parser.add_argument("--epubcheck-jar", default=None)
    parser.add_argument("--java", default="java")
    parser.add_argument("--ace-bin", default=None)
    parser.add_argument("--out", type=Path, default=None, help="gate report JSON")
    parser.add_argument("--acr-out", type=Path, default=None, help="ACR Markdown artifact")
    parser.add_argument("--guide-out", type=Path, default=None, help="localization guide Markdown artifact")
    parser.add_argument("--allow-missing-validators", action="store_true")
    args = parser.parse_args()

    selagraph = args.selagraph_bin
    if not selagraph.is_file():
        raise SystemExit(
            f"a11y-gate: {selagraph} not found; build `cargo build --release -p selagraph-cli --bin selagraph`"
        )
    if not args.document.is_file():
        raise SystemExit(f"a11y-gate: {args.document} does not exist")
    workdir = args.workdir or Path(tempfile.mkdtemp(prefix="selagraph-a11y-"))
    workdir.mkdir(parents=True, exist_ok=True)

    # 1. In-process accessibility report (with measured_gaps per target).
    completed = run([selagraph, "a11y", str(args.document), "--target", "all", "--format", "json"])
    if completed.returncode != 0:
        sys.stderr.write(completed.stdout.decode("utf-8", "replace"))
        sys.stderr.write(completed.stderr.decode("utf-8", "replace"))
    in_process_path = workdir / "a11y-report.json"
    in_process_path.write_bytes(completed.stdout)
    in_process = json.loads(completed.stdout.decode("utf-8"))
    measured_gaps = {
        report["target"]: report.get("measured_gaps", [])
        for report in in_process.get("reports", [])
    }

    # 2. Project the targets and write the ACR and localization guide.
    projections = {}
    for target in TARGETS:
        suffix = {"html": "html", "svg": "svg", "pdf": "pdf", "epub": "epub"}[target]
        path = workdir / f"document.{suffix}"
        projected = run([selagraph, "project", str(args.document), "--target", target])
        if projected.returncode != 0:
            sys.stderr.write(projected.stderr.decode("utf-8", "replace"))
            raise SystemExit(f"a11y-gate: projecting {target} failed")
        path.write_bytes(projected.stdout)
        projections[target] = path
    acr_completed = run([selagraph, "a11y", str(args.document), "--target", "all", "--format", "acr"])
    if acr_completed.returncode != 0:
        raise SystemExit("a11y-gate: the ACR report failed")
    if args.acr_out:
        args.acr_out.parent.mkdir(parents=True, exist_ok=True)
        args.acr_out.write_bytes(acr_completed.stdout)
    else:
        (workdir / "accessibility-acr.md").write_bytes(acr_completed.stdout)
    guide_completed = run([selagraph, "l10n", "guide"])
    if args.guide_out:
        args.guide_out.parent.mkdir(parents=True, exist_ok=True)
        args.guide_out.write_bytes(guide_completed.stdout)
    else:
        (workdir / "localization-guide.md").write_bytes(guide_completed.stdout)

    # 3. External validators.
    verapdf_bin = find_verapdf(args.verapdf_bin)
    epubcheck_jar = find_epubcheck_jar(args.epubcheck_jar)
    ace_bin = find_ace(args.ace_bin)
    verapdf = run_verapdf(verapdf_bin, projections["pdf"], workdir, workdir / "verapdf.json")
    epubcheck = run_epubcheck(args.java, epubcheck_jar, projections["epub"], workdir / "epubcheck.txt")
    ace = run_ace(ace_bin, projections["epub"], workdir)

    failures = []
    if not in_process.get("ok", False):
        failures.append("in-process accessibility checks failed")
    for validator in (verapdf, epubcheck):
        if not validator["available"]:
            if not args.allow_missing_validators:
                failures.append(f"{validator['name']} is required but unavailable: {validator.get('reason')}")
        elif not validator.get("passed"):
            failures.append(f"{validator['name']} reported non-conformance")
    if ace["available"] and not ace.get("passed"):
        failures.append("DAISY ACE reported non-conformance")

    report = {
        "schema": "selagraph-a11y-gate/1",
        "generated_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "document": str(args.document.relative_to(REPO_ROOT))
        if args.document.is_relative_to(REPO_ROOT)
        else str(args.document),
        "in_process_ok": bool(in_process.get("ok", False)),
        "measured_gaps": measured_gaps,
        "in_process": in_process.get("reports", []),
        "validators": {"verapdf": verapdf, "epubcheck": epubcheck, "ace": ace},
        "passed": not failures,
        "failures": failures,
    }
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    else:
        (workdir / "a11y-gate.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(
        "a11y-gate: "
        + ("PASS" if report["passed"] else "FAIL: " + "; ".join(failures))
        + f" (workdir {workdir})"
    )
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
