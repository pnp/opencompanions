#!/usr/bin/env python3
"""Install the signed local preview for the current user, without launching UI."""

import hashlib
import pathlib
import plistlib
import re
import shutil
import subprocess
import tempfile
import argparse
from macos_package_support import preview_directory

ROOT = pathlib.Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--app", choices=("People", "Files"), default="People",
                    help="Companion to install; existing People behavior is the default.")
parser.add_argument("--preview", type=pathlib.Path, help="Override the latest build-receipt directory.")
args = parser.parse_args()
try:
    SOURCE = preview_directory(args.preview, build=ROOT / ("target/macos-" + args.app.lower()),
                               app_name=args.app)
except (ValueError, KeyError) as error:
    raise SystemExit(str(error))
NAME = args.app
IDENTITY = "org.pnp.companions." + NAME.lower()
DESTINATION = pathlib.Path.home() / ("Applications/OpenCompanion " + NAME + " Preview")
APP = DESTINATION / (NAME + ".app")
LSREGISTER = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"


def verify(app):
    subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)], check=True)
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    if info.get("CFBundleIdentifier") != IDENTITY:
        raise SystemExit("Unexpected app identity.")
    return info


info = verify(SOURCE / (NAME + ".app"))
name = info["CompanionWorkerName"]
if not re.fullmatch(r"mac-auth-[a-f0-9]{12}", name):
    raise SystemExit("Invalid worker artifact name.")
for filename, expected in (
    (name, info["CompanionWorkerSHA256"]),
    ("libmsalruntime.dylib", info["CompanionSDK_SHA256"]),
):
    artifact = SOURCE / "auth" / filename
    if artifact.is_symlink() or hashlib.sha256(artifact.read_bytes()).hexdigest() != expected:
        raise SystemExit("Native artifact verification failed.")
    subprocess.run(["codesign", "--verify", "--strict", str(artifact)], check=True)

if DESTINATION.is_symlink() or APP.is_symlink():
    raise SystemExit("Refusing to install through a symlink.")
marker = DESTINATION / ".opencompanion-preview"
if DESTINATION.exists() and not marker.is_file():
    raise SystemExit("Destination already exists and is not an owned preview installation.")
if APP.exists():
    verify(APP)
    running = subprocess.run(["pgrep", "-f", str(APP / "Contents/MacOS" / NAME)], capture_output=True)
    if running.returncode == 0:
        raise SystemExit(f"Quit the installed {NAME} preview before updating it.")
DESTINATION.mkdir(parents=True, exist_ok=True)
marker.write_text(IDENTITY + "\n")

# Publish complete signed bundles by rename, not a discoverable half-copied app.
with tempfile.TemporaryDirectory(prefix=".install-", dir=DESTINATION) as temporary:
    staging = pathlib.Path(temporary)
    subprocess.run(["ditto", str(SOURCE / (NAME + ".app")), str(staging / (NAME + ".app"))], check=True)
    auth = DESTINATION / "auth"
    if auth.is_symlink():
        raise SystemExit("Refusing to install through a symlinked auth directory.")
    auth.mkdir(exist_ok=True)
    for filename in (name, "libmsalruntime.dylib"):
        source = SOURCE / "auth" / filename
        destination = auth / filename
        if destination.is_symlink():
            raise SystemExit("Refusing to replace a symlinked native artifact.")
        if not destination.exists() or destination.read_bytes() != source.read_bytes():
            shutil.copy2(source, staging / filename)
            (staging / filename).replace(destination)
    shutil.copytree(SOURCE / "auth/licenses", auth / "licenses", dirs_exist_ok=True)
    verify(staging / (NAME + ".app"))
    previous = staging / "previous"
    if APP.exists():
        APP.rename(previous)
    try:
        (staging / (NAME + ".app")).rename(APP)
    except OSError:
        if previous.exists():
            previous.rename(APP)
        raise

verify(APP)
unregistered = subprocess.run(
    [LSREGISTER, "-u", str(SOURCE / (NAME + ".app"))], capture_output=True, text=True
)
if unregistered.returncode and "-10814" not in unregistered.stdout + unregistered.stderr:
    raise SystemExit("Installed, but could not unregister the development copy.")
subprocess.run([LSREGISTER, "-f", str(APP)], check=True)
subprocess.run(["pluginkit", "-a", str(APP / ("Contents/PlugIns/" + NAME + "Widget.appex"))], check=True)
print(f"Installed signed local preview: {APP}")
print("No app UI was opened. Keep the adjacent auth directory with the app.")
