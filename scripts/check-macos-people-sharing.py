#!/usr/bin/env python3
"""Verify People-to-Files encrypted photo reuse with signed synthetic processes."""

import json
import plistlib
import selectors
import subprocess

from shared_macos_build import (
    ROOT, bundle_build_number, no_symlinks, require, signing_settings,
)

OUTPUT = ROOT / "target/macos-people/sharing-check"


def build_probe(name, settings, sources, metadata, groups, keychains):
    app = OUTPUT / (name + ".app")
    identifier = "org.pnp.companions." + name.lower()
    version = bundle_build_number(app, identifier)
    binary = app / "Contents/MacOS" / name
    binary.parent.mkdir(parents=True, exist_ok=True)
    info = {
        "CFBundleIdentifier": identifier, "CFBundleExecutable": name,
        "CFBundleName": name, "CFBundlePackageType": "APPL",
        "CFBundleVersion": str(version), "LSMinimumSystemVersion": "14.0",
        "LSUIElement": True, **metadata,
    }
    (app / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
    subprocess.run(
        ["xcrun", "swiftc", "-Osize", "-parse-as-library", "-target", "arm64-apple-macos14.0",
         *[str(ROOT / "macos" / source) for source in sources], "-o", str(binary)], check=True)
    entitlements = {
        "com.apple.security.app-sandbox": True,
        "com.apple.security.application-groups": groups,
        "keychain-access-groups": keychains,
    }
    entitlement_path = OUTPUT / (name + ".entitlements")
    no_symlinks(entitlement_path)
    entitlement_path.write_bytes(plistlib.dumps(entitlements))
    subprocess.run(
        ["codesign", "--force", "--options", "runtime", "--timestamp=none",
         "--sign", settings["identity"], "--entitlements", str(entitlement_path), str(app)],
        check=True, capture_output=True)
    subprocess.run(["codesign", "--verify", "--strict", str(app)], check=True, capture_output=True)
    signed = subprocess.run(
        ["codesign", "-d", "--entitlements", ":-", str(app)], check=True, capture_output=True)
    require(plistlib.loads(signed.stdout) == entitlements, "Unexpected sharing probe entitlements.")
    return binary


def invoke(binary, *arguments):
    result = subprocess.run(
        [str(binary), *arguments], check=True, capture_output=True, timeout=30)
    result = json.loads(result.stdout)
    require(list(result.values()) == ["passed"], "Synthetic sharing probe failed.")


def refresh_checks(settings, common):
    sources = common + [
        "Shared/SnapshotFetchLease.swift", "Shared/PeopleRefreshCoordinator.swift",
        "People/Tests/PeopleRefreshProbe.swift",
    ]
    people = settings[0]
    binaries = [
        build_probe(
            name, app, sources,
            {"CompanionAppGroup": people["group"], "CompanionKeychainGroup": people["keychain"]},
            list(dict.fromkeys([app["group"], people["group"]])),
            list(dict.fromkeys([app["keychain"], people["keychain"]])))
        for name, app in zip(
            ("PeopleRefreshHost", "FilesRefreshHost", "CalendarRefreshHost"), settings)
    ]

    def run(index, mode):
        reply = subprocess.run([str(binaries[index]), mode], check=True,
                               capture_output=True, timeout=10)
        return json.loads(reply.stdout)

    def pending(mode):
        process = subprocess.Popen([str(binaries[0]), mode], stdin=subprocess.PIPE,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                require(bool(selector.select(10)), "Refresh probe did not start.")
            require(json.loads(process.stdout.readline()) == {"fetch": "ready"},
                    "Refresh probe did not enter its synthetic fetch.")
            return process
        except BaseException:
            process.kill()
            process.communicate(timeout=10)
            raise

    process = None
    try:
        run(0, "stale")
        process = pending("pending")
        for index in (1, 2):
            reply = run(index, "refresh")
            require(reply["fetches"] == 0 and reply["in_flight"],
                    "A peer dispatched an overlapping request.")
            require(run(index, "read") == {"present": True},
                    "Network I/O blocked a shared snapshot read.")
        output, _ = process.communicate(b"x", timeout=10)
        require(process.returncode == 0 and json.loads(output)["did_fetch"],
                "Leader did not publish.")
        for index in (1, 2):
            require(run(index, "refresh")["fetches"] == 0, "Fresh data was fetched again.")
        for mutation in ("clear", "other"):
            run(0, "stale")
            process = pending("pending")
            run(1, mutation)
            output, _ = process.communicate(b"x", timeout=10)
            require(json.loads(output).get("rejected") == "stale",
                    "A superseded refresh restored old data.")
        for mode, rejection in (("pending-cancel", "cancelled"), ("pending-failure", "failed")):
            run(0, "stale")
            process = pending(mode)
            output, _ = process.communicate(b"x", timeout=10)
            require(json.loads(output).get("rejected") == rejection,
                    "Failed or cancelled refresh was published.")
            require(run(1, "refresh")["did_fetch"], "A failed leader retained the lease.")
        run(0, "stale")
        process = pending("pending")
        process.kill()
        process.communicate(timeout=10)
        require(run(2, "refresh")["did_fetch"], "Process death retained the fetch lease.")
    finally:
        if process is not None and process.poll() is None:
            process.kill()
            process.communicate(timeout=10)
        run(0, "cleanup")
    print('{"signed_people_refresh":"passed","applications":3,"live_requests":0,'
          '"scenarios":["overlap","nonblocking_read","fresh_reuse","clear","owner_change",'
          '"cancel","failure","process_death"]}')


def main():
    no_symlinks(OUTPUT, tree=True)
    people = signing_settings("people")
    files = signing_settings("files")
    common = [
        "Shared/SnapshotStore.swift", "People/Shared/PeopleSnapshot.swift",
        "People/Shared/SharedStore.swift", "People/Shared/ProfilePhotos.swift",
        "People/Shared/PeopleCachePolicy.swift",
        "People/Tests/PhotoFixtures.swift",
    ]
    writer = build_probe(
        "PeopleSharingWriter", people, common + ["People/Tests/StorageProbe.swift"],
        {"CompanionAppGroup": people["group"], "CompanionKeychainGroup": people["keychain"]},
        [people["group"]], [people["keychain"]])
    reader = build_probe(
        "FilesPeopleReader", files, common + [
            "Files/Shared/FilesFilters.swift", "Files/Host/FilesPeopleCache.swift",
            "Files/Tests/PeopleStorageReader.swift",
        ],
        {"CompanionAppGroup": files["group"], "CompanionKeychainGroup": files["keychain"],
         "CompanionPeopleAppGroup": people["group"],
         "CompanionPeopleKeychainGroup": people["keychain"]},
        [files["group"], people["group"]], [files["keychain"], people["keychain"]])
    try:
        invoke(writer, "shared-write")
        invoke(reader)
        invoke(reader)  # A separate launch must reuse the persisted photo.
        invoke(writer, "shared-corrupt-photo")
        invoke(reader, "--expect-no-photo")
        invoke(writer, "shared-clear")
        invoke(reader, "--expect-cleared")
        invoke(writer, "shared-other")
        invoke(reader, "--expect-cleared")
    finally:
        invoke(writer, "shared-cleanup")
    print('{"signed_people_files_photo_sharing":"passed","applications":2,'
          '"live_requests":0,"scenarios":["reuse","restart","corrupt_photo","clear","owner_mismatch"]}')
    refresh_checks([people, files, signing_settings("calendar")], common)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.SubprocessError):
        raise SystemExit("Signed photo-sharing check failed; no private data was printed.") from None
