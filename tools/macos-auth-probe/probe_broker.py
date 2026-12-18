#!/usr/bin/env python3
"""Headless diagnostic using Microsoft's supported Python-to-native broker path."""

import json
import logging
import os
import pathlib
import plistlib
import re
import signal
import sys
import threading
import time
import uuid


class UIProhibited(Exception):
    pass


def refuse_ui(**_):
    raise UIProhibited()


def safe_error(result):
    output = {}
    allowed = {
        "broker_error",
        "invalid_client",
        "invalid_grant",
        "invalid_scope",
        "interaction_required",
        "consent_required",
        "unauthorized_client",
        "access_denied",
    }
    value = result.get("error")
    output["error"] = value if isinstance(value, str) and value in allowed else "other"
    text = result.get("error_description", "")
    if isinstance(text, str):
        codes = sorted(set(re.findall(r"\bAADSTS[0-9]{5,9}\b", text)))
        if codes:
            output["aadsts"] = codes
    for key in ("_broker_error_code", "_broker_tag"):
        value = result.get(key)
        if isinstance(value, int):
            output[key.removeprefix("_")] = value
    return output


def graph_get(session, path, token):
    with session.get(
        "https://graph.microsoft.com" + path,
        headers={"Authorization": "Bearer " + token, "Accept": "application/json"},
        timeout=(10, 15),
        allow_redirects=False,
        stream=True,
    ) as response:
        body = bytearray()
        for chunk in response.iter_content(chunk_size=4096):
            if len(body) + len(chunk) > 65_536:
                return {"failure": {"error": "response_too_large"}}
            body.extend(chunk)
        if response.status_code != 200:
            fields = {"http_status": response.status_code}
            codes = sorted(set(re.findall(rb"\bAADSTS[0-9]{5,9}\b", body)))
            if codes:
                fields["aadsts"] = [code.decode("ascii") for code in codes]
            return {"failure": fields}
        return {"body": json.loads(body)}


def native_runtime_result(client, report, redirect, scopes=None):
    """Test a registered shared callback through the runtime's public API."""
    import pymsalruntime
    from msal import __version__
    from msal.sku import SKU

    codes = set()
    lock = threading.Lock()
    complete = threading.Event()
    results = []

    def capture_codes(message, _level):
        with lock:
            codes.update(re.findall(r"\bAADSTS[0-9]{5,9}\b", message))

    def completed(result):
        results.append(result)
        complete.set()

    log_handle = pymsalruntime.register_logging_callback(capture_codes)
    parameters = pymsalruntime.MSALRuntimeAuthParameters(
        client, "https://login.microsoftonline.com/organizations"
    )
    parameters.set_redirect_uri(redirect)
    parameters.set_requested_scopes(scopes or ["https://graph.microsoft.com/.default"])
    parameters.set_additional_parameter("msal_client_sku", SKU)
    parameters.set_additional_parameter("msal_client_ver", __version__)
    operation = pymsalruntime.signin_silently(parameters, str(uuid.uuid4()), completed)
    if not complete.wait(40):
        operation.cancel_async_operation()
        raise TimeoutError()
    result = results[0]
    error = result.get_error()
    if error:
        with lock:
            codes.update(re.findall(r"\bAADSTS[0-9]{5,9}\b", error.get_context()))
            observed_codes = sorted(codes)
        report(
            "native_runtime_acquisition_failed",
            aadsts=observed_codes,
            broker_error_code=error.get_error_code(),
            diagnostic_terms=[
                word for word in ("redirect", "scope", "authority", "client", "parameter", "unsupported")
                if word in error.get_context().lower()
            ],
        )
        return None
    account = result.get_account()
    if account is None:
        report("native_runtime_missing_account")
        return None
    return {
        "access_token": result.get_access_token(),
        "token_type": "pop" if result.is_pop_authorization() else "bearer",
        "expires_in": result.get_access_token_expiry_time() - int(time.time()),
        "token_source": "native_runtime",
        "id_token_claims": {"tid": account.get_realm(), "oid": account.get_local_account_id()},
    }


