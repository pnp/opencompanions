#!/usr/bin/env python3
"""Build a signed local People app/widget test package. Never publishes or modifies Entra."""

import hashlib
import argparse
import json
import os
import pathlib
import plistlib
import re
import shutil
import subprocess
import uuid
from macos_app_icon import people_icon
from macos_package_support import assets_group, storage_entitlements

ROOT = pathlib.Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "target/macos-people"
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--preview-name", default="preview",
                    help="Local output directory name under target/macos-people.")
parser.add_argument("--local-dev", action="store_true",
                    help="Local-only Apple Development build without a Developer ID certificate (uses login keychain; not for distribution).")
args = parser.parse_args()
if not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,63}", args.preview_name):
    raise SystemExit("Preview name must contain only lowercase letters, digits and hyphens.")
PREVIEW = OUTPUT / args.preview_name
if PREVIEW.is_symlink():
    raise SystemExit("Refusing to build through a symlinked preview directory.")
APP = PREVIEW / "People.app"
AUTH = PREVIEW / "auth"


def run(arguments, **kwargs):
    subprocess.run(arguments, check=True, **kwargs)


source = ROOT / "tools/macos-auth-native/src/main.rs"
defaults = re.findall(r'^const MAC_CLIENT_ID: &str = "([^"]+)";$', source.read_text(), re.MULTILINE)
if len(defaults) != 1:
    raise SystemExit("The native Rust Mac client ID was not found.")
client = os.environ.get("OPENCOMPANION_AUTH_CLIENT_ID", defaults[0])
try:
    parsed_client = uuid.UUID(client)
    if not parsed_client.int:
        raise ValueError()
    client = str(parsed_client)
except ValueError:
    raise SystemExit("Invalid OPENCOMPANION_AUTH_CLIENT_ID override; expected a nonzero client UUID.")
auth_mode = os.environ.get("OPENCOMPANION_AUTH_MODE", "broker")
if auth_mode not in ("broker", "edge"):
    raise SystemExit("Invalid OPENCOMPANION_AUTH_MODE; expected broker or edge.")
if shutil.which("xcodegen") is None:
    raise SystemExit("Install the build-only xcodegen tool before building.")

running = subprocess.run(
    ["pgrep", "-f", str(APP / "Contents/MacOS/People")], capture_output=True
)
if running.returncode == 0:
    raise SystemExit("Quit the People test app before rebuilding it.")
if APP.is_symlink():
    raise SystemExit("Refusing to build through a symlink at the test app destination.")
build_number = 1
if APP.exists():
    existing = plistlib.loads((APP / "Contents/Info.plist").read_bytes())
    if existing.get("CFBundleIdentifier") != "org.pnp.companions.people":
        raise SystemExit("Refusing to replace an unrelated app.")
    build_number = int(existing["CFBundleVersion"]) + 1

OUTPUT.mkdir(parents=True, exist_ok=True)
if args.local_dev:
    found = subprocess.run(
        ["security", "find-identity", "-v", "-p", "codesigning"],
        capture_output=True, text=True, check=True,
    )
    identity = os.environ.get("OPENCOMPANION_SIGN_IDENTITY")
    if not identity:
        dev_matches = re.findall(r'\) ([0-9A-Fa-f]{40}) "Apple Development:[^"]+"', found.stdout)
        if len(dev_matches) != 1:
            raise SystemExit("Set OPENCOMPANION_SIGN_IDENTITY to your Apple Development certificate SHA-1 for --local-dev.")
        identity = dev_matches[0]
    probe = OUTPUT / ".local-dev-team-probe"
    probe.write_bytes(b"#!/bin/sh\nexit 0\n")
    probe.chmod(0o700)
    try:
        run(["codesign", "--force", "--sign", identity, str(probe)])
        signed = subprocess.run(
            ["codesign", "-d", "--verbose=4", str(probe)], capture_output=True, text=True, check=True
        )
    finally:
        probe.unlink(missing_ok=True)
    authorities = re.findall(r"^Authority=(.+)$", signed.stderr, re.MULTILINE)
    if not authorities or not authorities[0].startswith("Apple Development:"):
        raise SystemExit("--local-dev requires an Apple Development certificate; omit --local-dev for Developer ID builds.")
    match = re.search(r"^TeamIdentifier=([A-Z0-9]{10})$", signed.stderr, re.MULTILINE)
    if not match:
        raise SystemExit("Selected Apple Development certificate has no team identifier.")
    team = match.group(1)
    settings = {
        "identity": identity,
        "team": team,
        "group": f"{team}.org.pnp.companions.people.shared",
        "keychain": f"{team}.org.pnp.companions.people.cache",
    }
else:
    run(["python3", str(ROOT / "scripts/check-macos-widget-storage.py")])
    settings = json.loads((OUTPUT / "signing-settings.json").read_text())
run(["bash", str(ROOT / "scripts/build-macos-auth-native.sh")])
native = ROOT / "target/macos-auth-native"
name = (native / "latest-probe").read_text().strip()
if not re.fullmatch(r"mac-auth-[a-f0-9]{12}", name):
    raise SystemExit("Invalid native worker artifact name.")

AUTH.mkdir(parents=True, exist_ok=True)
worker = native / name
library = native / "libmsalruntime.dylib"
for source in (worker, library):
    destination = AUTH / source.name
    if not destination.exists() or destination.read_bytes() != source.read_bytes():
        temporary = AUTH / (source.name + ".new")
        shutil.copy2(source, temporary)
        os.replace(temporary, destination)
