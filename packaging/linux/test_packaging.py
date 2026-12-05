"""Checks for the Linux packaging scripts that need no release binaries.

    python3 -m unittest discover -s packaging/linux -p 'test_*.py'
"""
from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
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
        self.assertIn("pkgname=super-md-bin", pkgbuild)
        self.assertIn("echo arch >", pkgbuild)
        repo = (self.folder / "arch/PKGBUILD").read_text()
        self.assertIn("pkgname=super-md\n", repo)
        self.assertIn("conflicts=('super-md-bin')", repo)
        self.assertIn("echo pacman >", repo)
        self.assertIn("sha256: " + "ab" * 32, (self.folder / "dev.supermd.SuperMD.yml").read_text())

    @unittest.skipUnless(shutil.which("bash"), "needs bash")
    def test_pkgbuild_is_valid_shell_and_matches_srcinfo(self):
        package.build_pkgbuild(self.args())
        subprocess.run(["bash", "-n", str(self.folder / "aur/PKGBUILD")], check=True)
        subprocess.run(["bash", "-n", str(self.folder / "arch/PKGBUILD")], check=True)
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


class RepositoryVersions(unittest.TestCase):
    def test_pacman_packages_sort_like_vercmp(self):
        names = ["super-md-0.7.0-1-x86_64.pkg.tar.zst", "super-md-0.7.0beta.10-1-x86_64.pkg.tar.zst",
                 "super-md-0.6.34-1-x86_64.pkg.tar.zst", "super-md-0.7.0beta.2-1-x86_64.pkg.tar.zst",
                 "super-md-0.7.0-2-x86_64.pkg.tar.zst", "super-md-0.7.0rc.1-1-x86_64.pkg.tar.zst"]
        self.assertEqual(sorted(names, key=package.pacman_key), [
            "super-md-0.6.34-1-x86_64.pkg.tar.zst", "super-md-0.7.0beta.2-1-x86_64.pkg.tar.zst",
            "super-md-0.7.0beta.10-1-x86_64.pkg.tar.zst", "super-md-0.7.0rc.1-1-x86_64.pkg.tar.zst",
            "super-md-0.7.0-1-x86_64.pkg.tar.zst", "super-md-0.7.0-2-x86_64.pkg.tar.zst"])
        self.assertIsNone(package.PACMAN_PACKAGE.match("super-md-bin-0.7.0-1-x86_64.pkg.tar.zst"))

    def test_rpm_packages_sort_like_rpm(self):
        names = ["super-md-0.7.0-1.fc42.x86_64.rpm", "super-md-0.7.0~beta.10-1.fc42.x86_64.rpm",
                 "super-md-0.7.0~beta.2-1.fc42.x86_64.rpm", "super-md-0.6.34-1.fc42.x86_64.rpm"]
        self.assertEqual(sorted(names, key=package.rpm_key), [
            "super-md-0.6.34-1.fc42.x86_64.rpm", "super-md-0.7.0~beta.2-1.fc42.x86_64.rpm",
            "super-md-0.7.0~beta.10-1.fc42.x86_64.rpm", "super-md-0.7.0-1.fc42.x86_64.rpm"])
        self.assertIsNone(package.RPM_PACKAGE.match("super-md-0.7.0-1.fc42.src.rpm"))


def throwaway_gpg_key(test: unittest.TestCase) -> str:
    home = Path(tempfile.mkdtemp(dir=Path.home() / ".cache") if (Path.home() / ".cache").is_dir() else tempfile.mkdtemp())
    test.addCleanup(subprocess.run, ["gpgconf", "--homedir", str(home), "--kill", "gpg-agent"], check=False)
    test.addCleanup(shutil.rmtree, home, True)
    home.chmod(0o700)
    patcher = unittest.mock.patch.dict("os.environ", {"GNUPGHOME": str(home)})
    patcher.start()
    test.addCleanup(patcher.stop)
    subprocess.run(["gpg", "--batch", "--passphrase", "", "--quick-gen-key", "Super MD test <test@invalid>",
                    "ed25519", "sign", "1d"], check=True, capture_output=True)
    listing = subprocess.run(["gpg", "--list-keys", "--with-colons"], check=True, capture_output=True, text=True).stdout
    return next(line.split(":")[9] for line in listing.splitlines() if line.startswith("fpr"))


