#!/usr/bin/env python3
"""Verify the approved team's sandboxed App Group/Keychain storage with synthetic data."""

import os
import json
import pathlib
import plistlib
import re
import shutil
import select
import subprocess

ROOT = pathlib.Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "target/macos-people"
APP = OUTPUT / "StorageProbe.app"
CONTENTS = APP / "Contents"
(CONTENTS / "MacOS").mkdir(parents=True, exist_ok=True)

identity = os.environ.get("OPENCOMPANION_SIGN_IDENTITY")
if not identity:
    found = subprocess.run(
        ["security", "find-identity", "-v", "-p", "codesigning"],
        capture_output=True, text=True, check=True,
    )
    matches = re.findall(r'\) ([0-9A-Fa-f]{40}) "Developer ID Application:[^"]+"', found.stdout)
    if len(matches) != 1:
        raise SystemExit("Set OPENCOMPANION_SIGN_IDENTITY to the approved Developer ID identity.")
    identity = matches[0]

binary = CONTENTS / "MacOS/StorageProbe"
subprocess.run(
    ["xcrun", "swiftc", "-O", "-parse-as-library", "-target", "arm64-apple-macos14.0",
     str(ROOT / "macos/People/Shared/PeopleSnapshot.swift"),
     str(ROOT / "macos/People/Shared/PeopleCachePolicy.swift"),
     str(ROOT / "macos/Shared/SnapshotStore.swift"),
     str(ROOT / "macos/People/Shared/SharedStore.swift"),
     str(ROOT / "macos/People/Shared/ProfilePhotos.swift"),
     str(ROOT / "macos/People/Tests/PhotoFixtures.swift"),
     str(ROOT / "macos/People/Tests/StorageProbe.swift"),
     "-o", str(binary)], check=True,
)
info = {
    "CFBundleIdentifier": "org.pnp.companions.storage-probe",
    "CFBundleExecutable": "StorageProbe",
    "CFBundleName": "Companions Storage Probe",
    "CFBundlePackageType": "APPL",
    "CFBundleVersion": "1",
    "LSMinimumSystemVersion": "14.0",
    "LSUIElement": True,
}
(CONTENTS / "Info.plist").write_bytes(plistlib.dumps(info))
subprocess.run(["codesign", "--force", "--options", "runtime", "--sign", identity, str(APP)], check=True)
signed = subprocess.run(
    ["codesign", "-d", "--verbose=4", str(APP)], capture_output=True, text=True, check=True
)
match = re.search(r"^TeamIdentifier=([A-Z0-9]{10})$", signed.stderr, re.MULTILINE)
if not match:
    raise SystemExit("Approved signature has no team identifier.")
team = match.group(1)
group = team + ".org.pnp.companions.people.shared"
keychain = team + ".org.pnp.companions.people.cache"
info.update(CompanionAppGroup=group, CompanionKeychainGroup=keychain)
(CONTENTS / "Info.plist").write_bytes(plistlib.dumps(info))
entitlements = {
    "com.apple.security.app-sandbox": True,
    "com.apple.security.application-groups": [group],
    "keychain-access-groups": [keychain],
}
path = OUTPUT / "StorageProbe.entitlements"
path.write_bytes(plistlib.dumps(entitlements))
subprocess.run(
    ["codesign", "--force", "--options", "runtime", "--sign", identity,
     "--entitlements", str(path), str(APP)], check=True,
)
subprocess.run(["codesign", "--verify", "--strict", str(APP)], check=True)
settings = {"identity": identity, "team": team, "group": group, "keychain": keychain}
settings_path = OUTPUT / "signing-settings.json"
settings_path.write_text(__import__("json").dumps(settings))
settings_path.chmod(0o600)
reader = OUTPUT / "StorageReader.app"
shutil.copytree(APP, reader, dirs_exist_ok=True)
reader_info = dict(info, CFBundleIdentifier="org.pnp.companions.storage-reader")
(reader / "Contents/Info.plist").write_bytes(plistlib.dumps(reader_info))
subprocess.run(
    ["codesign", "--force", "--options", "runtime", "--sign", identity,
     "--entitlements", str(path), str(reader)], check=True,
)
processes = []
reader_binary = reader / "Contents/MacOS/StorageProbe"


def run_probe(executable, mode):
    subprocess.run([str(executable), mode], timeout=30, check=True, capture_output=True)


def pending(executable, mode):
    process = subprocess.Popen(
        [str(executable), mode], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE, text=True,
    )
    processes.append(process)
    if not select.select([process.stdout], [], [], 30)[0]:
        raise AssertionError("Timed out waiting for a refresh ticket.")
    assert json.loads(process.stdout.readline()) == {"ticket": "ready"}
    return process


def commit(process):
    output, error = process.communicate("commit", timeout=30)
    assert process.returncode == 0, "Synthetic cache commit failed."
    return json.loads(output)["commit"]


try:
    subprocess.run([str(binary), "write"], timeout=30, check=True)
    subprocess.run([str(reader_binary), "read"], timeout=30, check=True)
    run_probe(binary, "photo-bounds")
    print("{\"cross_application_encrypted_storage\":\"passed\"}")
    run_probe(binary, "clear-cache")
    older = pending(binary, "pending-a")
    newer = pending(reader_binary, "pending-b")
    assert commit(older) == "stale", "Older account committed after a newer request began."
    assert commit(newer) == "accepted"
    run_probe(binary, "assert-b")

    older = pending(binary, "pending-b")
    newer = pending(reader_binary, "pending-b")
    assert commit(newer) == "accepted"
    assert commit(older) == "stale", "Older refresh overwrote a newer snapshot."

    older = pending(binary, "pending-b")
    run_probe(reader_binary, "clear-cache")
    assert commit(older) == "stale", "A refresh resurrected a cleared cache."
    run_probe(binary, "assert-empty")

    older = pending(binary, "pending-a")
    run_probe(reader_binary, "clear-cache")
    assert commit(older) == "stale", "Clearing an already-empty cache did not invalidate its refresh."
    run_probe(binary, "assert-empty")

    older = pending(binary, "pending-a")
    run_probe(reader_binary, "clear-cache")
    newer = pending(reader_binary, "pending-b")
    assert commit(newer) == "accepted"
    assert commit(older) == "stale", "Pre-clear refresh overwrote the new account."
    run_probe(binary, "assert-b")

    older = pending(binary, "pending-b")
    clearing = subprocess.Popen(
        [str(reader_binary), "clear-cache"], stdout=subprocess.PIPE, stderr=subprocess.PIPE
    )
    processes.append(clearing)
    assert commit(older) in ("accepted", "stale")
    clearing.communicate(timeout=30)
    assert clearing.returncode == 0
    run_probe(binary, "assert-empty")
    run_probe(binary, "write")
    photo = pending(binary, "pending-photo")
    run_probe(reader_binary, "clear-cache")
    assert commit(photo) == "stale", "A late photo restored a cleared cache."
    run_probe(binary, "assert-empty")
    print("{\"cross_process_cache_generations\":\"passed\",\"scenarios\":7}")
finally:
    for process in processes:
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)
    subprocess.run([str(binary), "cleanup"], timeout=30, check=True)
