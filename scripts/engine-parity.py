#!/usr/bin/env python3
"""Cross-runtime engine-pin automation and parity checks
(selagraph/selagraph-rs#157).

The engine is released from this repository (tag `selagraph-v<version>`);
the runtimes `selagraph-py`, `selagraph-ruby` and `selagraph-ts` pin the
engine version in their own files (the Python `pyproject.toml`, the Ruby
Cargo dependency and workflow checkout tags, the TypeScript
`selagraphEngineVersion` and its `TARGETS` list). This script is the single
source of truth for where those pins live and what they must equal:

* `latest-tag` — the latest engine release tag (GitHub releases or local
  git tags);
* `check` — verify every runtime pin matches the engine tag and the
  TypeScript projection `TARGETS` match the engine's
  `selagraph::projections::TARGETS`; prints a table, Markdown or JSON parity
  report (exit 1 on drift, unless `--report-only`);
* `bump` — apply a new engine version to the pin files of a runtime checkout
  and align its `TARGETS` list (used by `.github/workflows/engine-pin.yml` to
  open or update the engine-pin pull request in each runtime repository).

The pin locations are declared in `.github/engine-parity.json`.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
CONFIG_PATH = REPO_ROOT / ".github" / "engine-parity.json"
ENGINE_REPO = "selagraph/selagraph-rs"
TAG_PREFIX = "selagraph-v"


def load_config(path=CONFIG_PATH):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def version_key(tag):
    version = tag[len(TAG_PREFIX):] if tag.startswith(TAG_PREFIX) else tag
    parts = []
    for piece in re.split(r"[.-]", version):
        parts.append((0, int(piece)) if piece.isdigit() else (1, piece))
    return parts


def local_tags():
    completed = subprocess.run(
        ["git", "tag", "--list", f"{TAG_PREFIX}*"],
        cwd=REPO_ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        check=False,
    )
    return [line.strip() for line in completed.stdout.decode().splitlines() if line.strip()]


def github_tags(repository=ENGINE_REPO):
    completed = subprocess.run(
        ["gh", "api", f"repos/{repository}/releases?per_page=100"],
        cwd=REPO_ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if completed.returncode != 0:
        return []
    try:
        releases = json.loads(completed.stdout.decode("utf-8"))
    except ValueError:
        return []
    return [release.get("tag_name", "") for release in releases if release.get("tag_name")]


def latest_tag(offline=False, repository=ENGINE_REPO):
    tags = []
    if not offline:
        tags = [tag for tag in github_tags(repository) if tag.startswith(TAG_PREFIX)]
    if not tags:
        tags = [tag for tag in local_tags() if tag.startswith(TAG_PREFIX)]
    if not tags:
        raise SystemExit("engine-parity: no selagraph-v* tag found locally or on GitHub")
    tags.sort(key=version_key)
    return tags[-1]


def engine_targets(text=None):
    if text is None:
        targets_file = REPO_ROOT / load_config()["engine"]["targets_file"]
        text = targets_file.read_text(encoding="utf-8")
    match = re.search(
        r"pub const TARGETS\s*:\s*&\[&str\]\s*=\s*&\[(?P<targets>.*?)\];",
        text,
        re.DOTALL,
    )
    if not match:
        raise SystemExit("engine-parity: could not find `pub const TARGETS` in projections.rs")
    return re.findall(r'"([^"]+)"', match.group("targets"))


def engine_version_from_checkout():
    text = (REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(
        r'\[workspace\.package\][^\[]*?^version\s*=\s*"(?P<version>[^"]+)"',
        text,
        re.MULTILINE | re.DOTALL,
    )
    if not match:
        raise SystemExit("engine-parity: could not read the workspace version from Cargo.toml")
    return match.group("version")


def strip_prefix(tag):
    return tag[len(TAG_PREFIX):] if tag.startswith(TAG_PREFIX) else tag.lstrip("v")


def read_runtime_file(runtime, relative_path, repos_dir=None, ref=None):
    """Read a file of a runtime repository from a local checkout or GitHub.

    Returns (text, error). When `repos_dir` is set the file is read from
    `<repos_dir>/<repo basename>/<relative_path>`; otherwise it is fetched
    from the GitHub contents API with `gh`.
    """
    if repos_dir is not None:
        repo_name = runtime["repo"].split("/", 1)[-1]
        path = Path(repos_dir) / repo_name / relative_path
        if not path.is_file():
            return None, f"{path} is missing"
        return path.read_text(encoding="utf-8"), None
    query = f"?ref={ref}" if ref else ""
    url = f"repos/{runtime['repo']}/contents/{relative_path}{query}"
    completed = subprocess.run(
        ["gh", "api", "-H", "Accept: application/vnd.github.raw", url],
        cwd=REPO_ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if completed.returncode != 0:
        detail = completed.stderr.decode("utf-8", "replace").strip().splitlines()
        return None, f"gh api {url} failed: {detail[-1] if detail else completed.returncode}"
    return completed.stdout.decode("utf-8"), None


def replace_versions(text, pattern, version):
    matches = list(pattern.finditer(text))
    if not matches:
        return text, 0
    pieces = []
    last = 0
    count = 0
    for match in matches:
        start, end = match.span("version")
        if start < last:
            continue
        pieces.append(text[last:start])
        pieces.append(version)
        last = end
        count += 1
    pieces.append(text[last:])
    return "".join(pieces), count


def parse_targets(text, targets_regex):
    match = re.search(targets_regex, text, re.DOTALL)
    if not match:
        return None
    return re.findall(r'"([^"]+)"', match.group("targets"))


def render_targets(targets):
    return "export const TARGETS = [\n" + "".join(f'  "{target}",\n' for target in targets) + "]"


def replace_targets(text, targets_regex, targets):
    match = re.search(targets_regex, text, re.DOTALL)
    if not match:
        return text, False
    replacement = render_targets(targets)
    start = match.start()
    end = match.end()
    return text[:start] + replacement + text[end:], True


def check_runtime(runtime, expected_version, expected_targets, repos_dir=None, ref=None):
    result = {
        "name": runtime["name"],
        "repo": runtime["repo"],
        "pins": [],
        "targets": None,
        "status": "ok",
        "problems": [],
    }
    for pin in runtime.get("pins", []):
        text, error = read_runtime_file(runtime, pin["file"], repos_dir, ref or runtime.get("branch"))
        if error:
            result["pins"].append(
                {
                    "file": pin["file"],
                    "description": pin.get("description", ""),
                    "versions": [],
                    "expected": expected_version,
                    "ok": False,
                    "error": error,
                }
            )
            result["problems"].append(error)
            continue
        pattern = re.compile(pin["regex"], re.MULTILINE)
        versions = [match.group("version") for match in pattern.finditer(text)]
        if not versions:
            message = f"{pin['file']}: no pin marker matches {pin['regex']!r}"
            result["pins"].append(
                {
                    "file": pin["file"],
                    "description": pin.get("description", ""),
                    "versions": [],
                    "expected": expected_version,
                    "ok": False,
                    "error": "pin marker not found",
                }
            )
            result["problems"].append(message)
            continue
        ok = all(version == expected_version for version in versions)
        result["pins"].append(
            {
                "file": pin["file"],
                "description": pin.get("description", ""),
                "versions": versions,
                "expected": expected_version,
                "ok": ok,
            }
        )
        if not ok:
            result["problems"].append(
                f"{pin['file']}: pins {', '.join(sorted(set(versions)))} != {expected_version}"
            )
    if runtime.get("targets_file"):
        text, error = read_runtime_file(
            runtime, runtime["targets_file"], repos_dir, ref or runtime.get("branch")
        )
        targets_info = {
            "file": runtime["targets_file"],
            "engine": expected_targets,
            "runtime": [],
            "ok": False,
        }
        if error:
            result["problems"].append(error)
            targets_info["error"] = error
        else:
            runtime_targets = parse_targets(text, runtime["targets_regex"])
            targets_info["runtime"] = runtime_targets or []
            if runtime_targets is None:
                message = f"{runtime['targets_file']}: no TARGETS list matches"
                result["problems"].append(message)
                targets_info["error"] = "TARGETS marker not found"
            else:
                targets_info["ok"] = runtime_targets == expected_targets
                targets_info["missing"] = [t for t in expected_targets if t not in runtime_targets]
                targets_info["extra"] = [t for t in runtime_targets if t not in expected_targets]
                if not targets_info["ok"]:
                    result["problems"].append(
                        f"{runtime['targets_file']}: TARGETS differ from the engine "
                        f"(missing: {', '.join(targets_info['missing']) or '-'}; "
                        f"extra: {', '.join(targets_info['extra']) or '-'})"
                    )
        result["targets"] = targets_info
    if result["problems"]:
        result["status"] = "error" if any(pin.get("error") for pin in result["pins"]) or (
            result["targets"] and result["targets"].get("error")
        ) else "mismatch"
    return result


def parity_report(config, engine_tag, expected_version, expected_targets, runtimes):
    parity = all(runtime["status"] == "ok" for runtime in runtimes)
    return {
        "schema": "selagraph-engine-parity/1",
        "engine_repo": config["engine"]["repo"],
        "engine_tag": engine_tag,
        "engine_version": expected_version,
        "engine_targets": expected_targets,
        "parity": parity,
        "runtimes": runtimes,
    }


def format_table(report):
    lines = []
    lines.append(
        f"engine: {report['engine_tag']} (version {report['engine_version']}, "
        f"{len(report['engine_targets'])} projection targets)"
    )
    lines.append(f"parity: {'OK' if report['parity'] else 'DRIFT'}")
    for runtime in report["runtimes"]:
        lines.append(f"- {runtime['name']} ({runtime['repo']}): {runtime['status']}")
        for pin in runtime["pins"]:
            if pin.get("error"):
                lines.append(f"    {pin['file']}: {pin['error']}")
            else:
                lines.append(
                    f"    {pin['file']}: {'ok' if pin['ok'] else 'MISMATCH'} "
                    f"({', '.join(sorted(set(pin['versions'])))}; expected {pin['expected']})"
                )
        targets = runtime.get("targets")
        if targets:
            if targets.get("error"):
                lines.append(f"    {targets['file']}: {targets['error']}")
            else:
                lines.append(
                    f"    {targets['file']}: TARGETS {'ok' if targets['ok'] else 'MISMATCH'} "
                    f"({len(targets['runtime'])} listed, engine has {len(targets['engine'])})"
                )
                for missing in targets.get("missing", []):
                    lines.append(f"      missing: {missing}")
                for extra in targets.get("extra", []):
                    lines.append(f"      extra: {extra}")
    return "\n".join(lines) + "\n"


def format_markdown(report):
    lines = [
        "# Engine parity report",
        "",
        f"- Engine tag: `{report['engine_tag']}`",
        f"- Engine version: `{report['engine_version']}`",
        f"- Engine projection targets: {len(report['engine_targets'])}",
        f"- Parity: **{'OK' if report['parity'] else 'DRIFT'}**",
        "",
        "| Runtime | Repository | Pins | Targets | Status |",
        "|---|---|---|---|---|",
    ]
    for runtime in report["runtimes"]:
        pin_details = "; ".join(
            f"`{pin['file']}`: "
            + (
                f"error ({pin['error']})"
                if pin.get("error")
                else ", ".join(sorted(set(pin["versions"]))) if pin["ok"] else "MISMATCH " + ", ".join(sorted(set(pin["versions"])))
            )
            for pin in runtime["pins"]
        )
        targets = runtime.get("targets")
        if targets:
            if targets.get("error"):
                target_detail = f"error ({targets['error']})"
            elif targets["ok"]:
                target_detail = f"ok ({len(targets['runtime'])} targets)"
            else:
                target_detail = (
                    f"MISMATCH (missing {len(targets.get('missing', []))}, "
                    f"extra {len(targets.get('extra', []))})"
                )
        else:
            target_detail = "-"
        lines.append(
            f"| {runtime['name']} | `{runtime['repo']}` | {pin_details} | {target_detail} | {runtime['status']} |"
        )
    lines.append("")
    if not report["parity"]:
        lines.append("## Differences")
        lines.append("")
        for runtime in report["runtimes"]:
            for problem in runtime["problems"]:
                lines.append(f"- **{runtime['name']}**: {problem}")
        lines.append("")
    return "\n".join(lines) + "\n"


def runtime_by_name(config, name):
    for runtime in config["runtimes"]:
        if runtime["name"] == name or runtime["repo"] == name or runtime["repo"].split("/")[-1] == name:
            return runtime
    raise SystemExit(
        f"engine-parity: unknown runtime `{name}` (expected one of: "
        + ", ".join(runtime["name"] for runtime in config["runtimes"])
        + ")"
    )


def command_check(args, config):
    if args.engine_tag:
        engine_tag = args.engine_tag
    else:
        engine_tag = latest_tag(offline=args.offline, repository=config["engine"]["repo"])
    expected_version = args.engine_version or strip_prefix(engine_tag)
    targets_path = args.engine_targets_file
    if targets_path:
        expected_targets = engine_targets(Path(targets_path).read_text(encoding="utf-8"))
    else:
        expected_targets = engine_targets()
    runtimes = []
    for runtime in config["runtimes"]:
        if args.runtime and runtime["name"] != args.runtime:
            continue
        runtimes.append(
            check_runtime(
                runtime,
                expected_version,
                expected_targets,
                repos_dir=args.repos_dir,
                ref=args.ref,
            )
        )
    report = parity_report(config, engine_tag, expected_version, expected_targets, runtimes)
    if args.format == "json":
        output = json.dumps(report, indent=2) + "\n"
    elif args.format == "markdown":
        output = format_markdown(report)
    else:
        output = format_table(report)
    if args.out:
        Path(args.out).parent.mkdir(parents=True, exist_ok=True)
        Path(args.out).write_text(output, encoding="utf-8")
    sys.stdout.write(output)
    if not report["parity"] and not args.report_only:
        return 1
    return 0


def command_bump(args, config):
    runtime = runtime_by_name(config, args.runtime)
    repo_dir = Path(args.repo_dir)
    if not repo_dir.is_dir():
        raise SystemExit(f"engine-parity: {repo_dir} is not a directory")
    version = args.engine_version.lstrip("v")
    if not re.fullmatch(r"\d+\.\d+\.\d+([-.0-9A-Za-z]*)?", version):
        raise SystemExit(f"engine-parity: invalid engine version: {args.engine_version}")
    targets_path = args.engine_targets_file
    expected_targets = (
        engine_targets(Path(targets_path).read_text(encoding="utf-8"))
        if targets_path
        else engine_targets()
    )
    changes = []
    for pin in runtime.get("pins", []):
        path = repo_dir / pin["file"]
        if not path.is_file():
            raise SystemExit(f"engine-parity: {path} is missing; is this the right runtime checkout?")
        text = path.read_text(encoding="utf-8")
        pattern = re.compile(pin["regex"], re.MULTILINE)
        before = [match.group("version") for match in pattern.finditer(text)]
        if not before:
            raise SystemExit(
                f"engine-parity: {pin['file']} has no pin marker matching {pin['regex']!r}"
            )
        updated, count = replace_versions(text, pattern, version)
        if updated != text:
            changes.append((pin["file"], sorted(set(before)), version, count))
            if not args.dry_run:
                path.write_text(updated, encoding="utf-8")
        else:
            changes.append((pin["file"], sorted(set(before)), version, 0))
    if runtime.get("targets_file"):
        path = repo_dir / runtime["targets_file"]
        if not path.is_file():
            raise SystemExit(f"engine-parity: {path} is missing; is this the right runtime checkout?")
        text = path.read_text(encoding="utf-8")
        before = parse_targets(text, runtime["targets_regex"])
        if before is None:
            raise SystemExit(
                f"engine-parity: {runtime['targets_file']} has no TARGETS list matching "
                f"{runtime['targets_regex']!r}"
            )
        updated, _ = replace_targets(text, runtime["targets_regex"], expected_targets)
        if updated != text:
            changes.append(
                (runtime["targets_file"], before, expected_targets, len(expected_targets))
            )
            if not args.dry_run:
                path.write_text(updated, encoding="utf-8")
        else:
            changes.append((runtime["targets_file"], before, expected_targets, 0))
    for file_name, before, after, count in changes:
        if before == after or count == 0:
            print(f"{file_name}: unchanged ({before})")
        elif args.dry_run:
            print(f"{file_name}: would update {before} -> {after}")
        else:
            print(f"{file_name}: updated {before} -> {after}")
    if args.update_lock and not args.dry_run:
        lockfile = runtime.get("lockfile")
        if lockfile and (repo_dir / lockfile).is_file():
            manifest = repo_dir / lockfile
            manifest = manifest.parent / "Cargo.toml"
            completed = subprocess.run(
                [
                    "cargo",
                    "update",
                    "--manifest-path",
                    str(manifest),
                    "-p",
                    "selagraph",
                    "--precise",
                    version,
                ],
                cwd=repo_dir,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                check=False,
            )
            if completed.returncode != 0:
                print(
                    "engine-parity: cargo update failed (regenerate the lockfile in the "
                    "pull request): " + completed.stderr.decode("utf-8", "replace").strip(),
                    file=sys.stderr,
                )
            else:
                print(f"{lockfile}: updated the selagraph crate to {version}")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config", type=Path, default=CONFIG_PATH)
    subparsers = parser.add_subparsers(dest="command", required=True)

    latest = subparsers.add_parser("latest-tag", help="print the latest engine release tag")
    latest.add_argument("--offline", action="store_true")
    latest.add_argument("--engine-version", action="store_true", help="print the version instead of the tag")

    check = subparsers.add_parser("check", help="verify the runtime pins and target lists")
    check.add_argument("--engine-tag", default=None)
    check.add_argument("--engine-version", default=None)
    check.add_argument("--repos-dir", type=Path, default=None)
    check.add_argument("--ref", default=None)
    check.add_argument("--runtime", default=None)
    check.add_argument("--engine-targets-file", type=Path, default=None)
    check.add_argument("--offline", action="store_true")
    check.add_argument("--format", choices=["table", "markdown", "json"], default="table")
    check.add_argument("--out", type=Path, default=None)
    check.add_argument("--report-only", action="store_true", help="always exit 0 unless an error occurred")

    bump = subparsers.add_parser("bump", help="update the pin files of a runtime checkout")
    bump.add_argument("--runtime", required=True)
    bump.add_argument("--repo-dir", type=Path, required=True)
    bump.add_argument("--engine-version", required=True)
    bump.add_argument("--engine-targets-file", type=Path, default=None)
    bump.add_argument("--dry-run", action="store_true")
    bump.add_argument("--update-lock", action="store_true")

    args = parser.parse_args()
    config = load_config(args.config)
    if args.command == "latest-tag":
        tag = latest_tag(offline=args.offline, repository=config["engine"]["repo"])
        print(strip_prefix(tag) if args.engine_version else tag)
        return 0
    if args.command == "check":
        return command_check(args, config)
    if args.command == "bump":
        return command_bump(args, config)
    return 2


if __name__ == "__main__":
    sys.exit(main())
