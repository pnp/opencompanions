"""Shared, credential-free validation for the local Mac build and package tools."""

import hashlib
import json
import pathlib
import plistlib
import re
import shutil
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[1]
BUILD = ROOT / "target/macos-people"


def assets_group(team):
    if not re.fullmatch(r"[A-Z0-9]{10}", team):
        raise ValueError("Invalid public-assets signing team.")
    return f"{team}.org.pnp.companions.assets"


def storage_entitlements(name, team, group, keychain, widget=False):
    groups = [group]
    if name == "Files" or (name == "People" and not widget):
        groups.append(assets_group(team))
    result = {
        "com.apple.security.application-groups": groups,
        "keychain-access-groups": [keychain],
    }
    if widget:
        result["com.apple.security.app-sandbox"] = True
    return result


def verify_people_storage(bundle, info, team, widget=False):
    expected_group = f"{team}.org.pnp.companions.people.shared"
    expected_keychain = f"{team}.org.pnp.companions.people.cache"
    if (info.get("CompanionAppGroup") != expected_group
            or info.get("CompanionKeychainGroup") != expected_keychain
            or (widget and "CompanionAssetsAppGroup" in info)
            or (not widget and info.get("CompanionAssetsAppGroup") != assets_group(team))):
        raise ValueError("People storage metadata does not match the signing team.")
    signature = subprocess.run(
        ["codesign", "-d", "--entitlements", ":-", str(bundle)], capture_output=True, check=True)
    entitlements = plistlib.loads(signature.stdout)
    expected = storage_entitlements("People", team, expected_group, expected_keychain, widget)
    if any(entitlements.get(key) != value for key, value in expected.items()):
        raise ValueError("People storage entitlements do not match the declared scope.")
    if (entitlements.get("com.apple.security.get-task-allow")
            or (not widget and entitlements.get("com.apple.security.app-sandbox"))
            or (widget and any(entitlements.get(key) for key in (
                "com.apple.security.network.client", "com.apple.security.network.server",
                "com.apple.security.inherit")))):
        raise ValueError("Unexpected People sandbox, debug or network entitlement.")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_receipt(path, value):
    with tempfile.NamedTemporaryFile(mode="w", dir=path.parent, prefix=path.name + ".", delete=False) as stream:
        temporary = pathlib.Path(stream.name)
        json.dump(value, stream, indent=2)
        stream.write("\n")
    try:
        temporary.replace(path)
    finally:
        temporary.unlink(missing_ok=True)


def preview_directory(explicit=None, build=BUILD, app_name="People"):
    if explicit is not None:
        return pathlib.Path(explicit).expanduser().resolve()
    receipt = build / "build-receipt.json"
    if not receipt.is_file():
        raise ValueError("Build People first, or pass --preview with the package directory.")
    app = pathlib.Path(json.loads(receipt.read_text())["app"]).resolve()
    if app.name != app_name + ".app" or not app.is_relative_to(build.resolve()):
        raise ValueError("The build receipt points outside this checkout. Rebuild or pass --preview.")
    return app.parent


def worker_path(directory, info):
    name = info.get("CompanionWorkerName", "")
    if not re.fullmatch(r"mac-auth-[a-f0-9]{12}", name):
        raise ValueError("Invalid native worker name.")
    auth = directory / "auth"
    layout = info.get("CompanionWorkerLayout")
    if layout is None:
        return auth / name
    if layout != "app-bundle-v1":
        raise ValueError("Unsupported native worker layout.")
    app = auth / (name + ".app")
    contents = app / "Contents"
    binaries = contents / "MacOS"
    for path in (auth, app, contents, binaries):
        if path.is_symlink() or not path.is_dir():
            raise ValueError("Invalid native worker bundle directory.")
    metadata = contents / "Info.plist"
    if (metadata.is_symlink() or not metadata.is_file() or metadata.stat().st_size > 16_384
            or digest(metadata) != info.get("CompanionWorkerInfoSHA256")):
        raise ValueError("Native worker bundle metadata verification failed.")
    value = plistlib.loads(metadata.read_bytes())
    if (not isinstance(value, dict)
            or value.get("CFBundleExecutable") != "companion-auth-macos"
            or value.get("CFBundlePackageType") != "APPL"
            or not str(value.get("CFBundleIdentifier", "")).startswith("org.pnp.companions.auth.")
            or (binaries / "libmsalruntime.dylib").exists()):
        raise ValueError("Unexpected native worker bundle metadata or shadow SDK.")
    subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)],
                   capture_output=True, check=True)
    return binaries / "companion-auth-macos"


