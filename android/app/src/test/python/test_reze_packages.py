"""Checks for the Android on-demand Python package installer.

    python3 -m unittest discover -s android/app/src/test/python
"""
import hashlib
import io
import os
import shutil
import sys
import tempfile
import unittest
import unittest.mock
import urllib.error
import zipfile

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "..", "main", "python"))
import reze_packages  # noqa: E402
import reze_wheel_hashes  # noqa: E402


def wheel(entries, links=()):
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        for name, body in entries.items():
            archive.writestr(name, body)
        for name in links:
            info = zipfile.ZipInfo(name)
            info.external_attr = 0o120777 << 16
            archive.writestr(info, "/etc")
    return buffer.getvalue()


GOOD = {"demo/__init__.py": "x = 1\n", "demo-1.0.dist-info/METADATA": "Name: demo\nVersion: 1.0\n"}


class Installer(unittest.TestCase):
    def setUp(self):
        self.home = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.home)
        self.site = os.path.join(self.home, "site")
        os.makedirs(self.site)

    def install(self, data, sha256=None):
        entry = {"url": "https://chaquo.com/pypi-13.1/demo/demo.whl", "file": "demo.whl",
                 "sha256": hashlib.sha256(data).hexdigest() if sha256 is None else sha256}
        with unittest.mock.patch.object(reze_packages, "_fetch", return_value=data):
            return reze_packages._install_file(entry, self.site, self.home)

    def test_a_verified_wheel_installs(self):
        meta = self.install(wheel(GOOD))
        self.assertEqual(meta["Name"], "demo")
        self.assertTrue(os.path.isfile(os.path.join(self.site, "demo", "__init__.py")))

    def test_a_wheel_without_a_checksum_or_with_a_wrong_one_is_refused(self):
        with self.assertRaisesRegex(ValueError, "no checksum"):
            self.install(wheel(GOOD), sha256="")
        with self.assertRaisesRegex(ValueError, "checksum"):
            self.install(wheel(GOOD), sha256="0" * 64)
        self.assertEqual(os.listdir(self.site), [])

    def test_entries_that_leave_the_site_folder_are_refused_before_any_write(self):
        for entries, links in (
            ({**GOOD, "demo-1.0.data/purelib/../../escape.py": "x"}, ()),
            ({**GOOD, "../escape.py": "x"}, ()),
            ({**GOOD, "/abs.py": "x"}, ()),
            (GOOD, ("demo/link",)),
        ):
            with self.assertRaisesRegex(ValueError, "unsafe wheel"):
                self.install(wheel(entries, links))
            self.assertEqual(os.listdir(self.site), [])
        self.assertFalse(os.path.exists(os.path.join(self.home, "escape.py")))

    def test_a_symlink_already_in_the_site_folder_cannot_redirect_writes(self):
        outside = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, outside)
        os.symlink(outside, os.path.join(self.site, "demo"))
        with self.assertRaisesRegex(ValueError, "leaves the package folder"):
            self.install(wheel(GOOD))
        self.assertEqual(os.listdir(outside), [])

    def test_a_wheel_that_unpacks_too_large_is_refused(self):
        with unittest.mock.patch.object(reze_packages, "MAX_UNPACKED", 10):
            with self.assertRaisesRegex(ValueError, "too large"):
                self.install(wheel(GOOD))


TAG = "cp{}{}".format(*sys.version_info[:2])
DEMO = "demo-1.0-0-{0}-{0}-android_24_arm64_v8a.whl".format(TAG)


class Index(unittest.TestCase):
    PAGE = (DEMO.replace("1.0", "2.0") + '">x</a>' + '<a href="' + DEMO + '">x</a>')
    PAGE = ('<a href="' + PAGE).encode()

    @classmethod
    def setUpClass(cls):
        try:
            import packaging.version  # noqa: F401
        except ImportError:
            raise unittest.SkipTest("needs the packaging module")

    def test_only_pinned_chaquopy_builds_are_chosen(self):
        pins = {DEMO: "a" * 64}
        with unittest.mock.patch.object(reze_packages, "_fetch", return_value=self.PAGE), \
                unittest.mock.patch.dict(reze_packages.CHAQUOPY_SHA256, pins, clear=True):
            chosen = reze_packages._chaquopy_wheel("demo", None, "arm64-v8a", 26)
        self.assertEqual(chosen["file"], DEMO)
        self.assertEqual(chosen["sha256"], "a" * 64)
        with unittest.mock.patch.object(reze_packages, "_fetch", return_value=self.PAGE), \
                unittest.mock.patch.dict(reze_packages.CHAQUOPY_SHA256, {}, clear=True):
            with self.assertRaisesRegex(LookupError, "no verified checksum"):
                reze_packages._chaquopy_wheel("demo", None, "arm64-v8a", 26)

    def test_offline_is_reported_as_offline_not_as_unavailable(self):
        failure = urllib.error.URLError("no route")
        with unittest.mock.patch.object(reze_packages, "_fetch", side_effect=failure):
            with self.assertRaisesRegex(ConnectionError, "Couldn't reach"):
                reze_packages._chaquopy_wheel("demo", None, "arm64-v8a", 26)
            with self.assertRaisesRegex(ConnectionError, "Couldn't reach"):
                reze_packages._pypi_wheel("demo", None)
        missing = urllib.error.HTTPError("https://pypi.org/x", 404, "Not Found", {}, None)
        with unittest.mock.patch.object(reze_packages, "_fetch", side_effect=missing):
            self.assertIsNone(reze_packages._pypi_wheel("demo", None))


class Downloads(unittest.TestCase):
    def test_only_https_to_the_package_hosts(self):
        self.assertTrue(reze_packages._allowed("https://files.pythonhosted.org/a.whl"))
        self.assertFalse(reze_packages._allowed("http://pypi.org/pypi/x/json"))
        self.assertFalse(reze_packages._allowed("https://evil.example/a.whl"))
        with self.assertRaisesRegex(ValueError, "refused"):
            reze_packages._fetch("http://pypi.org/pypi/x/json")
        handler = reze_packages._Redirects()
        with self.assertRaisesRegex(ValueError, "refused a redirect"):
            handler.redirect_request(None, None, 302, "Found", {}, "http://evil.example/a.whl")

    def test_pins_are_sha256_digests_of_android_wheels(self):
        self.assertGreater(len(reze_wheel_hashes.CHAQUOPY_SHA256), 50)
        for name, digest in reze_wheel_hashes.CHAQUOPY_SHA256.items():
            self.assertRegex(name, r"^[A-Za-z0-9_.]+-[^-]+-\d+-(cp3\d+|py3|py2\.py3)-[^-]+-android_\d+_(arm64_v8a|x86_64|armeabi_v7a)\.whl$")
            self.assertRegex(digest, r"^[0-9a-f]{64}$")
        self.assertTrue(any(name.startswith("numpy-") for name in reze_wheel_hashes.CHAQUOPY_SHA256))


if __name__ == "__main__":
    unittest.main()
