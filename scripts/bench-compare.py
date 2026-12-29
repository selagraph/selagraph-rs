#!/usr/bin/env python3
"""Compare two Criterion baselines and fail on an egregious regression.

Criterion writes every measurement to

    target/criterion/<group>/<function>[/<parameter>]/<baseline>/estimates.json

where the baseline is `new` for the last run or the name passed to
`--save-baseline <name>`. This script reads two such baselines, compares the
mean estimate of every benchmark they share and exits 1 when a benchmark got
slower by more than the threshold factor.

The workflow:

    # once, on the version to compare against
    cargo bench -- --save-baseline main

    # after the change
    cargo bench -- --baseline main          # writes the `new` baseline

    python3 scripts/bench-compare.py --baseline main --current new

The default threshold is 2.0 (100% slower) and benchmarks whose baseline mean
is below `--min-time` seconds are ignored: the guard is meant to catch
egregious regressions, not to make shared CI runners flaky.

This script is a local and scheduled guard. Pull request CI compiles the
benchmarks (`cargo bench --no-run`) and runs the one-pass smoke
(`cargo bench -- --test`); it does not hold a machine-specific baseline.
"""

import argparse
import json
import sys
from pathlib import Path

DEFAULT_DIR = Path("target/criterion")
DEFAULT_BASELINE = "main"
DEFAULT_CURRENT = "new"
DEFAULT_THRESHOLD = 2.0
DEFAULT_MIN_TIME = 0.00005  # 50 microseconds


def collect(root: Path):
    """Return {benchmark id: {baseline name: mean seconds}}."""
    results = {}
    if not root.is_dir():
        return results
    for estimates in root.rglob("estimates.json"):
        baseline = estimates.parent.name
        if baseline in ("change", "report"):
            continue
        try:
            data = json.loads(estimates.read_text(encoding="utf-8"))
            mean_ns = float(data["mean"]["point_estimate"])
        except (OSError, KeyError, TypeError, ValueError):
            continue
        benchmark = "/".join(estimates.parent.parent.relative_to(root).parts)
        results.setdefault(benchmark, {})[baseline] = mean_ns / 1e9
    return results


def format_seconds(seconds: float) -> str:
    if seconds >= 1.0:
        return f"{seconds:.3f} s"
    if seconds >= 1e-3:
        return f"{seconds * 1e3:.3f} ms"
    if seconds >= 1e-6:
        return f"{seconds * 1e6:.3f} us"
    return f"{seconds * 1e9:.1f} ns"


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Compare two Criterion baselines and fail on a regression.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=__doc__,
    )
    parser.add_argument(
        "--dir",
        type=Path,
        default=DEFAULT_DIR,
        help=f"Criterion output directory (default: {DEFAULT_DIR})",
    )
    parser.add_argument(
        "--baseline",
        default=DEFAULT_BASELINE,
        help=f"baseline to compare against (default: {DEFAULT_BASELINE})",
    )
    parser.add_argument(
        "--current",
        default=DEFAULT_CURRENT,
        help=f"baseline to check (default: {DEFAULT_CURRENT})",
    )
    parser.add_argument(
        "--threshold",
        type=float,
        default=DEFAULT_THRESHOLD,
        help=f"fail when current / baseline exceeds this factor (default: {DEFAULT_THRESHOLD})",
    )
    parser.add_argument(
        "--min-time",
        type=float,
        default=DEFAULT_MIN_TIME,
        help=(
            "ignore benchmarks whose baseline mean is below this many seconds "
            f"(default: {DEFAULT_MIN_TIME})"
        ),
    )
    args = parser.parse_args()

    if args.threshold <= 1.0:
        parser.error("--threshold must be greater than 1.0")
    if args.min_time < 0.0:
        parser.error("--min-time must not be negative")

    measurements = collect(args.dir)
    baseline_missing = not any(args.baseline in values for values in measurements.values())
    current_missing = not any(args.current in values for values in measurements.values())
    if not measurements or baseline_missing:
        print(
            f"bench-compare: no `{args.baseline}` baseline under {args.dir}; "
            f"run `cargo bench -- --save-baseline {args.baseline}` first",
            file=sys.stderr,
        )
        return 2
    if current_missing:
        print(
            f"bench-compare: no `{args.current}` baseline under {args.dir}; "
            f"run `cargo bench -- --baseline {args.baseline}` first",
            file=sys.stderr,
        )
        return 2

    rows = []
    regressions = []
    compared = 0
    for benchmark in sorted(measurements):
        values = measurements[benchmark]
        before = values.get(args.baseline)
        after = values.get(args.current)
        if before is None:
            rows.append(("new", benchmark, "", after, ""))
            continue
        if after is None:
            rows.append(("missing", benchmark, before, "", ""))
            continue
        if before < args.min_time:
            rows.append(("ignored", benchmark, before, after, ""))
            continue
        compared += 1
        ratio = after / before if before > 0 else float("inf")
        if ratio > args.threshold:
            status = "REGRESSED"
            regressions.append((benchmark, before, after, ratio))
        elif ratio < 1.0 / args.threshold:
            status = "faster"
        else:
            status = "ok"
        rows.append((status, benchmark, before, after, ratio))

    width = max((len(row[1]) for row in rows), default=0)
    print(f"{'status':<10} {'benchmark':<{width}}  {'baseline':>12}  {'current':>12}  {'ratio':>7}")
    for status, benchmark, before, after, ratio in rows:
        before_text = format_seconds(before) if before != "" else "-"
        after_text = format_seconds(after) if after != "" else "-"
        ratio_text = f"{ratio:.2f}x" if ratio != "" else "-"
        print(
            f"{status:<10} {benchmark:<{width}}  {before_text:>12}  {after_text:>12}  {ratio_text:>7}"
        )

    print()
    print(
        f"{compared} benchmarks compared against `{args.baseline}` "
        f"(threshold {args.threshold:.2f}x, min time {format_seconds(args.min_time)})"
    )
    if regressions:
        print(f"{len(regressions)} regression(s):")
        for benchmark, before, after, ratio in regressions:
            print(
                f"  {benchmark}: {format_seconds(before)} -> {format_seconds(after)} ({ratio:.2f}x)"
            )
        return 1
    print("no regression")
    return 0


if __name__ == "__main__":
    sys.exit(main())
