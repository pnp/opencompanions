"""Local macOS build helpers. No installation, registration or publication."""

import json
import os
import pathlib
import plistlib
import re
import shutil
import subprocess
import uuid

from macos_package_support import assets_group, digest, storage_entitlements, worker_path, write_receipt

ROOT = pathlib.Path(__file__).resolve().parents[1]


def require(condition, message):
    if not condition:
        raise ValueError(message)


def no_symlinks(path, tree=False):
    require(not any(item.is_symlink() for item in (path, *path.parents)),
            "Refusing a symlinked build path.")
    if tree and path.is_dir():
        require(not any(item.is_symlink() for item in path.rglob("*")),
                "Refusing symlinked build contents.")


def private_file(path):
    no_symlinks(path)
    descriptor = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    os.fchmod(descriptor, 0o600)
    return os.fdopen(descriptor, "w")


def preview_path(output, name):
    require(re.fullmatch(r"[a-z0-9][a-z0-9-]{0,63}", name),
            "Preview name must contain only lowercase letters, digits and hyphens.")
    preview = output / name
    no_symlinks(preview, tree=True)
    return preview


def bundle_build_number(app, identifier):
    no_symlinks(app, tree=True)
    if not app.exists():
        return 1
    info_path = app / "Contents/Info.plist"
    require(info_path.is_file(), "Refusing to overwrite an incomplete or unrelated app.")
    info = plistlib.loads(info_path.read_bytes())
    require(info.get("CFBundleIdentifier") == identifier, "Refusing to overwrite an unrelated app.")
    version = str(info.get("CFBundleVersion", ""))
    require(re.fullmatch(r"[0-9]{1,9}", version), "Existing build number is invalid.")
    return int(version) + 1


def native_client_id():
    source = ROOT / "tools/macos-auth-native/src/main.rs"
    defaults = re.findall(r'^const MAC_CLIENT_ID: &str = "([^"]+)";$',
                          source.read_text(), re.MULTILINE)
    require(len(defaults) == 1, "The native Rust Mac client ID was not found.")
    try:
        client = uuid.UUID(os.environ.get("OPENCOMPANION_AUTH_CLIENT_ID", defaults[0]))
        require(client.int != 0, "The client UUID must not be zero.")
        return str(client)
    except ValueError:
        raise ValueError("Invalid native client ID; expected a nonzero UUID.") from None


def signing_settings(companion):
    path = ROOT / "target/macos-people/signing-settings.json"
    no_symlinks(path)
    settings = json.loads(path.read_text())
    require(re.fullmatch(r"[A-Z0-9]{10}", settings.get("team", "")), "Invalid signing team.")
    require(re.fullmatch(r"[a-fA-F0-9]{40}", settings.get("identity", "")),
            "Expected an approved signing fingerprint.")
    return {
        "identity": settings["identity"],
        "team": settings["team"],
        "group": f'{settings["team"]}.org.pnp.companions.{companion}.shared',
        "keychain": f'{settings["team"]}.org.pnp.companions.{companion}.cache',
    }


def stage_native(native, auth):
    no_symlinks(native)
    no_symlinks(auth, tree=True)
    no_symlinks(native / "latest-probe")
    name = (native / "latest-probe").read_text().strip()
    require(re.fullmatch(r"mac-auth-[a-f0-9]{12}", name), "Invalid native worker artifact name.")
    worker = native / name
    library = native / "libmsalruntime.dylib"
    for source, maximum in ((worker, 2_000_000), (library, 20_000_000)):
        no_symlinks(source)
        require(source.is_file() and 0 < source.stat().st_size <= maximum,
                "Missing or oversized native artifact.")
    require(name == "mac-auth-" + digest(worker)[:12], "Native worker name/hash mismatch.")
    licenses = native / "licenses"
    no_symlinks(licenses, tree=True)
    require(licenses.is_dir() and any(item.is_file() for item in licenses.rglob("*")),
            "Native SDK license notices are missing.")
    auth.mkdir(parents=True, exist_ok=True)
    for source in (worker, library):
        destination = auth / source.name
        if destination.exists() and digest(destination) == digest(source):
            continue
        require(source != worker or not destination.exists(), "Immutable worker content changed.")
        staging = auth / (source.name + ".new")
        no_symlinks(staging)
        shutil.copy2(source, staging)
        staging.replace(destination)
    shutil.copytree(licenses, auth / "licenses", dirs_exist_ok=True)
    return name, digest(worker), digest(library)


