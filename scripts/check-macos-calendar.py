#!/usr/bin/env python3
"""Headless Calendar tests and signed bundle checks. Live Graph refresh is opt-in."""

import argparse
import json
import os
import pathlib
import plistlib
import subprocess
import uuid

from macos_app_icon import calendar_icon
from macos_package_support import signing_team
from shared_macos_build import (
    ROOT, bundle_build_number, no_symlinks, require, signing_settings, verify_native,
)

OUTPUT = ROOT / "target/macos-calendar"
HOST_SHARED_SOURCES = [
    "Shared/SnapshotStore.swift", "Shared/CompanionStyle.swift",
    "Shared/CompanionWindow.swift",
    "Shared/WorkerRequest.swift", "Shared/WorkerFailure.swift",
    "Shared/SnapshotFetchLease.swift", "Shared/PeopleRefreshCoordinator.swift",
    "Shared/PeopleRefreshConsumer.swift",
    "People/Shared/PeopleSnapshot.swift", "People/Shared/ProfilePhotos.swift",
    "People/Shared/SharedStore.swift", "People/Shared/AvatarView.swift",
    "People/Shared/PeopleStyle.swift",
    "People/Shared/PeopleCachePolicy.swift",
]
LIVE_FAILURE_STAGES = frozenset({
    "native_broker", "native_callback_deadline", "credential_expired",
    "graph_http", "http_transport", "http_response_too_large",
    "graph_owner_response", "graph_owner_mismatch", "calendar_request",
    "calendar_owner_mismatch", "calendar_response", "calendar_next_link",
    "calendar_page_limit", "calendar_event_limit", "calendar_reply_limit",
    "calendar_event_validation", "calendar_decode", "calendar_snapshot_validation",
    "calendar_frame", "calendar_deadline",
    "calendar_worker_exit", "calendar_stale_refresh", "calendar_keychain",
    "calendar_cache_lock", "calendar_host",
})


def status(name, **details):
    print(json.dumps({name: "passed", **details}))


def check_bundle(preview):
    no_symlinks(preview)
    app = preview / "Calendar.app"
    extension = app / "Contents/PlugIns/CalendarWidget.appex"
    host_info = None
    team = signing_team(app)
    for bundle, identifier, kind, executable in (
        (app, "org.pnp.companions.calendar", "APPL", "Calendar"),
        (extension, "org.pnp.companions.calendar.widget", "XPC!", "CalendarWidget"),
    ):
        no_symlinks(bundle, tree=True)
        subprocess.run(["codesign", "--verify", "--deep", "--strict", str(bundle)],
                       capture_output=True, check=True)
        require(signing_team(bundle) == team, "Host/widget signing teams differ.")
        info = plistlib.loads((bundle / "Contents/Info.plist").read_bytes())
        require(info.get("CFBundleIdentifier") == identifier
                and info.get("CFBundlePackageType") == kind
                and info.get("CFBundleExecutable") == executable,
                "Unexpected bundle identity, executable or type.")
        require(info.get("LSMinimumSystemVersion") == "14.0", "Unexpected deployment target.")
        require("CompanionAssetsAppGroup" not in info,
                "Calendar must not declare public artwork storage.")
        signature = subprocess.run(["codesign", "-d", "--entitlements", ":-", str(bundle)],
                                   capture_output=True, check=True)
        entitlements = plistlib.loads(signature.stdout)
        expected_entitlements = {}
        for info_key, people_info_key, entitlement, suffix in (
            ("CompanionAppGroup", "CompanionPeopleAppGroup",
             "com.apple.security.application-groups", "shared"),
            ("CompanionKeychainGroup", "CompanionPeopleKeychainGroup",
             "keychain-access-groups", "cache"),
        ):
            expected = f"{team}.org.pnp.companions.calendar.{suffix}"
            expected_groups = [expected]
            if bundle == app:
                people_group = f"{team}.org.pnp.companions.people.{suffix}"
                require(info.get(people_info_key) == people_group,
                        "People cache metadata must match the Calendar host signing team.")
                expected_groups.append(people_group)
            else:
                require(people_info_key not in info,
                        "The widget must not declare People cache access.")
            require(info.get(info_key) == expected, "Calendar storage metadata mismatch.")
            expected_entitlements[entitlement] = expected_groups
        if bundle == extension:
            expected_entitlements["com.apple.security.app-sandbox"] = True
            require(info.get("NSExtension", {}).get("NSExtensionPointIdentifier")
                    == "com.apple.widgetkit-extension", "Missing WidgetKit discovery metadata.")
        else:
            host_info = info
            require(info.get("CFBundleIconFile") == "Calendar.icns"
                    and (app / "Contents/Resources/Calendar.icns").read_bytes()
                    == calendar_icon(ROOT / "res/app/calendar.ico"), "Calendar icon mismatch.")
            require(info.get("CFBundleURLTypes") == [{
                "CFBundleURLName": "org.pnp.companions.calendar",
                "CFBundleURLSchemes": ["opencompanion-calendar"],
            }], "Unexpected Calendar URL scheme.")
            require(uuid.UUID(info.get("CompanionClientID", "")).int != 0,
                    "Invalid native client ID.")
        require(entitlements == expected_entitlements,
                "Calendar entitlements must contain only the approved storage and sandbox scope.")
    require(host_info is not None, "Missing host metadata.")
    worker = verify_native(preview, host_info)
    status("calendar_bundle_contract", bundles=2)
    return app, worker


