#!/usr/bin/env python3
"""Verify private persona IPC; opt-in live checks print only statuses and counts."""

import argparse
import hashlib
import json
import os
import pathlib
import plistlib
import re
import selectors
import struct
import subprocess
import time
import uuid

ROOT = pathlib.Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--live", action="store_true")
parser.add_argument("--people-only", action="store_true", help="Limit the live probe to the People refresh.")
parser.add_argument("--self-test", action="store_true", help="Check diagnostic sanitization without live authentication.")
parser.add_argument("--preview", type=pathlib.Path,
                    help="Probe the exact worker and client configuration in this signed preview.")
args = parser.parse_args()
native = ROOT / "target/macos-auth-native"
client = None
if args.preview:
    app = args.preview.resolve() / "People.app"
    subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)], check=True)
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    native = app.parent / "auth"
    name = info["CompanionWorkerName"]
    client = info["CompanionClientID"]
else:
    name = (native / "latest-probe").read_text().strip()
assert re.fullmatch(r"mac-auth-[a-f0-9]{12}", name)
worker = native / name
if args.preview:
    for path, key in [(worker, "CompanionWorkerSHA256"), (native / "libmsalruntime.dylib", "CompanionSDK_SHA256")]:
        assert not path.is_symlink() and path.is_file()
        assert hashlib.sha256(path.read_bytes()).hexdigest() == info[key]
MAGIC = b"OCPS01\r\n"
SAFE_STAGES = {
    "native_broker", "native_callback_deadline", "persona_owner_mismatch",
    "graph_owner_mismatch", "graph_owner_response", "graph_http", "http_transport",
    "http_response_too_large", "people_response", "credential_expired",
}


def safe_diagnostic(line):
    if len(line) > 512:
        return None
    try:
        value = json.loads(line)
    except (ValueError, UnicodeError):
        return None
    if not isinstance(value, dict) or not isinstance(value.get("stage"), str) or value["stage"] not in SAFE_STAGES:
        return None
    code = value.get("code", 0)
    if type(code) is not int or not -(2 ** 63) <= code < 2 ** 63:
        return None
    return {"stage": value["stage"], "code": code}

if args.self_test:
    assert safe_diagnostic(b'{"stage":"graph_http","code":503,"token":"private-fixture"}') == {"stage": "graph_http", "code": 503}
    for line in (
        b'{"stage":["native_broker"],"code":1}', b'{"stage":"unknown","code":1}',
        b'{"stage":"graph_http","code":true}', b'{"stage":"graph_http","code":"private-fixture"}',
        b'{"stage":"graph_http","code":9223372036854775808}', b"private-fixture",
        b"x" * 513, b"[]",
    ):
        assert safe_diagnostic(line) is None
    print('{"safe_diagnostic_checks":"passed","checks":9}')
    raise SystemExit(0)


def request(mode, payload=None):
    env = {key: value for key, value in os.environ.items()
           if not key.startswith("DYLD_") and (client is None or not key.startswith("OPENCOMPANION_"))}
    if client:
        env["OPENCOMPANION_AUTH_CLIENT_ID"] = client
    process = subprocess.Popen(
        [str(worker), mode], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE, env=env,
    )
    try:
        body = b"" if payload is None else json.dumps(payload).encode()
        process.stdin.write(MAGIC + (struct.pack("<I", len(body)) + body if payload is not None else b""))
        process.stdin.flush()
        data = bytearray()
        line = bytearray()
        oversized_line = False
        diagnostic = None
        deadline = time.monotonic() + 45
        with selectors.DefaultSelector() as selector:
            selector.register(process.stdout, selectors.EVENT_READ, "output")
            selector.register(process.stderr, selectors.EVENT_READ, "error")
            while selector.get_map():
                remaining = deadline - time.monotonic()
                events = selector.select(max(0, remaining))
                if remaining <= 0 or not events:
                    raise AssertionError("Native persona check timed out.")
                for key, _ in events:
                    chunk = os.read(key.fileobj.fileno(), 4096)
                    if not chunk:
                        if key.data == "error" and not oversized_line:
                            diagnostic = safe_diagnostic(line) or diagnostic
                        selector.unregister(key.fileobj)
                    elif key.data == "output":
                        data.extend(chunk)
                        assert len(data) <= 262_156, "Oversized private frame."
                    else:
                        for byte in chunk:
                            if byte == 10:
                                if not oversized_line:
                                    diagnostic = safe_diagnostic(line) or diagnostic
                                line.clear()
                                oversized_line = False
                            elif not oversized_line:
                                if len(line) == 512:
                                    line.clear()
                                    oversized_line = True
                                else:
                                    line.append(byte)
        code = process.wait(timeout=5)
        if code:
            assert not data, "Worker failed after emitting a response."
            if diagnostic is not None:
                print(json.dumps({"section": mode, "exit_code": code, **diagnostic}), flush=True)
            return None, code
        assert len(data) >= 12 and data[:8] == MAGIC
        assert struct.unpack("<I", data[8:12])[0] == len(data) - 12
        value = json.loads(data[12:])
        assert "access_token" not in value and "token" not in value
        return value, 0
    finally:
        process.stdin.close()
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)
        process.stdout.close()
        process.stderr.close()


for mode in ("--organization", "--files"):
    value, code = request(mode, {"address": "invalid"})
    assert code == 2 and value is None
print('{"invalid_persona_requests":"rejected"}')

if args.live:
    snapshot, code = request("--snapshot")
    assert code == 0, "Live People acquisition failed."
    print(json.dumps({"section": "people", "status": "ready", "people_count": len(snapshot["people"])}), flush=True)
    if args.people_only:
        raise SystemExit(0)
    person = next(p for p in snapshot["people"] if p["email"])
    payload = {
        "tenant": snapshot["tenant"], "owner": snapshot["owner"],
        "personID": person["id"], "address": person["email"],
    }
    for mode in ("organization", "files"):
        value, code = request("--" + mode, payload)
        assert code == 0, f"{mode}: native authentication or ownership check failed (exit {code})."
        assert value["tenant"].lower() == payload["tenant"].lower()
        assert value["owner"].lower() == payload["owner"].lower()
        assert value["personID"] == payload["personID"] and value["address"] == payload["address"]
        report = {"section": mode, "status": value["status"]}
        if mode == "organization" and value["status"] == "ready":
            org = value["organization"]
            report.update(manager_status=org["managerStatus"], manager_count=int(org["manager"] is not None),
                          reports_status=org["reportsStatus"], reports_count=len(org["reports"]))
        elif mode == "files" and value["status"] == "ready":
            report.update(file_count=len(value["files"]["items"]))
        print(json.dumps(report), flush=True)
        assert value["status"] == "ready", f"{mode}: live data unavailable; see status."
        if mode == "organization" and value["organization"]["manager"] is not None:
            manager = value["organization"]["manager"]
            uuid.UUID(manager["id"])
            related = dict(payload, personID=manager["id"], address=manager["email"],
                           directoryID=manager["id"])
            parent, code = request("--organization", related)
            assert code == 0 and parent["status"] == "ready", "Directory navigation failed."
            assert parent["owner"].lower() == payload["owner"].lower()
            assert parent["tenant"].lower() == payload["tenant"].lower()
            assert parent["personID"] == manager["id"]
            print('{"directory_navigation":"passed"}', flush=True)
