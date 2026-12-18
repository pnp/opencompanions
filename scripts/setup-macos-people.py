#!/usr/bin/env python3
"""Check Mac prerequisites and prepare the pinned build-only native SDK environment."""

import argparse
import json
import pathlib
import platform
import re
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Report prerequisites without installing anything.")
    args = parser.parse_args()
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        raise SystemExit("Use an Apple Silicon Mac and an arm64 terminal/Python. Intel builds are not supported.")
    if sys.version_info < (3, 9):
        raise SystemExit("Python 3.9 or newer is required for build tooling.")
    missing = [tool for tool in ("cargo", "rustc", "xcodegen", "xcrun", "xcodebuild")
               if shutil.which(tool) is None]
    if missing:
        raise SystemExit("Missing build tools: " + ", ".join(missing) + ". See docs/macos-quickstart.md.")
    xcode = subprocess.run(["xcodebuild", "-version"], capture_output=True, text=True)
    if xcode.returncode:
        raise SystemExit("Select a full Xcode installation and complete its first launch/license setup.")
    print(xcode.stdout.strip())
    identities = subprocess.run(
        ["security", "find-identity", "-v", "-p", "codesigning"],
        capture_output=True, text=True, check=True,
    )
    count = len(re.findall(r'\) [0-9A-Fa-f]{40} "Developer ID Application:', identities.stdout))
    print(f"Developer ID Application identities: {count}")
    print("Company Portal: " + ("installed" if pathlib.Path("/Applications/Company Portal.app").exists()
                                  else "not found (needed for live SSO, not synthetic previews)"))
    if count == 0:
        raise SystemExit("A signed live widget build needs Developer ID Application. UI-only previews need no certificate; see the quickstart.")

    requirements = ROOT / "tools/macos-auth-probe/requirements-broker.txt"
    pins = {}
    for line in requirements.read_text().splitlines():
        match = re.fullmatch(r"([A-Za-z0-9_-]+)(?:\[[^]]+\])?==([A-Za-z0-9._+-]+)", line.strip())
        if not match:
            raise SystemExit("Expected exact SDK dependency pins.")
        pins[match.group(1)] = match.group(2)
    environment = ROOT / "target/macos-auth-probe/python"
    python = environment / "bin/python"
    check_code = (
        "import importlib.metadata,json,sys; "
        "print(json.dumps({name:importlib.metadata.version(name) for name in sys.argv[1:]}))"
    )
    ready = False
    if python.is_file():
        result = subprocess.run([str(python), "-c", check_code, *pins], capture_output=True, text=True)
        ready = result.returncode == 0 and json.loads(result.stdout) == pins
    print("Pinned native SDK environment: " + ("ready" if ready else "needs setup"))
    if args.check:
        return 0 if ready else 1
    if not ready:
        if not python.is_file():
            sdk_python = sys.executable if sys.version_info[:2] == (3, 11) else shutil.which("python3.11")
            if not sdk_python:
                raise SystemExit("Install Python 3.11 for the pinned native SDK wheel (for example: brew install python@3.11).")
            subprocess.run([sdk_python, "-m", "venv", str(environment)], check=True)
        subprocess.run(
            [str(python), "-m", "pip", "install", "--disable-pip-version-check", "--quiet",
             "-r", str(requirements)], check=True,
        )
        result = subprocess.run([str(python), "-c", check_code, *pins], capture_output=True, text=True, check=True)
        if json.loads(result.stdout) != pins:
            raise SystemExit("SDK dependency versions do not match the pins.")
    print("Ready. Run: python3 scripts/build-macos-people.py")
    print("No account, certificate, tenant or system setting was changed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
