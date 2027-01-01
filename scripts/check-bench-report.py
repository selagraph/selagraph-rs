#!/usr/bin/env python3
"""Check that the published benchmark report is complete and up to date with
the latest release (selagraph/selagraph-rs#184).

Validates the committed artifacts under `benchmarks/`:

* `report.json` — schema `selagraph-benchmark-report/1`, the commit, the
  hardware, the toolchain, the methodology, the `rice.sel` parse and
  evaluate numbers, the project measurements and the LSP round-trips;
* `report.md` — the site-ready report naming the commit, hardware,
  methodology and the `rice.sel` numbers, with the incumbent comparison and
  the history table;
* `history.json` — a non-empty trend whose latest row matches the report's
  commit and generated time;
* `incumbent.json` — the comparison records Selagraph, Asciidoctor and
  Metanorma (available or with an explicit reason);
* the report's Selagraph version matches the release version (`--release`,
  else the workspace version of `Cargo.toml`, else the latest
  `selagraph-v*` git tag).

```sh
python3 scripts/check-bench-report.py
python3 scripts/check-bench-report.py --release 0.0.21
```
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
SCHEMA = "selagraph-benchmark-report/1"


def workspace_version(root):
    text = (root / "Cargo.toml").read_text(encoding="utf-8")
    in_package = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped == "[workspace.package]":
            in_package = True
            continue
        if in_package and stripped.startswith("["):
            break
        if in_package:
            match = re.match(r'version\s*=\s*"([^"]+)"', stripped)
            if match:
                return match.group(1)
    return None


def latest_git_tag(root):
    completed = subprocess.run(
        ["git", "tag", "--list", "selagraph-v*", "--sort=-v:refname"],
        cwd=root,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if completed.returncode != 0:
        return None
    tags = [line.strip() for line in completed.stdout.decode().splitlines() if line.strip()]
    if not tags:
        return None
    return tags[0].removeprefix("selagraph-v")


def version_from_toolchain(report):
    text = ((report.get("toolchain") or {}).get("selagraph") or "").strip()
    if not text:
        return None
    match = re.search(r"(\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?)", text)
    return match.group(1) if match else None


def check(root, release=None, json_out=None):
    errors = []
    warnings = []
    benchmarks = root / "benchmarks"
    report_json = benchmarks / "report.json"
    report_md = benchmarks / "report.md"
    history_json = benchmarks / "history.json"
    incumbent_json = benchmarks / "incumbent.json"
    for path in (report_json, report_md, history_json, incumbent_json):
        if not path.is_file():
            errors.append(f"missing published artifact {path.relative_to(root)}")
    if errors:
        return errors, warnings, None

    try:
        report = json.loads(report_json.read_text(encoding="utf-8"))
    except ValueError as error:
        return [f"benchmarks/report.json does not parse: {error}"], warnings, None
    if report.get("schema") != SCHEMA:
        errors.append(f"report.json schema is {report.get('schema')!r}, expected {SCHEMA!r}")
    commit = report.get("commit") or {}
    if not commit.get("commit") or commit.get("commit") == "unknown":
        errors.append("report.json carries no commit")
    hardware = report.get("hardware") or {}
    for field in ("cpu_model", "machine", "system"):
        if not hardware.get(field):
            errors.append(f"report.json hardware.{field} is empty")
    if hardware.get("logical_cores") is None:
        errors.append("report.json hardware.logical_cores is missing")
    toolchain = report.get("toolchain") or {}
    for field in ("rustc", "cargo", "selagraph"):
        if not toolchain.get(field):
            errors.append(f"report.json toolchain.{field} is empty")
    methodology = report.get("methodology") or {}
    for field in ("runner", "max_iterations", "min_ms", "lsp_iterations", "sample_corpus"):
        if methodology.get(field) in (None, "", [], {}):
            errors.append(f"report.json methodology.{field} is missing")
    measurements = report.get("measurements") or {}
    for key in ("parse/rice", "evaluate/rice"):
        entry = measurements.get(key)
        if not entry:
            errors.append(f"report.json misses the rice.sel measurement `{key}`")
        elif entry.get("mean_ns") is None:
            errors.append(f"report.json `{key}` has no mean_ns")
    if not any(key.startswith("project/") for key in measurements):
        errors.append("report.json carries no project measurements")
    if "rice.sel" not in (methodology.get("sample_corpus") or ""):
        errors.append("report.json methodology.sample_corpus does not name rice.sel")
    lsp_rpc = report.get("lsp_rpc") or {}
    if not lsp_rpc.get("available") or not lsp_rpc.get("requests"):
        errors.append("report.json carries no LSP JSON-RPC round-trip measurements")

    # The Markdown report is the site-ready rendering of the same run.
    markdown = report_md.read_text(encoding="utf-8")
    short_commit = str(commit.get("commit", ""))[:12]
    for needle in ("## Methodology", "rice.sel", "Hardware", "Incumbent toolchain comparison", short_commit):
        if needle not in markdown:
            errors.append(f"benchmarks/report.md misses `{needle}`")
    if "Metanorma" not in markdown and "metanorma" not in markdown:
        errors.append("benchmarks/report.md has no Metanorma comparison section")

    try:
        history = json.loads(history_json.read_text(encoding="utf-8"))
    except ValueError as error:
        errors.append(f"benchmarks/history.json does not parse: {error}")
        history = []
    if not isinstance(history, list) or not history:
        errors.append("benchmarks/history.json is empty")
    else:
        latest = history[-1]
        if latest.get("commit") != commit.get("commit"):
            errors.append(
                "benchmarks/history.json's latest row commit "
                f"{latest.get('commit')!r} does not match report.json commit {commit.get('commit')!r}"
            )
        if latest.get("generated_at") != report.get("generated_at"):
            warnings.append(
                "history.json latest generated_at differs from report.json generated_at "
                "(the report may have been regenerated without --update-history)"
            )
        if len(history) < 1:
            errors.append("history has no run rows")

    try:
        incumbent = json.loads(incumbent_json.read_text(encoding="utf-8"))
    except ValueError as error:
        errors.append(f"benchmarks/incumbent.json does not parse: {error}")
        incumbent = {}
    if incumbent.get("schema") != "selagraph-incumbent-comparison/1":
        errors.append("benchmarks/incumbent.json has no incumbent schema")
    names = {tool.get("name") for tool in incumbent.get("toolchains", [])}
    for tool in ("selagraph", "asciidoctor", "metanorma"):
        if tool not in names:
            errors.append(f"benchmarks/incumbent.json misses the `{tool}` toolchain record")
    for tool in incumbent.get("toolchains", []):
        if tool.get("name") != "metanorma":
            continue
        if tool.get("available") is False:
            reason = tool.get("reason") or ""
            if not reason:
                errors.append(
                    "benchmarks/incumbent.json records Metanorma as unavailable without a reason "
                    "(CI enables it; regenerate with metanorma on PATH)"
                )
            elif reason == "skipped":
                warnings.append(
                    "benchmarks/incumbent.json was generated with --skip-metanorma; "
                    "the CI benchmark workflow runs Metanorma"
                )
    if incumbent.get("asciidoc_generated_by_selagraph") is not True:
        errors.append("benchmarks/incumbent.json was not produced from the engine's AsciiDoc")

    # Up-to-date with the latest release.
    expected = release or workspace_version(root) or latest_git_tag(root)
    actual = version_from_toolchain(report)
    if expected and actual and actual != expected:
        released = subprocess.run(
            ["git", "tag", "--list", f"selagraph-v{actual}"],
            cwd=root,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            check=False,
        )
        is_released = bool(released.stdout.decode().strip())
        if release is None and is_released and latest_git_tag(root) == actual:
            warnings.append(
                f"benchmarks/report.json records the last released Selagraph {actual}; "
                f"the workspace is {expected} (regenerate the benchmark report after release)"
            )
        else:
            errors.append(
                f"benchmarks/report.json records Selagraph {actual}, but the latest release/workspace is {expected}"
            )
    elif expected and not actual:
        errors.append("benchmarks/report.json toolchain.selagraph carries no version")

    summary = {
        "report": str(report_json.relative_to(root)),
        "commit": commit.get("commit"),
        "generated_at": report.get("generated_at"),
        "release": expected,
        "selagraph_version": actual,
        "history_runs": len(history) if isinstance(history, list) else 0,
        "rice_measurements": [key for key in sorted(measurements) if "/rice" in key],
        "metanorma_available": next(
            (
                bool(tool.get("available"))
                for tool in incumbent.get("toolchains", [])
                if tool.get("name") == "metanorma"
            ),
            False,
        ),
    }
    if json_out:
        json_out.parent.mkdir(parents=True, exist_ok=True)
        json_out.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    return errors, warnings, summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    parser.add_argument("--release", default=None, help="expected release version (default: workspace / latest tag)")
    parser.add_argument("--out", type=Path, default=None, help="write the summary JSON")
    args = parser.parse_args()
    errors, warnings, summary = check(args.root.resolve(), args.release, args.out)
    for warning in warnings:
        print(f"check-bench-report: warning: {warning}", file=sys.stderr)
    if errors:
        for error in errors:
            print(f"check-bench-report: {error}", file=sys.stderr)
        print(f"check-bench-report: {len(errors)} problem(s)", file=sys.stderr)
        return 1
    print(
        "check-bench-report: OK — report for commit "
        f"{str(summary['commit'])[:12]} (selagraph {summary['selagraph_version']}), "
        f"{summary['history_runs']} history run(s), Metanorma available="
        f"{summary['metanorma_available']}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
