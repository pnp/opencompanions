#!/usr/bin/env python3
"""Build a signed local Files app/widget. Never installs, registers or publishes."""

import argparse
import json
import plistlib
import re
import shutil
import subprocess

from macos_app_icon import files_icon
from shared_macos_build import (
    ROOT, build_configuration, bundle_build_number, native_client_id, no_symlinks,
    preview_path, private_file, require, sign_preview, signing_settings,
    size_receipt, stage_native, verify_native,
)


def files_build_configuration(output, settings, values):
    people_group = f'{settings["team"]}.org.pnp.companions.people.shared'
    people_keychain = f'{settings["team"]}.org.pnp.companions.people.cache'
    config, host, widget = build_configuration(output, "Files", settings, {
        **values,
        "COMPANION_PEOPLE_APP_GROUP": people_group,
        "COMPANION_PEOPLE_KEYCHAIN_GROUP": people_keychain,
    })
    entitlements = plistlib.loads(host.read_bytes())
    entitlements["com.apple.security.application-groups"].append(people_group)
    entitlements["keychain-access-groups"].append(people_keychain)
    host.write_bytes(plistlib.dumps(entitlements))
    return config, host, widget


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--preview-name", default="preview",
                        help="Output directory name under target/macos-files.")
    args = parser.parse_args()
    output = ROOT / "target/macos-files"
    preview = preview_path(output, args.preview_name)
    app = preview / "Files.app"
    build_number = bundle_build_number(app, "org.pnp.companions.files")
    bundle_build_number(preview / "FilesWidget.appex", "org.pnp.companions.files.widget")
    client = native_client_id()
    require(shutil.which("xcodegen"), "Install the existing build-only xcodegen prerequisite first.")
    running = subprocess.run(["pgrep", "-f", re.escape(str(app / "Contents/MacOS/Files"))],
                             capture_output=True)
    require(running.returncode == 1, "Quit the Files preview before rebuilding it.")
    no_symlinks(output)
    no_symlinks(output / "DerivedData")
    no_symlinks(output / "OpenCompanionFiles.xcodeproj", tree=True)
    output.mkdir(parents=True, exist_ok=True)
    log = output / "build.log"
    with private_file(log) as stream:
        def run(arguments):
            result = subprocess.run(arguments, stdout=stream, stderr=subprocess.STDOUT)
            require(result.returncode == 0, f"Build step failed; see private log: {log}")

        run(["python3", str(ROOT / "scripts/check-macos-widget-storage.py")])
        settings = signing_settings("files")
        run(["bash", str(ROOT / "scripts/build-macos-auth-native.sh"), "--files"])
        worker, worker_hash, sdk_hash = stage_native(ROOT / "target/macos-files-native",
                                                    preview / "auth")
        config, host, widget = files_build_configuration(output, settings, {
            "COMPANION_BUILD_NUMBER": str(build_number),
            "COMPANION_AUTH_CLIENT_ID": client,
            "COMPANION_WORKER_NAME": worker,
            "COMPANION_WORKER_SHA256": worker_hash,
            "COMPANION_SDK_SHA256": sdk_hash,
        })
        run(["xcodegen", "generate", "--spec", str(ROOT / "macos/files-project.yml"),
             "--project", str(output)])
        run(["xcodebuild", "-project", str(output / "OpenCompanionFiles.xcodeproj"),
             "-scheme", "Files", "-configuration", "Release",
             "-destination", "platform=macOS,arch=arm64",
             "-derivedDataPath", str(output / "DerivedData"), "-xcconfig", str(config),
             "CONFIGURATION_BUILD_DIR=" + str(preview), "-jobs", "2", "-quiet", "build"])
        resources = app / "Contents/Resources"
        resources.mkdir(exist_ok=True)
        (resources / "Files.icns").write_bytes(files_icon(ROOT / "res/app/files.ico"))
        app, extension = sign_preview(preview, "Files", settings, host, widget, run)
        verify_native(preview, plistlib.loads((app / "Contents/Info.plist").read_bytes()))
    print(json.dumps(size_receipt(output, app, extension, worker), indent=2))
    print("Keep Files.app and its auth sibling together. No app or widget was registered.")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error) if not isinstance(error, subprocess.SubprocessError)
                         else "Native verification failed.") from None
