"""Offline Calendar build, permission, source-selection and privacy checks."""

import contextlib
import copy
import importlib.util
import io
import json
import pathlib
import plistlib
import shutil
import struct
import subprocess
import sys
import unittest
import uuid
from unittest.mock import patch

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
from macos_app_icon import calendar_icon


def load_script(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / "scripts" / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


build = load_script("build-macos-calendar")
check = load_script("check-macos-calendar")


class CalendarBuildTests(unittest.TestCase):
    def setUp(self):
        self.output = ROOT / "target/macos-calendar-build-tests" / uuid.uuid4().hex
        self.output.mkdir(parents=True)
        self.addCleanup(shutil.rmtree, self.output)
        self.team = "EXAMPLE123"
        self.settings = {
            "identity": "A" * 40,
            "team": self.team,
            "group": f"{self.team}.org.pnp.companions.calendar.shared",
            "keychain": f"{self.team}.org.pnp.companions.calendar.cache",
        }
        self.people_group = f"{self.team}.org.pnp.companions.people.shared"
        self.people_keychain = f"{self.team}.org.pnp.companions.people.cache"
        self.app = self.output / "Calendar.app"
        self.widget = self.app / "Contents/PlugIns/CalendarWidget.appex"
        self.host_info = {
            "CFBundleIdentifier": "org.pnp.companions.calendar",
            "CFBundlePackageType": "APPL",
            "LSMinimumSystemVersion": "14.0",
            "CFBundleExecutable": "Calendar",
            "CFBundleIconFile": "Calendar.icns",
            "CFBundleURLTypes": [{
                "CFBundleURLName": "org.pnp.companions.calendar",
                "CFBundleURLSchemes": ["opencompanion-calendar"],
            }],
            "CompanionClientID": "00000000-0000-4000-8000-000000000001",
            "CompanionAppGroup": self.settings["group"],
            "CompanionKeychainGroup": self.settings["keychain"],
            "CompanionPeopleAppGroup": self.people_group,
            "CompanionPeopleKeychainGroup": self.people_keychain,
        }
        self.widget_info = {
            "CFBundleIdentifier": "org.pnp.companions.calendar.widget",
            "CFBundlePackageType": "XPC!",
            "CFBundleExecutable": "CalendarWidget",
            "LSMinimumSystemVersion": "14.0",
            "CompanionAppGroup": self.settings["group"],
            "CompanionKeychainGroup": self.settings["keychain"],
            "NSExtension": {"NSExtensionPointIdentifier": "com.apple.widgetkit-extension"},
        }
        self.entitlements = {
            self.app: {
                "com.apple.security.application-groups": [self.settings["group"], self.people_group],
                "keychain-access-groups": [self.settings["keychain"], self.people_keychain],
            },
            self.widget: {
                "com.apple.security.app-sandbox": True,
                "com.apple.security.application-groups": [self.settings["group"]],
                "keychain-access-groups": [self.settings["keychain"]],
            },
        }

    def run_bundle_check(self, widget_team=None):
        for bundle, info in ((self.app, self.host_info), (self.widget, self.widget_info)):
            (bundle / "Contents").mkdir(parents=True, exist_ok=True)
            (bundle / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
        resources = self.app / "Contents/Resources"
        resources.mkdir(exist_ok=True)
        (resources / "Calendar.icns").write_bytes(b"synthetic-icon")

        def codesign(arguments, **_):
            self.assertEqual(arguments[0], "codesign")
            output = (plistlib.dumps(self.entitlements[pathlib.Path(arguments[-1])])
                      if "--entitlements" in arguments else b"")
            return subprocess.CompletedProcess(arguments, 0, stdout=output, stderr=b"")

        with patch.object(check.subprocess, "run", side_effect=codesign), \
                patch.object(check, "signing_team", side_effect=lambda bundle:
                             widget_team if bundle == self.widget and widget_team else self.team), \
                patch.object(check, "verify_native", return_value=self.output / "worker"), \
                patch.object(check, "calendar_icon", return_value=b"synthetic-icon"), \
                contextlib.redirect_stdout(io.StringIO()):
            return check.check_bundle(self.output)

    def test_configuration_limits_people_access_to_host_without_assets(self):
        config, host, widget = build.calendar_build_configuration(
            self.output, self.settings, {
                "COMPANION_BUILD_NUMBER": "7",
                "COMPANION_PEOPLE_APP_GROUP": "unapproved.shared",
                "COMPANION_PEOPLE_KEYCHAIN_GROUP": "unapproved.cache",
            })
        self.assertEqual(plistlib.loads(host.read_bytes()), self.entitlements[self.app])
        self.assertEqual(plistlib.loads(widget.read_bytes()), self.entitlements[self.widget])
        values = dict(line.split(" = ", 1) for line in config.read_text().splitlines())
        host_info = plistlib.loads((ROOT / "macos/Calendar/Host/Info.plist").read_bytes())
        widget_info = plistlib.loads((ROOT / "macos/Calendar/Widget/Info.plist").read_bytes())
        for key, setting, expected in (
            ("CompanionPeopleAppGroup", "COMPANION_PEOPLE_APP_GROUP", self.people_group),
            ("CompanionPeopleKeychainGroup", "COMPANION_PEOPLE_KEYCHAIN_GROUP",
             self.people_keychain),
        ):
            self.assertEqual(host_info[key], f"$({setting})")
            self.assertEqual(values[setting], expected)
            self.assertNotIn(key, widget_info)
        for info in (host_info, widget_info):
            self.assertNotIn("CompanionAssetsAppGroup", info)
        project = (ROOT / "macos/calendar-project.yml").read_text()
        host_sources, widget_sources = project.split("  CalendarWidget:", 1)
        for source in check.HOST_SHARED_SOURCES:
            self.assertIn(source, host_sources)
        self.assertNotIn("People/", widget_sources)
        self.assertNotIn("PublicFileIcons", project)

    def test_bundle_rejects_excess_or_missing_permissions(self):
        self.assertEqual(self.run_bundle_check(), (self.app, self.output / "worker"))
        original = copy.deepcopy(self.entitlements)
        for bundle in (self.app, self.widget):
            for key in ("com.apple.security.application-groups", "keychain-access-groups"):
                expected = original[bundle][key]
                for groups in (expected[:-1], expected + [self.people_group],
                               ["OTHER12345." + item.split(".", 1)[1] for item in expected]):
                    with self.subTest(bundle=bundle.name, key=key, groups=groups):
                        self.entitlements = copy.deepcopy(original)
                        self.entitlements[bundle][key] = groups
                        with self.assertRaises(ValueError):
                            self.run_bundle_check()
            for key in ("com.apple.security.network.client", "com.apple.security.network.server",
                        "com.apple.security.inherit", "com.apple.security.get-task-allow"):
                self.entitlements = copy.deepcopy(original)
                self.entitlements[bundle][key] = True
                with self.subTest(bundle=bundle.name, permission=key), self.assertRaises(ValueError):
                    self.run_bundle_check()
        self.entitlements = original
        del self.entitlements[self.widget]["com.apple.security.app-sandbox"]
        with self.assertRaises(ValueError):
            self.run_bundle_check()

    def test_bundle_rejects_foreign_identity_and_unapproved_metadata(self):
        for key in ("CompanionPeopleAppGroup", "CompanionPeopleKeychainGroup"):
            expected = self.host_info.pop(key)
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.run_bundle_check()
            self.host_info[key] = "OTHER12345." + expected.split(".", 1)[1]
            with self.assertRaises(ValueError):
                self.run_bundle_check()
            self.host_info[key] = expected
            self.widget_info[key] = expected
            with self.assertRaises(ValueError):
                self.run_bundle_check()
            del self.widget_info[key]
        with self.assertRaises(ValueError):
            self.run_bundle_check(widget_team="OTHER12345")
        for info in (self.host_info, self.widget_info):
            info["CompanionAssetsAppGroup"] = f"{self.team}.org.pnp.companions.assets"
            with self.assertRaises(ValueError):
                self.run_bundle_check()
            del info["CompanionAssetsAppGroup"]
        self.host_info["CFBundleURLTypes"][0]["CFBundleURLSchemes"] = ["opencompanion-files"]
        with self.assertRaises(ValueError):
            self.run_bundle_check()

    def test_calendar_icon_preserves_approved_png_frames_and_rejects_changed_source(self):
        source = ROOT / "res/app/calendar.ico"
        original = source.read_bytes()
        frames = set()
        for index in range(struct.unpack_from("<H", original, 4)[0]):
            length, offset = struct.unpack_from("<II", original, 6 + 16 * index + 8)
            frames.add(original[offset:offset + length])
        icon = calendar_icon(source)
        self.assertEqual(icon[:4], b"icns")
        self.assertEqual(struct.unpack_from(">I", icon, 4)[0], len(icon))
        position = 8
        while position < len(icon):
            length = struct.unpack_from(">I", icon, position + 4)[0]
            self.assertIn(icon[position + 8:position + length], frames)
            position += length
        self.assertEqual(position, len(icon))
        changed = self.output / "calendar.ico"
        changed.write_bytes(original[:-1] + bytes([original[-1] ^ 1]))
        with self.assertRaises(ValueError):
            calendar_icon(changed)

    def test_synthetic_source_discovery_excludes_standalone_entry_points(self):
        root = self.output / "source-fixture"
        sources = check.HOST_SHARED_SOURCES + [
            "People/Tests/PhotoFixtures.swift",
            "Calendar/Host/CalendarModel.swift", "Calendar/Shared/CalendarSnapshot.swift",
            "Calendar/Widget/CalendarWidget.swift", "Calendar/Tests/ValidationTests.swift",
            "Calendar/Tests/Fixtures.swift", "Calendar/Tests/ModelTests.swift",
            "Calendar/Tests/RenderTests.swift", "Calendar/Tests/LayoutTests.swift",
        ]
        excluded = ["Calendar/Host/CalendarApp.swift", "Calendar/Tests/StorageReader.swift",
                    "Shared/PublicFileIcons.swift"]
        for name in sources + excluded:
            path = root / "macos" / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()
        with patch.object(check, "ROOT", root), patch.object(check, "OUTPUT", self.output), \
                patch.object(check.subprocess, "run") as run, \
                contextlib.redirect_stdout(io.StringIO()):
            check.check_synthetic(self.output / "renders")
        command = run.call_args_list[0].args[0]
        self.assertIn("-DCALENDAR_TESTS", command)
        self.assertEqual({value for value in command if value.endswith(".swift")},
                         {str(root / "macos" / name) for name in sources})
        self.assertEqual(run.call_args_list[1].kwargs["cwd"], root)
        self.assertEqual(run.call_args_list[1].args[0][-1], str(self.output / "renders"))

    def test_invalid_pipe_checks_cannot_start_owner_authentication(self):
        def reject(arguments, **kwargs):
            self.assertIn(arguments[1], ("--calendar-window", "--calendar-search", "--verify-owner"))
            if arguments[1] == "--verify-owner":
                self.assertFalse(kwargs["input"].startswith(b"OCPS01\r\n"))
            return subprocess.CompletedProcess(arguments, 1, stdout=b"", stderr=b"")
        with patch.object(check.subprocess, "run", side_effect=reject) as run, \
                contextlib.redirect_stdout(io.StringIO()):
            check.check_private_pipe(self.output / "worker", {})
        self.assertEqual(run.call_count, 9)

    def test_default_check_never_launches_live_refresh_or_storage_probe(self):
        with patch.object(sys, "argv", ["check-macos-calendar.py"]), \
                patch.object(check, "OUTPUT", self.output), \
                patch.object(check, "check_synthetic") as synthetic, \
                patch.object(check, "check_bundle", return_value=(self.app, self.output / "worker")), \
                patch.object(check, "check_private_pipe") as pipe, \
                patch.object(check, "check_storage") as storage, \
                patch.object(check.subprocess, "run") as run, \
                contextlib.redirect_stdout(io.StringIO()):
            check.main()
        synthetic.assert_called_once_with(None)
        pipe.assert_called_once()
        storage.assert_not_called()
        run.assert_not_called()
        for flag in ("--live", "--storage"):
            with patch.object(sys, "argv", ["check", "--synthetic-only", flag]), \
                    self.assertRaises(ValueError):
                check.main()

    def test_storage_reader_has_calendar_only_entitlements_and_accepts_check_count(self):
        (self.app / "Contents").mkdir(parents=True)
        (self.app / "Contents/Info.plist").write_bytes(plistlib.dumps(self.host_info))
        expected = self.entitlements[self.widget]
        def command(arguments, **_):
            if "--entitlements" in arguments and "-d" in arguments:
                output = plistlib.dumps(expected)
            elif "--check-storage" in arguments:
                output = b'{"calendar_storage":"passed"}'
            elif arguments[0].endswith("/CalendarStorageReader"):
                output = b'{"sandboxed_calendar_cache":"passed","checks":18}'
            else:
                output = b""
            return subprocess.CompletedProcess(arguments, 0, stdout=output, stderr=b"")
        with patch.object(check, "OUTPUT", self.output), \
                patch.object(check, "signing_settings", return_value=self.settings), \
                patch.object(check, "signing_team", return_value=self.team), \
                patch.object(check.subprocess, "run", side_effect=command) as run, \
                contextlib.redirect_stdout(io.StringIO()):
            check.check_storage(self.app, {})
        actual = plistlib.loads((self.output / "CalendarStorageReader.entitlements").read_bytes())
        self.assertEqual(actual, expected)
        compile_command = run.call_args_list[0].args[0]
        self.assertIn(str(ROOT / "macos/Calendar/Tests/StorageReader.swift"), compile_command)
        self.assertFalse(any("/People/" in value or value.endswith("ValidationTests.swift")
                             for value in compile_command))

    def test_live_failure_reports_only_allowlisted_stage_and_integer_codes(self):
        private = "SYNTHETIC-TOKEN person@example.invalid"
        valid = {"calendar_refresh": "failed", "stage": "graph_http", "code": 403,
                 "message": private, "data": {"event": private}}
        for report, include_diagnostic in (
            (valid, True),
            ({**valid, "stage": private}, False),
            ({**valid, "stage": ["graph_http"]}, False),
            ({**valid, "code": private}, False),
            ({**valid, "code": True}, False),
            ({**valid, "code": 2 ** 63}, False),
            ({**valid, "calendar_refresh": "passed"}, False),
            ([valid], False),
            ({**valid, "stage": private, "aadsts": 65002}, False),
        ):
            with self.subTest(report=report):
                result = subprocess.CompletedProcess(
                    [], 2, stdout=json.dumps(report).encode(), stderr=private.encode())
                output = io.StringIO()
                with patch.object(check.subprocess, "run", return_value=result) as run, \
                        contextlib.redirect_stdout(output), self.assertRaisesRegex(
                            ValueError, "^Calendar live refresh failed; private output was discarded.$"):
                    check.check_live(self.app, {})
                expected = {"calendar_live_graph_refresh": "failed"}
                if include_diagnostic:
                    expected.update(stage="graph_http", code=403)
                self.assertEqual(json.loads(output.getvalue()), expected)
                self.assertNotIn(private, output.getvalue())
                self.assertFalse(run.call_args.kwargs["check"])
        for aadsts in (65002, 10_000, 999_999_999, 9999, 1_000_000_000, -65002,
                       True, 65002.0, "65002", private, [65002], None):
            with self.subTest(aadsts=aadsts):
                report = {**valid, "stage": "native_broker", "code": -51410, "aadsts": aadsts}
                result = subprocess.CompletedProcess(
                    [], 2, stdout=json.dumps(report).encode(), stderr=private.encode())
                output = io.StringIO()
                with patch.object(check.subprocess, "run", return_value=result), \
                        contextlib.redirect_stdout(output), self.assertRaises(ValueError):
                    check.check_live(self.app, {})
                expected = {"calendar_live_graph_refresh": "failed",
                            "stage": "native_broker", "code": -51410}
                if type(aadsts) is int and 10_000 <= aadsts <= 999_999_999:
                    expected["aadsts"] = aadsts
                self.assertEqual(json.loads(output.getvalue()), expected)
                self.assertNotIn(private, output.getvalue())
        for raw in (private.encode(), b"\xffPRIVATE", b"[" * 2048, b"x" * 4097):
            result = subprocess.CompletedProcess([], 2, stdout=raw, stderr=private.encode())
            output = io.StringIO()
            with patch.object(check.subprocess, "run", return_value=result), \
                    contextlib.redirect_stdout(output), self.assertRaises(ValueError):
                check.check_live(self.app, {})
            self.assertEqual(json.loads(output.getvalue()), {"calendar_live_graph_refresh": "failed"})


if __name__ == "__main__":
    unittest.main()
