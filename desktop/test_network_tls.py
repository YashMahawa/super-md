"""TLS trust-store regression coverage for packaged Python builds."""
import os
import ssl
import importlib.util
import unittest
import json
import subprocess
import sys
import tempfile
from pathlib import Path
from unittest.mock import patch

from types import SimpleNamespace
import network_tls


# The frozen Qt app bundles certifi and cannot rely on system CA paths; the
# Linux packages' agent runtime has no certifi and uses the system roots.
BUNDLED_ROOTS = unittest.skipUnless(importlib.util.find_spec("certifi"), "certifi is not installed")


class NetworkTlsTests(unittest.TestCase):

    @BUNDLED_ROOTS
    def test_bundled_roots_work_without_compiled_system_ca_paths(self):
        with patch.dict(os.environ, {
            "SSL_CERT_FILE": os.path.join(os.path.abspath(os.sep), "no-system-ca-file"),
            "SSL_CERT_DIR": os.path.join(os.path.abspath(os.sep), "no-system-ca-dir"),
        }):
            context = network_tls.client_context()
        self.assertGreater(len(context.get_ca_certs()), 0)
        self.assertTrue(any(entry.get("issuer") for entry in context.get_ca_certs()))
        self.assertTrue(context.check_hostname)
        self.assertEqual(context.verify_mode, ssl.CERT_REQUIRED)

    def test_system_or_custom_context_is_augmented_not_replaced(self):
        class ExistingTrustContext:
            check_hostname = True
            verify_mode = ssl.CERT_REQUIRED

            def __init__(self):
                self.loaded = []

            def load_verify_locations(self, **kwargs):
                self.loaded.append(kwargs)

        existing = ExistingTrustContext()
        # certifi's bundle is added when installed (stubbed: the packaged runtime has none).
        bundle = SimpleNamespace(where=lambda: "/certifi/cacert.pem")
        with patch("network_tls.ssl.create_default_context", return_value=existing) as create, \
                patch("network_tls.certifi", bundle):
            context = network_tls.client_context()
        create.assert_called_once_with(purpose=ssl.Purpose.SERVER_AUTH)
        self.assertIs(context, existing)
        self.assertEqual(existing.loaded, [{"cafile": "/certifi/cacert.pem"}])
        self.assertTrue(context.check_hostname)
        self.assertEqual(context.verify_mode, ssl.CERT_REQUIRED)

    def test_without_certifi_the_platform_roots_still_verify(self):
        # The Linux packages' agent runtime has no certifi (agent-requirements.lock).
        with patch("network_tls.certifi", None):
            context = network_tls.client_context()
        self.assertTrue(context.check_hostname)
        self.assertEqual(context.verify_mode, ssl.CERT_REQUIRED)


if __name__ == "__main__":
    unittest.main()
