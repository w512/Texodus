# Releasing Texodus

GitHub Actions builds Windows and Linux packages. The local macOS release script signs and notarizes the app and disk image, prepares a signed Sparkle feed and tests the result locally. Publication is a separate step.

## Prepare a build

1. Set the same version in both workspace packages and in `benches/core/Cargo.toml`. Run `python3 scripts/build-number.py next`: it increments `crates/texodus-native/build-number` when the code differs from the previous build. Commit the new number before tagging. Sparkle compares this integer.
2. Update the lockfiles, changelog, screenshots and release notes. Check that the release tag matches the intended version.
3. Run the tests in [README.md](README.md) on an Apple Silicon Mac with the pinned Rust toolchain, Xcode and Metal installed. Finish the window tests before running the installer checks.

## Build Windows and Linux packages

Push the reviewed changes to master and check **Native checks**. To test packaging before tagging, run **Actions → Desktop packages → Run workflow** on master. Download the two workflow artifacts to test on clean x64 machines. Manual runs do not create or modify a release.

After verification, tag the tested commit. For 5.2.2, run:

```sh
git tag -a v5.2.2 -m "Texodus 5.2.2"
git push origin refs/tags/v5.2.2
```

The tag must match the native package version. Both packaging jobs must succeed before the workflow creates a draft with [RELEASE_NOTES.md](RELEASE_NOTES.md). A rerun updates only these four files in the draft and refuses to change a published release.

- `Texodus-5.2.2-x64-setup.exe` (unsigned Windows NSIS installer)
- `Texodus-5.2.2_amd64.deb`
- `Texodus-5.2.2-x86_64.AppImage`
- `SHA256SUMS.txt` for the three packages above

Test installation, opening and saving Markdown, and uninstallation. On Linux, test the AppImage separately. If a job fails, inspect the logs before retrying. Do not publish a partial release.

## macOS signing setup

Use an existing Developer ID Application certificate, the Apple notary credentials for its team and the Sparkle signing key for the public key in `scripts/package-macos.sh`. Keep private keys and account credentials outside the checkout. The Sparkle Keychain account is `dev.texodus.editor`.

```sh
security find-identity -v -p codesigning
xcrun notarytool store-credentials dev.texodus.editor.notary
```

The second command is needed only when setting up a new Keychain profile. Set `TEXODUS_NOTARY_PROFILE` to use another profile.

## Create the macOS files locally

```sh
export TEXODUS_SIGN_IDENTITY="<Developer ID Application certificate fingerprint>"
python3 scripts/release-macos.py
```

The script submits the application ZIP to Apple, attaches its ticket, builds and signs the DMG, then submits the image and attaches its ticket. Leave the app closed until both tickets have been attached. The final checksum and Sparkle signature cover the completed disk image.

If interrupted, use `python3 scripts/release-macos.py --resume` for the same build. The default tag is `v` followed by the package version. If using a custom tag, pass the same `--tag` on both invocations. Retain the local notarization records until verification finishes.

For additional testing, run `xcrun swift scripts/check-dialogs-macos.swift` from an Accessibility-enabled terminal with the test window active. This checks saving, external conflicts, cancelling a quit and retrying a failed session write.

## Read crash reports

The packages carry no function names. Keep the full copy of every release: `target/notary-<build>/texodus-native.symbols` for macOS and the `symbols-Linux` and `symbols-Windows` artifacts of the Desktop packages workflow, which GitHub deletes after 90 days. On macOS, take the load address and the frame addresses from the report:

```sh
atos -arch arm64 -o target/notary-<build>/texodus-native.symbols -l <load address> <address>
```

## Publish after approval

Edit the existing draft and attach the three files in `target/notary-<build>/assets/`. Do not upload notarization logs, credentials or test archives. For version 5.2.2, use tag `v5.2.2` and the [release notes](RELEASE_NOTES.md).

- `Texodus-5.2.2-arm64.dmg`
- `Texodus-5.2.2-arm64.dmg.sha256`
- `appcast.xml`

Verify the DMG checksum before uploading. The GitHub release must be marked latest for the app's [feed URL](https://github.com/w512/texodus/releases/latest/download/appcast.xml) to resolve to it. Confirm that the draft contains all seven assets before publishing.

After publishing, compare the downloaded files with the local assets. Check installation on a clean Mac and updating from an earlier Sparkle-enabled build. Any change to the disk image requires a new checksum and a newly signed feed.
