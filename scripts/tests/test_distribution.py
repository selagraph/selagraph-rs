#!/usr/bin/env python3
"""Tests of the distribution and benchmark tooling (selagraph/selagraph-rs#154,
#153): the Homebrew formula generator, the benchmark baseline comparison, the
workflow validator and the formula in the repository."""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent


def load_script(name):
    path = REPO_ROOT / "scripts" / name
    spec = importlib.util.spec_from_file_location(name.replace("-", "_").replace(".py", ""), path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class HomebrewFormulaTests(unittest.TestCase):
    def test_generator_renders_every_platform(self):
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            checksums = work / "SHA256SUMS"
            targets = [
                "aarch64-apple-darwin",
                "x86_64-apple-darwin",
                "aarch64-unknown-linux-gnu",
                "x86_64-unknown-linux-gnu",
            ]
            lines = []
            for index, target in enumerate(targets):
                lines.append(f"{'%064x' % (index + 1)}  selagraph-{target}.tar.gz")
            checksums.write_text("\n".join(lines) + "\n", encoding="utf-8")
            out = work / "selagraph.rb"
            completed = subprocess.run(
                [
                    sys.executable,
                    str(REPO_ROOT / "scripts" / "update-homebrew-formula.py"),
                    "--version",
                    "9.9.9",
                    "--checksums",
                    str(checksums),
                    "--out",
                    str(out),
                ],
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                check=False,
            )
            self.assertEqual(completed.returncode, 0, completed.stderr.decode())
            formula = out.read_text(encoding="utf-8")
            self.assertIn("class Selagraph < Formula", formula)
            self.assertIn('version "9.9.9"', formula)
            for index, target in enumerate(targets):
                self.assertIn(
                    f"https://github.com/selagraph/selagraph-rs/releases/download/"
                    f"selagraph-cli-v9.9.9/selagraph-{target}.tar.gz",
                    formula,
                )
                self.assertIn("%064x" % (index + 1), formula)
            self.assertIn('bin.install "selagraph"', formula)
            if subprocess.run(["sh", "-c", "command -v ruby"], check=False).returncode == 0:
                checked = subprocess.run(["ruby", "-c", str(out)], check=False, stdout=subprocess.PIPE)
                self.assertEqual(checked.returncode, 0, checked.stdout.decode())

    def test_generator_requires_every_digest(self):
        with tempfile.TemporaryDirectory() as temp:
            checksums = Path(temp) / "SHA256SUMS"
            checksums.write_text("%064x  selagraph-x86_64-apple-darwin.tar.gz\n" % 1, encoding="utf-8")
            completed = subprocess.run(
                [
                    sys.executable,
                    str(REPO_ROOT / "scripts" / "update-homebrew-formula.py"),
                    "--version",
                    "0.0.1",
                    "--checksums",
                    str(checksums),
                    "--out",
                    str(Path(temp) / "formula.rb"),
                ],
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                check=False,
            )
            self.assertNotEqual(completed.returncode, 0)
            self.assertIn("missing sha256", completed.stderr.decode())

    def test_repository_formula_is_valid_ruby(self):
        formula = REPO_ROOT / "packaging" / "homebrew" / "Formula" / "selagraph.rb"
        self.assertTrue(formula.is_file())
        text = formula.read_text(encoding="utf-8")
        self.assertIn("class Selagraph < Formula", text)
        self.assertIn("bin.install", text)
        if subprocess.run(["sh", "-c", "command -v ruby"], check=False).returncode == 0:
            checked = subprocess.run(["ruby", "-c", str(formula)], check=False, stdout=subprocess.PIPE)
            self.assertEqual(checked.returncode, 0, checked.stdout.decode())


class BenchmarkReportTests(unittest.TestCase):
    def test_compare_enforces_the_threshold_and_min_time(self):
        module = load_script("bench-report.py")
        baseline = {
            "parse/a": {"mean_ns": 1_000_000.0},
            "parse/b": {"mean_ns": 1_000_000.0},
            "parse/tiny": {"mean_ns": 10.0},
        }
        current = {
            "parse/a": {"mean_ns": 1_100_000.0},
            "parse/b": {"mean_ns": 3_000_000.0},
            "parse/tiny": {"mean_ns": 1000.0},
            "parse/new": {"mean_ns": 500_000.0},
        }
        comparison = module.compare(baseline, current, 1.5, 50_000.0)
        statuses = {row["key"]: row["status"] for row in comparison["rows"]}
        self.assertEqual(statuses["parse/a"], "ok")
        self.assertEqual(statuses["parse/b"], "REGRESSED")
        self.assertEqual(statuses["parse/tiny"], "ignored")
        self.assertEqual(statuses["parse/new"], "new")
        self.assertEqual(len(comparison["regressions"]), 1)
        self.assertEqual(comparison["regressions"][0]["key"], "parse/b")

    def test_measurement_keys_cover_all_modes(self):
        module = load_script("bench-report.py")
        payloads = {
            "parse": {"results": [{"document": "nesting", "mean_ns": 10}]},
            "project": {
                "results": [{"document": "templating", "target": "html", "mean_ns": 20}]
            },
            "lsp": {
                "results": [
                    {"document": "templating", "operation": "format", "mean_ns": 30}
                ]
            },
        }
        measurements = module.collect_measurements(payloads)
        self.assertIn("parse/nesting", measurements)
        self.assertIn("project/templating/html", measurements)
        self.assertIn("lsp/templating/format", measurements)

    def test_report_markdown_renders_a_synthetic_run(self):
        module = load_script("bench-report.py")
        with tempfile.TemporaryDirectory() as temp:
            report = {
                "generated_at": "2027-01-01T00:00:00+00:00",
                "commit": {"commit": "abc123", "branch": "main"},
                "hardware": {
                    "cpu_model": "Synthetic CPU",
                    "logical_cores": 8,
                    "memory_bytes": 16 * 1024**3,
                    "system": "Linux",
                    "release": "6.8",
                    "machine": "x86_64",
                    "runner_name": "test",
                },
                "toolchain": {"rustc": "rustc 1.89.0", "cargo": "cargo 1.89.0", "selagraph": "selagraph 0.0.0"},
                "methodology": {"max_iterations": 3, "min_ms": 1, "threshold": 1.5, "min_time_ns": 10_000.0},
                "memory": {"parse": {"peak_rss_bytes": 1024, "wall_seconds": 0.1}},
                "measurements": {
                    "parse/nesting": {
                        "mode": "parse",
                        "document": "nesting",
                        "bytes": 100,
                        "iterations": 3,
                        "mean_ns": 1000.0,
                        "median_ns": 1000.0,
                        "min_ns": 900.0,
                    }
                },
                "lsp_rpc": {"available": False, "requests": {}},
                "comparison": {
                    "threshold": 1.5,
                    "compared": 1,
                    "regressions": [],
                    "rows": [{"key": "parse/nesting", "status": "ok", "baseline_ns": 1000.0, "current_ns": 1000.0, "ratio": 1.0}],
                },
                "incumbent": None,
                "history": [],
            }
            path = Path(temp) / "report.md"
            module.write_markdown(report, path)
            text = path.read_text(encoding="utf-8")
            self.assertIn("# Selagraph performance report", text)
            self.assertIn("Synthetic CPU", text)
            self.assertIn("| nesting | 100 | 3 | 1.000 us |", text)
            self.assertIn("## Baseline comparison", text)


class LspRoundTripTests(unittest.TestCase):
    def test_lsp_roundtrip_driver_talks_jsonrpc_to_the_server(self):
        module = load_script("bench-report.py")
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            samples = work / "samples"
            samples.mkdir()
            (samples / "templating.sel").write_text(
                "~ Terms\ntype: iso-standard.section.terms\n\ntemplate term-entry(c: x) -> y {\n  term: c\n}\n",
                encoding="utf-8",
            )
            fake = work / "selagraph"
            fake.write_text(
                r"""#!/usr/bin/env python3
import json, sys

def read_message(stream):
    length = 0
    while True:
        line = stream.readline()
        if not line:
            return None
        text = line.decode().strip()
        if not text:
            break
        if text.lower().startswith("content-length:"):
            length = int(text.split(":", 1)[1])
    body = stream.read(length)
    return json.loads(body.decode())

def write_message(stream, value):
    body = json.dumps(value).encode()
    stream.write(b"Content-Length: " + str(len(body)).encode() + b"\r\n\r\n" + body)
    stream.flush()

stdin = sys.stdin.buffer
stdout = sys.stdout.buffer
while True:
    message = read_message(stdin)
    if message is None:
        break
    method = message.get("method", "")
    if method == "exit":
        break
    if method == "textDocument/didOpen":
        write_message(stdout, {"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": "", "diagnostics": []}})
        continue
    if "id" not in message:
        continue
    if method == "initialize":
        result = {"capabilities": {}}
    else:
        result = {"data": []} if "semanticTokens" in method else []
    write_message(stdout, {"jsonrpc": "2.0", "id": message["id"], "result": result})
""",
                encoding="utf-8",
            )
            fake.chmod(0o755)
            result = module.lsp_roundtrip_benchmark(fake, samples, 2)
            self.assertTrue(result.get("available"), result)
            requests = result.get("requests", {})
            for name in (
                "hover",
                "definition",
                "completion",
                "documentSymbol",
                "semanticTokens",
                "inlayHint",
                "documentLink",
                "references",
                "workspaceSymbol",
            ):
                self.assertIn(name, requests)
                self.assertEqual(requests[name]["iterations"], 2)
            self.assertGreaterEqual(requests["hover"]["mean_us"], 0.0)


class CheckBenchReportTests(unittest.TestCase):
    def make_fixture(self, root):
        benchmarks = root / "benchmarks"
        benchmarks.mkdir()
        report = {
            "schema": "selagraph-benchmark-report/1",
            "generated_at": "2027-01-01T00:00:00+00:00",
            "commit": {"commit": "abcdef1234567890", "branch": "main"},
            "hardware": {"cpu_model": "Pinned CPU", "machine": "x86_64", "system": "Linux", "logical_cores": 4},
            "toolchain": {"rustc": "rustc 1.89.0", "cargo": "cargo 1.89.0", "selagraph": "selagraph 0.0.21"},
            "methodology": {
                "runner": "selagraph/examples/bench_report.rs (release)",
                "max_iterations": 50,
                "min_ms": 25,
                "lsp_iterations": 5,
                "sample_corpus": "21 syntax-v2 samples + rice.sel",
            },
            "measurements": {
                "parse/rice": {"mean_ns": 1.0},
                "evaluate/rice": {"mean_ns": 2.0},
                "project/rice/html": {"mean_ns": 3.0},
            },
            "lsp_rpc": {"available": True, "requests": {"hover": {"mean_us": 1.0}}},
            "incumbent": None,
        }
        (benchmarks / "report.json").write_text(json.dumps(report), encoding="utf-8")
        (benchmarks / "report.md").write_text(
            "# Selagraph performance report\n\n## Hardware and toolchain\n\n"
            "## Methodology\n\nrice.sel\nabcdef123456\n"
            "## Incumbent toolchain comparison\n\nMetanorma\n",
            encoding="utf-8",
        )
        (benchmarks / "history.json").write_text(
            json.dumps([{"commit": "abcdef1234567890", "generated_at": "2027-01-01T00:00:00+00:00"}]),
            encoding="utf-8",
        )
        incumbent = {
            "schema": "selagraph-incumbent-comparison/1",
            "asciidoc_generated_by_selagraph": True,
            "toolchains": [
                {"name": "selagraph"},
                {"name": "asciidoctor", "available": True},
                {"name": "metanorma", "available": True},
            ],
        }
        (benchmarks / "incumbent.json").write_text(json.dumps(incumbent), encoding="utf-8")

    def test_a_complete_report_passes_the_up_to_date_check(self):
        module = load_script("check-bench-report.py")
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            self.make_fixture(root)
            errors, _warnings, summary = module.check(root, release="0.0.21")
            self.assertEqual(errors, [])
            self.assertEqual(summary["selagraph_version"], "0.0.21")

    def test_a_stale_or_incomplete_report_fails(self):
        module = load_script("check-bench-report.py")
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            self.make_fixture(root)
            errors, _warnings, _summary = module.check(root, release="0.0.22")
            self.assertTrue(any("latest release" in error for error in errors), errors)
            report_path = root / "benchmarks" / "report.json"
            report = json.loads(report_path.read_text(encoding="utf-8"))
            del report["measurements"]["parse/rice"]
            report_path.write_text(json.dumps(report), encoding="utf-8")
            errors, _warnings, _summary = module.check(root, release="0.0.21")
            self.assertTrue(any("parse/rice" in error for error in errors), errors)

    def test_metanorma_unavailable_without_a_reason_fails(self):
        module = load_script("check-bench-report.py")
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            self.make_fixture(root)
            incumbent_path = root / "benchmarks" / "incumbent.json"
            incumbent = json.loads(incumbent_path.read_text(encoding="utf-8"))
            for tool in incumbent["toolchains"]:
                if tool["name"] == "metanorma":
                    tool["available"] = False
                    tool["reason"] = ""
            incumbent_path.write_text(json.dumps(incumbent), encoding="utf-8")
            errors, _warnings, _summary = module.check(root, release="0.0.21")
            self.assertTrue(any("Metanorma" in error for error in errors), errors)


class ReleaseVerificationTests(unittest.TestCase):
    def test_expected_assets_cover_the_supply_chain(self):
        module = load_script("verify-release.py")
        cli = module.cli_expected_assets("0.0.21")
        for needle in [
            "SHA256SUMS",
            "SHA256SUMS.bundle",
            "selagraph-cli.cdx.json",
            "selagraph-cli.cdx.json.bundle",
            "selagraph-aarch64-apple-darwin.tar.gz",
            "selagraph-x86_64-pc-windows-msvc.zip",
            "selagraph-x86_64-unknown-linux-musl.tar.gz",
        ]:
            self.assertIn(needle, cli)
        engine = module.engine_expected_assets("0.0.21")
        for needle in [
            "selagraph.wasm",
            "selagraph-cli.wasm",
            "selagraph-wasm.cdx.json",
            "selagraph-rs.cdx.json",
            "selagraph-0.0.21.crate",
            "selagraph-0.0.21.crate.bundle",
            "selagraph-cli-0.0.21.crate",
            "SHA256SUMS.bundle",
        ]:
            self.assertIn(needle, engine)

    def test_checksums_and_sidecars_verify_and_report_mismatches(self):
        module = load_script("verify-release.py")
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            archive = work / "selagraph-aarch64-apple-darwin.tar.gz"
            archive.write_bytes(b"release archive")
            digest = module.sha256_file(archive)
            (work / "SHA256SUMS").write_text(f"{digest}  {archive.name}\n", encoding="utf-8")
            (work / "selagraph-aarch64-apple-darwin.sha256").write_text(
                f"{digest}  {archive.name}\n", encoding="utf-8"
            )
            sums = module.check_checksums(work, "SHA256SUMS", [archive.name])
            self.assertTrue(sums["ok"], sums)
            self.assertEqual(sums["verified"], 1)
            sidecars = module.check_sidecars(work)
            self.assertTrue(sidecars["ok"], sidecars)
            archive.write_bytes(b"tampered")
            sums = module.check_checksums(work, "SHA256SUMS")
            self.assertFalse(sums["ok"])
            self.assertTrue(any("sha256" in failure for failure in sums["failures"]))
            sidecars = module.check_sidecars(work)
            self.assertFalse(sidecars["ok"])

    def test_sbom_content_is_cyclonedx_with_components(self):
        module = load_script("verify-release.py")
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "selagraph-cli.cdx.json"
            path.write_text(
                json.dumps({"bomFormat": "CycloneDX", "specVersion": "1.5", "components": [{"name": "a"}]}),
                encoding="utf-8",
            )
            result = module.check_sbom(path)
            self.assertTrue(result["ok"], result)
            path.write_text(json.dumps({"bomFormat": "SPDX", "components": []}), encoding="utf-8")
            result = module.check_sbom(path)
            self.assertFalse(result["ok"])
            self.assertEqual(len(result["failures"]), 3)


class WorkflowValidationTests(unittest.TestCase):
    def test_workflows_validate(self):
        completed = subprocess.run(
            [sys.executable, str(REPO_ROOT / "scripts" / "validate-workflows.py")],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            check=False,
        )
        self.assertEqual(completed.returncode, 0, completed.stderr.decode())
        self.assertIn("workflow(s)", completed.stdout.decode())


if __name__ == "__main__":
    unittest.main()
