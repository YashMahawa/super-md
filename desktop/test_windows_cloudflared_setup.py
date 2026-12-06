"""The shared cloudflared installer uses a private Windows executable."""
import os
from pathlib import Path
import socket
import unittest
from unittest.mock import patch

from desktop import cloudflared_setup as setup
from desktop.mcp_server import quick_tunnel_listener


class WindowsCloudflaredSetupTest(unittest.TestCase):
    def test_official_windows_assets(self):
        with patch.object(setup.sys, "platform", "win32"):
            self.assertEqual(setup.asset_name("AMD64"), "cloudflared-windows-amd64.exe")
            self.assertEqual(setup.asset_name("i686"), "cloudflared-windows-386.exe")
            self.assertEqual(setup.binary_name(), "cloudflared.exe")

    def test_search_does_not_use_the_working_directory(self):
        root = Path.cwd()
        with patch.object(setup.sys, "platform", "win32"), patch.dict(os.environ, {
            "LOCALAPPDATA": os.fspath(root),
            "SUPERMD_CLOUDFLARED_SEARCH_PATH": os.pathsep.join((".", os.fspath(root))),
        }):
            self.assertEqual(setup.candidates(), [
                root / "cloudflared.exe",
                root / "Super MD/bin/cloudflared.exe",
            ])

    def test_quick_tunnel_reserves_the_port_before_external_connection(self):
        with quick_tunnel_listener("127.0.0.1", 0) as listener:
            host, port = listener.getsockname()
            self.assertGreater(port, 0)
            with socket.socket() as second:
                with self.assertRaises(OSError):
                    second.bind((host, port))


if __name__ == "__main__":
    unittest.main()
