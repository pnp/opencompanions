"""Offline tests for source selection, payload verification and notarization state."""

import contextlib
import hashlib
import importlib.util
import io
import json
import pathlib
import plistlib
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import macos_package_support as support
from macos_app_icon import files_icon, people_icon

spec = importlib.util.spec_from_file_location("notary_sample", ROOT / "scripts/notarize-macos-people.py")
notary = importlib.util.module_from_spec(spec)
spec.loader.exec_module(notary)


class DistributionTests(unittest.TestCase):
    def test_native_app_icons_keep_distinct_approved_sources(self):
        self.assertTrue(files_icon(ROOT / "res/app/files.ico").startswith(b"icns"))
        with self.assertRaises(ValueError):
            files_icon(ROOT / "res/app/people.ico")
        with self.assertRaises(ValueError):
            people_icon(ROOT / "res/app/files.ico")

    def test_latest_receipt_and_explicit_source(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary).resolve()
            with self.assertRaises(ValueError):
                support.preview_directory(build=root)

            current = root / "new-preview/People.app"
            (root / "build-receipt.json").write_text(json.dumps({"app": str(current)}))
            self.assertEqual(support.preview_directory(build=root), current.parent)
            self.assertEqual(support.preview_directory(root / "explicit", build=root), root / "explicit")
            (root / "build-receipt.json").write_text(json.dumps({"app": str(root.parent / "People.app")}))
            with self.assertRaises(ValueError):
                support.preview_directory(build=root)

    def test_files_receipt_does_not_select_a_people_bundle(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary).resolve()
            receipt = root / "build-receipt.json"
            receipt.write_text(json.dumps({"app": str(root / "preview/Files.app")}))
            self.assertEqual(support.preview_directory(build=root, app_name="Files"),
                             root / "preview")
            with self.assertRaises(ValueError):
                support.preview_directory(build=root)

    def test_verified_payload_refuses_changed_worker(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary).resolve()
            contents = root / "People.app/Contents"
            contents.mkdir(parents=True)
            auth = root / "auth"
            (auth / "licenses").mkdir(parents=True)
            (auth / "licenses/NOTICE.txt").write_text("Synthetic notice")
            worker = auth / "mac-auth-000000000001"
            worker.write_bytes(b"synthetic executable")
            sdk = auth / "libmsalruntime.dylib"
            sdk.write_bytes(b"synthetic library")
            info = {
                "CFBundleIdentifier": "org.pnp.companions.people",
                "CompanionAppGroup": "EXAMPLE123.org.pnp.companions.people.shared",
                "CompanionKeychainGroup": "EXAMPLE123.org.pnp.companions.people.cache",
                "CompanionAssetsAppGroup": "EXAMPLE123.org.pnp.companions.assets",
                "CompanionWorkerName": worker.name,
                "CompanionWorkerSHA256": support.digest(worker),
                "CompanionSDK_SHA256": support.digest(sdk),
            }
            (contents / "Info.plist").write_bytes(plistlib.dumps(info))
            widget = contents / "PlugIns/PeopleWidget.appex/Contents"
            widget.mkdir(parents=True)
            widget_info = dict(info)
            del widget_info["CompanionAssetsAppGroup"]
            (widget / "Info.plist").write_bytes(plistlib.dumps(widget_info))

            def codesign(arguments, **_):
                output = b""
                if "--entitlements" in arguments:
                    output = plistlib.dumps(support.storage_entitlements(
                        "People", "EXAMPLE123", info["CompanionAppGroup"],
                        info["CompanionKeychainGroup"], widget=arguments[-1].endswith(".appex")))
                return subprocess.CompletedProcess(arguments, 0, stdout=output)

            with patch.object(support.subprocess, "run", side_effect=codesign), \
                    patch.object(support, "signing_team", return_value="EXAMPLE123"):
                self.assertEqual(support.verify_preview(root), info)
                worker.write_bytes(b"modified")
                with self.assertRaises(ValueError):
                    support.verify_preview(root)

    def test_people_assets_scope_and_private_keychain_isolation(self):
        team = "EXAMPLE123"
        group = f"{team}.org.pnp.companions.people.shared"
        keychain = f"{team}.org.pnp.companions.people.cache"
        assets = f"{team}.org.pnp.companions.assets"
        for widget in (False, True):
            info = {"CompanionAppGroup": group, "CompanionKeychainGroup": keychain}
            if not widget:
                info["CompanionAssetsAppGroup"] = assets
            expected = {
                "com.apple.security.application-groups": [group] if widget else [group, assets],
                "keychain-access-groups": [keychain],
            }
            if widget:
                expected["com.apple.security.app-sandbox"] = True
            self.assertEqual(support.storage_entitlements(
                "People", team, group, keychain, widget), expected)

            def verify(metadata, entitlements):
                with patch.object(support.subprocess, "run", return_value=subprocess.CompletedProcess(
                        [], 0, stdout=plistlib.dumps(entitlements))):
                    support.verify_people_storage(pathlib.Path("fixture"), metadata, team, widget)

            verify(info, expected)
            for key, values in (
                ("com.apple.security.application-groups", [group, assets] if widget else [group]),
                ("com.apple.security.application-groups", [group, assets, f"{team}.org.pnp.companions.files.shared"]),
                ("keychain-access-groups", [keychain, f"{team}.org.pnp.companions.files.cache"]),
                ("keychain-access-groups", [assets]),
            ):
                with self.subTest(widget=widget, key=key, values=values), self.assertRaises(ValueError):
                    verify(info, dict(expected, **{key: values}))
            for value in (None, group, "OTHER12345.org.pnp.companions.assets"):
                metadata = dict(info)
                if value is None:
                    metadata.pop("CompanionAssetsAppGroup", None)
                else:
                    metadata["CompanionAssetsAppGroup"] = value
                if widget and value is None:
                    continue
                with self.subTest(widget=widget, metadata=value), self.assertRaises(ValueError):
                    verify(metadata, expected)
        host_info = plistlib.loads((ROOT / "macos/People/Host/Info.plist").read_bytes())
        widget_info = plistlib.loads((ROOT / "macos/People/Widget/Info.plist").read_bytes())
        self.assertEqual(host_info["CompanionAssetsAppGroup"], "$(COMPANION_ASSETS_APP_GROUP)")
        self.assertNotIn("CompanionAssetsAppGroup", widget_info)

    def test_bundled_worker_binds_signed_executable_and_metadata(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary).resolve()
            source = root / "source-worker"
            source.write_bytes(b"synthetic unsigned executable")
            auth = root / "auth"
            auth.mkdir()

            def sign(bundle):
                worker = bundle / "Contents/MacOS/companion-auth-macos"
                worker.write_bytes(worker.read_bytes() + b" synthetic signature")

            info = support.stage_auth_bundle(source, auth, "People", "0.1.0", "100", sign)
            bundle = auth / (info["CompanionWorkerName"] + ".app")
            worker = bundle / "Contents/MacOS/companion-auth-macos"
            metadata = bundle / "Contents/Info.plist"
            self.assertEqual(source.read_bytes(), b"synthetic unsigned executable")
            self.assertEqual(info["CompanionWorkerSHA256"], support.digest(worker))
            self.assertEqual(info["CompanionWorkerName"], "mac-auth-" + support.digest(worker)[:12])
            with patch.object(support.subprocess, "run"):
                self.assertEqual(support.worker_path(root, info), worker)
                original = metadata.read_bytes()
                metadata.write_bytes(original + b" ")
                with self.assertRaises(ValueError):
                    support.worker_path(root, info)
                metadata.write_bytes(original)
                shadow = worker.parent / "libmsalruntime.dylib"
                shadow.write_bytes(b"unverified shadow library")
                with self.assertRaises(ValueError):
                    support.worker_path(root, info)
                shadow.unlink()
                saved = bundle / "Contents/SavedMacOS"
                worker.parent.rename(saved)
                worker.parent.symlink_to(saved, target_is_directory=True)
                with self.assertRaises(ValueError):
                    support.worker_path(root, info)

    def test_unknown_worker_layout_is_not_treated_as_flat(self):
        with self.assertRaises(ValueError):
            support.worker_path(pathlib.Path("fixture"), {
                "CompanionWorkerName": "mac-auth-000000000001",
                "CompanionWorkerLayout": "unknown",
            })

    def test_notary_receipt_transitions(self):
        receipt = {"submission_id": "00000000-0000-4000-8000-000000000001",
                   "submitted_sha256": "before", "status": "In Progress"}
        self.assertEqual(notary.next_action(None, "before"), "submit")
        self.assertEqual(notary.next_action(receipt, "before"), "wait")
        receipt["status"] = "Accepted"
        self.assertEqual(notary.next_action(receipt, "before"), "staple")
        receipt["stapled_sha256"] = "after"
        self.assertEqual(notary.next_action(receipt, "after"), "verify")
        with self.assertRaises(ValueError):
            notary.next_action(receipt, "modified")
        receipt["status"] = "Invalid"
        with self.assertRaises(ValueError):
            notary.next_action(receipt, "before")

    def test_distribution_signature_requires_timestamp_and_runtime(self):
        complete = "TeamIdentifier=EXAMPLE123\nAuthority=Developer ID Application: Example\nTimestamp=example\nCodeDirectory v=20500 flags=0x10000(runtime)\n"
        for text, expected in [(complete, True), (complete.replace("Timestamp=", "Signed Time="), False),
                               (complete.replace("(runtime)", ""), False),
                               (complete.replace("EXAMPLE123", "OTHER12345"), False)]:
            with patch.object(support.subprocess, "run",
                              return_value=subprocess.CompletedProcess([], 0, stdout="", stderr=text)):
                self.assertEqual(support.distribution_signed(pathlib.Path("fixture"), "EXAMPLE123"), expected)

    def test_explicit_identity_must_have_the_requested_purpose(self):
        fingerprint = "A" * 40
        identities = f'  1) {fingerprint} "Developer ID Application: Synthetic"\n'
        with patch.object(support.subprocess, "run",
                          return_value=subprocess.CompletedProcess([], 0, stdout=identities, stderr="")):
            self.assertEqual(support.signing_identity("Developer ID Application", fingerprint), fingerprint)
            with self.assertRaises(ValueError):
                support.signing_identity("Developer ID Installer", fingerprint)

    def test_notary_resume_does_not_upload_again(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary).resolve()
            package = root / "Fixture.pkg"
            package.write_bytes(b"synthetic package")
            calls = []

            def invoke(arguments, **_):
                calls.append(arguments)
                output = ""
                if arguments[1:3] == ["notarytool", "submit"]:
                    output = '{"id":"00000000-0000-4000-8000-000000000001"}'
                elif arguments[1:3] == ["notarytool", "wait"]:
                    output = '{"status":"Accepted"}'
                elif arguments[1:3] == ["stapler", "staple"]:
                    target = pathlib.Path(arguments[-1])
                    target.write_bytes(target.read_bytes() + b"stapled")
                return subprocess.CompletedProcess(arguments, 0, stdout=output, stderr="")

            with patch.object(sys, "argv", ["notarize", str(package), "--profile", "synthetic-profile"]), \
                    patch.object(notary, "BUILD", root / "logs"), \
                    patch.object(notary.subprocess, "run", side_effect=invoke), \
                    contextlib.redirect_stdout(io.StringIO()):
                notary.main()
                receipt = json.loads(package.with_suffix(".notary.json").read_text())
                self.assertEqual(receipt["stapled_sha256"], hashlib.sha256(package.read_bytes()).hexdigest())
                calls.clear()
                notary.main()
            self.assertFalse(any("notarytool" in call for call in calls))
            self.assertTrue(any("validate" in call for call in calls))

    def test_interrupted_stapling_can_resume(self):
        for interruption in ("receipt", "replace"):
            with self.subTest(interruption=interruption), tempfile.TemporaryDirectory() as temporary:
                root = pathlib.Path(temporary).resolve()
                package = root / "Fixture.pkg"
                package.write_bytes(b"synthetic package")
                receipt_path = package.with_suffix(".notary.json")
                receipt_path.write_text(json.dumps({
                    "submission_id": "00000000-0000-4000-8000-000000000001",
                    "submitted_sha256": support.digest(package), "status": "Accepted",
                }))
                calls = []

                def invoke(arguments, **_):
                    calls.append(arguments)
                    if arguments[1:3] == ["stapler", "staple"]:
                        target = pathlib.Path(arguments[-1])
                        target.write_bytes(target.read_bytes() + b"stapled")
                    return subprocess.CompletedProcess(arguments, 0, stdout="", stderr="")

                original_replace = pathlib.Path.replace

                def replace(source, target):
                    if pathlib.Path(target) == package:
                        raise OSError("Synthetic interrupted replacement")
                    return original_replace(source, target)

                failure = (
                    patch.object(notary, "write_receipt", side_effect=OSError("Synthetic full disk"))
                    if interruption == "receipt" else
                    patch.object(pathlib.Path, "replace", replace)
                )
                with patch.object(sys, "argv", ["notarize", str(package), "--profile", "synthetic"]), \
                        patch.object(notary, "BUILD", root / "logs"), \
                        patch.object(notary.subprocess, "run", side_effect=invoke), \
                        contextlib.redirect_stdout(io.StringIO()):
                    with failure, self.assertRaises(OSError):
                        notary.main()
                    self.assertEqual(package.read_bytes(), b"synthetic package")
                    notary.main()
                self.assertEqual(package.read_bytes(), b"synthetic packagestapled")
                receipt = json.loads(receipt_path.read_text())
                self.assertEqual(receipt["stapled_sha256"], support.digest(package))
                self.assertEqual(receipt["gatekeeper_assessment"], "passed")
                self.assertFalse(any("notarytool" in call for call in calls))


if __name__ == "__main__":
    unittest.main()
