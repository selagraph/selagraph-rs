#!/usr/bin/env python3
"""Shared helpers of the benchmark scripts: subprocess timing with per-child
peak resident set size, tool version probes and formatting."""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import time


def run_capture(cmd, cwd=None, env=None, stdin_data=None, timeout=None):
    """Run a command and return (returncode, stdout, stderr, seconds, peak_rss_bytes).

    Uses os.wait4 where available so the peak resident set size of this one
    child is read from its rusage; falls back to subprocess.run elsewhere.
    """
    if hasattr(os, "wait4"):
        with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
            input_file = None
            stdin = subprocess.DEVNULL
            if stdin_data is not None:
                input_file = tempfile.TemporaryFile()
                input_file.write(stdin_data)
                input_file.seek(0)
                stdin = input_file
            started = time.perf_counter()
            process = subprocess.Popen(
                cmd,
                stdin=stdin,
                stdout=out,
                stderr=err,
                cwd=cwd,
                env=env,
            )
            pid, status, rusage = os.wait4(process.pid, 0)
            elapsed = time.perf_counter() - started
            process.returncode = os.waitstatus_to_exitcode(status)
            out.seek(0)
            stdout = out.read().decode("utf-8", "replace")
            err.seek(0)
            stderr = err.read().decode("utf-8", "replace")
            if input_file is not None:
                input_file.close()
            peak_rss = int(rusage.ru_maxrss) * (1 if sys.platform == "darwin" else 1024)
            return process.returncode, stdout, stderr, elapsed, peak_rss
    started = time.perf_counter()
    completed = subprocess.run(
        cmd,
        cwd=cwd,
        env=env,
        input=stdin_data,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=timeout,
        check=False,
    )
    elapsed = time.perf_counter() - started
    return (
        completed.returncode,
        completed.stdout.decode("utf-8", "replace"),
        completed.stderr.decode("utf-8", "replace"),
        elapsed,
        None,
    )


def command_output(cmd, cwd=None, timeout=30):
    try:
        completed = subprocess.run(
            cmd,
            cwd=cwd,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            check=False,
            timeout=timeout,
        )
        return completed.stdout.decode("utf-8", "replace").strip()
    except (OSError, subprocess.TimeoutExpired):
        return ""


def which(program):
    from shutil import which as find

    return find(program)


def format_bytes(count):
    if count is None:
        return "-"
    value = float(count)
    for unit in ("B", "KiB", "MiB", "GiB"):
        if value < 1024.0 or unit == "GiB":
            return f"{value:.1f} {unit}" if unit != "B" else f"{int(value)} B"
        value /= 1024.0
    return f"{count} B"


def format_ns(nanoseconds):
    if nanoseconds is None:
        return "-"
    if nanoseconds >= 1e9:
        return f"{nanoseconds / 1e9:.3f} s"
    if nanoseconds >= 1e6:
        return f"{nanoseconds / 1e6:.3f} ms"
    if nanoseconds >= 1e3:
        return f"{nanoseconds / 1e3:.3f} us"
    return f"{nanoseconds:.1f} ns"
