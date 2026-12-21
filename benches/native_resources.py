"""Measure isolated release windows. Optionally sample an existing reference PID."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

root = Path(__file__).resolve().parents[1]
sampler = root / "benches/resources.py"
parser = argparse.ArgumentParser()
parser.add_argument("output", type=Path)
parser.add_argument("--reference", type=int)
parser.add_argument("--seconds", type=int, default=60)
args = parser.parse_args()
args.output.mkdir(parents=True, exist_ok=True)


def sample(pid, label):
    with (args.output / (label + ".csv")).open("w") as out:
        return subprocess.Popen(
            [sys.executable, sampler, str(pid), "--seconds", str(args.seconds)], stdout=out
        )


for label, count, filename in [
    ("empty", 0, None),
    ("10k", 1, "large-10k.md"),
    ("100k", 1, "large-100k.md"),
    ("tabs", 10, "large-10k.md"),
]:
    with tempfile.TemporaryDirectory() as directory:
        folder = Path(directory).resolve()
        paths = []
        for i in range(count):
            path = folder / f"{i}.md"
            shutil.copyfile(root / "fixtures" / filename, path)
            paths.append(str(path))
        (folder / "session.json").write_text(json.dumps({
            "paths": paths, "active": paths[0] if paths else None
        }))
        process = subprocess.Popen(
            [root / "target/release/texodus-native"],
            env=dict(os.environ, TEXODUS_NATIVE_CONFIG_DIR=str(folder)),
        )
        try:
            time.sleep(6)
            if process.poll() is not None or not (folder / "settings.json").exists():
                raise RuntimeError(f"Failed to initialize {label}")
            samples = [sample(process.pid, label)]
            if args.reference and not count:
                samples.append(sample(args.reference, "reference"))
            for sampler_process in samples:
                if sampler_process.wait():
                    raise RuntimeError("Resource sampler stopped early")
            print(label, "complete", flush=True)
        finally:
            process.terminate()
            process.wait(timeout=10)
