#!/usr/bin/env python3
"""Keep one build number per state of the sources.

`next` increments the number if the code has changed since the recorded build, then records it.
`check` succeeds if the code still matches the recorded build. A number raised by hand is kept.
"""
import hashlib
import os
from pathlib import Path
import subprocess
import sys

os.chdir(Path(__file__).resolve().parents[1])
number = Path("crates/texodus-native/build-number")
record = Path("target/build-sources")
sources = ["crates", "vendor", "assets", ".cargo", "Cargo.toml", "Cargo.lock",
           "rust-toolchain.toml", "scripts/package-macos.sh", "scripts/sparkle-macos.sh"]


def fingerprint():
    files = subprocess.check_output(["git", "ls-files", "-z", "--cached", "--others",
                                     "--exclude-standard", "--", *sources])
    total = hashlib.sha256()
    for name in sorted(set(filter(None, files.split(b"\0")))):
        path = Path(os.fsdecode(name))
        if path != number and path.is_file():
            total.update(name + b"\0" + hashlib.sha256(path.read_bytes()).digest())
    return total.hexdigest()


def main():
    build = int(number.read_text())
    current = fingerprint()
    recorded = record.read_text().split() if record.exists() else None
    if sys.argv[1:] == ["check"]:
        sys.exit(recorded != [str(build), current])
    if sys.argv[1:] != ["next"]:
        sys.exit("Usage: build-number.py next|check")
    if recorded:
        used = int(recorded[0]) == build and recorded[1] != current
    else:
        # Builds made before this record existed.
        used = Path(f"target/notary-{build}").exists()
    if used:
        # Never reuse the directory of another notarized build.
        build += 1
        while Path(f"target/notary-{build}").exists():
            build += 1
        number.write_text(f"{build}\n")
    record.parent.mkdir(exist_ok=True)
    record.write_text(f"{build} {current}\n")


if __name__ == "__main__":
    main()