@unittest.skipUnless(shutil.which("makepkg") and shutil.which("repo-add") and shutil.which("gpg")
                     and os.geteuid() != 0, "needs makepkg, repo-add and gpg (not as root)")
class PacmanRepository(unittest.TestCase):
    def build(self, folder: Path, version: str) -> Path:
        work = folder / f"build-{version}"
        work.mkdir()
        (work / "PKGBUILD").write_text(
            f"pkgname=super-md\npkgver={version}\npkgrel=1\npkgdesc=test\narch=(x86_64)\nlicense=(MIT)\n"
            "options=(!debug)\npackage() { install -Dm644 /dev/null \"$pkgdir/usr/share/super-md-test\"; }\n")
        env = dict(os.environ, PKGDEST=str(folder / "pkgs"), PACKAGER="Test <test@invalid>")
        subprocess.run(["makepkg", "--nodeps", "--noconfirm", "--clean"], cwd=work, check=True, env=env,
                       capture_output=True)
        return folder / "pkgs"

    def test_signed_database_keeps_three_versions_without_symlinks(self):
        key = throwaway_gpg_key(self)
        folder = Path(tempfile.mkdtemp(dir=Path.home() / ".cache"))
        self.addCleanup(shutil.rmtree, folder)
        (folder / "pkgs").mkdir()
        repo = folder / "site/arch/x86_64"
        for version in ("0.7.0beta.1", "0.7.0beta.2", "0.7.0rc.1", "0.7.0"):
            pkgs = self.build(folder, version)
            package.build_pacman_repo(argparse.Namespace(pkgs=pkgs, repo=repo, key_id=key, passphrase_file=None,
                                                         keep=3, name="super-md"))
        names = sorted(p.name for p in repo.iterdir())
        self.assertNotIn("super-md-0.7.0beta.1-1-x86_64.pkg.tar.zst", names)
        for version in ("0.7.0beta.2", "0.7.0rc.1", "0.7.0"):
            self.assertIn(f"super-md-{version}-1-x86_64.pkg.tar.zst", names)
            self.assertIn(f"super-md-{version}-1-x86_64.pkg.tar.zst.sig", names)
        for name in ("super-md.db", "super-md.db.sig", "super-md.files", "super-md.files.sig"):
            self.assertFalse((repo / name).is_symlink(), name)
            self.assertTrue((repo / name).is_file(), name)
        subprocess.run(["gpg", "--verify", str(repo / "super-md.db.sig"), str(repo / "super-md.db")],
                       check=True, capture_output=True)
        listing = subprocess.run(["bsdtar", "-tf", str(repo / "super-md.db")], check=True, capture_output=True,
                                 text=True).stdout
        self.assertIn("super-md-0.7.0-1/desc", listing)
        self.assertNotIn("rc.1", listing)