def main():
    started = time.monotonic()

    def report(stage, **fields):
        print(
            json.dumps(
                dict(stage=stage, elapsed_ms=int((time.monotonic() - started) * 1000), **fields),
                sort_keys=True,
            ),
            flush=True,
        )

    def expired(_signum, _frame):
        raise TimeoutError()

    if sys.platform != "darwin":
        report("unsupported_platform")
        return 2
    arguments = sys.argv[1:]
    people_scopes = "--people-scopes" in arguments
    arguments = [argument for argument in arguments if argument != "--people-scopes"]
    native_runtime = arguments in (
        ["--native-runtime"], ["--native-runtime-default"], ["--native-runtime-wam"],
        ["--native-runtime-oob"]
    )
    if arguments and not native_runtime:
        report("invalid_arguments")
        return 2
    signal.signal(signal.SIGALRM, expired)
    signal.alarm(60)
    logging.disable(logging.CRITICAL)
    try:
        import truststore

        # Use the platform trust store; do not disable certificate verification.
        truststore.inject_into_ssl()
        import msal
        import requests

        root = pathlib.Path(__file__).resolve().parents[2]
        info = plistlib.loads((root / "tools/macos-auth-probe/Info.plist").read_bytes())
        client = os.environ.get("OPENCOMPANION_AUTH_CLIENT_ID", info["ProbeClientID"])
        if str(uuid.UUID(client)) != client.lower():
            report("invalid_client_configuration")
            return 2
        scopes = (
            ["https://graph.microsoft.com/User.Read", "https://graph.microsoft.com/People.Read"]
            if people_scopes else ["https://graph.microsoft.com/.default"]
        )
        if native_runtime:
            shared_callback = arguments == ["--native-runtime"]
            if arguments == ["--native-runtime-oob"]:
                report("native_runtime_legacy_callback")
                redirect = "urn:ietf:wg:oauth:2.0:oob"
            elif arguments == ["--native-runtime-wam"]:
                report("native_runtime_windows_callback")
                redirect = "ms-appx-web://Microsoft.AAD.BrokerPlugin/" + client
            else:
                report("native_runtime_shared_callback" if shared_callback else "native_runtime_control")
                redirect = (
                    "https://login.microsoftonline.com/common/oauth2/nativeclient"
                    if shared_callback else "msauth.com.msauth.unsignedapp://auth"
                )
            result = native_runtime_result(client, report, redirect, scopes)
            if result is None:
                return 2
        else:
            app = msal.PublicClientApplication(
                client,
                authority="https://login.microsoftonline.com/organizations",
                enable_broker_on_mac=True,
                token_cache=msal.TokenCache(),
                timeout=15,
                enable_pii_log=False,
            )
            report("python_msal_initialized")
            import pymsalruntime

            broker_codes = set()
            broker_codes_lock = threading.Lock()

            def capture_codes(message, _level):
                with broker_codes_lock:
                    broker_codes.update(re.findall(r"\bAADSTS[0-9]{5,9}\b", message))

            callback_handle = pymsalruntime.register_logging_callback(capture_codes)
            # In pinned MSAL 1.39.0, prompt="none" uses native signin_silently.
            # The callback rejects every UI/browser fallback before it is launched.
            result = app.acquire_token_interactive(
                scopes,
                parent_window_handle=msal.PublicClientApplication.CONSOLE_WINDOW_HANDLE,
                prompt="none",
                on_before_launching_ui=refuse_ui,
            )
        if "access_token" not in result:
            report("native_broker_acquisition_failed", **safe_error(result))
            return 2
        if result.get("token_source") != ("native_runtime" if native_runtime else "broker"):
            report("broker_route_not_proven")
            return 2
        claims = result.get("id_token_claims", {})
        tenant = claims.get("tid")
        owner = claims.get("oid")
        if (
            not tenant
            or not owner
            or not uuid.UUID(tenant).int
            or not uuid.UUID(owner).int
            or result.get("token_type", "").lower() != "bearer"
            or result.get("expires_in", 0) <= 0
        ):
            report("invalid_token_or_owner")
            return 2
        token = result["access_token"]
        report("native_broker_token_acquired")
        with requests.Session() as session:
            me = graph_get(session, "/v1.0/me?$select=id", token)
            if "failure" in me:
                report("graph_owner_failed", **me["failure"])
                return 3
            if me["body"].get("id", "").lower() != owner.lower():
                report("graph_owner_mismatch")
                return 3
            report("graph_owner_verified")
            people = graph_get(
                session, "/v1.0/me/people?$top=3&$select=id,displayName", token
            )
            if "failure" in people:
                report("graph_people_failed", **people["failure"])
                return 3
            records = people["body"].get("value")
            if (
                not isinstance(records, list)
                or len(records) > 3
                or not all(
                    isinstance(person, dict)
                    and isinstance(person.get("id"), str)
                    and isinstance(person.get("displayName"), str)
                    for person in records
                )
            ):
                report("invalid_people_response")
                return 3
            report("graph_people_read", count=len(records))
        return 0
    except UIProhibited:
        report("ui_or_browser_fallback_refused")
        return 2
    except TimeoutError:
        report("deadline_exceeded")
        return 2
    except Exception as error:
        # Exception messages can carry tokens or account identifiers.
        if type(error).__module__ == "msal.broker" and type(error).__name__ == "RedirectUriError":
            with broker_codes_lock:
                codes = sorted(broker_codes)
            report("broker_redirect_registration_required", aadsts=codes)
            return 2
        report(
            "probe_failed",
            exception_type=type(error).__name__,
            **safe_error({"error_description": str(error)}),
        )
        return 2
    finally:
        signal.alarm(0)


if __name__ == "__main__":
    raise SystemExit(main())
