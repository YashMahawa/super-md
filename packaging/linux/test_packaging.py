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


class AgentBuildTools(unittest.TestCase):
    """PyInstaller runs with full access to the frozen agent binaries, so
    every release build installs it pinned and hash-checked."""

    ROOT = HERE.parent.parent

    def test_pyinstaller_is_only_installed_from_the_hashed_lock(self):
        lock = "packaging/linux/agent-build-requirements.lock"
        for name in (".github/workflows/release.yml", ".github/workflows/windows-native.yml",
                     ".github/workflows/macos-package.yml", "packaging/macos/make-dmg.sh"):
            for line in (self.ROOT / name).read_text().splitlines():
                if "pip install" in line:
                    self.assertIn("--require-hashes", line, f"{name}: {line.strip()}")
                    self.assertNotRegex(line.lower(), r"\bpyinstaller\b", f"{name}: {line.strip()}")
        builds = [(self.ROOT / name).read_text() for name in
                  (".github/workflows/release.yml", ".github/workflows/windows-native.yml", "packaging/macos/make-dmg.sh")]
        for text in builds:
            self.assertIn(lock, text)

    def test_build_lock_pins_every_package_with_hashes(self):
        lines = (HERE / "agent-build-requirements.lock").read_text().splitlines()
        entries = [line for line in lines if line[:1].isalnum()]
        names = {entry.split("==")[0] for entry in entries}
        self.assertLessEqual({"pyinstaller", "pyinstaller-hooks-contrib", "altgraph"}, names)
        for index, line in enumerate(lines):
            if line[:1].isalnum():
                self.assertRegex(line, r"^[A-Za-z0-9_.-]+==[^ ;*]+[ ;\\]")
                self.assertIn("--hash=sha256:", lines[index + 1], line)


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
        spec = (self.folder / "reze.spec").read_text()
        self.assertIn(f"Version:        {stage.rpm_version(version)}", spec)
        self.assertIn(f"%global upstream_version {version}", spec)
        self.assertIn(f"/v{version}/reze-{version}-x86_64.tar.gz", spec)
        pkgbuild = (self.folder / "aur/PKGBUILD").read_text()
        self.assertIn(f"pkgver={stage.arch_version(version)}", pkgbuild)
        self.assertNotIn("-", stage.arch_version(version), "pkgver may not contain a hyphen")
        self.assertIn(f"_upver={version}", pkgbuild)
        self.assertIn("ab" * 32, (self.folder / "aur/.SRCINFO").read_text())
        self.assertIn("pkgname=reze-bin", pkgbuild)
        self.assertIn("provides=('reze' 'super-md')", pkgbuild)
        self.assertIn("replaces=('super-md-bin')", pkgbuild)
        self.assertIn("echo arch >", pkgbuild)
        repo = (self.folder / "arch/PKGBUILD").read_text()
        self.assertIn("pkgname=reze\n", repo)
        self.assertIn("conflicts=('reze-bin' 'super-md' 'super-md-bin')", repo)
        self.assertIn("replaces=('super-md')", repo)
        self.assertIn("Obsoletes:      super-md <", spec)
        self.assertIn("echo pacman >", repo)
        self.assertIn("sha256: " + "ab" * 32, (self.folder / "dev.agichaos.Reze.yml").read_text())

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
        root = ET.parse(HERE / "files/dev.agichaos.Reze.xml").getroot()
        ns = {"m": "http://www.freedesktop.org/standards/shared-mime-info"}
        types = {node.get("type"): [g.get("pattern") for g in node.findall("m:glob", ns)]
                 for node in root.findall("m:mime-type", ns)}
        self.assertEqual(types["application/vnd.supermd.smd"], ["*.reze", "*.smd"])
        self.assertEqual(types["application/vnd.supermd.fmd"], ["*.fmd"])
        entry = (HERE / "files/dev.agichaos.Reze.desktop").read_text()
        mime_line = next(line for line in entry.splitlines() if line.startswith("MimeType="))
        for mime in [*types, "text/markdown"]:
            self.assertIn(mime + ";", mime_line)
        self.assertIn("StartupWMClass=dev.agichaos.Reze", entry)

    @unittest.skipUnless(shutil.which("desktop-file-validate"), "needs desktop-file-utils")
    def test_desktop_entry_validates(self):
        with tempfile.TemporaryDirectory() as folder:
            for name in ("dev.agichaos.Reze.desktop", "dev.supermd.SuperMD.desktop"):
                path = Path(folder) / name
                path.write_text((HERE / "files" / name).read_text().replace("@EXEC@", "reze").replace("@TRYEXEC@", "reze"))
                result = subprocess.run(["desktop-file-validate", str(path)], capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertNotIn("error", result.stdout.lower())
                self.assertNotIn("more than one main category", result.stdout)

    def test_old_id_is_a_hidden_alias_without_file_types(self):
        alias = (HERE / "files/dev.supermd.SuperMD.desktop").read_text()
        self.assertIn("NoDisplay=true", alias)
        self.assertIn("Icon=dev.agichaos.Reze", alias)
        self.assertNotIn("MimeType=", alias)
        metainfo = (HERE / "files/dev.agichaos.Reze.metainfo.xml").read_text()
        self.assertIn("<id>dev.agichaos.Reze</id>", metainfo)
        self.assertIn("<replaces>\n    <id>dev.supermd.SuperMD</id>", metainfo)

    @unittest.skipUnless(shutil.which("appstreamcli"), "needs appstreamcli")
    def test_metainfo_validates(self):
        result = subprocess.run(["appstreamcli", "validate", "--no-net", "--pedantic",
                                 str(HERE / "files/dev.agichaos.Reze.metainfo.xml")], capture_output=True, text=True)
        self.assertNotIn("E:", result.stdout, result.stdout)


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
            (release / "Reze-1.0.0-x86_64.AppImage").write_bytes(b"\x7fELF test")
            key = folder / "key.pem"
            subprocess.run(["openssl", "genpkey", "-algorithm", "ed25519", "-out", str(key)], check=True)
            public = subprocess.run(["openssl", "pkey", "-in", str(key), "-pubout", "-outform", "DER"],
                                    check=True, capture_output=True).stdout
            import base64
            args = argparse.Namespace(dir=release, key=str(key), public=base64.b64encode(public).decode())
            sums = package.build_sums(args)
            self.assertRegex(sums.read_text(), r"^[0-9a-f]{64}  Reze-1\.0\.0-x86_64\.AppImage\n$")
            sums.write_text(sums.read_text().replace("Reze", "Rezo"))
            with self.assertRaises(subprocess.CalledProcessError):
                package.verify_signature(sums, release / "SHA256SUMS-linux.sig", args.public, der=True)


class RepositoryVersions(unittest.TestCase):
    def test_pacman_packages_sort_like_vercmp(self):
        names = ["reze-0.7.0-1-x86_64.pkg.tar.zst", "reze-0.7.0beta.10-1-x86_64.pkg.tar.zst",
                 "reze-0.6.34-1-x86_64.pkg.tar.zst", "reze-0.7.0beta.2-1-x86_64.pkg.tar.zst",
                 "reze-0.7.0-2-x86_64.pkg.tar.zst", "reze-0.7.0rc.1-1-x86_64.pkg.tar.zst"]
        self.assertEqual(sorted(names, key=package.pacman_key), [
            "reze-0.6.34-1-x86_64.pkg.tar.zst", "reze-0.7.0beta.2-1-x86_64.pkg.tar.zst",
            "reze-0.7.0beta.10-1-x86_64.pkg.tar.zst", "reze-0.7.0rc.1-1-x86_64.pkg.tar.zst",
            "reze-0.7.0-1-x86_64.pkg.tar.zst", "reze-0.7.0-2-x86_64.pkg.tar.zst"])
        self.assertIsNone(package.PACMAN_PACKAGE.match("reze-bin-0.7.0-1-x86_64.pkg.tar.zst"))

    def test_rpm_packages_sort_like_rpm(self):
        names = ["reze-0.7.0-1.fc42.x86_64.rpm", "reze-0.7.0~beta.10-1.fc42.x86_64.rpm",
                 "reze-0.7.0~beta.2-1.fc42.x86_64.rpm", "reze-0.6.34-1.fc42.x86_64.rpm"]
        self.assertEqual(sorted(names, key=package.rpm_key), [
            "reze-0.6.34-1.fc42.x86_64.rpm", "reze-0.7.0~beta.2-1.fc42.x86_64.rpm",
            "reze-0.7.0~beta.10-1.fc42.x86_64.rpm", "reze-0.7.0-1.fc42.x86_64.rpm"])
        self.assertIsNone(package.RPM_PACKAGE.match("reze-0.7.0-1.fc42.src.rpm"))


def throwaway_gpg_key(test: unittest.TestCase) -> str:
    home = Path(tempfile.mkdtemp(dir=Path.home() / ".cache") if (Path.home() / ".cache").is_dir() else tempfile.mkdtemp())
    test.addCleanup(subprocess.run, ["gpgconf", "--homedir", str(home), "--kill", "gpg-agent"], check=False)
    test.addCleanup(shutil.rmtree, home, True)
    home.chmod(0o700)
    patcher = unittest.mock.patch.dict("os.environ", {"GNUPGHOME": str(home)})
    patcher.start()
    test.addCleanup(patcher.stop)
    subprocess.run(["gpg", "--batch", "--passphrase", "", "--quick-gen-key", "Reze test <test@invalid>",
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
            f"pkgname=reze\npkgver={version}\npkgrel=1\npkgdesc=test\narch=(x86_64)\nlicense=(MIT)\n"
            "options=(!debug)\npackage() { install -Dm644 /dev/null \"$pkgdir/usr/share/reze-test\"; }\n")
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
                                                         keep=3, name="reze", alias=["super-md"]))
        names = sorted(p.name for p in repo.iterdir())
        self.assertNotIn("reze-0.7.0beta.1-1-x86_64.pkg.tar.zst", names)
        for version in ("0.7.0beta.2", "0.7.0rc.1", "0.7.0"):
            self.assertIn(f"reze-{version}-1-x86_64.pkg.tar.zst", names)
            self.assertIn(f"reze-{version}-1-x86_64.pkg.tar.zst.sig", names)
        for name in ("reze.db", "reze.db.sig", "reze.files", "reze.files.sig"):
            self.assertFalse((repo / name).is_symlink(), name)
            self.assertTrue((repo / name).is_file(), name)
        subprocess.run(["gpg", "--verify", str(repo / "reze.db.sig"), str(repo / "reze.db")],
                       check=True, capture_output=True)
        listing = subprocess.run(["bsdtar", "-tf", str(repo / "reze.db")], check=True, capture_output=True,
                                 text=True).stdout
        self.assertIn("reze-0.7.0-1/desc", listing)
        self.assertNotIn("rc.1", listing)
        # A pacman.conf still naming [super-md] reads the same signed database.
        self.assertEqual((repo / "super-md.db").read_bytes(), (repo / "reze.db").read_bytes())
        subprocess.run(["gpg", "--verify", str(repo / "super-md.db.sig"), str(repo / "super-md.db")],
                       check=True, capture_output=True)


