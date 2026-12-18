"""Offline tests for Files host-only access to the same-team People cache."""

import contextlib
import copy
import importlib.util
import io
import pathlib
import plistlib
import shutil
import subprocess
import sys
import unittest
import uuid
from unittest.mock import patch

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import shared_macos_build as shared


def load_script(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / "scripts" / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


build = load_script("build-macos-files")
check = load_script("check-macos-files")


class FilesBuildTests(unittest.TestCase):
    def setUp(self):
        self.output = ROOT / "target/macos-files-build-tests" / uuid.uuid4().hex
        self.output.mkdir(parents=True)
        self.addCleanup(shutil.rmtree, self.output)
        self.team = "EXAMPLE123"
        self.settings = {
            "identity": "A" * 40,
            "team": self.team,
            "group": f"{self.team}.org.pnp.companions.files.shared",
            "keychain": f"{self.team}.org.pnp.companions.files.cache",
        }
        self.people_group = f"{self.team}.org.pnp.companions.people.shared"
        self.people_keychain = f"{self.team}.org.pnp.companions.people.cache"
        self.assets = f"{self.team}.org.pnp.companions.assets"
        self.app = self.output / "Files.app"
        self.widget = self.app / "Contents/PlugIns/FilesWidget.appex"
        self.host_info = {
            "CFBundleIdentifier": "org.pnp.companions.files",
            "CFBundlePackageType": "APPL",
            "LSMinimumSystemVersion": "14.0",
            "CFBundleExecutable": "Files",
            "CFBundleIconFile": "Files.icns",
            "CFBundleURLTypes": [{
                "CFBundleURLName": "org.pnp.companions.files",
                "CFBundleURLSchemes": ["opencompanion-files"],
            }],
            "CompanionClientID": "00000000-0000-4000-8000-000000000001",
            "CompanionAppGroup": self.settings["group"],
            "CompanionKeychainGroup": self.settings["keychain"],
            "CompanionPeopleAppGroup": self.people_group,
            "CompanionPeopleKeychainGroup": self.people_keychain,
            "CompanionAssetsAppGroup": self.assets,
        }
        self.widget_info = {
            "CFBundleIdentifier": "org.pnp.companions.files.widget",
            "CFBundlePackageType": "XPC!",
            "LSMinimumSystemVersion": "14.0",
            "CompanionAppGroup": self.settings["group"],
            "CompanionKeychainGroup": self.settings["keychain"],
            "CompanionAssetsAppGroup": self.assets,
            "NSExtension": {"NSExtensionPointIdentifier": "com.apple.widgetkit-extension"},
        }
        self.entitlements = {
            self.app: {
                "com.apple.security.application-groups": [
                    self.settings["group"], self.assets, self.people_group],
                "keychain-access-groups": [self.settings["keychain"], self.people_keychain],
            },
            self.widget: {
                "com.apple.security.app-sandbox": True,
                "com.apple.security.application-groups": [self.settings["group"], self.assets],
                "keychain-access-groups": [self.settings["keychain"]],
            },
        }

    def run_bundle_check(self, widget_team=None):
        for bundle, info in ((self.app, self.host_info), (self.widget, self.widget_info)):
            (bundle / "Contents").mkdir(parents=True, exist_ok=True)
            (bundle / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
        resources = self.app / "Contents/Resources"
        resources.mkdir(exist_ok=True)
        (resources / "Files.icns").write_bytes(b"synthetic-icon")

        def codesign(arguments, **_):
            self.assertEqual(arguments[0], "codesign")
            output = (plistlib.dumps(self.entitlements[pathlib.Path(arguments[-1])])
                      if "--entitlements" in arguments else b"")
            return subprocess.CompletedProcess(arguments, 0, stdout=output, stderr=b"")

        def signing_team(bundle):
            return widget_team if bundle == self.widget and widget_team else self.team

        with patch.object(check.subprocess, "run", side_effect=codesign), \
                patch.object(check, "signing_team", side_effect=signing_team), \
                patch.object(check, "verify_native", return_value=self.output / "worker"), \
                patch.object(check, "files_icon", return_value=b"synthetic-icon"), \
                contextlib.redirect_stdout(io.StringIO()):
            return check.check_bundle(self.output)

    def test_same_team_people_access_is_host_only(self):
        self.assertEqual(self.run_bundle_check(), (self.app, self.output / "worker"))

    def test_bundle_rejects_missing_foreign_or_extra_storage_groups(self):
        original = copy.deepcopy(self.entitlements)
        for entitlement in ("com.apple.security.application-groups", "keychain-access-groups"):
            for bundle in (self.app, self.widget):
                expected = original[bundle][entitlement]
                for groups in (expected[:-1], ["OTHER12345." + item.split(".", 1)[1]
                                              for item in expected],
                               expected + [expected[-1]]):
                    with self.subTest(bundle=bundle.name, entitlement=entitlement, groups=groups):
                        self.entitlements = copy.deepcopy(original)
                        self.entitlements[bundle][entitlement] = groups
                        with self.assertRaises(ValueError):
                            self.run_bundle_check()
        self.entitlements = copy.deepcopy(original)
        self.entitlements[self.widget]["com.apple.security.application-groups"].append(
            self.people_group)
        with self.assertRaises(ValueError):
            self.run_bundle_check()

    def test_bundle_rejects_people_metadata_mismatch_and_foreign_widget_signer(self):
        for key in ("CompanionPeopleAppGroup", "CompanionPeopleKeychainGroup"):
            expected = self.host_info.pop(key)
            with self.subTest(key=key, malformed="missing"), self.assertRaises(ValueError):
                self.run_bundle_check()
            self.host_info[key] = "OTHER12345." + expected.split(".", 1)[1]
            with self.subTest(key=key, malformed="foreign"), self.assertRaises(ValueError):
                self.run_bundle_check()
            self.host_info[key] = expected
        with self.assertRaises(ValueError):
            self.run_bundle_check(widget_team="OTHER12345")
        for key in ("CompanionPeopleAppGroup", "CompanionPeopleKeychainGroup"):
            self.widget_info[key] = self.host_info[key]
            with self.subTest(widget_metadata=key), self.assertRaises(ValueError):
                self.run_bundle_check()
            del self.widget_info[key]

    def test_files_configuration_and_source_metadata_match(self):
        config, host, widget = build.files_build_configuration(
            self.output, self.settings, {
                "COMPANION_BUILD_NUMBER": "7",
                "COMPANION_PEOPLE_APP_GROUP": "unapproved.shared",
                "COMPANION_PEOPLE_KEYCHAIN_GROUP": "unapproved.cache",
                "COMPANION_ASSETS_APP_GROUP": "unapproved.assets",
            })
        self.assertEqual(plistlib.loads(host.read_bytes()), self.entitlements[self.app])
        self.assertEqual(plistlib.loads(widget.read_bytes()), self.entitlements[self.widget])
        values = dict(line.split(" = ", 1) for line in config.read_text().splitlines())
        host_info = plistlib.loads((ROOT / "macos/Files/Host/Info.plist").read_bytes())
        widget_info = plistlib.loads((ROOT / "macos/Files/Widget/Info.plist").read_bytes())
        for key, setting, expected in (
            ("CompanionPeopleAppGroup", "COMPANION_PEOPLE_APP_GROUP", self.people_group),
            ("CompanionPeopleKeychainGroup", "COMPANION_PEOPLE_KEYCHAIN_GROUP",
             self.people_keychain),
        ):
            self.assertEqual(host_info[key], f"$({setting})")
            self.assertEqual(values[setting], expected)
            self.assertNotIn(key, widget_info)
        for info in (host_info, widget_info):
            self.assertEqual(info["CompanionAssetsAppGroup"], "$(COMPANION_ASSETS_APP_GROUP)")
        self.assertEqual(values["COMPANION_ASSETS_APP_GROUP"], self.assets)

    def test_assets_metadata_must_match_in_each_consumer(self):
        for info in (self.host_info, self.widget_info):
            for value in (None, self.people_group, "OTHER12345.org.pnp.companions.assets"):
                with self.subTest(value=value):
                    if value is None:
                        info.pop("CompanionAssetsAppGroup")
                    else:
                        info["CompanionAssetsAppGroup"] = value
                    with self.assertRaises(ValueError):
                        self.run_bundle_check()
                    info["CompanionAssetsAppGroup"] = self.assets

    def test_shared_configuration_preserves_single_companion_permissions(self):
        settings = dict(self.settings, group=self.people_group, keychain=self.people_keychain)
        _, host, widget = shared.build_configuration(self.output, "People", settings, {})
        expected = {
            "com.apple.security.application-groups": [self.people_group],
            "keychain-access-groups": [self.people_keychain],
        }
        self.assertEqual(plistlib.loads(host.read_bytes()), dict(expected, **{
            "com.apple.security.application-groups": [self.people_group, self.assets]}))
        self.assertEqual(plistlib.loads(widget.read_bytes()),
                         dict(expected, **{"com.apple.security.app-sandbox": True}))

    def test_synthetic_compile_discovers_host_models_but_not_other_test_entry_points(self):
        root = self.output / "source-fixture"
        sources = [
            "People/Host/FileTypeIcon.swift", "Files/Widget/FilesWidget.swift",
            "People/Shared/PeopleSnapshot.swift", "People/Shared/ProfilePhotos.swift",
            "People/Shared/SharedStore.swift",
            "People/Shared/PeopleCachePolicy.swift",
            "Files/Host/FilesPeopleCache.swift", "Files/Host/FilesPeoplePicker.swift",
            "Files/Host/FilesTypePicker.swift", "Files/Shared/FilesSnapshot.swift",
            "Shared/SnapshotStore.swift", "Files/Tests/ValidationTests.swift",
            "People/Tests/PhotoFixtures.swift", "Files/Tests/PeopleSharingTests.swift",
        ]
        excluded = ["Files/Host/FilesApp.swift", "Files/Tests/StorageReader.swift"]
        for name in sources + excluded:
            path = root / "macos" / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()
        with patch.object(check, "ROOT", root), patch.object(check, "OUTPUT", self.output), \
                patch.object(check.subprocess, "run") as run, \
                contextlib.redirect_stdout(io.StringIO()):
            check.check_synthetic()
        command = run.call_args_list[0].args[0]
        self.assertEqual({value for value in command if value.endswith(".swift")},
                         {str(root / "macos" / name) for name in sources})


if __name__ == "__main__":
    unittest.main()
