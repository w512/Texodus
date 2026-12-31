#!/usr/bin/env python3
"""Build a Developer ID distribution, notarize both layers and sign the final feed."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import time

os.chdir(Path(__file__).resolve().parents[1])
release = Path("target/release")
app = release / "Texodus.app"
manifest = Path("crates/texodus-native")
build = (manifest / "build-number").read_text().strip()
version = re.search(r'^version = "([^"]+)"', (manifest / "Cargo.toml").read_text(), re.M)[1]
image = release / f"Texodus-{version}-arm64.dmg"
state = Path(f"target/notary-{int(build)}")
profile = os.environ.get("TEXODUS_NOTARY_PROFILE", "dev.texodus.editor.notary")


def run(*cmd):
    subprocess.run(cmd, check=True)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def signing_info(path):
    run("codesign", "--verify", "--deep", "--strict", path)
    result = subprocess.check_output(["codesign", "-dv", "--verbose=4", path],
                                     stderr=subprocess.STDOUT, text=True)
    if "Authority=Developer ID Application:" not in result or "Timestamp=" not in result:
        raise SystemExit(f"Expected timestamped Developer ID signature on {path}")
    if path == app and "(runtime)" not in result:
        raise SystemExit("Hardened runtime is required")
    return re.search(r"^TeamIdentifier=(.+)$", result, re.M)[1]


def notarize(kind, archive, target):
    receipt = state / f"{kind}.json"
    log = state / f"{kind}-log.json"
    auth = ["-p", profile]
    if not receipt.exists():
        output = subprocess.check_output(["xcrun", "notarytool", "submit", archive,
                                          *auth, "--no-wait", "-f", "json"])
        receipt.write_bytes(output)
    job = json.loads(receipt.read_bytes())["id"]
    print(f"{kind} submission {job}", flush=True)
    if not log.exists():
        status = json.loads(subprocess.check_output(
            ["xcrun", "notarytool", "wait", job, *auth, "--timeout", "30m", "-f", "json"]))
        print(kind, status["status"], flush=True)
        run("xcrun", "notarytool", "log", job, *auth, log)
    data = json.loads(log.read_bytes())
    if data["jobId"] != job or data["status"] != "Accepted":
        raise SystemExit(f"Not accepted. Inspect {log}")
    # Match the exact binaries even on resume after another build or stapling.
    tickets = {entry["path"]: entry["cdhash"] for entry in data["ticketContents"]
               if entry.get("arch", "arm64") == "arm64"}
    binaries = [(app, archive.name + "/Texodus.app")]
    if kind == "dmg":
        binaries.append((target, archive.name))
    for binary, path in binaries:
        signature = subprocess.check_output(["codesign", "-dv", "--verbose=4", binary],
                                            stderr=subprocess.STDOUT, text=True)
        if re.search(r"^CDHash=(.+)$", signature, re.M)[1] != tickets.get(path):
            raise SystemExit(f"Signed code mismatch for {path}")
    if kind == "app" and data["sha256"] != digest(archive):
        raise SystemExit("Archive changed after submission")
    if kind == "dmg" and data["sha256"] != digest(archive):
        # Stapling modifies the disk image. Accept only the recorded final bytes.
        previous = state / "stapled.sha256"
        if not previous.exists() or previous.read_text() != digest(archive):
            raise SystemExit("Disk image changed after submission")
    elif subprocess.run(["xcrun", "stapler", "validate", target],
                        capture_output=True).returncode != 0:
        for attempt in range(5):
            if subprocess.run(["xcrun", "stapler", "staple", target]).returncode == 0:
                break
            time.sleep(5 * (attempt + 1))
    run("xcrun", "stapler", "validate", target)
    if kind == "dmg":
        (state / "stapled.sha256").write_text(digest(archive))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--resume", action="store_true", help="continue this build after interruption")
    parser.add_argument("--tag", default=f"v{version}")
    args = parser.parse_args()
    if not os.environ.get("TEXODUS_SIGN_IDENTITY"):
        parser.error("Set TEXODUS_SIGN_IDENTITY to a Developer ID Application certificate fingerprint")
    if not re.fullmatch(r"[a-zA-Z0-9._-]+", args.tag):
        parser.error("Invalid GitHub release tag")
    if state.exists() and not args.resume:
        parser.error(f"{state} already exists. Use --resume or increment the build number")
    state.mkdir(parents=True, exist_ok=True)
    archive = state / "Texodus.zip"
    if not (state / "app.json").exists():
        run("./scripts/package-macos.sh")
        shutil.copy2(release / "texodus-native.symbols", state)
        archive.unlink(missing_ok=True)
        run("ditto", "-c", "-k", "--keepParent", app, archive)
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    if (info["CFBundleIdentifier"], info["CFBundleVersion"], info["CFBundleShortVersionString"]) != (
            "dev.texodus.editor", build, version):
        raise SystemExit("Unexpected application or version. Do not mix release builds")
    team = signing_info(app)
    framework = app / "Contents/Frameworks/Sparkle.framework"
    helpers = framework / "Versions/Current"
    for component in (framework, helpers / "Autoupdate", helpers / "Updater.app",
                      helpers / "XPCServices/Installer.xpc", helpers / "XPCServices/Downloader.xpc"):
        if signing_info(component) != team:
            raise SystemExit(f"Signing team mismatch for {component}")
    print("Application and Sparkle signing teams match", flush=True)
    notarize("app", archive, app)
    run("spctl", "-a", "-t", "execute", "-vv", app)
    if not (state / "dmg.json").exists():
        run("./scripts/dmg-macos.sh", "--stapled-app")
    if signing_info(image) != team:
        raise SystemExit("Mismatched signing team")
    notarize("dmg", image, image)
    run("spctl", "-a", "-t", "open", "--context", "context:primary-signature", "-vv", image)
    run("hdiutil", "verify", "-quiet", image)
    checksum = Path(str(image) + ".sha256")
    checksum.write_text(f"{digest(image)}  {image.name}\n")
    run("./scripts/appcast-macos.sh", args.tag)
    run("python3", "scripts/check-dmg-macos.py", image, "--release")
    run("python3", "scripts/check-sparkle-macos.py")
    run("python3", "scripts/check-project-startup-macos.py")
    try:
        run("python3", "scripts/check-recovery-macos.py")
    finally:
        run("cargo", "build", "--release", "--locked", "-p", "texodus-native")
    output = state / "assets"
    output.mkdir(exist_ok=True)
    for artifact in (image, checksum, release / "appcast.xml"):
        shutil.copy2(artifact, output)
    print(f"Verified files for {args.tag} in {output}. Nothing published.")


if __name__ == "__main__":
    main()
