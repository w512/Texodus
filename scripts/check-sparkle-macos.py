"""Run the embedded updater against the signed release feed on loopback only."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import plistlib
import subprocess
import tempfile
import shutil
import threading
import time
import uuid
import re

base = Path(__file__).resolve().parents[1]
release = base / "target/release"
source = release / "Texodus.app"
feed = (release / "appcast.xml").read_bytes()


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/test.dmg":
            self.send_response(200)
            self.send_header("Content-Length", str(len(self.server.image)))
            self.end_headers()
            self.wfile.write(self.server.image)
            return
        if not self.path.startswith("/appcast.xml"):
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/xml")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(self.server.feed)
        self.server.checked.set()


with tempfile.TemporaryDirectory(prefix="texodus-update-") as directory, \
        ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    tmp = Path(directory)
    app = tmp / "Texodus.app"
    subprocess.run(["ditto", source, app], check=True)
    plist = app / "Contents/Info.plist"
    info = plistlib.loads(plist.read_bytes())
    build = int(info["CFBundleVersion"])
    assert info["SUFeedURL"] == "https://github.com/w512/texodus/releases/latest/download/appcast.xml"
    assert all(info[k] for k in ("SURequireSignedFeed", "SUVerifyUpdateBeforeExtraction",
                                 "SURequireFeedBundleIdentifier"))
    info["SUFeedURL"] = f"http://127.0.0.1:{server.server_port}/appcast.xml"
    info["NSAppTransportSecurity"] = {"NSAllowsLocalNetworking": True}
    # Sparkle uses CFPreferences by bundle identifier even with a temporary HOME.
    # Give this run its own defaults and ephemeral signing identity.
    probe_id = "dev.texodus.probe." + uuid.uuid4().hex
    info["CFBundleIdentifier"] = probe_id
    key, public = subprocess.check_output(["xcrun", "swift", "-e", """
        import Foundation
        import CryptoKit
        let key = Curve25519.Signing.PrivateKey()
        print(key.rawRepresentation.base64EncodedString())
        print(key.publicKey.rawRepresentation.base64EncodedString())
    """]).splitlines()
    info["SUPublicEDKey"] = public.decode()
    local = tmp / "appcast.xml"
    local.write_bytes(feed.replace(b"dev.texodus.editor", probe_id.encode()))
    tool = base / "target/sparkle-2.11.0/bin/sign_update"
    subprocess.run([tool, "--ed-key-file", "-", local], input=key, check=True)
    feed = local.read_bytes()
    exe = app / "Contents/MacOS" / info["CFBundleExecutable"]
    # First exercise the real Rust application and its background scheduler.
    server.feed = feed
    server.checked = threading.Event()
    info["SUEnableAutomaticChecks"] = True
    plist.write_bytes(plistlib.dumps(info))
    subprocess.run(["codesign", "--force", "--sign", "-", app], check=True)
    env = dict(os.environ, CFFIXED_USER_HOME=str(tmp), HOME=str(tmp),
               TEXODUS_NATIVE_CONFIG_DIR=str(tmp / "profile"))
    with subprocess.Popen([exe], cwd=tmp, env=env) as editor:
        try:
            assert server.checked.wait(15), "No automatic check from Texodus"
            time.sleep(0.5)
            assert editor.poll() is None
            print("Packaged editor automatic check OK", flush=True)
        finally:
            editor.terminate()
    info["SUEnableAutomaticChecks"] = False
    # The probe has a different identifier and is ad hoc signed. Sparkle
    # requires the installer and host to share a signing team. Use the same
    # pinned release's ad hoc framework in this disposable probe only.
    framework = app / "Contents/Frameworks/Sparkle.framework"
    shutil.rmtree(framework)
    subprocess.run(["ditto", tool.parent.parent / "Sparkle.framework", framework], check=True)
    exe.unlink()
    subprocess.run(["xcrun", "clang", "-fobjc-arc", "-framework", "AppKit",
                    "-F", app / "Contents/Frameworks", "-framework", "Sparkle",
                    "-Wl,-rpath,@executable_path/../Frameworks",
                    base / "scripts/sparkle-probe.m", "-o", exe], check=True)
    for number, content, expected in [
            (build - 1, feed, f"available:{build}"),
            (build, feed, "current"),
            (build + 1, feed, "current"),
            (build - 1, feed.replace(b"<title>Texodus", b"<title>Changed"), "error:1000")]:
        server.feed = content
        info["CFBundleVersion"] = str(number)
        plist.write_bytes(plistlib.dumps(info))
        subprocess.run(["codesign", "--force", "--sign", "-", app], check=True)
        result = subprocess.check_output([exe, "-SUEnableAutomaticChecks", "NO"],
                                         text=True, env=env, timeout=22).strip()
        print(f"Installed build {number}, feed build {build}, result {result}", flush=True)
        assert result.startswith(expected), expected
    # Create an isolated upgrade with a unique bundle ID and test signing key.
    # No production URL or production signing key is used by this installer.
    stage = tmp / "image"
    stage.mkdir()
    new_app = stage / "Texodus.app"
    subprocess.run(["ditto", app, new_app], check=True)
    updated = dict(info, CFBundleVersion=str(build), ProbeInstalled=True)
    (new_app / "Contents/Info.plist").write_bytes(plistlib.dumps(updated))
    subprocess.run(["codesign", "--force", "--sign", "-", new_app], check=True)
    disk = tmp / "test.dmg"
    subprocess.run(["hdiutil", "create", "-quiet", "-format", "UDZO", "-fs", "HFS+",
                    "-volname", "TexodusTest", "-srcfolder", stage, disk], check=True)
    signature = subprocess.check_output([tool, "--ed-key-file", "-", "-p", disk], input=key).strip()
    server.image = disk.read_bytes()
    url = f"http://127.0.0.1:{server.server_port}/test.dmg".encode()
    xml = re.sub(rb'url="[^"]+"', b'url="' + url + b'"', feed)
    xml = re.sub(rb'length="[0-9]+"', b'length="%d"' % len(server.image), xml)
    xml = re.sub(rb'edSignature="[^"]+"', b'edSignature="' + signature + b'"', xml)
    assert b"https://github.com/" not in xml
    local.write_bytes(xml)
    subprocess.run([tool, "--ed-key-file", "-", local], input=key, check=True)
    server.feed = local.read_bytes()
    subprocess.run([exe, "-SUEnableAutomaticChecks", "NO"], env=dict(env, TEXODUS_TEST_INSTALL="1"),
                   cwd=tmp, timeout=45, check=True)
    for _ in range(120):
        if (tmp / "restarted").exists():
            break
        time.sleep(0.1)
    assert plistlib.loads(plist.read_bytes()).get("ProbeInstalled")
    assert (tmp / "restarted").read_text() == "ok"
    print("Local signed test DMG installed and relaunched OK")
    server.shutdown()
    subprocess.run(["defaults", "delete", probe_id], check=False)
    print("Signed feed, version ordering, tampering, cancellation and continuation OK")
