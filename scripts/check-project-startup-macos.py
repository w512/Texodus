#!/usr/bin/env python3
"""Check release startup and Launch Services with isolated, temporary profiles."""
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time

BASE = Path(__file__).resolve().parent.parent
BUNDLE = BASE / "target/release/Texodus.app"
EXE = BUNDLE / "Contents/MacOS/texodus-native"


def wait_for(check, seconds=20):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        try:
            if check():
                return
        except (OSError, ValueError, KeyError):
            pass
        time.sleep(0.1)
    raise RuntimeError("Timed out waiting for the saved project sessions")


def write(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value), encoding="utf-8")


with tempfile.TemporaryDirectory(prefix="texodus-project-check-") as temp:
    root = Path(temp).resolve()
    profile = root / "profile"
    a, b = root / "Project A", root / "Project B"
    a.mkdir()
    b.mkdir()
    first, second, opened = a / "a.md", b / "b.md", b / "Русский 👩🏽‍💻.md"
    for path in (first, second, opened):
        path.write_text("# " + path.name, encoding="utf-8")
    sessions = (profile / "session.json", profile / "windows/1/session.json")
    write(profile / "settings.json", {"theme": "Dark", "scheme": "Nord"})
    write(profile / "windows.json", {"slots": [0, 1], "next": 1})
    for session, folder, path in zip(sessions, (a, b), (first, second)):
        write(session, {"paths": [str(path)], "active": str(path), "pinned": [str(path)],
                        "workspace": {"root": str(folder), "expanded": [str(folder)],
                                      "selected": str(path), "recent": [str(path)]}})

    for run in (1, 2):
        before = [path.stat().st_ino for path in sessions]
        with (root / f"startup-{run}.log").open("w") as log:
            process = subprocess.Popen([str(EXE)], cwd=BASE, stdout=log, stderr=log,
                                       env=dict(os.environ, TEXODUS_NATIVE_CONFIG_DIR=str(profile)))
            try:
                wait_for(lambda: all(path.stat().st_ino != inode for path, inode in zip(sessions, before)))
                assert process.poll() is None
                for session, folder, path in zip(sessions, (a, b), (first, second)):
                    state = json.loads(session.read_text())
                    assert state["paths"] == [str(path)]
                    assert state["pinned"] == [str(path)] and state["active"] == str(path)
                    assert state["workspace"]["root"] == str(folder)
                    assert state["workspace"]["expanded"] == [str(folder)]
                print(f"Release startup {run} passed for two project windows")
            finally:
                process.terminate()
                process.wait(timeout=10)

    log = root / "launch-services.log"

    def own_processes():
        listing = subprocess.run(["pgrep", "-f", str(EXE)], capture_output=True, text=True)
        result = []
        for pid in listing.stdout.split():
            descriptors = subprocess.run(["lsof", "-a", "-p", pid, "-d", "1,2", "-Fn"],
                                         capture_output=True, text=True)
            if ("n" + str(log)) in descriptors.stdout.splitlines():
                result.append(int(pid))
        return result

    try:
        subprocess.run(["/usr/bin/open", "-n", "-g", "-a", str(BUNDLE),
                        "--stdout", str(log), "--stderr", str(log),
                        "--env", "TEXODUS_NATIVE_CONFIG_DIR=" + str(profile),
                        str(opened), str(second), str(opened)], check=True)
        wait_for(lambda: any(json.loads(path.read_text())["active"] == str(opened) for path in sessions))
        state = [json.loads(path.read_text()) for path in sessions]
        assert sum(s["paths"].count(str(opened)) for s in state) == 1
        assert sum(s["paths"].count(str(second)) for s in state) == 1
        print("Launch Services passed for Unicode file URLs and duplicate routing")
    finally:
        for pid in own_processes():
            os.kill(pid, signal.SIGTERM)
        wait_for(lambda: not own_processes(), seconds=10)
