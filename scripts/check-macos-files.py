#!/usr/bin/env python3
"""Headless Files tests and signed bundle checks. Live Graph refresh is opt-in."""

import argparse
import json
import os
import pathlib
import plistlib
import subprocess
import uuid

from macos_app_icon import files_icon
from macos_package_support import signing_team
from shared_macos_build import (
    ROOT, bundle_build_number, no_symlinks, require, signing_settings, verify_native,
)

OUTPUT = ROOT / "target/macos-files"


def status(name, **details):
    print(json.dumps({name: "passed", **details}))


def check_bundle(preview):
    no_symlinks(preview)
    app = preview / "Files.app"
    extension = app / "Contents/PlugIns/FilesWidget.appex"
    host_info = None
    team = signing_team(app)
    for bundle, identifier, kind in (
        (app, "org.pnp.companions.files", "APPL"),
        (extension, "org.pnp.companions.files.widget", "XPC!"),
    ):
        no_symlinks(bundle, tree=True)
        subprocess.run(["codesign", "--verify", "--deep", "--strict", str(bundle)],
                       capture_output=True, check=True)
        require(signing_team(bundle) == team, "Host/widget signing teams differ.")
        info = plistlib.loads((bundle / "Contents/Info.plist").read_bytes())
        require(info.get("CFBundleIdentifier") == identifier
                and info.get("CFBundlePackageType") == kind, "Unexpected bundle identity or type.")
        require(info.get("LSMinimumSystemVersion") == "14.0", "Unexpected deployment target.")
        signature = subprocess.run(["codesign", "-d", "--entitlements", ":-", str(bundle)],
                                   capture_output=True, check=True)
        entitlements = plistlib.loads(signature.stdout)
        for info_key, people_info_key, entitlement, suffix in (
            ("CompanionAppGroup", "CompanionPeopleAppGroup",
             "com.apple.security.application-groups", "shared"),
            ("CompanionKeychainGroup", "CompanionPeopleKeychainGroup",
             "keychain-access-groups", "cache"),
        ):
            expected = f"{team}.org.pnp.companions.files.{suffix}"
            expected_groups = [expected]
            if entitlement == "com.apple.security.application-groups":
                assets = f"{team}.org.pnp.companions.assets"
                require(info.get("CompanionAssetsAppGroup") == assets,
                        "Public artwork metadata must match the signing team.")
                expected_groups.append(assets)
            if bundle == app:
                people_group = f"{team}.org.pnp.companions.people.{suffix}"
                require(info.get(people_info_key) == people_group,
                        "People cache metadata must match the Files host signing team.")
                expected_groups.append(people_group)
            else:
                require(people_info_key not in info,
                        "The widget must not declare People cache access.")
            require(info.get(info_key) == expected
                    and entitlements.get(entitlement) == expected_groups,
                    "Files storage identity or entitlement mismatch.")
        require(not entitlements.get("com.apple.security.get-task-allow"),
                "Debug entitlement is not permitted in this Release preview.")
        if bundle == extension:
            require(entitlements.get("com.apple.security.app-sandbox") is True,
                    "The widget must be sandboxed.")
            require(not any(entitlements.get(key) for key in (
                "com.apple.security.network.client", "com.apple.security.network.server",
                "com.apple.security.inherit",
            )), "The widget must not have network or inherited permissions.")
            require(info.get("NSExtension", {}).get("NSExtensionPointIdentifier")
                    == "com.apple.widgetkit-extension", "Missing WidgetKit discovery metadata.")
        else:
            host_info = info
            require(not entitlements.get("com.apple.security.app-sandbox"),
                    "The native-worker host must not be sandboxed.")
            require(info.get("CFBundleExecutable") == "Files", "Unexpected host executable.")
            require(info.get("CFBundleIconFile") == "Files.icns"
                    and (app / "Contents/Resources/Files.icns").read_bytes()
                    == files_icon(ROOT / "res/app/files.ico"), "Files icon mismatch.")
            require(info.get("CFBundleURLTypes") == [{
                "CFBundleURLName": "org.pnp.companions.files",
                "CFBundleURLSchemes": ["opencompanion-files"],
            }], "Unexpected Files URL scheme.")
            require(uuid.UUID(info.get("CompanionClientID", "")).int != 0,
                    "Invalid native client ID.")
    require(host_info is not None, "Missing host metadata.")
    worker = verify_native(preview, host_info)
    status("files_bundle_contract", bundles=2)
    return app, worker


