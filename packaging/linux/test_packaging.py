"""Checks for the Linux packaging scripts that need no release binaries.

    python3 -m unittest discover -s packaging/linux -p 'test_*.py'
"""
from __future__ import annotations

import argparse
import shutil
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import package  # noqa: E402
import stage  # noqa: E402


class Templates(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.folder)

    def args(self, **extra):
        return argparse.Namespace(out=self.folder, sha256="ab" * 32, **extra)

    def test_every_template_fills_completely(self):
        package.build_rpm_spec(self.args())
        package.build_pkgbuild(self.args())
        package.build_flatpak(self.args())
        version = stage.version()
        spec = (self.folder / "super-md.spec").read_text()
        self.assertIn(f"Version:        {stage.rpm_version(version)}", spec)
        self.assertIn(f"%global upstream_version {version}", spec)
        self.assertIn(f"/v{version}/super-md-{version}-x86_64.tar.gz", spec)
        pkgbuild = (self.folder / "aur/PKGBUILD").read_text()
        self.assertIn(f"pkgver={stage.arch_version(version)}", pkgbuild)
        self.assertNotIn("-", stage.arch_version(version), "pkgver may not contain a hyphen")
        self.assertIn(f"_upver={version}", pkgbuild)
        self.assertIn("ab" * 32, (self.folder / "aur/.SRCINFO").read_text())
        self.assertIn("sha256: " + "ab" * 32, (self.folder / "dev.supermd.SuperMD.yml").read_text())

    @unittest.skipUnless(shutil.which("bash"), "needs bash")
    def test_pkgbuild_is_valid_shell_and_matches_srcinfo(self):
        package.build_pkgbuild(self.args())
        subprocess.run(["bash", "-n", str(self.folder / "aur/PKGBUILD")], check=True)
        if shutil.which("makepkg"):
            printed = subprocess.run(["makepkg", "--printsrcinfo"], cwd=self.folder / "aur",
                                     check=True, capture_output=True, text=True).stdout
            self.assertEqual(printed, (self.folder / "aur/.SRCINFO").read_text())


