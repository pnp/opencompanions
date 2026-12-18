import importlib.util
import pathlib
import types
import unittest
from unittest.mock import Mock, patch

path = pathlib.Path(__file__).with_name("probe_broker.py")
spec = importlib.util.spec_from_file_location("probe_broker", path)
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)


class BrokerProbeTests(unittest.TestCase):
    def test_error_output_excludes_identity_and_credentials(self):
        result = probe.safe_error({
            "error": "broker_error",
            "error_description": "AADSTS50011 person@example.invalid secret-token",
            "access_token": "secret-token",
            "_broker_error_code": 123,
        })
        self.assertEqual(result, {
            "error": "broker_error", "aadsts": ["AADSTS50011"], "broker_error_code": 123,
        })

    def test_unexpected_error_shape_fails_closed(self):
        self.assertEqual(probe.safe_error({"error": {"access_token": "secret"}}), {"error": "other"})

    def test_ui_fallback_is_refused(self):
        for surface in ("broker", "browser"):
            with self.assertRaises(probe.UIProhibited):
                probe.refuse_ui(ui=surface)

    def test_native_runtime_honors_callback_and_reports_errors_without_secrets(self):
        error = Mock()
        error.get_context.return_value = "AADSTS50011 person@example.invalid secret-token"
        error.get_error_code.return_value = -51411
        result = Mock()
        result.get_error.return_value = error
        parameters = Mock()
        runtime = types.ModuleType("pymsalruntime")
        runtime.register_logging_callback = Mock(return_value=object())
        runtime.MSALRuntimeAuthParameters = Mock(return_value=parameters)
        runtime.signin_silently = Mock(
            side_effect=lambda _parameters, _correlation, callback: callback(result)
        )
        msal = types.ModuleType("msal")
        msal.__version__ = "test"
        sku = types.ModuleType("msal.sku")
        sku.SKU = "test"
        reports = []
        with patch.dict("sys.modules", {"pymsalruntime": runtime, "msal": msal, "msal.sku": sku}):
            output = probe.native_runtime_result(
                "test-client",
                lambda stage, **fields: reports.append((stage, fields)),
                "https://example.invalid/callback",
            )
        self.assertIsNone(output)
        parameters.set_redirect_uri.assert_called_once_with("https://example.invalid/callback")
        runtime.signin_silently.assert_called_once()
        self.assertEqual(reports[0][1]["aadsts"], ["AADSTS50011"])
        self.assertNotIn("person@example.invalid", str(reports))
        self.assertNotIn("secret-token", str(reports))


if __name__ == "__main__":
    unittest.main()
