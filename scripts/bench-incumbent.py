#!/usr/bin/env python3
"""Compare Selagraph with an incumbent toolchain on the same ISO-style
document (selagraph/selagraph-rs#153).

The comparison runs the release `selagraph` CLI over the reference document
`testsuite/samples/rice.sel` and an incumbent renderer over the equivalent
AsciiDoc document, measuring wall-clock time and the peak resident set size of
each command (whole process, including startup, so the numbers are
end-to-end).

The AsciiDoc document is produced from the Selagraph source with the engine's
own `selagraph convert <file> --to asciidoc --out <path>` unless `--adoc`
names an existing file. The incumbent renderers are:

* Asciidoctor (`asciidoctor -b html5 -o /dev/null <adoc>`), when `asciidoctor`
  is on PATH;
* Metanorma (`metanorma compile -t iso -x html <adoc>`), when `metanorma` is
  on PATH and `--skip-metanorma` is not passed.

A toolchain that is missing or fails is recorded as unavailable; the script
still writes the comparison of everything that ran.

```sh
python3 scripts/bench-incumbent.py --iterations 5 --out benchmarks/incumbent.json
```
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from benchutil import command_output, run_capture, which  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent
METHODOLOGY = (
    "Each toolchain is measured end-to-end: the process is spawned for every "
    "iteration and its wall-clock time and peak resident set size "
    "(`ru_maxrss`) are recorded. Selagraph runs its release CLI over "
    "`testsuite/samples/rice.sel` (the ISO-style reference document); the "
    "incumbents render the equivalent AsciiDoc produced by `selagraph convert "
    "--to asciidoc`. Asciidoctor runs `-b html5 -o /dev/null`; Metanorma runs "
    "`compile -t iso -x html` when available. The comparison measures the "
    "whole command, so startup time is included for both sides."
)


def measure_command(name, command, iterations, timeout=600):
    timings = []
    peak = None
    failure = None
    for _ in range(max(1, iterations)):
        returncode, _stdout, stderr, elapsed, peak_rss = run_capture(
            command, cwd=REPO_ROOT, timeout=timeout
        )
        if returncode != 0:
            failure = stderr.strip().splitlines()
            failure = failure[-1] if failure else f"exit code {returncode}"
            break
        timings.append(elapsed * 1000.0)
        if peak_rss is not None:
            peak = max(peak or 0, peak_rss)
    if failure is not None or not timings:
        return {
            "name": name,
            "available": False,
            "reason": failure or "no measurement",
            "command": command,
        }
    timings.sort()
    return {
        "name": name,
        "available": True,
        "iterations": len(timings),
        "mean_ms": sum(timings) / len(timings),
        "median_ms": timings[len(timings) // 2],
        "min_ms": timings[0],
        "max_ms": timings[-1],
        "peak_rss_bytes": peak,
        "command": command,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sel", type=Path, default=REPO_ROOT / "testsuite" / "samples" / "rice.sel")
    parser.add_argument("--adoc", type=Path, default=None, help="existing AsciiDoc equivalent; generated when omitted")
    parser.add_argument("--selagraph-bin", type=Path, default=REPO_ROOT / "target" / "release" / "selagraph")
    parser.add_argument("--iterations", type=int, default=5)
    parser.add_argument("--asciidoctor-bin", default="asciidoctor")
    parser.add_argument("--metanorma-bin", default="metanorma")
    parser.add_argument("--skip-metanorma", action="store_true")
    parser.add_argument("--out", type=Path, default=REPO_ROOT / "benchmarks" / "incumbent.json")
    args = parser.parse_args()

    selagraph_bin = args.selagraph_bin
    if not selagraph_bin.is_file():
        raise SystemExit(
            f"bench-incumbent: {selagraph_bin} not found; run "
            "`cargo build --release -p selagraph-cli --bin selagraph` or pass --selagraph-bin"
        )
    sel = args.sel
    if not sel.is_file():
        raise SystemExit(f"bench-incumbent: {sel} does not exist")
    workdir = Path(tempfile.mkdtemp(prefix="selagraph-incumbent-"))
    adoc = args.adoc
    generated_adoc = False
    if adoc is None:
        adoc = workdir / "rice.adoc"
        returncode, _stdout, stderr, _elapsed, _peak = run_capture(
            [str(selagraph_bin), "convert", str(sel), "--to", "asciidoc", "--out", str(adoc)],
            cwd=REPO_ROOT,
        )
        if returncode != 0 or not adoc.is_file():
            raise SystemExit(
                "bench-incumbent: `selagraph convert --to asciidoc` failed: "
                + stderr.strip()
            )
        generated_adoc = True
    if not adoc.is_file():
        raise SystemExit(f"bench-incumbent: {adoc} does not exist")

    toolchains = []
    selagraph_operations = []
    for name, extra in (
        ("parse", ["parse", str(sel)]),
        ("evaluate", ["evaluate", str(sel)]),
        ("project-html", ["project", str(sel), "--target", "html"]),
    ):
        selagraph_operations.append(
            measure_command(name, [str(selagraph_bin)] + extra, args.iterations)
        )
    toolchains.append(
        {
            "name": "selagraph",
            "version": command_output([str(selagraph_bin), "--version"]),
            "operations": selagraph_operations,
        }
    )

    asciidoctor = args.asciidoctor_bin
    resolved = which(asciidoctor)
    if resolved:
        operation = measure_command(
            "html5",
            [resolved, "-b", "html5", "-o", os.devnull, str(adoc)],
            args.iterations,
        )
        toolchains.append(
            {
                "name": "asciidoctor",
                "version": command_output([resolved, "--version"]).splitlines()[0]
                if command_output([resolved, "--version"])
                else "unknown",
                "available": operation.get("available", False),
                "reason": operation.get("reason"),
                "operations": [operation],
            }
        )
    else:
        toolchains.append(
            {
                "name": "asciidoctor",
                "available": False,
                "reason": "asciidoctor not found on PATH",
                "operations": [],
            }
        )

    if not args.skip_metanorma and which(args.metanorma_bin):
        operation = measure_command(
            "iso-html",
            [which(args.metanorma_bin), "compile", "-t", "iso", "-x", "html", str(adoc)],
            args.iterations,
            timeout=1800,
        )
        toolchains.append(
            {
                "name": "metanorma",
                "version": command_output([which(args.metanorma_bin), "--version"], timeout=120),
                "available": operation.get("available", False),
                "reason": operation.get("reason"),
                "operations": [operation],
            }
        )
    else:
        toolchains.append(
            {
                "name": "metanorma",
                "available": False,
                "reason": "metanorma not found on PATH" if not args.skip_metanorma else "skipped",
                "operations": [],
            }
        )

    result = {
        "schema": "selagraph-incumbent-comparison/1",
        "generated_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "document": str(sel.relative_to(REPO_ROOT)) if sel.is_relative_to(REPO_ROOT) else str(sel),
        "sizes": {
            "sel_bytes": sel.stat().st_size,
            "adoc_bytes": adoc.stat().st_size,
        },
        "asciidoc_generated_by_selagraph": generated_adoc,
        "methodology": METHODOLOGY,
        "toolchains": toolchains,
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(f"bench-incumbent: wrote {args.out}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