def check_synthetic(render_directory=None):
    sources = [
        "People/Host/FileTypeIcon.swift", "Files/Widget/FilesWidget.swift",
        "People/Shared/PeopleSnapshot.swift", "People/Shared/ProfilePhotos.swift",
        "People/Shared/SharedStore.swift",
        "People/Shared/PeopleCachePolicy.swift",
    ]
    sources = [ROOT / "macos" / source for source in sources]
    sources += sorted(path for path in (ROOT / "macos/Files/Host").glob("*.swift")
                      if path.name != "FilesApp.swift")
    sources += sorted((ROOT / "macos/Shared").glob("*.swift"))
    sources += sorted((ROOT / "macos/Files/Shared").glob("*.swift"))
    tests = [
        ROOT / "macos/Files/Tests/ValidationTests.swift",
        ROOT / "macos/People/Tests/PhotoFixtures.swift",
    ]
    for name in ("IconTests.swift", "QueryCacheTests.swift", "CacheFlowTests.swift",
                 "PeopleSharingTests.swift"):
        additional = ROOT / "macos/Files/Tests" / name
        if additional.is_file():
            tests.append(additional)
    require(all(path.is_file() for path in sources + tests),
            "Files Swift sources and validation tests must exist before checking.")
    binary = OUTPUT / "ValidationTests"
    no_symlinks(binary)
    subprocess.run(
        ["xcrun", "swiftc", "-Osize", "-parse-as-library", "-DFILES_TESTS",
         "-target", "arm64-apple-macos14.0", *map(str, sources + tests), "-o", str(binary)],
        check=True,
    )
    arguments = [str(binary)]
    if render_directory is not None:
        no_symlinks(render_directory, tree=True)
        render_directory.mkdir(parents=True, exist_ok=True)
        arguments.append(str(render_directory))
    subprocess.run(arguments, check=True, timeout=90 if render_directory is not None else 30)
    status("files_synthetic_tests")


def check_private_pipe(worker, environment):
    malformed = b"OCPS01\r\n" + (1).to_bytes(4, "little") + b"{"
    cases = 0
    for mode in ("--files-search", "--files-smart"):
        for request in (b"incorrect", malformed):
            result = subprocess.run([str(worker), mode], input=request,
                                    capture_output=True, env=environment, timeout=5)
            require(result.returncode != 0 and not result.stdout,
                    "Worker accepted an invalid private request.")
            cases += 1
        with open(os.devnull, "wb") as regular:
            result = subprocess.run([str(worker), mode], input=malformed, stdout=regular,
                                    stderr=subprocess.PIPE, env=environment, timeout=5)
            require(result.returncode != 0, "Worker accepted non-pipe output.")
            cases += 1
    status("files_private_pipe_rejection", cases=cases)