def stage_auth_bundle(source_worker, auth, name, release_version, build_number, sign):
    if name not in ("People", "Files", "Calendar"):
        raise ValueError("Unsupported companion.")
    app = auth / (name + "Auth.app")
    binaries = app / "Contents/MacOS"
    binaries.mkdir(parents=True, exist_ok=False)
    worker = binaries / "companion-auth-macos"
    shutil.copy2(source_worker, worker)
    metadata = app / "Contents/Info.plist"
    metadata.write_bytes(plistlib.dumps({
        "CFBundleIdentifier": "org.pnp.companions.auth." + name.lower(),
        "CFBundleExecutable": worker.name,
        "CFBundleName": name + " Authentication",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version(release_version),
        "CFBundleVersion": version(build_number),
        "LSMinimumSystemVersion": "14.0",
        "LSUIElement": True,
    }))
    sign(app)
    worker_hash = digest(worker)
    info_hash = digest(metadata)
    worker_name = "mac-auth-" + worker_hash[:12]
    app.rename(auth / (worker_name + ".app"))
    return {
        "CompanionWorkerName": worker_name,
        "CompanionWorkerSHA256": worker_hash,
        "CompanionWorkerLayout": "app-bundle-v1",
        "CompanionWorkerInfoSHA256": info_hash,
    }


def verify_preview(directory):
    app = directory / "People.app"
    if app.is_symlink() or not app.is_dir():
        raise ValueError("Expected a regular People.app bundle.")
    subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)], check=True)
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    if info.get("CFBundleIdentifier") != "org.pnp.companions.people":
        raise ValueError("Unexpected application identity.")
    team = signing_team(app)
    verify_people_storage(app, info, team)
    extension = app / "Contents/PlugIns/PeopleWidget.appex"
    widget_info = plistlib.loads((extension / "Contents/Info.plist").read_bytes())
    if signing_team(extension) != team:
        raise ValueError("People host and widget signing teams differ.")
    verify_people_storage(extension, widget_info, team, widget=True)
    name = info.get("CompanionWorkerName", "")
    if not re.fullmatch(r"mac-auth-[a-f0-9]{12}", name):
        raise ValueError("Invalid native worker name.")
    auth = directory / "auth"
    if auth.is_symlink():
        raise ValueError("Refusing a symlinked auth directory.")
    for filename, key, maximum in (
        (name, "CompanionWorkerSHA256", 2_000_000),
        ("libmsalruntime.dylib", "CompanionSDK_SHA256", 20_000_000),
    ):
        artifact = worker_path(directory, info) if key == "CompanionWorkerSHA256" else auth / filename
        if (artifact.is_symlink() or not artifact.is_file()
                or not 0 < artifact.stat().st_size <= maximum or digest(artifact) != info.get(key)):
            raise ValueError("Native artifact verification failed.")
        subprocess.run(["codesign", "--verify", "--strict", str(artifact)], check=True)
    licenses = auth / "licenses"
    if licenses.is_symlink() or not licenses.is_dir() or not any(licenses.iterdir()):
        raise ValueError("Native SDK license notices are missing.")
    if any(path.is_symlink() for path in licenses.rglob("*")):
        raise ValueError("Refusing symlinked license content.")
    return info


def signing_identity(kind, explicit=None):
    if explicit:
        if not re.fullmatch(r"[0-9A-Fa-f]{40}", explicit):
            raise ValueError("Supply the signing identity's SHA-1 fingerprint, not a password.")
    policy = "basic" if kind == "Developer ID Installer" else "codesigning"
    result = subprocess.run(
        ["security", "find-identity", "-v", "-p", policy],
        capture_output=True, text=True, check=True,
    )
    matches = re.findall(r'\) ([0-9A-Fa-f]{40}) "' + re.escape(kind) + r':[^"]+"', result.stdout)
    if explicit:
        if explicit.lower() not in {value.lower() for value in matches}:
            raise ValueError(f"The selected fingerprint is not a valid {kind} identity.")
        return explicit
    if len(matches) != 1:
        raise ValueError(f"Found {len(matches)} valid {kind} identities. Select an approved fingerprint explicitly.")
    return matches[0]


def signing_team(path):
    result = subprocess.run(
        ["codesign", "-d", "--verbose=4", str(path)], capture_output=True, text=True, check=True
    )
    match = re.search(r"^TeamIdentifier=([A-Z0-9]{10})$", result.stderr, re.MULTILINE)
    if not match:
        raise ValueError("A Developer ID team signature is required.")
    return match.group(1)

def distribution_signed(path, team):
    result = subprocess.run(
        ["codesign", "-d", "--verbose=4", str(path)], capture_output=True, text=True, check=True
    )
    lines = result.stderr.splitlines()
    return (
        f"TeamIdentifier={team}" in lines
        and any(line.startswith("Authority=Developer ID Application:") for line in lines)
        and any(line.startswith("Timestamp=") for line in lines)
        and any(line.startswith("CodeDirectory ") and "(runtime)" in line for line in lines)
    )


def version(value):
    if not re.fullmatch(r"[0-9]{1,4}(?:\.[0-9]{1,2}){0,2}", value):
        raise ValueError("Use a numeric version such as 0.1.0, with at most three components.")
    return value
