#!/usr/bin/env python3
"""Tests of the accessibility validation gate (selagraph/selagraph-rs#181)."""

from __future__ import annotations

import importlib.util
import re
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent


def load_script(name):
    path = REPO_ROOT / "scripts" / name
    spec = importlib.util.spec_from_file_location(name.replace("-", "_").replace(".py", ""), path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class A11yGateTests(unittest.TestCase):
    def test_verapdf_compliance_is_read_from_the_json_report(self):
        module = load_script("a11y-gate.py")
        compliant = {
            "report": {
                "jobs": [
                    {
                        "itemDetails": {
                            "validationResult": [
                                {"profileName": "PDF/UA-2", "compliant": True, "failedRules": 0}
                            ]
                        }
                    }
                ]
            }
        }
        self.assertTrue(module.verapdf_compliant(__import__("json").dumps(compliant)))
        compliant["report"]["jobs"][0]["itemDetails"]["validationResult"][0]["compliant"] = False
        self.assertFalse(module.verapdf_compliant(__import__("json").dumps(compliant)))
        self.assertIsNone(module.verapdf_compliant("not json"))
        self.assertIsNone(module.verapdf_compliant("{}"))

    def test_the_gate_pins_the_validator_versions_and_checksums(self):
        module = load_script("a11y-gate.py")
        self.assertEqual(module.VERAPDF_VERSION, "1.30.4")
        self.assertEqual(module.EPUBCHECK_VERSION, "5.4.0")
        workflow = (REPO_ROOT / ".github" / "workflows" / "a11y.yml").read_text(encoding="utf-8")
        for needle in [
            "installer-1.30.4-installer.zip",
            "3365a20890e042ec1b89553e9685b68e1707fcde3f3aa520a581a698f4a6980e",
            "epubcheck-5.4.0.zip",
            "33350c61038e71dfb3d45a76aed04bf5481e6d5500cb780f6e98db8bbd15a28c",
            "scripts/a11y-gate.py",
            "ua2",
        ]:
            self.assertIn(needle, workflow)
        # The pinned URLs in the workflow must match the versions the gate
        # reports.
        self.assertRegex(workflow, re.escape(module.VERAPDF_VERSION))
        self.assertRegex(workflow, re.escape(module.EPUBCHECK_VERSION))

    def test_the_demo_document_covers_every_a11y_feature(self):
        fixture = (REPO_ROOT / "scripts" / "fixtures" / "a11y-demo.sel").read_text(encoding="utf-8")
        for needle in [
            "svg { accessible: true }",
            "type: table",
            "type: figure",
            "type: math.formula",
            "alt:",
            "type: footnote",
            "xref(#tab-1)",
        ]:
            self.assertIn(needle, fixture)
        self.assertTrue((REPO_ROOT / "docs" / "accessibility-acr.md").is_file())
        self.assertTrue((REPO_ROOT / "docs" / "localization-guide.md").is_file())


if __name__ == "__main__":
    unittest.main()
