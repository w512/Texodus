#!/usr/bin/env python3
"""Measure a test-owned empty release window with an isolated settings profile."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def positive_seconds(value):
    seconds = int(value)
    if seconds < 1:
        raise argparse.ArgumentTypeError("duration must be at least one second")
    return seconds


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("label")
    parser.add_argument("--output", type=Path, default=ROOT / "target/idle-profile")
    parser.add_argument("--active-seconds", type=positive_seconds, default=60)
    parser.add_argument("--background-seconds", type=positive_seconds, default=30)
    parser.add_argument("--sample-stacks", action="store_true")
    parser.add_argument("--resume-seconds", type=int, default=0)
    parser.add_argument("--phases", nargs="+", choices=("active", "background", "hidden"),
                        default=("active", "background", "hidden"))
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("this profiler requires macOS")
    if Path(args.label).name != args.label or args.label in (".", ".."):
        parser.error("label must be a filename without directory components")
    if args.resume_seconds < 0:
        parser.error("--resume-seconds cannot be negative")
    args.output.mkdir(parents=True, exist_ok=True)
    ctl = ROOT / "target/idle_ctl"
    helper = ROOT / "scripts/idle-window-macos.swift"
    if not ctl.exists() or ctl.stat().st_mtime < helper.stat().st_mtime:
        subprocess.run(["swiftc", "-O", str(helper), "-o", str(ctl)], check=True)

    def control(action="status", pid=0):
        return json.loads(subprocess.check_output([ctl, action, str(pid)], text=True))

    def wait_state(pid, active, hidden):
        until = time.monotonic() + 8
        while time.monotonic() < until:
            status = control("status", pid)
            if status["active"] == active and status["hidden"] == hidden:
                return status
            time.sleep(.2)
        raise RuntimeError(f"Unexpected activation state: {status}")

    previous = control()
    executable = ROOT / "target/release/Texodus.app/Contents/MacOS/texodus-native"
    result = {
        "label": args.label,
        "previous_frontmost": previous,
        "phases": [],
        "platform": platform.platform(),
        "binary_sha256": hashlib.sha256(executable.read_bytes()).hexdigest(),
        "state_validation": "activation and visibility checked at endpoints and once per second",
    }
    summary_path = args.output / f"{args.label}.json"
    with tempfile.TemporaryDirectory(prefix="texodus-idle-") as tmp:
        profile = Path(tmp)
        (profile / "settings.json").write_text(json.dumps({
            "restore_session": False, "layout": "Split", "theme": "Light", "scheme": "Native",
        }))
        with (args.output / f"{args.label}-app.log").open("w") as log:
            process = subprocess.Popen(
                [executable], stdout=log, stderr=log,
                env=dict(os.environ, TEXODUS_NATIVE_CONFIG_DIR=str(profile)),
            )
            try:
                time.sleep(6)
                if process.poll() is not None:
                    raise RuntimeError("Test application exited")
                phases = [(name, args.active_seconds if name == "active" else args.background_seconds)
                          for name in args.phases]
                if args.resume_seconds:
                    phases.append(("reactivated", args.resume_seconds))
                for phase, duration in phases:
                    if phase in ("active", "reactivated"):
                        control("unhide", process.pid)
                        control("activate", process.pid)
                        expected = (True, False)
                    elif phase == "background":
                        control("activate", previous["pid"])
                        expected = (False, False)
                    else:
                        control("hide", process.pid)
                        expected = (False, True)
                    wait_state(process.pid, *expected)
                    time.sleep(3)
                    before = wait_state(process.pid, *expected)
                    csv_path = args.output / f"{args.label}-{phase}.csv"
                    with csv_path.open("w") as output:
                        command = [
                            sys.executable, ROOT / "benches/resources.py",
                            str(process.pid), "--seconds", str(duration),
                        ]
                        mismatches = []
                        with subprocess.Popen(command, stdout=output) as sampler:
                            while sampler.poll() is None:
                                try:
                                    sampler.wait(timeout=1)
                                except subprocess.TimeoutExpired:
                                    state = control("status", process.pid)
                                    if (state["active"], state["hidden"]) != expected:
                                        mismatches.append(state)
                            if sampler.returncode:
                                raise subprocess.CalledProcessError(sampler.returncode, command)
                    after = control("status", process.pid)
                    with csv_path.open() as source:
                        rows = list(csv.DictReader(source))
                    elapsed = float(rows[-1]["seconds"]) - float(rows[0]["seconds"])
                    cpu = 100 * (float(rows[-1]["cpu_seconds"]) -
                                 float(rows[0]["cpu_seconds"])) / elapsed
                    summary = {
                        "phase": phase,
                        "state_mismatches": len(mismatches),
                        "valid_state": not mismatches and (after["active"], after["hidden"]) == expected,
                        "seconds": elapsed,
                        "cpu_one_core_percent": cpu,
                        "rss_mib": statistics.median(int(row["rss_kib"]) for row in rows) / 1024,
                        "start": before, "end": after,
                    }
                    result["phases"].append(summary)
                    summary_path.write_text(json.dumps(result, indent=2) + "\n")
                    print(json.dumps(summary), flush=True)
                    if args.sample_stacks and phase in ("active", "background"):
                        subprocess.run([
                            "/usr/bin/sample", str(process.pid), "5", "5", "-file",
                            str(args.output / f"{args.label}-{phase}.sample.txt"),
                        ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
            finally:
                process.terminate()
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
                control("activate", previous["pid"])


if __name__ == "__main__":
    main()