def check_storage(app, environment):
    settings = signing_settings("files")
    require(settings["team"] == signing_team(app), "Storage signer must match the host team.")
    host_info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    require(host_info["CompanionAppGroup"] == settings["group"]
            and host_info["CompanionKeychainGroup"] == settings["keychain"],
            "Storage reader must use the host's Files storage groups.")
    reader = OUTPUT / "FilesStorageReader.app"
    identifier = "org.pnp.companions.files.storage-reader"
    version = bundle_build_number(reader, identifier)
    contents = reader / "Contents"
    (contents / "MacOS").mkdir(parents=True, exist_ok=True)
    binary = contents / "MacOS/FilesStorageReader"
    info = {
        "CFBundleIdentifier": identifier,
        "CFBundleExecutable": "FilesStorageReader",
        "CFBundleName": "Files Storage Reader",
        "CFBundlePackageType": "APPL",
        "CFBundleVersion": str(version),
        "LSMinimumSystemVersion": "14.0",
        "LSUIElement": True,
        "CompanionAppGroup": host_info["CompanionAppGroup"],
        "CompanionKeychainGroup": host_info["CompanionKeychainGroup"],
    }
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    sources = [
        "Shared/SnapshotStore.swift", "Files/Shared/FilesSnapshot.swift", "Files/Shared/FilesFilters.swift",
        "Files/Shared/FilesQueryCache.swift",
        "Files/Tests/FilesCacheDiagnostics.swift",
        "Files/Tests/StorageReader.swift",
    ]
    subprocess.run(
        ["xcrun", "swiftc", "-Osize", "-parse-as-library", "-target", "arm64-apple-macos14.0",
         *[str(ROOT / "macos" / source) for source in sources], "-o", str(binary)], check=True,
    )
    entitlements = {
        "com.apple.security.app-sandbox": True,
        "com.apple.security.application-groups": [host_info["CompanionAppGroup"]],
        "keychain-access-groups": [host_info["CompanionKeychainGroup"]],
    }
    entitlement_path = OUTPUT / "FilesStorageReader.entitlements"
    no_symlinks(entitlement_path)
    entitlement_path.write_bytes(plistlib.dumps(entitlements))
    subprocess.run(
        ["codesign", "--force", "--options", "runtime", "--timestamp=none",
         "--sign", settings["identity"], "--entitlements", str(entitlement_path), str(reader)],
        check=True, capture_output=True,
    )
    subprocess.run(["codesign", "--verify", "--strict", str(reader)], check=True, capture_output=True)
    require(signing_team(reader) == settings["team"], "Unexpected storage reader signing team.")
    signature = subprocess.run(["codesign", "-d", "--entitlements", ":-", str(reader)],
                               check=True, capture_output=True)
    require(plistlib.loads(signature.stdout) == entitlements,
            "Storage reader must have only the sandbox and shared-storage entitlements.")
    subprocess.run([str(app / "Contents/MacOS/Files"), "--check-storage"],
                   check=True, capture_output=True, env=environment, timeout=30)
    result = subprocess.run([str(binary)], check=True, capture_output=True,
                            env=environment, timeout=30)
    require(json.loads(result.stdout) == {"sandboxed_files_cache": "passed"},
            "The sandboxed reader did not verify the synthetic snapshot.")
    status("files_signed_storage", applications=2, sandboxed_reader=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--preview", type=pathlib.Path, default=OUTPUT / "preview",
                        help="Directory containing Files.app and its auth sibling.")
    parser.add_argument("--synthetic-only", action="store_true",
                        help="Compile and run the offline Swift tests without a signed bundle.")
    parser.add_argument("--render-directory", type=pathlib.Path,
                        help="Also run synthetic PNG/OCR checks and save their output here.")
    parser.add_argument("--storage", action="store_true",
                        help="Verify synthetic host storage from a separately signed sandboxed reader.")
    parser.add_argument("--live", action="store_true",
                        help="Opt in to the built host's Graph-only --refresh-only check; no Work IQ.")
    args = parser.parse_args()
    require(not args.synthetic_only or not (args.live or args.storage),
            "--synthetic-only cannot be combined with --storage or --live.")
    no_symlinks(OUTPUT)
    OUTPUT.mkdir(parents=True, exist_ok=True)
    check_synthetic(args.render_directory)
    if args.synthetic_only:
        print('{"signed_bundle":"skipped","live_graph":"skipped","workiq":"not_requested"}')
        return
    app, worker = check_bundle(args.preview.absolute())
    environment = {key: value for key, value in os.environ.items()
                   if not key.startswith(("DYLD_", "OPENCOMPANION_"))}
    check_private_pipe(worker, environment)
    executable = app / "Contents/MacOS/Files"
    if args.storage:
        check_storage(app, environment)
    if args.live:
        subprocess.run([str(executable), "--refresh-only"], check=True, capture_output=True,
                       env=environment, timeout=100)
        status("files_live_graph_refresh")
    else:
        print('{"live_graph":"skipped","workiq":"not_requested"}')


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error) if not isinstance(error, subprocess.SubprocessError)
                         else "Files validation command failed; no private output was printed.") from None
