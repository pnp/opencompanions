"""Offline regression checks for macOS probe client selection."""

import contextlib
import io
import os
import pathlib
import plistlib
import re
import runpy
import shutil
import signal
import subprocess
import sys
import tempfile
import types
import unittest
from unittest import mock


ROOT = pathlib.Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "tools/macos-auth-probe"
DEFAULT = "7acd1687-fdfb-43f1-814d-f3e8bb8d604a"
OVERRIDE = "12345678-9ABC-4DEF-8123-456789ABCDEF"
CASES = [(None, DEFAULT), (OVERRIDE, OVERRIDE), ("invalid", None), ("", None)]


class ClientSelected(BaseException):
    pass


class ProbeConfiguration(unittest.TestCase):
    def test_swift_bundle_configuration(self):
        source = (ROOT / "scripts/build-macos-auth-probe.sh").read_text()
        code = re.search(r"python3 - [^\n]+\n(.*?)\nPY", source, re.DOTALL).group(1)
        for override, expected in CASES:
            with self.subTest(override=override), tempfile.TemporaryDirectory() as folder:
                info = pathlib.Path(folder) / "Info.plist"
                shutil.copyfile(PACKAGE / "Info.plist", info)
                environment = os.environ.copy()
                environment.pop("OPENCOMPANION_AUTH_CLIENT_ID", None)
                if override is not None:
                    environment["OPENCOMPANION_AUTH_CLIENT_ID"] = override
                result = subprocess.run(
                    [sys.executable, "-c", code, str(info)],
                    env=environment,
                    capture_output=True,
                    check=False,
                )
                if expected is None:
                    self.assertNotEqual(result.returncode, 0)
                else:
                    self.assertEqual(result.returncode, 0)
                    self.assertEqual(plistlib.loads(info.read_bytes())["ProbeClientID"], expected)

    def test_python_probe_configuration(self):
        probe = runpy.run_path(str(PACKAGE / "probe_broker.py"))
        for override, expected in CASES:
            with (
                self.subTest(override=override),
                mock.patch.dict(os.environ),
                mock.patch.object(sys, "platform", "darwin"),
                mock.patch.object(sys, "argv", ["probe_broker.py"]),
                mock.patch.object(signal, "SIGALRM", 0, create=True),
                mock.patch.object(signal, "alarm", create=True),
                mock.patch.object(signal, "signal"),
                mock.patch("logging.disable"),
                contextlib.redirect_stdout(io.StringIO()),
            ):
                os.environ.pop("OPENCOMPANION_AUTH_CLIENT_ID", None)
                if override is not None:
                    os.environ["OPENCOMPANION_AUTH_CLIENT_ID"] = override
                select = mock.Mock(side_effect=ClientSelected)
                modules = {
                    "truststore": types.SimpleNamespace(inject_into_ssl=lambda: None),
                    "msal": types.SimpleNamespace(PublicClientApplication=select, TokenCache=dict),
                    "requests": types.SimpleNamespace(),
                }
                with mock.patch.dict(sys.modules, modules):
                    if expected is None:
                        self.assertEqual(probe["main"](), 2)
                        select.assert_not_called()
                    else:
                        with self.assertRaises(ClientSelected):
                            probe["main"]()
                        self.assertEqual(select.call_args.args[0], expected)


if __name__ == "__main__":
    unittest.main()
