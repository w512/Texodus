"""Kill a disposable smoke instance, change its file, then restart the packaged app."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

base = Path(__file__).resolve().parents[1]
bundle = base / "target/release/Texodus.app/Contents/MacOS/texodus-native"
subprocess.run(["cargo", "build", "--release", "--locked", "-p", "texodus-native",
                "--features", "smoke"], cwd=base, check=True)


def wait(process, check):
    for _ in range(250):
        assert process.poll() is None, "editor terminated early"
        if check():
            return
        time.sleep(0.05)
    raise RuntimeError("Timed out waiting for recovery data")


with tempfile.TemporaryDirectory(prefix="texodus-crash-") as directory:
    tmp = Path(directory).resolve()
    (tmp / "target").mkdir()
    with subprocess.Popen([base / "target/release/texodus-native", "--smoke"], cwd=tmp,
                          env=dict(os.environ, TMPDIR=str(tmp), TEXODUS_SMOKE_CRASH="1")) as child:
        profile = tmp / f"texodus-smoke-{child.pid}"
        file = tmp / f"target/smoke-{child.pid}/original.md"
        session = profile / "session.json"

        def drafts():
            state = json.loads(session.read_text())
            return [(profile / "recovery" / bytes(tab["draft"]).hex()).read_text()
                    for tab in state["tabs"] if tab["draft"]]

        try:
            wait(child, lambda: session.exists() and drafts() == ["edited", "🌍 черновик"])
        finally:
            child.kill()
    assert file.read_text() == "original"
    file.write_text("external")
    before = session.stat().st_ino
    with subprocess.Popen([bundle], cwd=tmp, env=dict(os.environ,
                          TEXODUS_NATIVE_CONFIG_DIR=str(profile))) as app:
        try:
            wait(app, lambda: session.stat().st_ino != before)
            time.sleep(2)
            assert app.poll() is None and file.read_text() == "external"
            assert drafts() == ["edited", "🌍 черновик"], "Unexpected recovered drafts: " + repr(drafts())
            tabs = json.loads(session.read_text())["tabs"]
            assert tabs[1]["active"] and tabs[1]["position"]["selection"] == {"start": 5, "end": 13}
            print("SIGKILL and packaged restart preserved both drafts, selection and external file")
        finally:
            app.terminate()

    # Corrupt only the disposable manifest. Give every draft an age beyond the
    # cleanup threshold and verify that the next two launches preserve it.
    recovery = profile / "recovery"
    copies = {p.name: p.read_bytes() for p in recovery.iterdir() if p.is_file()}
    assert len(copies) == 2
    old = time.time() - 8 * 86400
    for name in copies:
        os.utime(recovery / name, (old, old))
    damaged = b'{"tabs":['
    session.write_bytes(damaged)
    for _ in range(2):
        before = session.stat().st_ino
        with subprocess.Popen([bundle], cwd=tmp, env=dict(os.environ,
                              TEXODUS_NATIVE_CONFIG_DIR=str(profile))) as app:
            try:
                wait(app, lambda: session.stat().st_ino != before)
                assert json.loads(session.read_text())["paths"] == []
                archive, = profile.glob("damaged-session-*")
                assert (archive / "session.json").read_bytes() == damaged
                for name, data in copies.items():
                    assert (archive / "recovery" / name).read_bytes() == data
                assert file.read_text() == "external"
            finally:
                app.terminate()
    print("Damaged session and both aged drafts preserved across two packaged restarts")
