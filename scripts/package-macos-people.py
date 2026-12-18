#!/usr/bin/env python3
"""Build a signed arm64 installer from a verified People preview. Does not install or upload it."""

import argparse
import json
import os
import pathlib
import platform
import plistlib
import shutil
import subprocess
import tempfile
import time
import xml.etree.ElementTree as ET

from macos_package_support import (
    BUILD, ROOT, digest, distribution_signed, preview_directory, signing_identity, signing_team,
    stage_auth_bundle, storage_entitlements, verify_preview, version, worker_path, write_receipt,
)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--preview", type=pathlib.Path, help="Defaults to the latest build receipt.")
    parser.add_argument("--version", type=version, help="Numeric package/app version, for example 0.1.0.")
    parser.add_argument("--build-number", type=version, help="App and widget build version.")
    parser.add_argument("--output", type=pathlib.Path, help="A new .pkg path; existing files are not overwritten.")
    parser.add_argument("--application-identity", default=os.environ.get("OPENCOMPANION_SIGN_IDENTITY"))
    parser.add_argument("--installer-identity", default=os.environ.get("OPENCOMPANION_INSTALLER_IDENTITY"))
    parser.add_argument("--accept-sdk-terms", action="store_true",
                        help="Confirm that you reviewed the separate native SDK terms and have the required distribution rights.")
    parser.add_argument("--check-live", action="store_true",
                        help="Check signed-stage SSO/People, sections and photos before creating the installer.")
    args = parser.parse_args()
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        parser.error("Packaging currently requires an Apple Silicon Mac.")
    if not args.accept_sdk_terms:
        parser.error("Review the SDK notices, then pass --accept-sdk-terms if your distribution is authorized.")
    source = preview_directory(args.preview)
    info = verify_preview(source)
    application_identity = signing_identity("Developer ID Application", args.application_identity)
    installer_identity = signing_identity("Developer ID Installer", args.installer_identity)
    release_version = args.version or version(info["CFBundleShortVersionString"])
    build_number = args.build_number or version(info["CFBundleVersion"])
    output = (args.output or ROOT / "dist/macos" / f"People-{release_version}-arm64.pkg").resolve()
    if output.suffix != ".pkg" or output.exists():
        parser.error("Choose a new .pkg output path.")
    output.parent.mkdir(parents=True, exist_ok=True)
    BUILD.mkdir(parents=True, exist_ok=True)
    log_path = BUILD / "package.log"
    if log_path.is_symlink():
        parser.error("Refusing a symlinked package log.")
    log_path.touch(mode=0o600, exist_ok=True)
    log_path.chmod(0o600)
    source_team = signing_team(source / "People.app")

    with log_path.open("w") as log, tempfile.TemporaryDirectory(prefix="package-", dir=BUILD) as temporary:
        temporary = pathlib.Path(temporary)

        def run(arguments, retry_timestamp=False, **kwargs):
            attempts = 3 if retry_timestamp else 1
            for attempt in range(attempts):
                result = subprocess.run(arguments, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                        text=True, timeout=300, **kwargs)
                log.write(result.stdout)
                log.flush()
                if not result.returncode:
                    return result.stdout
                if attempt + 1 == attempts or "The timestamp service is not available." not in result.stdout:
                    break
                time.sleep(2 * (attempt + 1))
            raise RuntimeError(f"{pathlib.Path(arguments[0]).name} failed. See local log: {log_path}")

        payload = temporary / "root"
        destination = payload / "Applications/OpenCompanion People"
        destination.mkdir(parents=True)
        app = destination / "People.app"
        run(["ditto", str(source / "People.app"), str(app)])
        auth = destination / "auth"
        auth.mkdir()
        sdk = auth / "libmsalruntime.dylib"
        shutil.copy2(source / "auth/libmsalruntime.dylib", sdk)
        shutil.copytree(source / "auth/licenses", auth / "licenses")

        def sign(path, entitlements=None):
            command = ["codesign", "--force", "--options", "runtime", "--timestamp",
                       "--sign", application_identity]
            if entitlements:
                command += ["--entitlements", str(entitlements)]
            run(command + [str(path)], retry_timestamp=True)

        sign(sdk)
        worker_info = stage_auth_bundle(
            worker_path(source, info), auth, "People", release_version, build_number, sign)
        info.update(worker_info)
        worker = worker_path(destination, info)
        if signing_team(worker) != source_team:
            raise ValueError("The package signer and source app use different teams. Rebuild with the selected identity.")
        info.update(
            CompanionSDK_SHA256=digest(sdk), CFBundleShortVersionString=release_version,
            CFBundleVersion=build_number,
        )
        (app / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
        host_entitlements = temporary / "host.plist"
        widget_entitlements = temporary / "widget.plist"
        host_entitlements.write_bytes(plistlib.dumps(storage_entitlements(
            "People", source_team, info["CompanionAppGroup"], info["CompanionKeychainGroup"])))
        widget_entitlements.write_bytes(plistlib.dumps(storage_entitlements(
            "People", source_team, info["CompanionAppGroup"], info["CompanionKeychainGroup"],
            widget=True)))
        extension = app / "Contents/PlugIns/PeopleWidget.appex"
        widget_info_path = extension / "Contents/Info.plist"
        widget_info = plistlib.loads(widget_info_path.read_bytes())
        if (widget_info["CFBundleShortVersionString"] != release_version
                or widget_info["CFBundleVersion"] != build_number):
            widget_info.update(CFBundleShortVersionString=release_version, CFBundleVersion=build_number)
            widget_info_path.write_bytes(plistlib.dumps(widget_info))
            sign(extension, widget_entitlements)
        elif not distribution_signed(extension, source_team):
            sign(extension, widget_entitlements)
        libraries = list((app / "Contents/Frameworks").glob("*.dylib"))
        for library in libraries:
            if not distribution_signed(library, source_team):
                sign(library)
        sign(app, host_entitlements)
        verify_preview(destination)
        if not all(distribution_signed(path, source_team) for path in [app, extension, sdk, worker, *libraries]):
            raise ValueError("A staged code signature lacks Developer ID, hardened runtime or a secure timestamp.")

        if args.check_live:
            environment = {key: value for key, value in os.environ.items()
                           if not key.startswith(("DYLD_", "OPENCOMPANION_"))}
            for mode in ("--refresh-only", "--check-details", "--check-photos"):
                result = run([str(app / "Contents/MacOS/People"), mode], env=environment)
                print(result.strip())

        component_plist = temporary / "components.plist"
        run(["pkgbuild", "--analyze", "--root", str(payload), str(component_plist)])
        components = plistlib.loads(component_plist.read_bytes())
        for component in components:
            component["BundleIsRelocatable"] = False
            component["BundleOverwriteAction"] = "upgrade"
        component_plist.write_bytes(plistlib.dumps(components))
        component = temporary / "People-component.pkg"
        run(["pkgbuild", "--root", str(payload), "--component-plist", str(component_plist),
             "--identifier", "org.pnp.companions.people.pkg", "--version", release_version,
             "--install-location", "/", "--ownership", "recommended", str(component)])
        requirements = temporary / "requirements.plist"
        requirements.write_bytes(plistlib.dumps({"os": ["14.0"], "arch": ["arm64"]}))
        distribution = temporary / "Distribution.xml"
        run(["productbuild", "--synthesize", "--product", str(requirements),
             "--package", str(component), str(distribution)])
        document = ET.parse(distribution)
        title = ET.Element("title")
        title.text = "People for macOS (sample)"
        document.getroot().insert(0, title)
        document.write(distribution, encoding="utf-8", xml_declaration=True)
        packaged = temporary / "People.pkg"
        run(["productbuild", "--distribution", str(distribution), "--package-path", str(temporary),
             "--sign", installer_identity, "--timestamp", str(packaged)])
        signature = run(["pkgutil", "--check-signature", str(packaged)])
        trusted = (
            "Status: signed by a developer certificate issued by Apple for distribution",
            "Status: signed by a certificate trusted by Mac OS X",
        )
        if not any(status in signature for status in trusted):
            raise ValueError("Installer signature verification did not report a signed package.")

        # Inspect the actual installer payload, never install it during a build.
        expanded = temporary / "expanded"
        run(["pkgutil", "--expand-full", str(packaged), str(expanded)])
        installed_apps = list(expanded.rglob("Payload/Applications/OpenCompanion People/People.app"))
        if len(installed_apps) != 1:
            raise ValueError("Installer payload does not contain exactly one People app.")
        verify_preview(installed_apps[0].parent)
        if any(path.name in {"Build.private.xcconfig", "signing-settings.json"} for path in expanded.rglob("*")):
            raise ValueError("Private build configuration entered the package.")
        with tempfile.NamedTemporaryFile(dir=output.parent, prefix=output.name + ".", delete=False) as staged:
            final_staging = pathlib.Path(staged.name)
        try:
            shutil.copy2(packaged, final_staging)
            os.link(final_staging, output)
        finally:
            final_staging.unlink(missing_ok=True)

    receipt = {
        "package": str(output), "sha256": digest(output), "bytes": output.stat().st_size,
        "version": release_version, "build_number": build_number,
        "architecture": "arm64", "minimum_macos": "14.0",
        "install_directory": "/Applications/OpenCompanion People",
        "signed": True, "notarized": False, "installed": False,
        "signed_stage_live_check": "passed" if args.check_live else "not run",
        "sdk_terms_acknowledged": True,
    }
    write_receipt(output.with_suffix(".build.json"), receipt)
    print(json.dumps(receipt, indent=2))
    print("Signed package built. Not installed, notarized or published.")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, RuntimeError, OSError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error))