def check_synthetic(render_directory=None):
    sources = [ROOT / "macos" / name for name in HOST_SHARED_SOURCES]
    sources.append(ROOT / "macos/People/Tests/PhotoFixtures.swift")
    sources += sorted(path for path in (ROOT / "macos/Calendar/Host").glob("*.swift")
                      if path.name != "CalendarApp.swift")
    for directory in ("Shared", "Widget", "Tests"):
        sources += sorted(path for path in (ROOT / "macos/Calendar" / directory).glob("*.swift")
                          if path.name != "StorageReader.swift")
    require((ROOT / "macos/Calendar/Tests/ValidationTests.swift") in sources
            and all(path.is_file() for path in sources),
            "Calendar Swift sources and validation tests must exist before checking.")
    binary = OUTPUT / "ValidationTests"
    no_symlinks(binary)
    subprocess.run(
        ["xcrun", "swiftc", "-Osize", "-parse-as-library", "-DCALENDAR_TESTS",
         "-target", "arm64-apple-macos14.0", *map(str, sources), "-o", str(binary)],
        check=True,
    )
    arguments = [str(binary)]
    if render_directory is not None:
        render_directory = render_directory.absolute()
        no_symlinks(render_directory, tree=True)
        render_directory.mkdir(parents=True, exist_ok=True)
        arguments.append(str(render_directory))
    subprocess.run(arguments, check=True, cwd=ROOT,
                   timeout=90 if render_directory is not None else 30)
    status("calendar_synthetic_tests")


def check_private_pipe(worker, environment):
    malformed = b"OCPS01\r\n" + (1).to_bytes(4, "little") + b"{"
    cases = 0
    for mode in ("--calendar-window", "--calendar-search", "--verify-owner"):
        # Owner verification accepts a magic-only request: never send valid magic to it.
        requests = (b"incorrect", b"OCPS") if mode == "--verify-owner" else (b"incorrect", malformed)
        for request in requests:
            result = subprocess.run([str(worker), mode], input=request,
                                    capture_output=True, env=environment, timeout=5)
            require(result.returncode != 0 and not result.stdout,
                    "Worker accepted an invalid private request.")
            cases += 1
        with open(os.devnull, "wb") as regular:
            result = subprocess.run([str(worker), mode], input=b"incorrect", stdout=regular,
                                    stderr=subprocess.PIPE, env=environment, timeout=5)
            require(result.returncode != 0, "Worker accepted non-pipe output.")
            cases += 1
    status("calendar_private_pipe_rejection", cases=cases)


