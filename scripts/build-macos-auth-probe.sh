#!/bin/bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
package="$root/tools/macos-auth-probe"
output="$root/target/macos-auth-probe"
app="$output/MacAuthProbe.app"
identity="${OPENCOMPANION_SIGN_IDENTITY:--}"
profile="${OPENCOMPANION_PROVISIONING_PROFILE:-}"

if [[ "$(uname -s)" != Darwin ]]; then
    echo "This probe requires macOS." >&2
    exit 1
fi
if [[ -n "$profile" && ( "$identity" == "-" || ! -f "$profile" ) ]]; then
    echo "A provisioned Keychain test requires a signing identity and a valid profile path." >&2
    exit 1
fi

swift build --package-path "$package" --scratch-path "$output/spm" \
    --configuration release --product MacAuthProbe --jobs 2
bin="$(swift build --package-path "$package" --scratch-path "$output/spm" \
    --configuration release --show-bin-path)"
framework="$output/spm/artifacts/microsoft-authentication-library-for-objc/MSAL/MSAL.xcframework/macos-arm64_x86_64/MSAL.framework"

mkdir -p "$app/Contents/MacOS" "$app/Contents/Frameworks" "$app/Contents/Resources"
cp "$bin/MacAuthProbe" "$app/Contents/MacOS/MacAuthProbe"
cp "$package/Info.plist" "$app/Contents/Info.plist"
rm -f "$app/Contents/embedded.provisionprofile"
ditto "$framework" "$app/Contents/Frameworks/MSAL.framework"
cp -f "$output/spm/checkouts/microsoft-authentication-library-for-objc/LICENSE" \
    "$app/Contents/Resources/MSAL-LICENSE.txt"

python3 - "$app/Contents/Info.plist" <<'PY'
import os
import pathlib
import plistlib
import sys
import uuid

path = pathlib.Path(sys.argv[1])
info = plistlib.loads(path.read_bytes())
client = os.environ.get("OPENCOMPANION_AUTH_CLIENT_ID", info["ProbeClientID"])
if str(uuid.UUID(client)) != client.lower():
    raise SystemExit("Invalid configured client ID.")
info["ProbeClientID"] = client
path.write_bytes(plistlib.dumps(info))
PY

install_name_tool -add_rpath "@executable_path/../Frameworks" "$app/Contents/MacOS/MacAuthProbe"
codesign --force --options runtime --sign "$identity" "$app/Contents/Frameworks/MSAL.framework"
codesign --force --options runtime --sign "$identity" "$app"
if [[ -n "$profile" ]]; then
    python3 - "$app" "$output/entitlements.plist" "$profile" <<'PY'
import datetime
import pathlib
import plistlib
import re
import subprocess
import sys

app = pathlib.Path(sys.argv[1])
result = subprocess.run(
    ["codesign", "-d", "--verbose=4", str(app)], capture_output=True, text=True, check=True
)
match = re.search(r"^TeamIdentifier=([A-Z0-9]{10})$", result.stderr, re.MULTILINE)
if not match:
    raise SystemExit("Selected signature has no Apple team identifier.")
team = match.group(1)
bundle = plistlib.loads((app / "Contents/Info.plist").read_bytes())["CFBundleIdentifier"]
identifier = f"{team}.{bundle}"
profile = pathlib.Path(sys.argv[3])
decoded = subprocess.run(
    ["security", "cms", "-D", "-i", str(profile)], capture_output=True, check=True
)
provisioning = plistlib.loads(decoded.stdout)
permissions = provisioning.get("Entitlements", {})
def permits(pattern):
    return isinstance(pattern, str) and (
        pattern == identifier
        or (pattern.endswith(".*") and identifier.startswith(pattern[:-1]))
    )
expires = provisioning.get("ExpirationDate")
if (
    team not in provisioning.get("TeamIdentifier", [])
    or not isinstance(expires, datetime.datetime)
    or expires.replace(tzinfo=datetime.timezone.utc) <= datetime.datetime.now(datetime.timezone.utc)
    or not permits(permissions.get("com.apple.application-identifier"))
    or not any(permits(group) for group in permissions.get("keychain-access-groups", []))
):
    raise SystemExit("Provisioning profile does not authorize this team/app/private Keychain group, or expired.")
entitlements = {
    "com.apple.application-identifier": identifier,
    "com.apple.developer.team-identifier": team,
    "keychain-access-groups": [identifier],
}
pathlib.Path(sys.argv[2]).write_bytes(plistlib.dumps(entitlements))
(app / "Contents/embedded.provisionprofile").write_bytes(profile.read_bytes())
PY
    codesign --force --options runtime --sign "$identity" \
        --entitlements "$output/entitlements.plist" "$app"
fi
codesign --verify --deep --strict "$app"

python3 - "$app" <<'PY'
import pathlib
import sys

app = pathlib.Path(sys.argv[1])
binary = app / "Contents/MacOS/MacAuthProbe"
files = [p for p in app.rglob("*") if p.is_file() and not p.is_symlink()]
print(f"Probe executable: {binary.stat().st_size} bytes")
print(f"Complete bundle (including universal MSAL): {sum(p.stat().st_size for p in files)} bytes")
print(f"Run: {binary}")
PY
