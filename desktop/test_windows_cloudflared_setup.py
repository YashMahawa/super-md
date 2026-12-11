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

    @unittest.skipIf(os.name == "nt", "POSIX search path and modes")
    def test_posix_search_skips_relative_and_untrusted_binaries(self):
        import tempfile
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            shared = root / "shared"
            shared.mkdir()
            (shared / "cloudflared").write_text("#!/bin/sh\n")
            (shared / "cloudflared").chmod(0o777)
            linked = root / "linked"
            linked.mkdir()
            (linked / "cloudflared").symlink_to("/bin/true")
            with patch.object(setup.sys, "platform", "linux"), patch.dict(os.environ, {
                "HOME": folder, "XDG_DATA_HOME": folder,
                "SUPERMD_CLOUDFLARED_SEARCH_PATH": os.pathsep.join((".", "bin", os.fspath(shared), os.fspath(linked))),
            }):
                self.assertNotIn(Path("cloudflared"), setup.candidates())
                self.assertNotIn(Path("bin/cloudflared"), setup.candidates())
                self.assertIsNone(setup.find())
                good = root / "good"
                good.mkdir()
                (good / "cloudflared").write_text("#!/bin/sh\n")
                (good / "cloudflared").chmod(0o755)
                os.environ["SUPERMD_CLOUDFLARED_SEARCH_PATH"] = os.pathsep.join((os.fspath(shared), os.fspath(good)))
                self.assertEqual(setup.find(), good / "cloudflared")

    def test_quick_tunnel_reserves_the_port_before_external_connection(self):
        with quick_tunnel_listener("127.0.0.1", 0) as listener:
            host, port = listener.getsockname()
            self.assertGreater(port, 0)
            with socket.socket() as second:
                with self.assertRaises(OSError):
                    second.bind((host, port))


if __name__ == "__main__":
    unittest.main()