def check_storage(app, environment):
    settings = signing_settings("calendar")
    require(settings["team"] == signing_team(app), "Storage signer must match the host team.")
    host_info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    require(host_info["CompanionAppGroup"] == settings["group"]
            and host_info["CompanionKeychainGroup"] == settings["keychain"],
            "Storage reader must use the host's Calendar storage groups.")
    reader = OUTPUT / "CalendarStorageReader.app"
    identifier = "org.pnp.companions.calendar.storage-reader"
    version = bundle_build_number(reader, identifier)
    contents = reader / "Contents"
    (contents / "MacOS").mkdir(parents=True, exist_ok=True)
    binary = contents / "MacOS/CalendarStorageReader"
    info = {
        "CFBundleIdentifier": identifier,
        "CFBundleExecutable": "CalendarStorageReader",
        "CFBundleName": "Calendar Storage Reader",
        "CFBundlePackageType": "APPL",
        "CFBundleVersion": str(version),
        "LSMinimumSystemVersion": "14.0",
        "LSUIElement": True,
        "CompanionAppGroup": host_info["CompanionAppGroup"],
        "CompanionKeychainGroup": host_info["CompanionKeychainGroup"],
    }
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    sources = [ROOT / "macos/Shared/SnapshotStore.swift"]
    sources += sorted((ROOT / "macos/Calendar/Shared").glob("*.swift"))
    sources += [ROOT / "macos/Shared/CompanionStyle.swift",
                ROOT / "macos/Calendar/Tests/StorageReader.swift"]
    subprocess.run(
        ["xcrun", "swiftc", "-Osize", "-parse-as-library", "-target", "arm64-apple-macos14.0",
         *map(str, sources), "-o", str(binary)], check=True,
    )
    entitlements = {
        "com.apple.security.app-sandbox": True,
        "com.apple.security.application-groups": [host_info["CompanionAppGroup"]],
        "keychain-access-groups": [host_info["CompanionKeychainGroup"]],
    }
    entitlement_path = OUTPUT / "CalendarStorageReader.entitlements"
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
            "Storage reader must have only the sandbox and Calendar storage entitlements.")
    host_result = subprocess.run([str(app / "Contents/MacOS/Calendar"), "--check-storage"],
                                 check=True, capture_output=True, env=environment, timeout=30)
    require(json.loads(host_result.stdout).get("calendar_storage") == "passed",
            "Host did not write the synthetic Calendar storage probe.")
    result = subprocess.run([str(binary)], check=True, capture_output=True,
                            env=environment, timeout=30)
    require(json.loads(result.stdout).get("sandboxed_calendar_cache") == "passed",
            "The sandboxed reader did not verify the synthetic snapshot.")
    status("calendar_signed_storage", applications=2, sandboxed_reader=True)


def check_live(app, environment):
    result = subprocess.run([str(app / "Contents/MacOS/Calendar"), "--refresh-only"],
                            check=False, capture_output=True, env=environment, timeout=100)
    report = {}
    if len(result.stdout) <= 4096:
        try:
            decoded = json.loads(result.stdout)
            if isinstance(decoded, dict):
                report = decoded
        except (ValueError, UnicodeError, RecursionError):
            pass
    if result.returncode != 0:
        diagnostic = {"calendar_live_graph_refresh": "failed"}
        stage, code = report.get("stage"), report.get("code")
        if (report.get("calendar_refresh") == "failed"
                and isinstance(stage, str) and stage in LIVE_FAILURE_STAGES
                and type(code) is int and -(2 ** 63) <= code < 2 ** 63):
            diagnostic.update(stage=stage, code=code)
            aadsts = report.get("aadsts")
            if type(aadsts) is int and 10_000 <= aadsts <= 999_999_999:
                diagnostic["aadsts"] = aadsts
        print(json.dumps(diagnostic))
        raise ValueError("Calendar live refresh failed; private output was discarded.")
    require(report.get("calendar_refresh") == "passed"
            and type(report.get("count")) is int and report["count"] >= 0,
            "Host did not confirm a Calendar refresh.")
    status("calendar_live_graph_refresh", count=report["count"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--preview", type=pathlib.Path, default=OUTPUT / "preview",
                        help="Directory containing Calendar.app and its auth sibling.")
    parser.add_argument("--synthetic-only", action="store_true",
                        help="Compile and run offline Swift tests without a signed bundle.")
    parser.add_argument("--render-directory", type=pathlib.Path,
                        help="Also run synthetic PNG/OCR checks and save their output here.")
    parser.add_argument("--storage", action="store_true",
                        help="Read the synthetic Calendar probe from a signed sandboxed reader.")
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
    if args.storage:
        check_storage(app, environment)
    if args.live:
        check_live(app, environment)
    else:
        print('{"live_graph":"skipped","workiq":"not_requested"}')


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error) if not isinstance(error, subprocess.SubprocessError)
                         else "Calendar validation command failed; no private output was printed.") from None
