#!/usr/bin/env python3
"""Headless synthetic tests, private-pipe rejection and optional live cache read."""

import argparse
import json
import os
import pathlib
import plistlib
import subprocess
from macos_app_icon import people_icon
from macos_package_support import signing_team, verify_people_storage

ROOT = pathlib.Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "target/macos-people"
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--live", action="store_true", help="Refresh through the built host and verify its cache from a sandboxed reader.")
parser.add_argument("--preview", type=pathlib.Path, default=OUTPUT / "preview",
                    help="Directory containing the signed People.app and its auth sibling.")
args = parser.parse_args()
OUTPUT.mkdir(parents=True, exist_ok=True)
app = args.preview.resolve() / "People.app"
extension = app / "Contents/PlugIns/PeopleWidget.appex"
team = signing_team(app)
for bundle in (app, extension):
    subprocess.run(["codesign", "--verify", "--deep", "--strict", str(bundle)], check=True)
    metadata = json.loads(
        (bundle / "Contents/Resources/Metadata.appintents/extract.actionsdata").read_text()
    )
    assert "PeopleConfiguration" in metadata["actions"], "Missing host/widget App Intent metadata."
    info = plistlib.loads((bundle / "Contents/Info.plist").read_bytes())
    assert signing_team(bundle) == team
    verify_people_storage(bundle, info, team, widget=bundle == extension)
    if bundle == app:
        assert info.get("CFBundleIconFile") == "People.icns"
        assert (bundle / "Contents/Resources/People.icns").read_bytes() == people_icon(ROOT / "res/app/people.ico")
print('{"widget_bundle_contract":"passed"}')
sources = [
    "Shared/PeopleSnapshot.swift", "Shared/SharedStore.swift", "Shared/AvatarView.swift",
    "Shared/PeopleConfiguration.swift",
    "Shared/PeopleCachePolicy.swift",
    "Shared/PeopleStyle.swift",
    "Shared/PersonaDetails.swift",
    "Shared/ProfilePhotos.swift",
    "Host/PeopleWorker.swift", "Host/PeopleDependencies.swift", "Host/PeopleModel.swift",
    "Host/PeopleAuthentication.swift",
    "Host/EdgeAuth.swift", "Host/EdgeCDP.swift",
    "Widget/PeopleWidget.swift",
    "Host/FileTypeIcon.swift", "Tests/PhotoFixtures.swift",
    "Tests/PersonaFixtures.swift", "Tests/EdgeAuthTests.swift", "Tests/WorkerFailureTests.swift", "Tests/ValidationTests.swift",
]
binary = OUTPUT / "ValidationTests"
subprocess.run(
    ["xcrun", "swiftc", "-O", "-parse-as-library", "-DPEOPLE_TESTS", "-target", "arm64-apple-macos14.0",
     *map(str, sorted((ROOT / "macos/Shared").glob("*.swift"))),
     *[str(ROOT / "macos/People" / source) for source in sources], "-o", str(binary)], check=True,
)
subprocess.run([str(binary), str(app / "Contents/Resources/People.icns")], timeout=30, check=True)
cache_binary = OUTPUT / "CacheFlowTests"
cache_sources = [source for source in sources if not source.startswith("Tests/")]
cache_sources += ["Tests/PhotoFixtures.swift", "Tests/CacheFlowTests.swift",
                  "Tests/SharedPeopleRefreshTests.swift", "Tests/WorkerSuccessTests.swift"]
subprocess.run(
    ["xcrun", "swiftc", "-O", "-parse-as-library", "-DPEOPLE_TESTS", "-DPEOPLE_CACHE_TESTS",
     "-target", "arm64-apple-macos14.0",
     *map(str, sorted((ROOT / "macos/Shared").glob("*.swift"))),
     *[str(ROOT / "macos/People" / source) for source in cache_sources],
     "-o", str(cache_binary)], check=True,
)
subprocess.run([str(cache_binary)], timeout=30, check=True)
subprocess.run(["python3", str(ROOT / "scripts/check-macos-widget-storage.py")], check=True)
native = ROOT / "target/macos-auth-native"
name = (native / "latest-probe").read_text().strip()
assert name.startswith("mac-auth-") and len(name) == 21 and all(c in "0123456789abcdef" for c in name[9:])
worker = native / name
environment = {key: value for key, value in os.environ.items() if not key.startswith(("DYLD_", "OPENCOMPANION_"))}
for mode_args in (["--snapshot"], ["--accounts"], ["--snapshot", "--token-stdin"],
                  ["--people-verify", "--token-stdin"]):
    for request in (b"incorrect",):
        result = subprocess.run(
            [str(worker), *mode_args], input=request, capture_output=True, env=environment, timeout=5
        )
        assert result.returncode != 0 and not result.stdout, f"Worker accepted a bad request for {mode_args}."
    with open(os.devnull, "wb") as regular:
        result = subprocess.run(
            [str(worker), *mode_args], input=b"OCPS01\r\n", stdout=regular,
            stderr=subprocess.PIPE, env=environment, timeout=5,
        )
        assert result.returncode != 0, f"Worker accepted non-pipe output for {mode_args}."
# Verify compiled worker rejects malformed and expired --token-stdin payloads while stdin stays open
expired_jwt = b"eyJhbGciOiJub25lIn0.eyJ0aWQiOiIwMDAwMDAwMC0wMDAwLTQwMDAtODAwMC0wMDAwMDAwMDAwMDEiLCJvaWQiOiIwMDAwMDAwMC0wMDAwLTQwMDAtODAwMC0wMDAwMDAwMDAwMDIiLCJleHAiOjEwfQ.sig"
for expected_stage, payload in (
    ("supplied_token_format", b"OCPS01\r\n" + (0).to_bytes(4, "little")),
    ("credential_expired", b"OCPS01\r\n" + len(expired_jwt).to_bytes(4, "little") + expired_jwt + (9_999_999_999).to_bytes(8, "little")),
):
    proc = subprocess.Popen(
        [str(worker), "--snapshot", "--token-stdin"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=environment,
    )
    try:
        proc.stdin.write(payload)
        proc.stdin.flush()
        rc = proc.wait(timeout=5)
        out = proc.stdout.read()
        err = proc.stderr.read().decode("utf-8", "replace").strip()
        assert rc == 2 and not out, f"Unexpected worker result for {expected_stage}: rc={rc}"
        diag = json.loads(err)
        assert diag.get("stage") == expected_stage, f"Expected {expected_stage}, got {diag}"
    finally:
        proc.stdin.close()
        proc.stdout.close()
        proc.stderr.close()
print('{"private_pipe_rejection":"passed"}')
if args.live:
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    live_environment = dict(environment, OPENCOMPANION_AUTH_CLIENT_ID=info["CompanionClientID"])
    result = subprocess.run(
        [str(worker), "--snapshot"], input=b"OCPS01\r\n", capture_output=True,
        env=live_environment, timeout=5,
    )
    assert result.returncode == 2 and not result.stdout and not result.stderr, "Closed parent did not cancel its worker."
    print('{"parent_lifetime_cancellation":"passed"}')
    subprocess.run(
        [str(app / "Contents/MacOS/People"), "--refresh-only"],
        timeout=40, check=True,
    )
    subprocess.run(
        [str(OUTPUT / "StorageReader.app/Contents/MacOS/StorageProbe"), "read-live"],
        timeout=30, check=True,
    )
