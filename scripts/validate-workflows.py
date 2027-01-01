#!/usr/bin/env python3
"""Validate the repository's GitHub Actions workflows, composite actions and
packaging files (selagraph/selagraph-rs#154).

Checks every `.github/workflows/*.yml` and every composite `action.yml`:

* the YAML parses, the workflow names its triggers and jobs, every job names
  a runner or a reusable workflow, every step has `run` or `uses`;
* every composite action step with `run` names a `shell`;
* every local `uses: ./path` names an existing directory with `action.yml`;
* every remote `uses:` is pinned to a ref after `@`;
* every `scripts/...` or `action-check/...` path a workflow runs exists, and
  every workflow `run:` block avoids a stage-all (`git add -A`, `git add .`,
  `git add -u`) and inline PR bodies containing backticks;
* `action-check/action.yml` declares the inputs its steps reference.

The script needs PyYAML. `actionlint` is run separately in CI for the
GitHub-specific expression checks.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

try:
    import yaml
except ImportError:  # pragma: no cover - diagnosed in main
    yaml = None

REPO_ROOT = Path(__file__).resolve().parent.parent
SKIP_DIRS = {"target", "node_modules", ".git", ".wt"}

STAGE_ALL = re.compile(r"git\s+add\s+(-A|--all|-u|--update|\.)(\s|$)")
INLINE_PR_BODY = re.compile(r"gh\s+pr\s+(create|edit)\b[^\n]*--body(?!-file)\b")
SCRIPT_REFERENCE = re.compile(r"(?:^|[\s\"'(=])((?:scripts|action-check)/[A-Za-z0-9_./-]+\.(?:py|sh|mjs|yml))")


def load_yaml(path):
    text = path.read_text(encoding="utf-8")
    return yaml.safe_load(text)


def iter_steps(document, where):
    jobs = document.get("jobs") or {}
    if not isinstance(jobs, dict):
        return
    for job_name, job in jobs.items():
        if not isinstance(job, dict):
            continue
        for index, step in enumerate(job.get("steps") or []):
            if isinstance(step, dict):
                yield f"{where}:{job_name}:step[{index}]", step


def check_workflow(path, errors):
    relative = path.relative_to(REPO_ROOT)
    try:
        document = load_yaml(path)
    except Exception as error:  # noqa: BLE001 - reported
        errors.append(f"{relative}: YAML does not parse: {error}")
        return
    if not isinstance(document, dict):
        errors.append(f"{relative}: the document is not a mapping")
        return
    if not document.get("name"):
        errors.append(f"{relative}: missing `name`")
    # PyYAML (YAML 1.1) reads the `on` key as the boolean True.
    if "on" not in document and True not in document:
        errors.append(f"{relative}: missing `on:` triggers")
    jobs = document.get("jobs")
    if not isinstance(jobs, dict) or not jobs:
        errors.append(f"{relative}: missing `jobs:`")
        return
    for job_name, job in jobs.items():
        if not isinstance(job, dict):
            errors.append(f"{relative}: job `{job_name}` is not a mapping")
            continue
        if "uses" not in job and "runs-on" not in job:
            errors.append(f"{relative}: job `{job_name}` has neither `runs-on` nor `uses`")
        if "steps" in job and not isinstance(job["steps"], list):
            errors.append(f"{relative}: job `{job_name}` steps are not a list")
    for where, step in iter_steps(document, str(relative)):
        if "uses" not in step and "run" not in step:
            errors.append(f"{where}: step has neither `run` nor `uses`")
        uses = step.get("uses")
        if isinstance(uses, str):
            if uses.startswith("./"):
                target = REPO_ROOT / uses[2:]
                if not (target.is_dir() and (target / "action.yml").is_file()):
                    errors.append(f"{where}: local action `{uses}` has no action.yml")
            elif "@" not in uses:
                errors.append(f"{where}: `uses: {uses}` is not pinned to a ref")
        run = step.get("run")
        if isinstance(run, str):
            if STAGE_ALL.search(run):
                errors.append(f"{where}: uses a stage-all `git add`; stage explicit paths")
            if INLINE_PR_BODY.search(run):
                errors.append(f"{where}: passes a PR body inline; use --body-file")
            for reference in SCRIPT_REFERENCE.findall(run):
                if reference.startswith("${{") or reference.startswith("action-check/action"):
                    continue
                if not (REPO_ROOT / reference).exists():
                    errors.append(f"{where}: references missing file `{reference}`")


def check_composite_action(path, errors):
    relative = path.relative_to(REPO_ROOT)
    try:
        document = load_yaml(path)
    except Exception as error:  # noqa: BLE001 - reported
        errors.append(f"{relative}: YAML does not parse: {error}")
        return
    if not isinstance(document, dict):
        errors.append(f"{relative}: the document is not a mapping")
        return
    runs = document.get("runs") or {}
    if runs.get("using") != "composite":
        errors.append(f"{relative}: runs.using is not `composite`")
    steps = runs.get("steps") or []
    if not isinstance(steps, list) or not steps:
        errors.append(f"{relative}: composite action has no steps")
        return
    inputs = set((document.get("inputs") or {}).keys())
    for index, step in enumerate(steps):
        where = f"{relative}:step[{index}]"
        if not isinstance(step, dict):
            errors.append(f"{where}: step is not a mapping")
            continue
        if "run" in step and "shell" not in step:
            errors.append(f"{where}: composite `run` step has no `shell`")
        uses = step.get("uses")
        if isinstance(uses, str) and not uses.startswith("./") and "@" not in uses:
            errors.append(f"{where}: `uses: {uses}` is not pinned to a ref")
        run = step.get("run")
        if isinstance(run, str):
            if STAGE_ALL.search(run):
                errors.append(f"{where}: uses a stage-all `git add`")
            if INLINE_PR_BODY.search(run):
                errors.append(f"{where}: passes a PR body inline; use --body-file")
            for reference in SCRIPT_REFERENCE.findall(run):
                if reference.startswith("${{"):
                    continue
                if reference.startswith("action-check/"):
                    candidate = path.parent / Path(reference).relative_to("action-check")
                    if candidate.exists():
                        continue
                if not (REPO_ROOT / reference).exists():
                    errors.append(f"{where}: references missing file `{reference}`")
        for value in step.values():
            if not isinstance(value, str):
                continue
            for name in re.findall(r"inputs\.([A-Za-z0-9_-]+)", value):
                if inputs and name not in inputs:
                    errors.append(f"{where}: references undeclared input `{name}`")


def main():
    global REPO_ROOT
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    args = parser.parse_args()
    if yaml is None:
        print("validate-workflows: PyYAML is not installed (python3 -m pip install pyyaml)", file=sys.stderr)
        return 2
    REPO_ROOT = args.root.resolve()
    errors = []
    workflows_dir = REPO_ROOT / ".github" / "workflows"
    workflow_files = sorted(
        path for path in workflows_dir.glob("*.y*ml") if path.is_file()
    ) if workflows_dir.is_dir() else []
    if not workflow_files:
        errors.append(".github/workflows has no workflow files")
    for path in workflow_files:
        check_workflow(path, errors)
    actions_dir = REPO_ROOT / ".github" / "actions"
    action_files = sorted(
        path / "action.yml" for path in actions_dir.iterdir() if path.is_dir() and (path / "action.yml").is_file()
    ) if actions_dir.is_dir() else []
    action_check = REPO_ROOT / "action-check" / "action.yml"
    if action_check.is_file():
        action_files.append(action_check)
    for path in action_files:
        check_composite_action(path, errors)
    if not action_check.is_file():
        errors.append("action-check/action.yml is missing")
    for required in (
        "install.sh",
        "Dockerfile",
        "packaging/homebrew/Formula/selagraph.rb",
        "action-check/check.sh",
        "scripts/bench-report.py",
        "scripts/bench-incumbent.py",
        "scripts/engine-parity.py",
        "scripts/update-homebrew-formula.py",
        "scripts/a11y-gate.py",
        "scripts/fixtures/a11y-demo.sel",
        "scripts/check-bench-report.py",
        "scripts/verify-release.py",
        ".github/engine-parity.json",
    ):
        if not (REPO_ROOT / required).is_file():
            errors.append(f"missing required file: {required}")
    if errors:
        for error in errors:
            print(f"validate-workflows: {error}", file=sys.stderr)
        print(f"validate-workflows: {len(errors)} problem(s)", file=sys.stderr)
        return 1
    print(
        f"validate-workflows: {len(workflow_files)} workflow(s), "
        f"{len(action_files)} composite action(s) validated"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