def build_configuration(output, name, settings, values):
    host = output / f"{name}.entitlements"
    widget = output / f"{name}Widget.entitlements"
    base = output / f"{name}WidgetBase.entitlements"
    for path, content in (
        (host, storage_entitlements(name, settings["team"], settings["group"], settings["keychain"])),
        (widget, storage_entitlements(
            name, settings["team"], settings["group"], settings["keychain"], widget=True)),
        (base, {"com.apple.security.app-sandbox": True}),
    ):
        no_symlinks(path)
        path.write_bytes(plistlib.dumps(content))
    configuration = {
        "CODE_SIGN_IDENTITY": settings["identity"],
        "DEVELOPMENT_TEAM": settings["team"],
        "COMPANION_WIDGET_BASE_ENTITLEMENTS": str(base),
        "COMPANION_APP_GROUP": settings["group"],
        "COMPANION_KEYCHAIN_GROUP": settings["keychain"],
        **values,
        "COMPANION_ASSETS_APP_GROUP": assets_group(settings["team"]),
    }
    config = output / "Build.private.xcconfig"
    with private_file(config) as stream:
        for key, value in configuration.items():
            require(not any(char in str(value) for char in "\r\n"), "Invalid build setting.")
            stream.write(f"{key} = {value}\n")
    return config, host, widget


def sign_preview(preview, name, settings, host_entitlements, widget_entitlements, run):
    app = preview / f"{name}.app"
    extension = app / f"Contents/PlugIns/{name}Widget.appex"
    common = ["codesign", "--force", "--options", "runtime", "--timestamp=none",
              "--sign", settings["identity"]]
    for library in sorted((app / "Contents/Frameworks").glob("*.dylib")):
        run([*common, str(library)])
    for widget in (preview / f"{name}Widget.appex", extension):
        run([*common, "--entitlements", str(widget_entitlements), str(widget)])
        run(["codesign", "--verify", "--strict", str(widget)])
    run([*common, "--entitlements", str(host_entitlements), str(app)])
    run(["codesign", "--verify", "--deep", "--strict", str(app)])
    return app, extension


def verify_native(preview, info):
    auth = preview / "auth"
    no_symlinks(auth, tree=True)
    name = info.get("CompanionWorkerName", "")
    require(re.fullmatch(r"mac-auth-[a-f0-9]{12}", name), "Invalid bundled worker name.")
    for filename, key, maximum in (
        (name, "CompanionWorkerSHA256", 2_000_000),
        ("libmsalruntime.dylib", "CompanionSDK_SHA256", 20_000_000),
    ):
        artifact = worker_path(preview, info) if key == "CompanionWorkerSHA256" else auth / filename
        require(artifact.is_file() and 0 < artifact.stat().st_size <= maximum
                and digest(artifact) == info.get(key), "Bundled native artifact hash mismatch.")
        subprocess.run(["codesign", "--verify", "--strict", str(artifact)],
                       capture_output=True, check=True)
    require(name == "mac-auth-" + info["CompanionWorkerSHA256"][:12],
            "Bundled native worker name/hash mismatch.")
    require((auth / "licenses").is_dir()
            and any(path.is_file() for path in (auth / "licenses").rglob("*")),
            "Bundled SDK license notices are missing.")
    return worker_path(preview, info)


def size_receipt(output, app, extension, worker):
    app_bytes = sum(path.stat().st_size for path in app.rglob("*")
                    if path.is_file() and not path.is_symlink())
    auth = app.parent / "auth"
    receipt = {
        "app": str(app),
        "widget": str(extension),
        "worker": worker,
        "app_bundle_bytes": app_bytes,
        "runtime_payload_bytes_before_license_text":
            app_bytes + (auth / worker).stat().st_size + (auth / "libmsalruntime.dylib").stat().st_size,
        "refresh_mode": "host-driven encrypted snapshot; no network in the extension",
        "signed": True,
        "notarized": False,
        "registered": False,
        "distribution": "local test only",
    }
    destination = output / "build-receipt.json"
    no_symlinks(destination)
    write_receipt(destination, receipt)
    return receipt