@unittest.skipUnless(shutil.which("dpkg-deb") and shutil.which("gpg"), "needs dpkg-deb and gpg")
class AptRepository(unittest.TestCase):
    def test_signed_repository_with_a_transitional_super_md_package(self):
        key = throwaway_gpg_key(self)
        folder = Path(tempfile.mkdtemp(dir=Path.home() / ".cache"))
        self.addCleanup(shutil.rmtree, folder)
        root = folder / "root"
        (root / "DEBIAN").mkdir(parents=True)
        (root / "DEBIAN/control").write_text("Package: reze\nVersion: 0.7.0~beta.4\nArchitecture: amd64\n"
                                             "Maintainer: T <t@invalid>\nDescription: test\n")
        (folder / "debs").mkdir()
        subprocess.run(["dpkg-deb", "--root-owner-group", "--build", str(root),
                        str(folder / "debs/reze_0.7.0-beta.4_amd64.deb")], check=True, capture_output=True)
        repo = folder / "site/apt"
        package.build_apt_repo(argparse.Namespace(debs=folder / "debs", repo=repo, key_id=key, passphrase_file=None,
                                                  keep=3, url="file:///x", transitional=True))
        packages = (repo / "dists/stable/main/binary-amd64/Packages").read_text()
        self.assertIn("Package: reze\nVersion: 0.7.0~beta.4", packages)
        self.assertIn("Package: super-md\nVersion: 0.7.0~beta.4", packages)
        self.assertIn("Depends: reze (>= 0.7.0~beta.4)", packages)
        self.assertTrue((repo / "pool/main/r/reze/super-md_0.7.0-beta.4_all.deb").is_file())
        self.assertTrue((repo / "reze-archive-keyring.gpg").is_file())
        self.assertIn("reze-archive-keyring.gpg", (repo / "reze.sources").read_text())
        subprocess.run(["gpg", "--verify", str(repo / "dists/stable/InRelease")], check=True, capture_output=True)
        # Without the transitional package (a release later) only reze is listed.
        package.build_apt_repo(argparse.Namespace(debs=folder / "debs", repo=repo, key_id=key, passphrase_file=None,
                                                  keep=3, url="file:///x", transitional=False))
        self.assertNotIn("super-md", (repo / "dists/stable/main/binary-amd64/Packages").read_text())


