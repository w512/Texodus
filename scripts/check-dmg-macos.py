#!/usr/bin/env python3
"""Verify the disk image, copy the app off the read-only volume and open a test document."""
import hashlib
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
import time

image = Path(sys.argv[1]).resolve()
checksum = Path(str(image) + ".sha256").read_text().split()[0]
assert hashlib.sha256(image.read_bytes()).hexdigest() == checksum
with tempfile.TemporaryDirectory(prefix="texodus-install-") as directory:
    tmp = Path(directory).resolve()
    mount = tmp / "volume"
    app = tmp / "Texodus.app"
    subprocess.run(["hdiutil", "attach", "-readonly", "-nobrowse", "-quiet",
                    "-mountpoint", mount, image], check=True)
    try:
        assert (mount / "Applications").readlink() == Path("/Applications")
        subprocess.run(["ditto", mount / "Texodus.app", app], check=True)
    finally:
        subprocess.run(["hdiutil", "detach", "-quiet", mount], check=True)
    subprocess.run(["codesign", "--verify", "--strict", "--verbose", app], check=True)
    if "--release" in sys.argv[2:]:
        for artifact in (image, app):
            subprocess.run(["xcrun", "stapler", "validate", artifact], check=True)
        subprocess.run(["spctl", "-a", "-t", "execute", "-vv", app], check=True)
        if shutil.which("syspolicy_check"):
            subprocess.run(["syspolicy_check", "distribution", app], check=True)
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    assert info["CFBundleName"] == "Texodus"
    assert info["CFBundleIdentifier"] == "dev.texodus.editor"
    assert image.name.startswith("Texodus-" + info["CFBundleShortVersionString"] + "-")
    types = info["CFBundleDocumentTypes"]
    assert {ext for t in types for ext in t["CFBundleTypeExtensions"]} == {
        "md", "mkd", "mdown", "markdown", "txt"}
    assert all(t["CFBundleTypeRole"] == "Editor" for t in types)
    doc = tmp / "Тест установки 🌍.md"
    content = "# Texodus\n\nПроверка запуска\n"
    doc.write_text(content)
    profile = tmp / "profile"
    session = profile / "session.json"
    executable = app / "Contents/MacOS" / info["CFBundleExecutable"]
    with subprocess.Popen([executable, doc], cwd=tmp,
                          env=dict(os.environ, TEXODUS_NATIVE_CONFIG_DIR=str(profile))) as process:
        try:
            for _ in range(150):
                assert process.poll() is None
                if session.exists() and json.loads(session.read_text())["active"] == str(doc):
                    break
                time.sleep(0.1)
            else:
                active = json.loads(session.read_text()).get("active") if session.exists() else None
                raise RuntimeError(f"Installed app did not open the test document (active={active!r})")
            assert doc.read_text() == content
        finally:
            process.terminate()
    print("DMG checksum, install link, detached launch, document types and Unicode path passed")
