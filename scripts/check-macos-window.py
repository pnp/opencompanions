#!/usr/bin/env python3
"""Check shared window policy; optionally build synthetic UI probes without launching them."""

import argparse
import pathlib
import plistlib
import shutil
import subprocess

from shared_macos_build import ROOT, no_symlinks


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build-ui-probes", action="store_true")
    parser.add_argument("--output", type=pathlib.Path, default=ROOT / "target/macos-window-check")
    args = parser.parse_args()
    output = args.output.resolve()
    no_symlinks(output, tree=True)
    output.mkdir(parents=True, exist_ok=True)
    binary = output / "CompanionWindowTests"
    subprocess.run([
        "xcrun", "swiftc", "-Osize", "-parse-as-library", "-target", "arm64-apple-macos14.0",
        str(ROOT / "macos/Shared/CompanionWindow.swift"),
        str(ROOT / "macos/Shared/Tests/CompanionWindowTests.swift"), "-o", str(binary),
    ], check=True)
    subprocess.run([str(binary)], check=True, timeout=30)
    if args.build_ui_probes:
        for mode in ("before", "after"):
            name = "CompanionSpaces" + mode.title()
            app = output / (name + ".app")
            executable = app / "Contents/MacOS" / name
            if app.exists():
                raise ValueError("A UI probe already exists; preserve it or choose a fresh check directory.")
            executable.parent.mkdir(parents=True)
            shutil.copy2(binary, executable)
            (app / "Contents/Info.plist").write_bytes(plistlib.dumps({
                "CFBundleIdentifier": "org.pnp.companions.spaces-test." + mode,
                "CFBundleExecutable": name, "CFBundleName": name,
                "CFBundlePackageType": "APPL", "CFBundleVersion": "1",
                "LSMinimumSystemVersion": "14.0", "LSUIElement": True, "ProbeMode": mode,
            }))
            subprocess.run(["codesign", "--force", "--sign", "-", str(app)],
                           check=True, capture_output=True)
            print("Synthetic UI probe built, not launched:", app)


if __name__ == "__main__":
    main()
