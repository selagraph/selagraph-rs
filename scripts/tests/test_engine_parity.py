#!/usr/bin/env python3
"""Tests of scripts/engine-parity.py on fixture runtime checkouts
(selagraph/selagraph-rs#157)."""

from __future__ import annotations

import importlib.util
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPT = REPO_ROOT / "scripts" / "engine-parity.py"
TARGETS_FILE = REPO_ROOT / "selagraph" / "src" / "projections.rs"


def load_module():
    spec = importlib.util.spec_from_file_location("engine_parity", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def write_fixture(root, version, targets, ruby_version=None, ts_targets=None):
    python = root / "selagraph-py"
    (python / "src").mkdir(parents=True, exist_ok=True)
    (python / "pyproject.toml").write_text(
        "[project]\nname = \"selagraph\"\n\n[tool.selagraph]\n"
        f"selagraph_engine_version = \"{version}\"\n",
        encoding="utf-8",
    )
    ruby = root / "selagraph-ruby"
    (ruby / "ext" / "selagraph_native").mkdir(parents=True, exist_ok=True)
    (ruby / ".github" / "workflows").mkdir(parents=True, exist_ok=True)
    (ruby / "ext" / "selagraph_native" / "Cargo.toml").write_text(
        "[package]\nname = \"selagraph_native\"\n\n[dependencies]\n"
        f"selagraph = \"{ruby_version or version}\"\n",
        encoding="utf-8",
    )
    for name, copies in (("ci.yml", 1), ("release.yml", 2)):
        body = "\n".join(
            f"      - name: Check out the engine at selagraph-v{ruby_version or version}\n"
            f"        uses: actions/checkout@v4\n"
            f"        with:\n"
            f"          ref: selagraph-v{ruby_version or version}\n"
            for _ in range(copies)
        )
        (ruby / ".github" / "workflows" / name).write_text(body, encoding="utf-8")
    ts = root / "selagraph-ts"
    (ts / "src").mkdir(parents=True, exist_ok=True)
    (ts / "package.json").write_text(
        json.dumps(
            {
                "name": "selagraph",
                "selagraphEngineVersion": version,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    listed = ts_targets if ts_targets is not None else targets
    target_text = "export const TARGETS = [\n" + "".join(f'  "{target}",\n' for target in listed) + "];\n"
    (ts / "src" / "engine.mjs").write_text(
        "// engine bindings\n" + target_text + "\n", encoding="utf-8"
    )


def run_script(*args):
    return subprocess.run(
        [sys.executable, str(SCRIPT)] + [str(argument) for argument in args],
        cwd=REPO_ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )


class EngineParityTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        module = load_module()
        cls.targets = module.engine_targets()
        cls.config = module.load_config()
        assert len(cls.targets) >= 10, cls.targets

    def test_check_passes_when_every_pin_and_target_matches(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            write_fixture(root, "0.0.19", self.targets)
            completed = run_script(
                "check",
                "--engine-tag",
                "selagraph-v0.0.19",
                "--repos-dir",
                root,
                "--engine-targets-file",
                TARGETS_FILE,
                "--format",
                "json",
            )
            self.assertEqual(completed.returncode, 0, completed.stderr.decode())
            report = json.loads(completed.stdout.decode())
            self.assertTrue(report["parity"], report)
            self.assertEqual(report["engine_version"], "0.0.19")
            self.assertEqual(report["engine_targets"], self.targets)
            self.assertEqual([runtime["name"] for runtime in report["runtimes"]], ["python", "ruby", "typescript"])
            for runtime in report["runtimes"]:
                self.assertEqual(runtime["status"], "ok", runtime)
            markdown = run_script(
                "check",
                "--engine-tag",
                "selagraph-v0.0.19",
                "--repos-dir",
                root,
                "--engine-targets-file",
                TARGETS_FILE,
                "--format",
                "markdown",
            )
            self.assertEqual(markdown.returncode, 0)
            self.assertIn("Parity: **OK**", markdown.stdout.decode())

    def test_check_reports_drift(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            stale_targets = [target for target in self.targets if target != "rxl"] + ["bogus"]
            write_fixture(root, "0.0.19", self.targets, ruby_version="0.0.18", ts_targets=stale_targets)
            completed = run_script(
                "check",
                "--engine-tag",
                "selagraph-v0.0.19",
                "--repos-dir",
                root,
                "--engine-targets-file",
                TARGETS_FILE,
                "--format",
                "json",
            )
            self.assertEqual(completed.returncode, 1)
            report = json.loads(completed.stdout.decode())
            self.assertFalse(report["parity"])
            runtimes = {runtime["name"]: runtime for runtime in report["runtimes"]}
            self.assertEqual(runtimes["python"]["status"], "ok")
            self.assertEqual(runtimes["ruby"]["status"], "mismatch")
            self.assertEqual(runtimes["typescript"]["status"], "mismatch")
            self.assertFalse(runtimes["typescript"]["targets"]["ok"])
            self.assertEqual(runtimes["typescript"]["targets"]["missing"], ["rxl"])
            self.assertEqual(runtimes["typescript"]["targets"]["extra"], ["bogus"])
            report_only = run_script(
                "check",
                "--engine-tag",
                "selagraph-v0.0.19",
                "--repos-dir",
                root,
                "--engine-targets-file",
                TARGETS_FILE,
                "--report-only",
                "--format",
                "markdown",
            )
            self.assertEqual(report_only.returncode, 0)
            self.assertIn("Parity: **DRIFT**", report_only.stdout.decode())

    def test_bump_updates_pins_targets_and_restores_parity(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            stale_targets = [target for target in self.targets if target != "rxl"]
            write_fixture(root, "0.0.19", self.targets, ts_targets=stale_targets)
            # Dry run changes nothing.
            dry = run_script(
                "bump",
                "--runtime",
                "ruby",
                "--repo-dir",
                root / "selagraph-ruby",
                "--engine-version",
                "0.0.20",
                "--engine-targets-file",
                TARGETS_FILE,
                "--dry-run",
            )
            self.assertEqual(dry.returncode, 0, dry.stderr.decode())
            self.assertIn("would update", dry.stdout.decode())
            self.assertIn('selagraph = "0.0.19"', (root / "selagraph-ruby" / "ext" / "selagraph_native" / "Cargo.toml").read_text())
            # Bump all three runtimes to 0.0.20.
            for runtime, directory, expected_file in (
                ("python", "selagraph-py", "pyproject.toml"),
                ("ruby", "selagraph-ruby", "ext/selagraph_native/Cargo.toml"),
                ("typescript", "selagraph-ts", "package.json"),
            ):
                bump = run_script(
                    "bump",
                    "--runtime",
                    runtime,
                    "--repo-dir",
                    root / directory,
                    "--engine-version",
                    "0.0.20",
                    "--engine-targets-file",
                    TARGETS_FILE,
                )
                self.assertEqual(bump.returncode, 0, bump.stderr.decode())
                self.assertIn("0.0.20", bump.stdout.decode())
                self.assertTrue((root / directory / expected_file).is_file())
            ruby_workflows = (root / "selagraph-ruby" / ".github" / "workflows")
            self.assertIn("selagraph-v0.0.20", (ruby_workflows / "ci.yml").read_text())
            release_text = (ruby_workflows / "release.yml").read_text()
            self.assertEqual(release_text.count("selagraph-v0.0.20"), 4)
            self.assertNotIn("selagraph-v0.0.19", release_text)
            engine_js = (root / "selagraph-ts" / "src" / "engine.mjs").read_text()
            module = load_module()
            self.assertEqual(module.parse_targets(engine_js, "export const TARGETS = \\[(?P<targets>[^\\]]*)\\]"), self.targets)
            check = run_script(
                "check",
                "--engine-tag",
                "selagraph-v0.0.20",
                "--repos-dir",
                root,
                "--engine-targets-file",
                TARGETS_FILE,
                "--format",
                "json",
            )
            self.assertEqual(check.returncode, 0, check.stdout.decode())
            self.assertTrue(json.loads(check.stdout.decode())["parity"])

    def test_bump_rejects_a_checkout_without_the_pin_marker(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "selagraph-py").mkdir()
            (root / "selagraph-py" / "pyproject.toml").write_text("[project]\nname = \"selagraph\"\n", encoding="utf-8")
            completed = run_script(
                "bump",
                "--runtime",
                "python",
                "--repo-dir",
                root / "selagraph-py",
                "--engine-version",
                "0.0.20",
                "--engine-targets-file",
                TARGETS_FILE,
            )
            self.assertNotEqual(completed.returncode, 0)
            self.assertIn("no pin marker", completed.stderr.decode())

    def test_config_declares_the_three_runtimes(self):
        names = [runtime["name"] for runtime in self.config["runtimes"]]
        self.assertEqual(names, ["python", "ruby", "typescript"])
        self.assertEqual(self.config["engine"]["tag_prefix"], "selagraph-v")

    def test_replace_versions_replaces_every_occurrence(self):
        module = load_module()
        pattern = module.re.compile("selagraph-v(?P<version>\\d+\\.\\d+\\.\\d+)")
        text, count = module.replace_versions(
            "ref: selagraph-v0.0.19\nref: selagraph-v0.0.19\n", pattern, "0.0.20"
        )
        self.assertEqual(count, 2)
        self.assertEqual(text, "ref: selagraph-v0.0.20\nref: selagraph-v0.0.20\n")


if __name__ == "__main__":
    unittest.main()