class Launcher(unittest.TestCase):
    """files/reze desktop-integration, as the AppImage and tarball run it."""

    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root)
        lib = self.root / "app/usr/lib/reze"
        share = self.root / "app/usr/share"
        lib.mkdir(parents=True)
        shutil.copy2(HERE / "files/reze", lib / "reze")
        (lib / "VERSION").write_text("9.9.9\n")
        (lib / "install-kind").write_text("tarball\n")
        (lib / "bin").mkdir()
        (lib / "bin/reze").write_text("#!/bin/sh\nexit 0\n")
        (lib / "bin/reze").chmod(0o755)
        (share / "applications").mkdir(parents=True)
        (share / "applications/dev.agichaos.Reze.desktop").write_text(
            (HERE / "files/dev.agichaos.Reze.desktop").read_text().replace("@EXEC@", "reze").replace("@TRYEXEC@", "reze"))
        (share / "applications/dev.supermd.SuperMD.desktop").write_text(
            (HERE / "files/dev.supermd.SuperMD.desktop").read_text().replace("@EXEC@", "reze").replace("@TRYEXEC@", "reze"))
        (share / "mime/packages").mkdir(parents=True)
        shutil.copy2(HERE / "files/dev.agichaos.Reze.xml", share / "mime/packages")
        for size in ("scalable", "48x48"):
            (share / f"icons/hicolor/{size}/apps").mkdir(parents=True)
            (share / f"icons/hicolor/{size}/apps/dev.agichaos.Reze.{'svg' if size == 'scalable' else 'png'}").write_text("x")
        # A stand-in xdg-mime that keeps to this folder.
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        (bin_dir / "xdg-mime").write_text(
            '#!/bin/sh\nlist="$XDG_CONFIG_HOME/mimeapps.list"\n'
            'case "$1" in query) grep "^$3=" "$list" 2>/dev/null | cut -d= -f2 | tr -d ";" ;; '
            'default) mkdir -p "$XDG_CONFIG_HOME"; echo "$3=$2;" >> "$list" ;; esac\n')
        (bin_dir / "xdg-mime").chmod(0o755)
        self.data, self.config = self.root / "data", self.root / "config"
        self.cache = self.root / "cache"
        self.env = {"HOME": str(self.root / "home"), "XDG_DATA_HOME": str(self.data), "XDG_CONFIG_HOME": str(self.config),
                    "XDG_CACHE_HOME": str(self.cache), "PATH": f"{bin_dir}:/usr/bin:/bin"}
        self.launcher = self.root / "app/usr/lib/reze/reze"

    def run_launcher(self, *args, **env):
        return subprocess.run([str(self.launcher), *args], env={**self.env, **env}, check=True,
                              capture_output=True, text=True)

    def entry(self) -> str:
        return (self.data / "applications/dev.agichaos.Reze.desktop").read_text()

    def test_launcher_is_posix_shell(self):
        subprocess.run(["sh", "-n", str(HERE / "files/reze")], check=True)

    def test_first_start_integrates_and_remove_cleans_up(self):
        self.run_launcher()  # a GUI start of a tarball copy
        entry = self.entry()
        self.assertIn(f"Exec={self.launcher} %F\n", entry)
        self.assertIn(f"TryExec={self.launcher}\n", entry)
        self.assertIn(f"X-SuperMD-Source={self.launcher}\n", entry)
        self.assertTrue((self.data / "mime/packages/dev.agichaos.Reze.xml").is_file())
        self.assertTrue((self.data / "icons/hicolor/48x48/apps/dev.agichaos.Reze.png").is_file())
        self.assertIn("application/vnd.supermd.smd=dev.agichaos.Reze.desktop;", (self.config / "mimeapps.list").read_text())
        self.assertEqual((self.data / "reze/desktop-integration").read_text(), f"{self.launcher} 9.9.9\n")
        if shutil.which("desktop-file-validate"):
            result = subprocess.run(["desktop-file-validate", str(self.data / "applications/dev.agichaos.Reze.desktop")],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.run_launcher("desktop-integration", "--remove")
        self.assertFalse((self.data / "applications/dev.agichaos.Reze.desktop").exists())
        self.assertFalse((self.data / "mime/packages/dev.agichaos.Reze.xml").exists())
        self.assertFalse(list(self.data.glob("icons/hicolor/*/apps/dev.agichaos.Reze.*")))
        self.assertNotIn("supermd", (self.config / "mimeapps.list").read_text())

    def test_an_existing_default_is_left_alone(self):
        self.config.mkdir()
        (self.config / "mimeapps.list").write_text("application/vnd.supermd.smd=other.desktop;\n")
        self.run_launcher("desktop-integration")
        self.assertEqual((self.config / "mimeapps.list").read_text(), "application/vnd.supermd.smd=other.desktop;\n"
                         "application/vnd.supermd.fmd=dev.agichaos.Reze.desktop;\n")

    def test_appimage_keeps_the_installer_wrapper_and_quotes_paths(self):
        image = self.root / "My Apps/Super MD.AppImage"
        image.parent.mkdir()
        image.write_text("")
        self.run_launcher("desktop-integration", APPIMAGE=str(image))
        self.assertIn(f'Exec="{image}" %F\n', self.entry())
        # The installer's entry for the same AppImage keeps its wrapper as Exec.
        wrapper = "/home/u/.local/bin/super-md"
        path = self.data / "applications/dev.agichaos.Reze.desktop"
        path.write_text(self.entry().replace(f'Exec="{image}" %F', f"Exec={wrapper} %F").replace(f"TryExec={image}", f"TryExec={wrapper}"))
        (self.data / "reze/desktop-integration").write_text(f"{image} 0.0.1\n")  # after a self-update
        self.run_launcher("desktop-integration", "--if-needed", APPIMAGE=str(image))
        self.assertIn(f"Exec={wrapper} %F\n", self.entry())
        self.assertEqual((self.data / "reze/desktop-integration").read_text(), f"{image} 9.9.9\n")

    def test_remove_user_install_moves_the_home_copy_aside(self):
        home = Path(self.env["HOME"])
        image = home / ".local/lib/reze/Reze.AppImage"
        image.parent.mkdir(parents=True)
        image.write_text("")
        self.run_launcher("desktop-integration", APPIMAGE=str(image))
        # The app's "Use the package only" button runs this.
        out = self.run_launcher("remove-user-install").stdout
        self.assertIn("Moved the user install", out)
        self.assertFalse(image.exists())
        self.assertFalse((self.data / "applications/dev.agichaos.Reze.desktop").exists())
        [backup] = sorted((self.data / "reze").glob("old-user-install-*"))
        self.assertTrue((backup / ".local/lib/reze/Reze.AppImage").exists())
        self.assertIn("no user install", self.run_launcher("remove-user-install").stdout)

    def test_super_md_folders_move_to_reze_and_stay_reachable(self):
        for base in (self.config, self.data, self.cache):
            (base / "super-md/sub").mkdir(parents=True)
            (base / "super-md/sub/note.json").write_text(base.name)
        self.run_launcher("--version")
        for base in (self.config, self.data, self.cache):
            self.assertEqual((base / "reze/sub/note.json").read_text(), base.name)
            self.assertTrue((base / "super-md").is_symlink())
            self.assertEqual(os.readlink(base / "super-md"), "reze")
            # Older tools that still use the old path read and write the same files.
            self.assertEqual((base / "super-md/sub/note.json").read_text(), base.name)
        self.run_launcher("--version")  # a second start changes nothing
        self.assertEqual(os.readlink(self.config / "super-md"), "reze")

    def test_both_folders_merge_without_losing_anything(self):
        (self.config / "super-md").mkdir(parents=True)
        (self.config / "reze").mkdir(parents=True)
        (self.config / "super-md/native-gtk.ini").write_text("old settings")
        (self.config / "super-md/recent.json").write_text("old recent")
        (self.config / "reze/recent.json").write_text("new recent")
        self.run_launcher("--version")
        self.assertEqual((self.config / "reze/native-gtk.ini").read_text(), "old settings")
        self.assertEqual((self.config / "reze/recent.json").read_text(), "new recent")
        [leftovers] = (self.config / "reze").glob("super-md-leftovers-*")
        self.assertEqual((leftovers / "recent.json").read_text(), "old recent")
        self.assertEqual(os.readlink(self.config / "super-md"), "reze")

    def test_a_fresh_start_links_the_old_name(self):
        self.config.mkdir()
        self.run_launcher("--version")
        self.assertTrue((self.config / "reze").is_dir())
        self.assertEqual(os.readlink(self.config / "super-md"), "reze")

    def test_old_desktop_files_are_migrated(self):
        # A Super MD tarball or AppImage integrated itself under the old ID.
        (self.data / "applications").mkdir(parents=True)
        (self.data / "mime/packages").mkdir(parents=True)
        (self.data / "icons/hicolor/48x48/apps").mkdir(parents=True)
        (self.data / "applications/dev.supermd.SuperMD.desktop").write_text(
            f"[Desktop Entry]\nType=Application\nName=Super MD\nExec=x\nMimeType=application/vnd.supermd.smd;\n"
            f"X-SuperMD-Source={self.launcher}\n")
        (self.data / "mime/packages/dev.supermd.SuperMD.xml").write_text("<mime-info/>")
        (self.data / "icons/hicolor/48x48/apps/dev.supermd.SuperMD.png").write_text("x")
        self.config.mkdir()
        (self.config / "mimeapps.list").write_text("[Default Applications]\napplication/vnd.supermd.smd=dev.supermd.SuperMD.desktop;\n")
        self.run_launcher()
        alias = (self.data / "applications/dev.supermd.SuperMD.desktop").read_text()
        self.assertIn("NoDisplay=true", alias)
        self.assertNotIn("MimeType=", alias)
        self.assertIn(f"Exec={self.launcher} %F", alias)
        self.assertFalse((self.data / "mime/packages/dev.supermd.SuperMD.xml").exists())
        self.assertFalse((self.data / "icons/hicolor/48x48/apps/dev.supermd.SuperMD.png").exists())
        self.assertIn("application/vnd.supermd.smd=dev.agichaos.Reze.desktop;", (self.config / "mimeapps.list").read_text())
        self.run_launcher("desktop-integration", "--remove")
        self.assertFalse((self.data / "applications/dev.supermd.SuperMD.desktop").exists())

    def test_opt_out_and_agent_commands_do_not_integrate(self):
        self.run_launcher(SUPERMD_NO_DESKTOP_INTEGRATION="1")
        self.run_launcher("--version")
        self.assertFalse((self.data / "applications").exists())


FAKE_APPIMAGE = """#!/bin/sh
# Stands in for the AppImage: unpacks its desktop files, ignores the rest.
if [ "${1-}" = --appimage-extract ]; then
    mkdir -p squashfs-root/usr && cp -R "@SHARE@" squashfs-root/usr/share
fi
exit 0
"""


@unittest.skipUnless(shutil.which("openssl") and shutil.which("sha256sum"), "needs openssl and sha256sum")
class InstallerHome(unittest.TestCase):
    """install.sh in a throwaway HOME, from a signed stand-in release (--from)."""

    def setUp(self):
        import base64
        self.root = Path(tempfile.mkdtemp(prefix="supermd-home-"))
        self.addCleanup(shutil.rmtree, self.root)
        share = self.root / "share"
        (share / "applications").mkdir(parents=True)
        (share / "applications/dev.agichaos.Reze.desktop").write_text(
            (HERE / "files/dev.agichaos.Reze.desktop").read_text().replace("@EXEC@", "reze").replace("@TRYEXEC@", "reze"))
        (share / "applications/dev.supermd.SuperMD.desktop").write_text(
            (HERE / "files/dev.supermd.SuperMD.desktop").read_text().replace("@EXEC@", "reze").replace("@TRYEXEC@", "reze"))
        (share / "mime/packages").mkdir(parents=True)
        shutil.copy2(HERE / "files/dev.agichaos.Reze.xml", share / "mime/packages")
        (share / "icons/hicolor/48x48/apps").mkdir(parents=True)
        (share / "icons/hicolor/48x48/apps/dev.agichaos.Reze.png").write_text("x")
        release = self.root / "release"
        release.mkdir()
        image = release / "Reze-9.9.9-x86_64.AppImage"
        image.write_text(FAKE_APPIMAGE.replace("@SHARE@", str(share)))
        image.chmod(0o755)
        key = self.root / "key.pem"
        subprocess.run(["openssl", "genpkey", "-algorithm", "ed25519", "-out", str(key)], check=True)
        public = base64.b64encode(subprocess.run(["openssl", "pkey", "-in", str(key), "-pubout", "-outform", "DER"],
                                                 check=True, capture_output=True).stdout).decode()
        package.build_sums(argparse.Namespace(dir=release, key=str(key), public=public))
        key.unlink()
        self.home = self.root / "home"
        self.home.mkdir()
        self.data = self.home / ".local/share"
        self.bin = self.home / ".local/bin"
        self.system = self.root / "system"
        tools = self.root / "tools"
        tools.mkdir()
        (tools / "xdg-mime").write_text("#!/bin/sh\nexit 0\n")  # keep the real one out of the test
        (tools / "xdg-mime").chmod(0o755)
        self.env = {"HOME": str(self.home), "PATH": f"{tools}:/usr/bin:/bin", "SUPERMD_TEST_RELEASE_KEY": public,
                    "SUPERMD_TEST_SYSTEM_ROOT": str(self.system), "LC_ALL": "C"}

    def install(self, *args, **env):
        result = subprocess.run(["sh", str(HERE / "install.sh"), "--from", str(self.root / "release"), "--no-agents", *args],
                                env={**self.env, **env}, capture_output=True, text=True, stdin=subprocess.DEVNULL)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return result.stderr

    def backups(self) -> list[Path]:
        return sorted(self.data.glob("reze/old-user-install-*"))

    def check(self, **env) -> str:
        result = subprocess.run(["sh", str(HERE / "install.sh"), "--check"], env={**self.env, **env},
                                capture_output=True, text=True, stdin=subprocess.DEVNULL)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def test_check_picks_the_package_only_where_gtk_and_glibc_are_new_enough(self):
        # No pkg-config answer: the installed library's file name decides.
        tools = Path(self.env["PATH"].split(":")[0])
        (tools / "pkg-config").write_text("#!/bin/sh\nexit 1\n")
        (tools / "pkg-config").chmod(0o755)
        glibc = {"SUPERMD_TEST_GLIBC_VERSION": "2.39"}
        self.assertTrue(self.check(**glibc).startswith("unknown:"))
        lib = self.system / "usr/lib/x86_64-linux-gnu"
        lib.mkdir(parents=True)
        (lib / "libgtk-4.so.1.600.9").write_text("")  # Ubuntu 22.04's GTK 4.6.9
        self.assertIn("appimage: the AppImage with its own GTK fits (GTK 4.6.9 is older than 4.14.0)", self.check(**glibc))
        (lib / "libgtk-4.so.1.1400.2").write_text("")  # and 4.14.2, the newer one counts
        self.assertIn("package: the system packages fit (GTK 4.14.2, glibc 2.39)", self.check(**glibc))
        # Ubuntu 24.04, Fedora 40: the packages; RHEL 9 (GTK 4.12), Debian 12 (4.8) and
        # glibc older than the packages were built with: the AppImage.
        for gtk, libc, fits in (("4.14.5", "2.39", "package"), ("4.20.1", "2.41", "package"),
                                ("4.12.3", "2.34", "appimage"), ("4.8.3", "2.36", "appimage"),
                                ("4.16.0", "2.35", "appimage")):
            self.assertTrue(self.check(SUPERMD_TEST_GTK_VERSION=gtk, SUPERMD_TEST_GLIBC_VERSION=libc).startswith(fits + ":"),
                            (gtk, libc))

    def test_an_old_system_gets_the_appimage_and_loses_an_unusable_package(self):
        (self.system / "usr/lib/reze").mkdir(parents=True)
        (self.system / "usr/lib/reze/install-kind").write_text("deb\n")
        log = self.install("--yes", SUPERMD_TEST_GTK_VERSION="4.6.9", SUPERMD_TEST_GLIBC_VERSION="2.35")
        self.assertIn("too old for the Reze packages (GTK 4.6.9 is older than 4.14.0)", log)
        self.assertIn("Removing the system package of Reze, which cannot run here", log)
        self.assertEqual((self.data / "reze/installer/method").read_text(), "appimage\n")
        self.assertTrue((self.home / ".local/lib/reze/Reze.AppImage").exists())

    def test_a_foreign_launcher_link_is_moved_aside_not_written_through(self):
        other = self.root / "qt/super-md"
        other.parent.mkdir()
        other.write_text("#!/bin/sh\nexec qt-app\n")
        self.bin.mkdir(parents=True)
        (self.bin / "reze").symlink_to(other)
        log = self.install()
        self.assertEqual(other.read_text(), "#!/bin/sh\nexec qt-app\n", "wrote through the link")
        launcher = self.bin / "reze"
        self.assertFalse(launcher.is_symlink())
        self.assertIn("# Installed by the Reze installer", launcher.read_text())
        [backup] = self.backups()
        self.assertEqual((backup / ".local/bin/reze").readlink(), other)
        self.assertIn("not written by this installer", log)
        # The desktop files are replaced through a rename too.
        entry = self.data / "applications/dev.agichaos.Reze.desktop"
        self.assertFalse(entry.is_symlink())
        self.assertIn(f"TryExec={launcher}", entry.read_text())
        # --uninstall removes our launcher but leaves anyone else's alone.
        self.install("--uninstall")
        self.assertFalse(launcher.exists())
        launcher.write_text("#!/bin/sh\nexec qt-app\n")
        self.assertIn("did not write it", self.install("--uninstall"))
        self.assertTrue(launcher.exists())

    def test_a_super_md_appimage_install_becomes_reze(self):
        # What the Super MD installer left in ~/.local before the rename.
        old_lib = self.home / ".local/lib/super-md"
        old_lib.mkdir(parents=True)
        (old_lib / "Super-MD.AppImage").write_text("old")
        self.bin.mkdir(parents=True)
        (self.bin / "super-md").write_text(f"#!/bin/sh\n# Installed by the Super MD installer; runs the AppImage.\nexec {old_lib}/Super-MD.AppImage\n")
        (self.data / "applications").mkdir(parents=True)
        (self.data / "applications/dev.supermd.SuperMD.desktop").write_text(
            f"[Desktop Entry]\nType=Application\nName=Super MD\nExec={self.bin}/super-md %F\nX-SuperMD-Source={old_lib}/Super-MD.AppImage\n")
        (self.data / "super-md/agent-runtime").mkdir(parents=True)
        (self.data / "super-md/agent-runtime/marker").write_text("runtime")
        config = self.home / ".config/super-md"
        config.mkdir(parents=True)
        (config / "native-gtk.ini").write_text("[Session]\n")
        self.install()
        # Settings and data moved, old paths still lead there.
        self.assertEqual((self.home / ".config/reze/native-gtk.ini").read_text(), "[Session]\n")
        self.assertEqual(os.readlink(self.home / ".config/super-md"), "reze")
        self.assertEqual((self.data / "reze/agent-runtime/marker").read_text(), "runtime")
        self.assertEqual(os.readlink(self.data / "super-md"), "reze")
        # The new launcher, and the old command kept as the same launcher.
        for name in ("reze", "super-md"):
            text = (self.bin / name).read_text()
            self.assertIn("# Installed by the Reze installer", text)
            self.assertIn(".local/lib/reze/Reze.AppImage", text)
        self.assertFalse(old_lib.exists())
        self.assertTrue((self.home / ".local/lib/reze/Reze.AppImage").exists())
        alias = (self.data / "applications/dev.supermd.SuperMD.desktop").read_text()
        self.assertIn("NoDisplay=true", alias)
        self.assertIn(f"TryExec={self.bin}/reze", alias)
        self.assertIn(f"TryExec={self.bin}/reze", (self.data / "applications/dev.agichaos.Reze.desktop").read_text())
        # Uninstalling removes both commands and both entries, keeps the data.
        self.install("--uninstall")
        for path in (self.bin / "reze", self.bin / "super-md", self.data / "applications/dev.supermd.SuperMD.desktop",
                     self.data / "applications/dev.agichaos.Reze.desktop"):
            self.assertFalse(path.exists(), path)
        self.assertEqual((self.home / ".config/reze/native-gtk.ini").read_text(), "[Session]\n")

    def test_a_user_install_shadowing_the_package_is_moved_aside(self):
        self.install()
        user_files = [self.bin / "reze", self.home / ".local/lib/reze/Reze.AppImage",
                      self.data / "applications/dev.agichaos.Reze.desktop",
                      self.data / "mime/packages/dev.agichaos.Reze.xml",
                      self.data / "icons/hicolor/48x48/apps/dev.agichaos.Reze.png"]
        for path in user_files:
            self.assertTrue(path.exists(), path)
        # A system package arrives: the installer warns about the AppImage...
        (self.system / "usr/lib/reze").mkdir(parents=True)
        (self.system / "usr/lib/reze/install-kind").write_text("pacman\n")
        self.assertIn("also installed system-wide", self.install("--yes"))
        # ...and moves the user install aside, keeping each file.
        log = self.install("--remove-user-install")
        self.assertIn("so the system package runs", log)
        for path in user_files:
            self.assertFalse(path.exists() or path.is_symlink(), path)
        [backup] = self.backups()
        for path in user_files:
            self.assertTrue((backup / path.relative_to(self.home)).exists(), path)
        self.assertFalse((self.home / ".local/lib/reze").exists())
        self.assertIn("no user install", self.install("--remove-user-install"))


class AptVersions(unittest.TestCase):
    def test_pool_keeps_the_newest_versions(self):
        names = ["reze_0.6.9_amd64.deb", "reze_0.6.34_amd64.deb", "reze_0.7.0_amd64.deb"]
        self.assertEqual(sorted(names, key=package.version_key)[-1], "reze_0.7.0_amd64.deb")
        self.assertEqual(sorted(names, key=package.version_key)[0], "reze_0.6.9_amd64.deb")

    def test_pool_orders_betas_before_their_release(self):
        order = ["0.6.34", "0.7.0-beta.1", "0.7.0-beta.2", "0.7.0-beta.10", "0.7.0-rc.1", "0.7.0", "0.7.1"]
        names = [f"reze_{v}_amd64.deb" for v in order]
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
