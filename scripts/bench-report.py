#!/usr/bin/env python3
"""Produce the reproducible performance report of selagraph-rs
(selagraph/selagraph-rs#153).

The report runs the release-build measurement kernel
(`selagraph/examples/bench_report.rs`) in four modes — parse, evaluate,
project and lsp — over the conformance samples and `rice.sel`, measures the
peak resident memory of each mode process, drives the real `selagraph lsp`
binary over JSON-RPC for the language-server request latencies, records the
commit, hardware and toolchain of the run, compares every measurement against
a baseline report with a regression threshold, and optionally merges the
incumbent-toolchain comparison produced by `scripts/bench-incumbent.py`.

It writes three artifacts:

* `benchmarks/report.json` — the machine-readable report (also the baseline
  for the next run);
* `benchmarks/report.md` — the site-ready Markdown report;
* `benchmarks/history.json` — one summary row appended per run.

```sh
cargo build --release -p selagraph --example bench_report
cargo build --release -p selagraph-cli --bin selagraph
python3 scripts/bench-report.py --update-history
python3 scripts/bench-report.py --baseline benchmarks/report.json --enforce
```
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import platform
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from benchutil import command_output, format_bytes, format_ns, run_capture  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent
SCHEMA = "selagraph-benchmark-report/1"
DEFAULT_THRESHOLD = 1.5
DEFAULT_MIN_TIME_NS = 10_000.0
HISTORY_LIMIT = 30
MODES = ("parse", "evaluate", "project", "lsp")


def hardware_metadata():
    cpu_model = platform.processor() or platform.machine()
    for candidate in (
        ["sysctl", "-n", "machdep.cpu.brand_string"],
        ["sysctl", "-n", "hw.model"],
    ):
        value = command_output(candidate)
        if value:
            cpu_model = value
            break
    try:
        with open("/proc/cpuinfo", "r", encoding="utf-8") as handle:
            for line in handle:
                if line.lower().startswith("model name"):
                    cpu_model = line.split(":", 1)[1].strip()
                    break
    except OSError:
        pass
    memory_bytes = None
    if hasattr(os, "sysconf"):
        try:
            page_size = os.sysconf("SC_PAGE_SIZE")
            pages = os.sysconf("SC_PHYS_PAGES")
            if page_size > 0 and pages > 0:
                memory_bytes = int(page_size) * int(pages)
        except (ValueError, OSError):
            pass
    return {
        "system": platform.system(),
        "release": platform.release(),
        "version": platform.version(),
        "machine": platform.machine(),
        "cpu_model": cpu_model,
        "logical_cores": os.cpu_count(),
        "memory_bytes": memory_bytes,
        "runner_os": os.environ.get("RUNNER_OS"),
        "runner_arch": os.environ.get("RUNNER_ARCH"),
        "runner_name": os.environ.get("RUNNER_NAME"),
    }


def toolchain_metadata(selagraph_bin):
    version = None
    if selagraph_bin and Path(selagraph_bin).is_file():
        version = command_output([str(selagraph_bin), "--version"])
    return {
        "rustc": command_output(["rustc", "--version"]),
        "cargo": command_output(["cargo", "--version"]),
        "selagraph": version,
    }


def git_metadata():
    return {
        "commit": command_output(["git", "rev-parse", "HEAD"], cwd=REPO_ROOT)
        or os.environ.get("GITHUB_SHA", "unknown"),
        "commit_date": command_output(["git", "show", "-s", "--format=%cI", "HEAD"], cwd=REPO_ROOT),
        "branch": command_output(["git", "rev-parse", "--abbrev-ref", "HEAD"], cwd=REPO_ROOT)
        or os.environ.get("GITHUB_REF_NAME", ""),
    }


def build(selagraph_bin):
    print("bench-report: building the release bench_report example and CLI", file=sys.stderr)
    for command in (
        ["cargo", "build", "--release", "-p", "selagraph", "--example", "bench_report"],
        ["cargo", "build", "--release", "-p", "selagraph-cli", "--bin", "selagraph"],
    ):
        completed = subprocess.run(command, cwd=REPO_ROOT, check=False)
        if completed.returncode != 0:
            raise SystemExit(f"bench-report: build failed: {' '.join(command)}")
    return selagraph_bin


def run_mode(mode, report_runner, samples_dir, max_iterations, min_ms):
    command = [
        str(report_runner),
        "--mode",
        mode,
        "--max-iterations",
        str(max_iterations),
        "--min-ms",
        str(min_ms),
    ]
    if samples_dir:
        command.extend(["--samples-dir", str(samples_dir)])
    returncode, stdout, stderr, elapsed, peak_rss = run_capture(command, cwd=REPO_ROOT)
    if returncode != 0:
        raise SystemExit(
            f"bench-report: {mode} measurement failed ({returncode}): {stderr.strip()}"
        )
    payload = json.loads(stdout)
    payload["peak_rss_bytes"] = peak_rss
    payload["wall_seconds"] = elapsed
    return payload


def measurement_key(mode, entry):
    if mode == "project":
        return f"project/{entry['document']}/{entry['target']}"
    if mode == "lsp":
        return f"lsp/{entry['document']}/{entry['operation']}"
    return f"{mode}/{entry['document']}"


def collect_measurements(mode_payloads):
    measurements = {}
    for mode in MODES:
        payload = mode_payloads.get(mode)
        if payload is None:
            continue
        for entry in payload.get("results", []):
            key = measurement_key(mode, entry)
            measurements[key] = {
                "mode": mode,
                "document": entry.get("document"),
                "bytes": entry.get("bytes"),
                "iterations": entry.get("iterations"),
                "mean_ns": entry.get("mean_ns"),
                "median_ns": entry.get("median_ns"),
                "min_ns": entry.get("min_ns"),
            }
            if "target" in entry:
                measurements[key]["target"] = entry["target"]
            if "operation" in entry:
                measurements[key]["operation"] = entry["operation"]
            if "error" in entry:
                measurements[key]["error"] = entry["error"]
    return measurements


# --- the LSP JSON-RPC round-trip latency --------------------------------


def read_lsp_message(stream):
    length = 0
    while True:
        line = stream.readline()
        if not line:
            return None
        text = line.decode("utf-8", "replace").strip()
        if not text:
            break
        if text.lower().startswith("content-length:"):
            length = int(text.split(":", 1)[1].strip())
    body = stream.read(length)
    if len(body) < length:
        return None
    return json.loads(body.decode("utf-8", "replace"))


def write_lsp_message(stream, value):
    body = json.dumps(value).encode("utf-8")
    stream.write(b"Content-Length: " + str(len(body)).encode("ascii") + b"\r\n\r\n" + body)
    stream.flush()


def request_lsp(writer, reader, identifier, method, params):
    write_lsp_message(
        writer,
        {"jsonrpc": "2.0", "id": identifier, "method": method, "params": params},
    )
    while True:
        message = read_lsp_message(reader)
        if message is None:
            raise RuntimeError(f"the language server closed before answering {method}")
        if message.get("id") == identifier:
            if "error" in message:
                raise RuntimeError(f"{method} failed: {message['error']}")
            return message.get("result")


def lsp_roundtrip_benchmark(selagraph_bin, samples_dir, iterations):
    """Drive `selagraph lsp` over JSON-RPC and time every new request."""
    if not selagraph_bin or not Path(selagraph_bin).is_file():
        return {"available": False, "reason": "selagraph binary not found", "requests": {}}
    samples = Path(samples_dir) if samples_dir else REPO_ROOT / "testsuite" / "samples"
    document = samples / "templating.sel"
    if not document.is_file():
        candidates = sorted(samples.glob("*.sel")) if samples.is_dir() else []
        if not candidates:
            return {"available": False, "reason": "no sample documents found", "requests": {}}
        document = candidates[0]
    source = document.read_text(encoding="utf-8")
    lines = source.splitlines()
    type_line = next((index for index, line in enumerate(lines) if line.strip().startswith("type:")), 0)
    template_line = next(
        (index for index, line in enumerate(lines) if line.strip().startswith("template ")), 0
    )
    type_value = lines[type_line].split(":", 1)[1].strip() if type_line < len(lines) else ""
    type_character = len(lines[type_line]) - len(type_value) + 1 if type_line < len(lines) else 0
    uri = document.resolve().as_uri()
    requests = [
        ("hover", "textDocument/hover", {"textDocument": {"uri": uri}, "position": {"line": type_line, "character": type_character}}),
        ("definition", "textDocument/definition", {"textDocument": {"uri": uri}, "position": {"line": type_line, "character": type_character}}),
        ("completion", "textDocument/completion", {"textDocument": {"uri": uri}, "position": {"line": type_line, "character": type_character}}),
        ("documentSymbol", "textDocument/documentSymbol", {"textDocument": {"uri": uri}}),
        ("semanticTokens", "textDocument/semanticTokens/full", {"textDocument": {"uri": uri}}),
        ("inlayHint", "textDocument/inlayHint", {"textDocument": {"uri": uri}}),
        ("documentLink", "textDocument/documentLink", {"textDocument": {"uri": uri}}),
        ("references", "textDocument/references", {"textDocument": {"uri": uri}, "position": {"line": template_line, "character": 10}, "context": {"includeDeclaration": True}}),
        ("workspaceSymbol", "workspace/symbol", {"query": "term"}),
    ]
    process = subprocess.Popen(
        [str(selagraph_bin), "lsp"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
    )
    results = {}
    try:
        request_lsp(
            process.stdin,
            process.stdout,
            1,
            "initialize",
            {"rootUri": samples.resolve().as_uri(), "capabilities": {}},
        )
        write_lsp_message(
            process.stdin,
            {
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {
                    "textDocument": {
                        "uri": uri,
                        "languageId": "selagraph",
                        "version": 1,
                        "text": source,
                    }
                },
            },
        )
        # Drain the publishDiagnostics notification of didOpen.
        read_lsp_message(process.stdout)
        for name, method, params in requests:
            timings = []
            for _ in range(max(1, iterations)):
                started = time.perf_counter()
                request_lsp(process.stdin, process.stdout, 2, method, params)
                timings.append((time.perf_counter() - started) * 1e6)
            timings.sort()
            results[name] = {
                "method": method,
                "iterations": len(timings),
                "mean_us": sum(timings) / len(timings),
                "median_us": timings[len(timings) // 2],
                "min_us": timings[0],
            }
        write_lsp_message(
            process.stdin,
            {"jsonrpc": "2.0", "id": 99, "method": "shutdown", "params": None},
        )
        read_lsp_message(process.stdout)
        write_lsp_message(
            process.stdin,
            {"jsonrpc": "2.0", "method": "exit", "params": None},
        )
        process.stdin.close()
    except Exception as error:  # noqa: BLE001 - reported in the report
        process.kill()
        process.wait()
        return {"available": False, "reason": f"{type(error).__name__}: {error}", "requests": {}}
    peak_rss = None
    if hasattr(os, "wait4"):
        try:
            _pid, status, rusage = os.wait4(process.pid, 0)
            process.returncode = os.waitstatus_to_exitcode(status)
            peak_rss = int(rusage.ru_maxrss) * (1 if sys.platform == "darwin" else 1024)
        except ChildProcessError:
            pass
    if process.returncode is None:
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
    return {
        "available": True,
        "document": str(document.relative_to(REPO_ROOT)) if document.is_relative_to(REPO_ROOT) else str(document),
        "peak_rss_bytes": peak_rss,
        "requests": results,
    }


# --- the baseline comparison ----------------------------------------------


def compare(baseline, measurements, threshold, min_time_ns):
    rows = []
    regressions = []
    compared = 0
    for key in sorted(set(baseline) | set(measurements)):
        before = baseline.get(key)
        after = measurements.get(key)
        if before is None:
            rows.append({"key": key, "status": "new", "baseline_ns": None, "current_ns": after.get("mean_ns"), "ratio": None})
            continue
        if after is None:
            rows.append({"key": key, "status": "missing", "baseline_ns": before.get("mean_ns"), "current_ns": None, "ratio": None})
            continue
        before_ns = before.get("mean_ns")
        after_ns = after.get("mean_ns")
        if not before_ns or not after_ns:
            continue
        if before_ns < min_time_ns:
            rows.append({"key": key, "status": "ignored", "baseline_ns": before_ns, "current_ns": after_ns, "ratio": after_ns / before_ns})
            continue
        compared += 1
        ratio = after_ns / before_ns
        if ratio > threshold:
            status = "REGRESSED"
            regressions.append({"key": key, "baseline_ns": before_ns, "current_ns": after_ns, "ratio": ratio})
        elif ratio < 1.0 / threshold:
            status = "faster"
        else:
            status = "ok"
        rows.append({"key": key, "status": status, "baseline_ns": before_ns, "current_ns": after_ns, "ratio": ratio})
    return {
        "threshold": threshold,
        "min_time_ns": min_time_ns,
        "compared": compared,
        "regressions": regressions,
        "rows": rows,
    }


# --- the report writers ----------------------------------------------------


def summary_entry(report):
    measurements = report["measurements"]

    def total(mode):
        values = [
            entry["mean_ns"]
            for key, entry in measurements.items()
            if entry["mode"] == mode and entry.get("mean_ns") is not None and "error" not in entry
        ]
        return round(sum(values) / 1e6, 3) if values else None

    return {
        "generated_at": report["generated_at"],
        "commit": report["commit"]["commit"],
        "branch": report["commit"]["branch"],
        "cpu_model": report["hardware"]["cpu_model"],
        "os": report["hardware"]["system"],
        "parse_mean_total_ms": total("parse"),
        "evaluate_mean_total_ms": total("evaluate"),
        "project_mean_total_ms": total("project"),
        "lsp_mean_total_ms": total("lsp"),
        "peak_rss_bytes": {
            mode: payload.get("peak_rss_bytes")
            for mode, payload in report.get("memory", {}).items()
        },
    }


def write_markdown(report, path):
    lines = []
    lines.append("# Selagraph performance report")
    lines.append("")
    lines.append(f"Generated at {report['generated_at']} from commit `{report['commit']['commit']}` (branch `{report['commit']['branch']}`).")
    lines.append("")
    lines.append("## Hardware and toolchain")
    lines.append("")
    lines.append("| Item | Value |")
    lines.append("|---|---|")
    for label, value in (
        ("CPU", report["hardware"]["cpu_model"]),
        ("Logical cores", report["hardware"]["logical_cores"]),
        ("Memory", format_bytes(report["hardware"]["memory_bytes"])),
        ("System", f"{report['hardware']['system']} {report['hardware']['release']} ({report['hardware']['machine']})"),
        ("Runner", report["hardware"].get("runner_name") or "local"),
        ("rustc", report["toolchain"]["rustc"]),
        ("cargo", report["toolchain"]["cargo"]),
        ("selagraph", report["toolchain"].get("selagraph") or "-"),
    ):
        lines.append(f"| {label} | {value} |")
    lines.append("")
    lines.append("## Methodology")
    lines.append("")
    lines.append(
        "Measurements come from the release build of the "
        "`selagraph/examples/bench_report.rs` kernel, one process per mode. "
        "Each operation warms up once and then runs until at least "
        f"{report['methodology']['min_ms']} ms of samples (or "
        f"{report['methodology']['max_iterations']} iterations) are collected; "
        "the report gives the mean, median and minimum nanoseconds of one "
        "operation over the 21 syntax-v2 samples and the reference document "
        "`rice.sel` (22 documents). Peak memory is the maximum resident set "
        "size (`ru_maxrss`) of the mode process, recorded by the driver. "
        "The LSP request latencies are measured over JSON-RPC against the real "
        "`selagraph lsp` process with the `templating.sel` sample open. "
        "Reproduce the baseline comparison with "
        "`python3 scripts/bench-report.py --baseline benchmarks/report.json "
        f"--threshold {report['methodology']['threshold']} --enforce`."
    )
    lines.append("")
    lines.append(
        "The regression threshold is "
        f"`{report['methodology']['threshold']}x` on the mean of a measurement "
        f"whose baseline mean is at least {format_ns(report['methodology']['min_time_ns'])}; "
        "measurements under that floor are noise on shared runners and are "
        "ignored."
    )
    lines.append("")
    lines.append("## Memory")
    lines.append("")
    lines.append("| Mode | Peak RSS | Wall time |")
    lines.append("|---|---|---|")
    for mode in MODES:
        payload = report.get("memory", {}).get(mode)
        if payload is None:
            continue
        lines.append(
            f"| {mode} | {format_bytes(payload.get('peak_rss_bytes'))} | "
            f"{payload.get('wall_seconds', 0.0):.2f} s |"
        )
    lsp_rpc = report.get("lsp_rpc", {})
    if lsp_rpc.get("available"):
        lines.append(
            f"| lsp-rpc | {format_bytes(lsp_rpc.get('peak_rss_bytes'))} | - |"
        )
    lines.append("")
    for mode, title in (
        ("parse", "Parse"),
        ("evaluate", "Evaluate"),
        ("project", "Project"),
        ("lsp", "Language server (format and diagnose)"),
    ):
        rows = [
            (key, entry)
            for key, entry in report["measurements"].items()
            if entry["mode"] == mode
        ]
        if not rows:
            continue
        lines.append(f"## {title}")
        lines.append("")
        if mode == "project":
            lines.append("| Document | Target | Bytes | Iterations | Mean | Median | Min |")
            lines.append("|---|---|---:|---:|---:|---:|---:|")
            for key, entry in sorted(rows):
                lines.append(
                    f"| {entry['document']} | {entry.get('target', '')} | "
                    f"{entry.get('bytes') or '-'} | {entry.get('iterations', '-')} | "
                    f"{format_ns(entry.get('mean_ns'))} | {format_ns(entry.get('median_ns'))} | "
                    f"{format_ns(entry.get('min_ns'))} |"
                )
        elif mode == "lsp":
            lines.append("| Document | Operation | Bytes | Iterations | Mean | Median | Min |")
            lines.append("|---|---|---:|---:|---:|---:|---:|")
            for key, entry in sorted(rows):
                lines.append(
                    f"| {entry['document']} | {entry.get('operation', '')} | "
                    f"{entry.get('bytes', '-')} | {entry.get('iterations', '-')} | "
                    f"{format_ns(entry.get('mean_ns'))} | {format_ns(entry.get('median_ns'))} | "
                    f"{format_ns(entry.get('min_ns'))} |"
                )
        else:
            lines.append("| Document | Bytes | Iterations | Mean | Median | Min |")
            lines.append("|---|---:|---:|---:|---:|---:|")
            for key, entry in sorted(rows):
                lines.append(
                    f"| {entry['document']} | {entry.get('bytes', '-')} | "
                    f"{entry.get('iterations', '-')} | {format_ns(entry.get('mean_ns'))} | "
                    f"{format_ns(entry.get('median_ns'))} | {format_ns(entry.get('min_ns'))} |"
                )
        lines.append("")
    if lsp_rpc.get("available"):
        lines.append("## Language server request round-trips")
        lines.append("")
        lines.append(f"Document: `{lsp_rpc.get('document', '')}`")
        lines.append("")
        lines.append("| Request | Method | Iterations | Mean | Median | Min |")
        lines.append("|---|---|---:|---:|---:|---:|")
        for name, entry in sorted(lsp_rpc.get("requests", {}).items()):
            lines.append(
                f"| {name} | `{entry['method']}` | {entry['iterations']} | "
                f"{entry['mean_us']:.1f} us | {entry['median_us']:.1f} us | "
                f"{entry['min_us']:.1f} us |"
            )
        lines.append("")
    comparison = report.get("comparison")
    if comparison:
        lines.append("## Baseline comparison")
        lines.append("")
        lines.append(
            f"Threshold `{comparison['threshold']}x`; {comparison['compared']} measurements "
            f"compared; {len(comparison['regressions'])} regression(s)."
        )
        lines.append("")
        if comparison["regressions"]:
            lines.append("| Benchmark | Baseline | Current | Ratio |")
            lines.append("|---|---:|---:|---:|")
            for regression in comparison["regressions"]:
                lines.append(
                    f"| {regression['key']} | {format_ns(regression['baseline_ns'])} | "
                    f"{format_ns(regression['current_ns'])} | {regression['ratio']:.2f}x |"
                )
            lines.append("")
        changed = [
            row
            for row in comparison["rows"]
            if row["status"] in ("faster", "REGRESSED")
        ]
        if changed:
            lines.append("| Status | Benchmark | Baseline | Current | Ratio |")
            lines.append("|---|---|---:|---:|---:|")
            for row in changed:
                lines.append(
                    f"| {row['status']} | {row['key']} | {format_ns(row['baseline_ns'])} | "
                    f"{format_ns(row['current_ns'])} | {row['ratio']:.2f}x |"
                )
            lines.append("")
    incumbent = report.get("incumbent")
    if incumbent:
        lines.append("## Incumbent toolchain comparison")
        lines.append("")
        lines.append(incumbent.get("methodology", ""))
        lines.append("")
        lines.append("| Toolchain | Operation | Iterations | Mean | Median | Min | Peak RSS |")
        lines.append("|---|---|---:|---:|---:|---:|---:|")
        for tool in incumbent.get("toolchains", []):
            for operation in tool.get("operations", []):
                lines.append(
                    f"| {tool['name']} {tool.get('version', '')} | {operation['name']} | "
                    f"{operation.get('iterations', '-')} | "
                    f"{operation.get('mean_ms', 0):.2f} ms | "
                    f"{operation.get('median_ms', 0):.2f} ms | "
                    f"{operation.get('min_ms', 0):.2f} ms | "
                    f"{format_bytes(operation.get('peak_rss_bytes'))} |"
                )
        lines.append("")
    history = report.get("history") or []
    if history:
        lines.append("## History")
        lines.append("")
        lines.append("| Generated at | Commit | CPU | Parse total | Project total | Peak RSS (parse) |")
        lines.append("|---|---|---|---:|---:|---:|")
        for entry in history[-HISTORY_LIMIT:]:
            lines.append(
                f"| {entry['generated_at']} | `{str(entry.get('commit', ''))[:12]}` | "
                f"{entry.get('cpu_model', '')} | "
                f"{entry.get('parse_mean_total_ms', '-')} ms | "
                f"{entry.get('project_mean_total_ms', '-')} ms | "
                f"{format_bytes((entry.get('peak_rss_bytes') or {}).get('parse'))} |"
            )
        lines.append("")
    Path(path).write_text("\n".join(lines) + "\n", encoding="utf-8")


def parse_modes(value):
    modes = [mode.strip() for mode in value.split(",") if mode.strip()]
    unknown = [mode for mode in modes if mode not in MODES and mode != "lsp-rpc"]
    if unknown:
        raise SystemExit(f"bench-report: unknown mode(s): {', '.join(unknown)}")
    return modes


def main():
    parser = argparse.ArgumentParser(
        description="Produce the reproducible Selagraph performance report.",
    )
    parser.add_argument("--report-runner", type=Path, default=None, help="path to the bench_report example binary")
    parser.add_argument("--selagraph-bin", type=Path, default=None, help="path to the selagraph CLI binary")
    parser.add_argument("--samples-dir", type=Path, default=None, help="sample corpus directory")
    parser.add_argument("--modes", default=",".join(MODES + ("lsp-rpc",)))
    parser.add_argument("--max-iterations", type=int, default=50)
    parser.add_argument("--min-ms", type=int, default=25)
    parser.add_argument("--lsp-iterations", type=int, default=5)
    parser.add_argument("--build", action="store_true", help="build the release binaries first")
    parser.add_argument("--baseline", type=Path, default=None, help="baseline report.json to compare against")
    parser.add_argument("--threshold", type=float, default=DEFAULT_THRESHOLD)
    parser.add_argument("--min-time-ms", type=float, default=DEFAULT_MIN_TIME_NS / 1e6)
    parser.add_argument("--enforce", action="store_true", help="exit 1 when a regression exceeds the threshold")
    parser.add_argument("--incumbent", type=Path, default=None, help="incumbent comparison JSON")
    parser.add_argument("--history", type=Path, default=REPO_ROOT / "benchmarks" / "history.json")
    parser.add_argument("--update-history", action="store_true")
    parser.add_argument("--out-json", type=Path, default=REPO_ROOT / "benchmarks" / "report.json")
    parser.add_argument("--out-md", type=Path, default=REPO_ROOT / "benchmarks" / "report.md")
    parser.add_argument("--label", default="")
    args = parser.parse_args()

    report_runner = args.report_runner or REPO_ROOT / "target" / "release" / "examples" / "bench_report"
    selagraph_bin = args.selagraph_bin or REPO_ROOT / "target" / "release" / "selagraph"
    if args.build:
        build(selagraph_bin)
    if not Path(report_runner).is_file():
        raise SystemExit(
            f"bench-report: {report_runner} not found; run "
            "`cargo build --release -p selagraph --example bench_report` or pass --build"
        )
    modes = parse_modes(args.modes)
    mode_payloads = {}
    memory = {}
    for mode in MODES:
        if mode not in modes:
            continue
        payload = run_mode(mode, report_runner, args.samples_dir, args.max_iterations, args.min_ms)
        mode_payloads[mode] = payload
        memory[mode] = {
            "peak_rss_bytes": payload.get("peak_rss_bytes"),
            "wall_seconds": payload.get("wall_seconds"),
        }
        errors = [entry["document"] for entry in payload.get("results", []) if "error" in entry]
        print(
            f"bench-report: {mode}: {len(payload.get('results', []))} measurements, "
            f"{len(errors)} with diagnostics, peak RSS {format_bytes(payload.get('peak_rss_bytes'))}",
            file=sys.stderr,
        )
    measurements = collect_measurements(mode_payloads)
    lsp_rpc = {"available": False, "requests": {}}
    if "lsp-rpc" in modes:
        lsp_rpc = lsp_roundtrip_benchmark(selagraph_bin, args.samples_dir, args.lsp_iterations)
        if lsp_rpc.get("available"):
            for name, entry in lsp_rpc["requests"].items():
                measurements[f"lsp_rpc/{name}"] = {
                    "mode": "lsp_rpc",
                    "document": lsp_rpc.get("document"),
                    "mean_ns": entry["mean_us"] * 1000.0,
                    "median_ns": entry["median_us"] * 1000.0,
                    "min_ns": entry["min_us"] * 1000.0,
                    "iterations": entry["iterations"],
                }
            memory["lsp_rpc"] = {
                "peak_rss_bytes": lsp_rpc.get("peak_rss_bytes"),
                "wall_seconds": None,
            }
    else:
        memory.pop("lsp_rpc", None)

    baseline = None
    comparison = None
    if args.baseline is not None:
        if not args.baseline.is_file():
            raise SystemExit(f"bench-report: baseline {args.baseline} does not exist")
        baseline_payload = json.loads(args.baseline.read_text(encoding="utf-8"))
        baseline = baseline_payload.get("measurements", {})
        comparison = compare(baseline, measurements, args.threshold, args.min_time_ms * 1e6)
        comparison["baseline"] = str(args.baseline)
        print(
            f"bench-report: compared {comparison['compared']} measurements against "
            f"{args.baseline} (threshold {args.threshold}x): "
            f"{len(comparison['regressions'])} regression(s)",
            file=sys.stderr,
        )

    incumbent = None
    if args.incumbent is not None and args.incumbent.is_file():
        incumbent = json.loads(args.incumbent.read_text(encoding="utf-8"))

    generated_at = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0).isoformat()
    report = {
        "schema": SCHEMA,
        "generated_at": generated_at,
        "label": args.label,
        "commit": git_metadata(),
        "hardware": hardware_metadata(),
        "toolchain": toolchain_metadata(selagraph_bin),
        "methodology": {
            "runner": "selagraph/examples/bench_report.rs (release)",
            "max_iterations": args.max_iterations,
            "min_ms": args.min_ms,
            "lsp_iterations": args.lsp_iterations,
            "threshold": args.threshold,
            "min_time_ns": args.min_time_ms * 1e6,
            "memory_metric": "peak resident set size (ru_maxrss) of the mode process",
            "sample_corpus": "21 syntax-v2 samples + rice.sel",
        },
        "memory": memory,
        "measurements": measurements,
        "lsp_rpc": lsp_rpc,
        "comparison": comparison,
        "incumbent": incumbent,
    }
    history_path = args.history
    history = []
    if history_path.is_file():
        try:
            history = json.loads(history_path.read_text(encoding="utf-8"))
            if not isinstance(history, list):
                history = []
        except (OSError, ValueError):
            history = []
    entry = summary_entry(report)
    if args.update_history:
        history.append(entry)
        history = history[-HISTORY_LIMIT:]
        history_path.parent.mkdir(parents=True, exist_ok=True)
        history_path.write_text(json.dumps(history, indent=2) + "\n", encoding="utf-8")
    report["history"] = history

    args.out_json.parent.mkdir(parents=True, exist_ok=True)
    args.out_json.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    args.out_md.parent.mkdir(parents=True, exist_ok=True)
    write_markdown(report, args.out_md)
    print(f"bench-report: wrote {args.out_json} and {args.out_md}", file=sys.stderr)
    if comparison and comparison["regressions"] and args.enforce:
        for regression in comparison["regressions"]:
            print(
                f"bench-report: regression {regression['key']}: "
                f"{format_ns(regression['baseline_ns'])} -> {format_ns(regression['current_ns'])} "
                f"({regression['ratio']:.2f}x > {args.threshold}x)",
                file=sys.stderr,
            )
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