class DesktopIntegration(unittest.TestCase):
    def test_mime_types_and_desktop_entry_agree(self):
        root = ET.parse(HERE / "files/dev.supermd.SuperMD.xml").getroot()
        ns = {"m": "http://www.freedesktop.org/standards/shared-mime-info"}
        types = {node.get("type"): [g.get("pattern") for g in node.findall("m:glob", ns)]
                 for node in root.findall("m:mime-type", ns)}
        self.assertEqual(types["application/vnd.supermd.smd"], ["*.smd"])
        self.assertEqual(types["application/vnd.supermd.fmd"], ["*.fmd"])
        entry = (HERE / "files/dev.supermd.SuperMD.desktop").read_text()
        mime_line = next(line for line in entry.splitlines() if line.startswith("MimeType="))
        for mime in [*types, "text/markdown"]:
            self.assertIn(mime + ";", mime_line)
        self.assertIn("StartupWMClass=dev.supermd.SuperMD", entry)

    @unittest.skipUnless(shutil.which("desktop-file-validate"), "needs desktop-file-utils")
    def test_desktop_entry_validates(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "dev.supermd.SuperMD.desktop"
            path.write_text((HERE / "files/dev.supermd.SuperMD.desktop").read_text()
                            .replace("@EXEC@", "super-md").replace("@TRYEXEC@", "super-md"))
            result = subprocess.run(["desktop-file-validate", str(path)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertNotIn("error", result.stdout.lower())
            self.assertNotIn("more than one main category", result.stdout)


class Installer(unittest.TestCase):
    def test_installer_is_posix_shell_and_embeds_the_release_key(self):
        subprocess.run(["sh", "-n", str(HERE / "install.sh")], check=True)
        text = (HERE / "install.sh").read_text()
        import base64
        raw = base64.b64decode((HERE.parents[1] / "packaging/keys/update-signing.pub").read_text().strip())
        der = base64.b64encode(bytes.fromhex("302a300506032b6570032100") + raw).decode()
        self.assertIn(der, text, "install.sh must verify with the same key as the app")


@unittest.skipUnless(shutil.which("openssl"), "needs openssl")
class Signatures(unittest.TestCase):
    def test_sums_are_signed_and_tampering_is_caught(self):
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            release = folder / "release"
            release.mkdir()
            (release / "Super-MD-1.0.0-x86_64.AppImage").write_bytes(b"\x7fELF test")
            key = folder / "key.pem"
            subprocess.run(["openssl", "genpkey", "-algorithm", "ed25519", "-out", str(key)], check=True)
            public = subprocess.run(["openssl", "pkey", "-in", str(key), "-pubout", "-outform", "DER"],
                                    check=True, capture_output=True).stdout
            import base64
            args = argparse.Namespace(dir=release, key=str(key), public=base64.b64encode(public).decode())
            sums = package.build_sums(args)
            self.assertRegex(sums.read_text(), r"^[0-9a-f]{64}  Super-MD-1\.0\.0-x86_64\.AppImage\n$")
            sums.write_text(sums.read_text().replace("Super", "Duper"))
            with self.assertRaises(subprocess.CalledProcessError):
                package.verify_signature(sums, release / "SHA256SUMS-linux.sig", args.public, der=True)


class AptVersions(unittest.TestCase):
    def test_pool_keeps_the_newest_versions(self):
        names = ["super-md_0.6.9_amd64.deb", "super-md_0.6.34_amd64.deb", "super-md_0.7.0_amd64.deb"]
        self.assertEqual(sorted(names, key=package.version_key)[-1], "super-md_0.7.0_amd64.deb")
        self.assertEqual(sorted(names, key=package.version_key)[0], "super-md_0.6.9_amd64.deb")

    def test_pool_orders_betas_before_their_release(self):
        order = ["0.6.34", "0.7.0-beta.1", "0.7.0-beta.2", "0.7.0-beta.10", "0.7.0-rc.1", "0.7.0", "0.7.1"]
        names = [f"super-md_{v}_amd64.deb" for v in order]
        self.assertEqual(sorted(reversed(names), key=package.version_key), names)


class PackageVersions(unittest.TestCase):
    CASES = [("0.6.34", "0.7.0-beta.1"), ("0.7.0-beta.1", "0.7.0-beta.2"), ("0.7.0-beta.9", "0.7.0-beta.10"),
             ("0.7.0-beta.2", "0.7.0-rc.1"), ("0.7.0-rc.1", "0.7.0"), ("0.7.0", "0.7.1-beta.1")]

    def test_spellings(self):
        self.assertEqual(stage.deb_version("0.7.0-beta.1"), "0.7.0~beta.1")
        self.assertEqual(stage.rpm_version("0.7.0-beta.1"), "0.7.0~beta.1")
        self.assertEqual(stage.arch_version("0.7.0-beta.1"), "0.7.0beta.1")
        for convert in (stage.deb_version, stage.rpm_version, stage.arch_version):
            self.assertEqual(convert("0.7.0"), "0.7.0")
        with self.assertRaises(ValueError):
            stage.split_version("0.7")

    def test_semver_order(self):
        for older, newer in self.CASES:
            self.assertLess(stage.version_key(older), stage.version_key(newer), (older, newer))

    @unittest.skipUnless(shutil.which("dpkg"), "needs dpkg")
    def test_dpkg_order(self):
        for older, newer in self.CASES:
            subprocess.run(["dpkg", "--compare-versions", stage.deb_version(older), "lt", stage.deb_version(newer)],
                           check=True)

    @unittest.skipUnless(shutil.which("vercmp"), "needs pacman's vercmp")
    def test_pacman_order(self):
        for older, newer in self.CASES:
            result = subprocess.run(["vercmp", stage.arch_version(older), stage.arch_version(newer)],
                                    check=True, capture_output=True, text=True).stdout.strip()
            self.assertEqual(result, "-1", (older, newer))

    @unittest.skipUnless(shutil.which("rpm"), "needs rpm")
    def test_rpm_order(self):
        for older, newer in self.CASES:
            older, newer = stage.rpm_version(older), stage.rpm_version(newer)
            result = subprocess.run(["rpm", "--eval", f"%{{lua: print(rpm.vercmp('{older}', '{newer}'))}}"],
                                    check=True, capture_output=True, text=True).stdout.strip()
            self.assertEqual(result, "-1", (older, newer))


if __name__ == "__main__":
    unittest.main()