shutil.copytree(native / "licenses", AUTH / "licenses", dirs_exist_ok=True)

host_entitlements = OUTPUT / "People.entitlements"
widget_entitlements = OUTPUT / "PeopleWidget.entitlements"
widget_base_entitlements = OUTPUT / "PeopleWidgetBase.entitlements"
host_permissions = storage_entitlements(
    "People", settings["team"], settings["group"], settings["keychain"])
widget_permissions = storage_entitlements(
    "People", settings["team"], settings["group"], settings["keychain"], widget=True)
if args.local_dev:
    host_permissions.pop("keychain-access-groups")
    widget_permissions.pop("keychain-access-groups")
host_entitlements.write_bytes(plistlib.dumps(host_permissions))
widget_entitlements.write_bytes(plistlib.dumps(widget_permissions))
# Xcode signs discovery-safe products first; the supported Team-prefixed sharing
# entitlements are applied by codesign below rather than Xcode's profile resolver.
widget_base_entitlements.write_bytes(plistlib.dumps({"com.apple.security.app-sandbox": True}))
configuration = {
    "CODE_SIGN_IDENTITY": settings["identity"],
    "DEVELOPMENT_TEAM": settings["team"],
    "COMPANION_WIDGET_BASE_ENTITLEMENTS": str(widget_base_entitlements),
    "COMPANION_BUILD_NUMBER": str(build_number),
    "COMPANION_APP_GROUP": settings["group"],
    "COMPANION_ASSETS_APP_GROUP": assets_group(settings["team"]),
    "COMPANION_KEYCHAIN_GROUP": settings["keychain"],
    "COMPANION_AUTH_CLIENT_ID": client,
    "COMPANION_WORKER_NAME": name,
    "COMPANION_WORKER_SHA256": hashlib.sha256(worker.read_bytes()).hexdigest(),
    "COMPANION_SDK_SHA256": hashlib.sha256(library.read_bytes()).hexdigest(),
    "COMPANION_AUTH_MODE": auth_mode,
}
if args.local_dev:
    configuration["OTHER_SWIFT_FLAGS"] = "$(inherited) -DOPENCOMPANION_LOCAL_DEV_KEYCHAIN"
config = OUTPUT / "Build.private.xcconfig"
config.write_text("".join(f"{key} = {value}\n" for key, value in configuration.items()))
config.chmod(0o600)
run(["xcodegen", "generate", "--spec", str(ROOT / "macos/project.yml"), "--project", str(OUTPUT)])
log = OUTPUT / "build.log"
with log.open("w") as stream:
    result = subprocess.run(
        ["xcodebuild", "-project", str(OUTPUT / "OpenCompanionPeople.xcodeproj"),
         "-scheme", "People", "-configuration", "Release", "-destination", "platform=macOS,arch=arm64",
         "-derivedDataPath", str(OUTPUT / "DerivedData"), "-xcconfig", str(config),
         "CONFIGURATION_BUILD_DIR=" + str(PREVIEW), "-jobs", "2", "-quiet", "build"],
        stdout=stream, stderr=subprocess.STDOUT,
    )
log.chmod(0o600)
if result.returncode:
    lines = log.read_text().splitlines()
    errors = [line for line in lines if "error:" in line or "warning:" in line]
    print("\n".join(errors[-30:]))
    raise SystemExit(f"Xcode build failed; full local log: {log}")

extension = APP / "Contents/PlugIns/PeopleWidget.appex"
resources = APP / "Contents/Resources"
resources.mkdir(exist_ok=True)
(resources / "People.icns").write_bytes(people_icon(ROOT / "res/app/people.ico"))
identity = settings["identity"]
for dylib in sorted((APP / "Contents/Frameworks").glob("*.dylib")):
    run(["codesign", "--force", "--options", "runtime", "--sign", identity, str(dylib)])
for widget in (PREVIEW / "PeopleWidget.appex", extension):
    run(["codesign", "--force", "--options", "runtime", "--sign", identity,
         "--entitlements", str(widget_entitlements), str(widget)])
run(["codesign", "--force", "--options", "runtime", "--sign", identity,
     "--entitlements", str(host_entitlements), str(APP)])
run(["codesign", "--verify", "--deep", "--strict", str(APP)])
run(["codesign", "--verify", "--strict", str(AUTH / name)])
run(["codesign", "--verify", "--strict", str(AUTH / "libmsalruntime.dylib")])

app_bytes = sum(path.stat().st_size for path in APP.rglob("*") if path.is_file() and not path.is_symlink())
payload = app_bytes + (AUTH / name).stat().st_size + (AUTH / "libmsalruntime.dylib").stat().st_size
receipt = {
    "app": str(APP),
    "widget": str(extension),
    "worker": name,
    "app_bundle_bytes": app_bytes,
    "runtime_payload_bytes_before_license_text": payload,
    "refresh_mode": "host-driven encrypted snapshot; no autonomous Graph refresh in the extension",
    "signed": True,
    "local_dev": args.local_dev,
    "notarized": False,
    "registered": False,
    "distribution": "local development only (login keychain)" if args.local_dev else "local test only",
}
receipt_name = "build-receipt-local-dev.json" if args.local_dev else "build-receipt.json"
(OUTPUT / receipt_name).write_text(json.dumps(receipt, indent=2))
print(json.dumps(receipt, indent=2))
if args.local_dev:
    print("Local Apple Development build: uses login keychain, not for distribution or sandboxed widget sharing.")
print("Keep People.app and its auth sibling folder together. No app or widget was registered.")