class Launcher(unittest.TestCase):
    """files/super-md desktop-integration, as the AppImage and tarball run it."""

    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root)
        lib = self.root / "app/usr/lib/super-md"
        share = self.root / "app/usr/share"
        lib.mkdir(parents=True)
        shutil.copy2(HERE / "files/super-md", lib / "super-md")
        (lib / "VERSION").write_text("9.9.9\n")
        (lib / "install-kind").write_text("tarball\n")
        (lib / "supermd-linux").write_text("#!/bin/sh\nexit 0\n")
        (lib / "supermd-linux").chmod(0o755)
        (share / "applications").mkdir(parents=True)
        (share / "applications/dev.supermd.SuperMD.desktop").write_text(
            (HERE / "files/dev.supermd.SuperMD.desktop").read_text().replace("@EXEC@", "super-md").replace("@TRYEXEC@", "super-md"))
        (share / "mime/packages").mkdir(parents=True)
        shutil.copy2(HERE / "files/dev.supermd.SuperMD.xml", share / "mime/packages")
        for size in ("scalable", "48x48"):
            (share / f"icons/hicolor/{size}/apps").mkdir(parents=True)
            (share / f"icons/hicolor/{size}/apps/dev.supermd.SuperMD.{'svg' if size == 'scalable' else 'png'}").write_text("x")
        # A stand-in xdg-mime that keeps to this folder.
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        (bin_dir / "xdg-mime").write_text(
            '#!/bin/sh\nlist="$XDG_CONFIG_HOME/mimeapps.list"\n'
            'case "$1" in query) grep "^$3=" "$list" 2>/dev/null | cut -d= -f2 | tr -d ";" ;; '
            'default) mkdir -p "$XDG_CONFIG_HOME"; echo "$3=$2;" >> "$list" ;; esac\n')
        (bin_dir / "xdg-mime").chmod(0o755)
        self.data, self.config = self.root / "data", self.root / "config"
        self.env = {"HOME": str(self.root / "home"), "XDG_DATA_HOME": str(self.data), "XDG_CONFIG_HOME": str(self.config),
                    "PATH": f"{bin_dir}:/usr/bin:/bin"}
        self.launcher = self.root / "app/usr/lib/super-md/super-md"

    def run_launcher(self, *args, **env):
        return subprocess.run([str(self.launcher), *args], env={**self.env, **env}, check=True,
                              capture_output=True, text=True)

    def entry(self) -> str:
        return (self.data / "applications/dev.supermd.SuperMD.desktop").read_text()

    def test_launcher_is_posix_shell(self):
        subprocess.run(["sh", "-n", str(HERE / "files/super-md")], check=True)

    def test_first_start_integrates_and_remove_cleans_up(self):
        self.run_launcher()  # a GUI start of a tarball copy
        entry = self.entry()
        self.assertIn(f"Exec={self.launcher} %F\n", entry)
        self.assertIn(f"TryExec={self.launcher}\n", entry)
        self.assertIn(f"X-SuperMD-Source={self.launcher}\n", entry)
        self.assertTrue((self.data / "mime/packages/dev.supermd.SuperMD.xml").is_file())
        self.assertTrue((self.data / "icons/hicolor/48x48/apps/dev.supermd.SuperMD.png").is_file())
        self.assertIn("application/vnd.supermd.smd=dev.supermd.SuperMD.desktop;", (self.config / "mimeapps.list").read_text())
        self.assertEqual((self.data / "super-md/desktop-integration").read_text(), f"{self.launcher} 9.9.9\n")
        if shutil.which("desktop-file-validate"):
            result = subprocess.run(["desktop-file-validate", str(self.data / "applications/dev.supermd.SuperMD.desktop")],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.run_launcher("desktop-integration", "--remove")
        self.assertFalse((self.data / "applications/dev.supermd.SuperMD.desktop").exists())
        self.assertFalse((self.data / "mime/packages/dev.supermd.SuperMD.xml").exists())
        self.assertFalse(list(self.data.glob("icons/hicolor/*/apps/dev.supermd.SuperMD.*")))
        self.assertNotIn("supermd", (self.config / "mimeapps.list").read_text())

    def test_an_existing_default_is_left_alone(self):
        self.config.mkdir()
        (self.config / "mimeapps.list").write_text("application/vnd.supermd.smd=other.desktop;\n")
        self.run_launcher("desktop-integration")
        self.assertEqual((self.config / "mimeapps.list").read_text(), "application/vnd.supermd.smd=other.desktop;\n"
                         "application/vnd.supermd.fmd=dev.supermd.SuperMD.desktop;\n")

    def test_appimage_keeps_the_installer_wrapper_and_quotes_paths(self):
        image = self.root / "My Apps/Super MD.AppImage"
        image.parent.mkdir()
        image.write_text("")
        self.run_launcher("desktop-integration", APPIMAGE=str(image))
        self.assertIn(f'Exec="{image}" %F\n', self.entry())
        # The installer's entry for the same AppImage keeps its wrapper as Exec.
        wrapper = "/home/u/.local/bin/super-md"
        path = self.data / "applications/dev.supermd.SuperMD.desktop"
        path.write_text(self.entry().replace(f'Exec="{image}" %F', f"Exec={wrapper} %F").replace(f"TryExec={image}", f"TryExec={wrapper}"))
        (self.data / "super-md/desktop-integration").write_text(f"{image} 0.0.1\n")  # after a self-update
        self.run_launcher("desktop-integration", "--if-needed", APPIMAGE=str(image))
        self.assertIn(f"Exec={wrapper} %F\n", self.entry())
        self.assertEqual((self.data / "super-md/desktop-integration").read_text(), f"{image} 9.9.9\n")

    def test_opt_out_and_agent_commands_do_not_integrate(self):
        self.run_launcher(SUPERMD_NO_DESKTOP_INTEGRATION="1")
        self.run_launcher("--version")
        self.assertFalse((self.data / "applications").exists())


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
