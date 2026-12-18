#!/usr/bin/env python3
"""Submit a signed .pkg with a local Keychain profile, resume waiting, then staple and assess it."""

import argparse
import json
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import uuid

from macos_package_support import BUILD, digest, write_receipt


def wait_duration(value):
    match = re.fullmatch(r"([1-9][0-9]*)([smh]?)", value)
    if not match:
        raise ValueError("Use a bounded duration such as 15m.")
    seconds = int(match.group(1)) * {"": 1, "s": 1, "m": 60, "h": 3600}[match.group(2)]
    if seconds > 3600:
        raise ValueError("Wait at most one hour per invocation; rerun to resume.")
    return value


def wait_seconds(value):
    unit = value[-1] if value[-1].isalpha() else ""
    number = value[:-1] if unit else value
    return int(number) * {"": 1, "s": 1, "m": 60, "h": 3600}[unit]


def next_action(receipt, sha256):
    if receipt is None:
        return "submit"
    if sha256 not in (receipt.get("submitted_sha256"), receipt.get("stapled_sha256")):
        raise ValueError("Package bytes changed since submission. Use a new package filename.")
    uuid.UUID(receipt["submission_id"])
    if receipt.get("status") == "Accepted":
        return "verify" if receipt.get("stapled_sha256") == sha256 else "staple"
    if receipt.get("status") == "Invalid":
        raise ValueError("Apple rejected this package. Fix it and create a new package; it will not be resubmitted automatically.")
    return "wait"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=pathlib.Path)
    parser.add_argument("--profile", default=os.environ.get("OPENCOMPANION_NOTARY_PROFILE"),
                        help="Stored notarytool Keychain profile name. Never pass a password or API key.")
    parser.add_argument("--timeout", type=wait_duration, default="15m", help="Apple wait limit, at most 1h; a timeout keeps the receipt for resumption.")
    args = parser.parse_args()
    if not args.profile:
        parser.error("Provide --profile or OPENCOMPANION_NOTARY_PROFILE with your stored Keychain profile name.")
    package = args.package.expanduser().resolve()
    if not package.is_file() or package.suffix != ".pkg":
        parser.error("Provide an existing signed .pkg.")
    receipt_path = package.with_suffix(".notary.json")
    if receipt_path.is_symlink():
        parser.error("Refusing a symlinked notarization receipt.")
    receipt = json.loads(receipt_path.read_text()) if receipt_path.exists() else None
    action = next_action(receipt, digest(package))
    BUILD.mkdir(parents=True, exist_ok=True)
    log_path = BUILD / "notarization.log"
    if log_path.is_symlink():
        parser.error("Refusing a symlinked notarization log.")
    log_path.touch(mode=0o600, exist_ok=True)
    log_path.chmod(0o600)

    def save():
        write_receipt(receipt_path, receipt)

    with log_path.open("w") as log:
        def run(arguments, required=True):
            timeout = wait_seconds(args.timeout) + 60 if arguments[1:3] == ["notarytool", "wait"] else 600
            result = subprocess.run(arguments, capture_output=True, text=True, timeout=timeout)
            log.write(result.stdout + result.stderr)
            log.flush()
            if required and result.returncode:
                raise RuntimeError(f"{pathlib.Path(arguments[0]).name} failed. See local log: {log_path}")
            return result

        run(["pkgutil", "--check-signature", str(package)])
        if action == "submit":
            result = run(["xcrun", "notarytool", "submit", str(package), "--keychain-profile",
                          args.profile, "--output-format", "json"])
            submission = json.loads(result.stdout)
            submission_id = str(uuid.UUID(submission["id"]))
            receipt = {"package": package.name, "submission_id": submission_id,
                       "submitted_sha256": digest(package), "status": "In Progress"}
            save()
            action = "wait"
            print(f"Apple submission recorded: {submission_id}", flush=True)
        if action == "wait":
            result = run(["xcrun", "notarytool", "wait", receipt["submission_id"],
                          "--keychain-profile", args.profile, "--output-format", "json",
                          "--timeout", args.timeout], required=False)
            try:
                status = json.loads(result.stdout).get("status")
            except json.JSONDecodeError:
                status = None
            if status in ("Accepted", "Invalid", "In Progress"):
                receipt["status"] = status
                save()
            if status != "Accepted":
                if status == "Invalid":
                    report = BUILD / ("notary-" + receipt["submission_id"] + ".json")
                    run(["xcrun", "notarytool", "log", receipt["submission_id"],
                         "--keychain-profile", args.profile, str(report)], required=False)
                    if report.exists():
                        report.chmod(0o600)
                    raise RuntimeError(f"Apple rejected the package. Inspect the local report: {report}")
                raise RuntimeError(f"Notarization is not confirmed. The receipt is saved; rerun to resume. Log: {log_path}")
            action = "staple"
        if action == "staple":
            with tempfile.TemporaryDirectory(prefix=".notary-", dir=package.parent) as temporary:
                staged = pathlib.Path(temporary) / package.name
                shutil.copy2(package, staged)
                run(["xcrun", "stapler", "staple", str(staged)])
                # Record both recoverable hashes before replacing the submitted bytes.
                receipt["stapled_sha256"] = digest(staged)
                save()
                staged.replace(package)
        run(["xcrun", "stapler", "validate", str(package)])
        run(["spctl", "--assess", "--type", "install", "--verbose=2", str(package)])
        receipt["gatekeeper_assessment"] = "passed"
        save()
    print(json.dumps({"package": str(package), "status": "Accepted", "stapled": True,
                      "gatekeeper_assessment": "passed", "installed": False}, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, RuntimeError, OSError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error))
