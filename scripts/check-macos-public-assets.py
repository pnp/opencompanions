#!/usr/bin/env python3
"""Verify synthetic public artwork across signed hosts and a network-free sandboxed reader."""

import json
import plistlib
import subprocess
import uuid

from macos_package_support import assets_group, signing_team
from shared_macos_build import ROOT, no_symlinks, require, signing_settings


def main():
    settings = signing_settings("files")
    group = assets_group(settings["team"])
    output = ROOT / "target/macos-public-assets"
    no_symlinks(output, tree=True)
    output.mkdir(parents=True, exist_ok=True)
    executables = []
    for name, widget in (("PeopleIconProbe", False), ("FilesIconProbe", False),
                         ("WidgetIconProbe", True)):
        app = output / f"{name}.app"
        contents = app / "Contents"
        (contents / "MacOS").mkdir(parents=True, exist_ok=True)
        binary = contents / "MacOS" / name
        sources = ["Shared/PublicFileIcons.swift", "Files/Tests/PublicIconStorageProbe.swift"]
        if not widget:
            sources += ["People/Host/FileTypeIcon.swift", "Shared/CompanionStyle.swift"]
        subprocess.run(
            ["xcrun", "swiftc", "-Osize", "-parse-as-library", "-target", "arm64-apple-macos14.0",
             *(["-DFILES_WIDGET"] if widget else []),
             *[str(ROOT / "macos" / source) for source in sources], "-o", str(binary)], check=True)
        info = {
            "CFBundleIdentifier": f"org.pnp.companions.assets.{name.lower()}",
            "CFBundleExecutable": name, "CFBundleName": name,
            "CFBundlePackageType": "APPL", "CFBundleVersion": "1",
            "LSMinimumSystemVersion": "14.0", "LSUIElement": True,
            "CompanionAssetsAppGroup": group,
        }
        (contents / "Info.plist").write_bytes(plistlib.dumps(info))
        entitlements = {"com.apple.security.application-groups": [group]}
        if widget:
            entitlements["com.apple.security.app-sandbox"] = True
        path = output / f"{name}.entitlements"
        path.write_bytes(plistlib.dumps(entitlements))
        subprocess.run(
            ["codesign", "--force", "--options", "runtime", "--timestamp=none",
             "--sign", settings["identity"], "--entitlements", str(path), str(app)],
            check=True, capture_output=True)
        subprocess.run(["codesign", "--verify", "--strict", str(app)], check=True, capture_output=True)
        require(signing_team(app) == settings["team"], "Unexpected public-assets signer.")
        signature = subprocess.run(
            ["codesign", "-d", "--entitlements", ":-", str(app)], check=True, capture_output=True)
        require(plistlib.loads(signature.stdout) == entitlements,
                "Public artwork probes must not have private account or Keychain permissions.")
        executables.append(binary)
    identifier = str(uuid.uuid4())

    def run(binary, mode):
        result = subprocess.run([str(binary), mode, identifier], check=True,
                                capture_output=True, timeout=30)
        if mode != "cleanup":
            require(json.loads(result.stdout) == {"public_artwork": "passed"},
                    "The public artwork probe did not verify its image.")

    people, files, widget = executables
    try:
        run(people, "write")
        run(files, "read")
        run(widget, "read")
        run(files, "corrupt")
        run(people, "reject")
        run(widget, "reject")
        run(files, "write")
        run(people, "read")
    finally:
        run(people, "cleanup")
    print('{"signed_public_artwork":"passed","applications":3,"private_groups":false,"network":false}')


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error) if not isinstance(error, subprocess.SubprocessError)
                         else "Public artwork validation failed; no private output was printed.") from None
