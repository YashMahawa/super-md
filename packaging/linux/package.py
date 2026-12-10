#!/usr/bin/env python3
"""Build Super MD's Linux packages from release binaries.

    package.py deb       --out dist            Debian/Ubuntu .deb
    package.py appimage  --out dist [--tool T] AppImage (needs appimagetool)
    package.py tarball   --out dist            portable .tar.gz (AUR, COPR, Flatpak)
    package.py rpm-spec  --out dist            Fedora spec for the tarball
    package.py pkgbuild  --out dist            AUR PKGBUILD + .SRCINFO (reze-bin) and the
                                               pacman-repository PKGBUILD (reze, arch/)
    package.py flatpak   --out dist            Flatpak manifest for the tarball
    package.py sums      --dir dist [--key K]  SHA256SUMS-linux (+ Ed25519 .sig)
    package.py apt-repo  --debs dist --repo R --key-id ID
                                               add .debs to a signed apt repository
    package.py pacman-repo --pkgs dist --repo R --key-id ID
                                               add .pkg.tar.zst to a signed pacman repository
    package.py rpm-repo  --rpms dist --repo R --key-id ID
                                               add .rpm to a signed dnf repository
    package.py repo-key  --key-id ID --out reze.asc
                                               export the repositories' public key

Repositories keep the newest --keep (3) versions. Signing uses the GPG
key in $GNUPGHOME; with a passphrase, put `pinentry-mode loopback` and
`passphrase-file` in its gpg.conf so repo-add and rpmsign can sign too.

Every format installs the same tree (see stage.py). Binaries default to
$CARGO_TARGET_DIR/release/{reze,smd-engine}.
"""
from __future__ import annotations

import argparse
import gzip
import hashlib
import io
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import stage as staging  # noqa: E402

HERE = Path(__file__).resolve().parent
ROOT = staging.ROOT
APP_ID = staging.APP_ID
REPO = "YashMahawa/reze"
HOMEPAGE = f"https://github.com/{REPO}"
PAGES = "https://yashmahawa.github.io/reze"
MAINTAINER = "Yash Mahawar <yashmahawar4338@gmail.com>"
SUMMARY = "Reze — beautiful, fast native Markdown notes (formerly Super MD)"
DESCRIPTION = (
    "Reze writes, reads and typesets Markdown and portable .smd study notes "
    "with maths, diagrams and slides. It includes an MCP server and skill so AI "
    "agents (Claude, Codex, Gemini, Cursor…) can work with the notes you have open."
)
# The packages use the system's GTK: 4.14 or newer (gtk4-rs v4_14; Pango
# 1.50, which GTK 4.14 needs anyway, is enough: newer Pango's font loading
# is looked up at run time). They are built on Ubuntu 24.04, so glibc 2.39.
# Older systems get the AppImage, which carries its own GTK (see
# bundled/build-runtime.sh); install.sh chooses.
MIN_GTK = "4.14"
MIN_GLIBC = "2.39"
DEB_DEPENDS = (
    f"libgtk-4-1 (>= {MIN_GTK}), libpango-1.0-0 (>= 1.50), libglib2.0-0t64 | libglib2.0-0, "
    f"libcairo2, libgdk-pixbuf-2.0-0, libgraphene-1.0-0, libenchant-2-2, libgcc-s1, libc6 (>= {MIN_GLIBC}), "
    # GIO's TLS module: YouTube thumbnails and titles come over HTTPS.
    "glib-networking"
)
SUMS = "SHA256SUMS-linux"


def version() -> str:
    return staging.version()


def binaries(args) -> tuple[Path, Path]:
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "release"
    gtk = args.gtk or target / "reze"
    engine = args.engine or target / "smd-engine"
    for binary in (gtk, engine):
        if not binary.is_file():
            sys.exit(f"{binary} is missing; build the release binaries first")
    return gtk, engine


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def tree_size_kib(root: Path) -> int:
    return sum((p.stat().st_size + 1023) // 1024 for p in root.rglob("*") if p.is_file() and not p.is_symlink())


# ── .deb ────────────────────────────────────────────────────────────────

POSTINST = """#!/bin/sh
set -e
# Debian's triggers refresh these caches too; this keeps older dpkg setups right.
if [ "$1" = configure ]; then
    command -v update-mime-database >/dev/null 2>&1 && update-mime-database /usr/share/mime || true
    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q /usr/share/applications || true
    command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true
fi
exit 0
"""

POSTRM = """#!/bin/sh
set -e
if [ "$1" = remove ] || [ "$1" = purge ]; then
    command -v update-mime-database >/dev/null 2>&1 && update-mime-database /usr/share/mime || true
    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q /usr/share/applications || true
fi
exit 0
"""


def build_deb(args) -> Path:
    gtk, engine = binaries(args)
    ver = version()
    with tempfile.TemporaryDirectory(dir=args.out) as work:
        root = staging.stage(Path(work) / "root", "deb", gtk, engine)
        debian = root / "DEBIAN"
        debian.mkdir()
        control = "\n".join([
            "Package: reze",
            # Super MD was renamed Reze: this package takes over from it (the
            # repository's transitional super-md package pulls it in).
            f"Provides: super-md (= {staging.deb_version(ver)})",
            f"Replaces: super-md (<< {staging.deb_version(ver)})",
            f"Breaks: super-md (<< {staging.deb_version(ver)})",
            f"Version: {staging.deb_version(ver)}",
            "Architecture: amd64",
            f"Maintainer: {MAINTAINER}",
            f"Installed-Size: {tree_size_kib(root)}",
            f"Depends: {DEB_DEPENDS}",
            "Recommends: python3 (>= 3.10), python3-venv, curl",
            "Suggests: cloudflared",
            "Section: editors",
            "Priority: optional",
            f"Homepage: {HOMEPAGE}",
            f"Description: {SUMMARY}",
            *(" " + line for line in wrap(DESCRIPTION)),
        ]) + "\n"
        (debian / "control").write_text(control)
        for name, text in (("postinst", POSTINST), ("postrm", POSTRM)):
            (debian / name).write_text(text)
            (debian / name).chmod(0o755)
        for path in root.rglob("*"):
            if not path.is_symlink():
                path.chmod(0o755 if path.is_dir() or os.access(path, os.X_OK) else 0o644)
        # The file name keeps the Cargo form ("~" is not safe in GitHub asset
        # names); the control Version above is what apt compares.
        out = args.out / f"reze_{ver}_amd64.deb"
        subprocess.run(["dpkg-deb", "--root-owner-group", "-Zxz", "--build", str(root), str(out)], check=True)
    return out


def wrap(text: str, width: int = 72) -> list[str]:
    lines, line = [], ""
    for word in text.split():
        if line and len(line) + 1 + len(word) > width:
            lines.append(line)
            line = word
        else:
            line = f"{line} {word}".strip()
    return lines + [line] if line else lines


# ── AppImage ────────────────────────────────────────────────────────────

APPRUN = """#!/bin/sh
# Reze AppImage entry: the same `reze` command as the packages,
# so `Reze.AppImage agent mcp` runs the agent tools.
here=$(dirname -- "$(readlink -f -- "$0")")
export APPDIR="${APPDIR:-$here}"
@RUNTIME@exec "$here/usr/lib/reze/reze" "$@"
"""

# With the bundled GTK: its settings schemas (the file chooser's). Only
# this variable is set: the libraries are found through RUNPATH and the
# image loaders next to the binary (a relocatable gdk-pixbuf), so programs
# Reze starts see the system as it is.
APPRUN_RUNTIME = """\
export GSETTINGS_SCHEMA_DIR="$here/usr/lib/reze/share/glib-2.0/schemas${GSETTINGS_SCHEMA_DIR:+:$GSETTINGS_SCHEMA_DIR}"
# HTTPS (YouTube thumbnails) uses the system's GIO modules: its TLS module
# (glib-networking) knows the system's certificates, and dconf keeps
# settings. A module built for an older GLib loads into this newer one;
# one from a newer GLib might need functions this one lacks, so then none.
for dir in /usr/lib/x86_64-linux-gnu/gio/modules /usr/lib64/gio/modules /usr/lib/gio/modules; do
    [ -d "$dir" ] || continue
    for glib in "${dir%/gio/modules}"/libglib-2.0.so.0.*; do
        minor=${glib##*.so.0.}; minor=${minor%%.*}
        case "$minor" in ''|*[!0-9]*) continue ;; esac
        if [ $((minor / 100)) -le @GLIB_MINOR@ ]; then
            export GIO_EXTRA_MODULES="$dir${GIO_EXTRA_MODULES:+:$GIO_EXTRA_MODULES}"
        fi
        break
    done
    break
done
# Spell checking uses the system's Enchant, which finds the system's
# dictionaries; only a system without it gets the bundled copy.
if ! { /sbin/ldconfig -p 2>/dev/null || ldconfig -p 2>/dev/null; } | grep -q 'libenchant-2\\.so\\.2 '; then
    export LD_LIBRARY_PATH="$here/usr/lib/reze/lib/fallback${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi
"""

GLIB_FAMILY = ("libglib-2.0.so.0", "libgobject-2.0.so.0", "libgio-2.0.so.0", "libgmodule-2.0.so.0")

# Bundled only as a fallback (see APPRUN_RUNTIME): the system's copy knows
# where the system keeps its plug-ins and data.
FALLBACK_LIBRARIES = re.compile(r"libenchant-2\.so[.0-9]*")

# Libraries every desktop system has, which must come from the system: the
# C runtime, the GPU and display stack (Mesa's drivers load the system's
# copies, and two of one would clash), and fonts (the system's fontconfig
# reads its own configuration). Everything else the app links is bundled.
HOST_LIBRARIES = re.compile(
    r"(linux-vdso|ld-linux.*|libc|libm|libdl|libpthread|librt|libutil|libresolv|libanl|libgcc_s|libstdc\+\+"
    r"|libX11|libX11-xcb|libxcb.*|libXau|libXdmcp|libGL|libGLX|libEGL|libGLdispatch|libOpenGL|libGLESv2|libgbm|libdrm"
    r"|libwayland-.*|libfontconfig|libfreetype|libexpat|libz|libbz2|libbrotli.*|libuuid)\.so[.0-9]*")


def linked_libraries(paths: list[Path], runtime: Path) -> dict[str, Path]:
    """soname → file for everything `paths` load (ldd: the whole closure)."""
    env = dict(os.environ, LD_LIBRARY_PATH=str(runtime / "lib"))
    found: dict[str, Path] = {}
    for path in paths:
        out = subprocess.run(["ldd", str(path)], check=True, capture_output=True, text=True, env=env).stdout
        for line in out.splitlines():
            match = re.match(r"\s*(\S+) => (/\S+) \(", line)
            if match:
                found.setdefault(match.group(1), Path(match.group(2)))
            elif "not found" in line:
                sys.exit(f"{path}: {line.strip()}")
    return found


def glib_minor(runtime: Path) -> int:
    """The bundled GLib's minor version (84 for 2.84.4), from its library name."""
    names = [p.name for p in (runtime / "lib").glob("libglib-2.0.so.0.*")]
    match = re.search(r"\.so\.0\.(\d+)\.", " ".join(names) + " ")
    if not match:
        sys.exit(f"no libglib-2.0.so.0.* in {runtime}/lib")
    return int(match.group(1)) // 100


def bundle_runtime(appdir: Path, runtime: Path) -> list[str]:
    """Copy the GTK runtime the binary links (bundled/build-runtime.sh) into
    usr/lib/reze/lib and point the binary and every library there with
    RUNPATH. Returns the bundled sonames."""
    reze = appdir / "usr/lib/reze"
    libdir = reze / "lib"
    loaders = libdir / "gdk-pixbuf-2.0/2.10.0/loaders"
    loaders.mkdir(parents=True)
    # SVG icons: librsvg's loader, from the build system (AlmaLinux 9).
    svg = next((p for d in ("/usr/lib64", "/usr/lib/x86_64-linux-gnu", "/usr/lib")
                for p in Path(d).glob("gdk-pixbuf-2.0/2.10.0/loaders/libpixbufloader-svg.so")), None)
    if svg is None:
        sys.exit("librsvg's gdk-pixbuf loader is missing (install librsvg2)")
    shutil.copy2(svg, loaders / svg.name)
    binary = reze / "bin/reze"
    libraries = linked_libraries([binary, loaders / svg.name], runtime)
    bundled = []
    (libdir / "fallback").mkdir()
    for soname, source in sorted(libraries.items()):
        if HOST_LIBRARIES.fullmatch(soname):
            continue
        name = f"fallback/{soname}" if FALLBACK_LIBRARIES.fullmatch(soname) else soname
        shutil.copyfile(source.resolve(), libdir / name)
        (libdir / name).chmod(0o755)
        bundled.append(name)
    patchelf = shutil.which("patchelf") or sys.exit("patchelf is required")
    # System libraries loaded into Reze (Enchant, GIO modules) need GLib by
    # soname and have no RUNPATH: had they loaded it first, the system's
    # older copy would stand in for the bundled one. As direct dependencies
    # of the binary, the bundled GLib libraries are always loaded first.
    needed = subprocess.run([patchelf, "--print-needed", str(binary)], check=True, capture_output=True,
                            text=True).stdout.split()
    for soname in GLIB_FAMILY:
        if soname in bundled and soname not in needed:
            subprocess.run([patchelf, "--add-needed", soname, str(binary)], check=True)
    for path, origin in ([(binary, "$ORIGIN/../lib"), (loaders / svg.name, "$ORIGIN/../../..")] +
                         [(libdir / name, "$ORIGIN/.." if name.startswith("fallback/") else "$ORIGIN")
                          for name in bundled]):
        subprocess.run([patchelf, "--set-rpath", origin, str(path)], check=True)
    # The loader cache, relative to usr/lib/reze (gdk-pixbuf finds it from
    # /proc/self/exe: bin/../lib/gdk-pixbuf-2.0/2.10.0/loaders.cache).
    query = subprocess.run([str(runtime / "bin/gdk-pixbuf-query-loaders"), str(loaders / svg.name)], check=True,
                           capture_output=True, text=True, env=dict(os.environ, LD_LIBRARY_PATH=str(runtime / "lib"))).stdout
    cache = query.replace(f'"{loaders / svg.name}"', f'"lib/gdk-pixbuf-2.0/2.10.0/loaders/{svg.name}"')
    if "lib/gdk-pixbuf-2.0/2.10.0/loaders/" not in cache or str(appdir) in cache:
        sys.exit("could not write the relative gdk-pixbuf loader cache")
    (libdir / "gdk-pixbuf-2.0/2.10.0/loaders.cache").write_text(cache)
    schemas = reze / "share/glib-2.0/schemas"
    schemas.mkdir(parents=True)
    for schema in sorted((runtime / "share/glib-2.0/schemas").glob("org.gtk.gtk4.*.xml")):
        shutil.copy2(schema, schemas / schema.name)
    subprocess.run([str(runtime / "bin/glib-compile-schemas"), str(schemas)], check=True,
                   env=dict(os.environ, LD_LIBRARY_PATH=str(runtime / "lib")))
    # Licences: the libraries are LGPL; their versions and sources.
    versions = (runtime / "VERSIONS").read_text() if (runtime / "VERSIONS").is_file() else ""
    (appdir / "usr/share/licenses/reze/BUNDLED-LIBRARIES.txt").write_text(
        "This AppImage carries GTK 4 and the libraries below (LGPL-2.1-or-later and\n"
        "compatible licences), built from unmodified upstream sources by\n"
        "packaging/linux/bundled/build-runtime.sh in Reze's repository.\n\n"
        + versions + "\nBundled files:\n" + "".join(f"  {name}\n" for name in bundled))
    return bundled


def build_appimage(args) -> Path:
    gtk, engine = binaries(args)
    ver = version()
    tool = args.tool or shutil.which("appimagetool")
    if not tool:
        sys.exit("appimagetool is required (see packaging/linux/README.md)")
    out = args.out / f"Reze-{ver}-x86_64.AppImage"
    with tempfile.TemporaryDirectory(dir=args.out) as work:
        appdir = staging.stage(Path(work) / "Reze.AppDir", "appimage", gtk, engine)
        if args.runtime_prefix:
            bundle_runtime(appdir, args.runtime_prefix)
        runtime = APPRUN_RUNTIME.replace("@GLIB_MINOR@", str(glib_minor(args.runtime_prefix))) if args.runtime_prefix else ""
        (appdir / "AppRun").write_text(APPRUN.replace("@RUNTIME@", runtime))
        (appdir / "AppRun").chmod(0o755)
        shutil.copyfile(appdir / f"usr/share/applications/{APP_ID}.desktop", appdir / f"{APP_ID}.desktop")
        shutil.copyfile(appdir / f"usr/share/icons/hicolor/256x256/apps/{APP_ID}.png", appdir / f"{APP_ID}.png")
        (appdir / ".DirIcon").symlink_to(f"{APP_ID}.png")
        env = dict(os.environ, ARCH="x86_64", APPIMAGE_EXTRACT_AND_RUN="1", VERSION=ver)
        command = [str(tool), "--no-appstream", str(appdir), str(out)]
        if args.runtime:
            command[1:1] = ["--runtime-file", str(args.runtime)]
        subprocess.run(command, check=True, env=env)
    out.chmod(0o755)
    return out


# ── Tarball, spec, PKGBUILD, Flatpak ────────────────────────────────────

def tarball_name(ver: str) -> str:
    return f"reze-{ver}-x86_64.tar.gz"


def build_tarball(args) -> Path:
    gtk, engine = binaries(args)
    ver = version()
    out = args.out / tarball_name(ver)
    epoch = int(os.environ.get("SOURCE_DATE_EPOCH", "0")) or None
    with tempfile.TemporaryDirectory(dir=args.out) as work:
        top = Path(work) / f"reze-{ver}"
        staging.stage(top, "tarball", gtk, engine)

        def normalise(info: tarfile.TarInfo) -> tarfile.TarInfo:
            info.uid = info.gid = 0
            info.uname = info.gname = "root"
            if epoch:
                info.mtime = epoch
            return info

        with tarfile.open(out, "w:gz", compresslevel=9) as tar:
            tar.add(top, arcname=top.name, filter=normalise)
    return out


def release_url(ver: str, name: str) -> str:
    return f"{HOMEPAGE}/releases/download/v{ver}/{name}"


def tarball_sha(args, ver: str) -> str:
    path = args.out / tarball_name(ver)
    if args.sha256:
        return args.sha256
    if path.is_file():
        return sha256(path)
    sys.exit(f"{path} is missing: build the tarball first or pass --sha256")


def render(template: str, **values: str) -> str:
    text = (HERE / template).read_text()
    for key, value in values.items():
        text = text.replace(f"@{key}@", value)
    leftover = re.findall(r"@[A-Z_]+@", text)
    if leftover:
        sys.exit(f"{template}: unfilled {sorted(set(leftover))}")
    return text


def build_rpm_spec(args) -> Path:
    ver = version()
    out = args.out / "reze.spec"
    import datetime
    when = datetime.datetime.fromtimestamp(int(os.environ.get("SOURCE_DATE_EPOCH", "0")) or
                                           datetime.datetime.now().timestamp(), datetime.timezone.utc)
    out.write_text(render("rpm/reze.spec.in", VERSION=staging.rpm_version(ver), UPSTREAM_VERSION=ver, URL=HOMEPAGE, DATE=when.strftime("%a %b %d %Y"),
                          SOURCE=release_url(ver, tarball_name(ver)), SUMMARY=SUMMARY,
                          DESCRIPTION="\n".join(wrap(DESCRIPTION))))
    return out


def build_pkgbuild(args) -> Path:
    """The AUR's reze-bin (PKGBUILD + .SRCINFO, downloads the release
    tarball) and arch/PKGBUILD for Reze's own pacman repository (package
    reze, built by CI next to a copy of the tarball)."""
    ver = version()
    sha = tarball_sha(args, ver)
    common = dict(VERSION=staging.arch_version(ver), UPSTREAM_VERSION=ver, URL=HOMEPAGE,
                  SOURCE=release_url(ver, tarball_name(ver)), SHA256=sha, SUMMARY=SUMMARY, MAINTAINER=MAINTAINER)
    aur = dict(common, PKGNAME="reze-bin", PROVIDES="'reze' 'super-md'", CONFLICTS="'reze' 'super-md' 'super-md-bin'",
               REPLACES="'super-md-bin'", INSTALL_KIND="arch",
               PURPOSE="AUR package: updated by an AUR helper.")
    repo = dict(common, PKGNAME="reze", PROVIDES="'super-md'", CONFLICTS="'reze-bin' 'super-md' 'super-md-bin'",
                REPLACES="'super-md'", INSTALL_KIND="pacman",
                PURPOSE="Reze's pacman repository (https://yashmahawa.github.io/reze/arch): updated by pacman -Syu.")
    folder = args.out / "aur"
    folder.mkdir(exist_ok=True)
    (folder / "PKGBUILD").write_text(render("aur/PKGBUILD.in", **aur))
    (folder / ".SRCINFO").write_text(render("aur/SRCINFO.in", **common))
    (args.out / "arch").mkdir(exist_ok=True)
    (args.out / "arch/PKGBUILD").write_text(render("aur/PKGBUILD.in", **repo))
    return folder


def build_flatpak(args) -> Path:
    ver = version()
    out = args.out / f"{APP_ID}.yml"
    out.write_text(render("flatpak/dev.agichaos.Reze.yml.in", VERSION=ver,
                          SOURCE=release_url(ver, tarball_name(ver)), SHA256=tarball_sha(args, ver)))
    return out


# ── Checksums and signature ─────────────────────────────────────────────

def build_sums(args) -> Path:
    folder: Path = args.dir
    names = sorted(p.name for p in folder.iterdir()
                   if p.is_file() and not p.name.startswith(".") and p.name not in (SUMS, SUMS + ".sig"))
    sums = folder / SUMS
    sums.write_text("".join(f"{sha256(folder / name)}  {name}\n" for name in names))
    key = args.key or os.environ.get("SUPERMD_UPDATE_SIGNING_KEY_FILE")
    if key:
        signature = folder / (SUMS + ".sig")
        subprocess.run(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key,
                        "-in", str(sums), "-out", str(signature)], check=True)
        if args.public:
            verify_signature(sums, signature, args.public, der=True)
        else:
            public = (ROOT / "packaging/keys/update-signing.pub").read_text().strip()
            verify_signature(sums, signature, public)
    return sums


def verify_signature(sums: Path, signature: Path, public_b64: str, der: bool = False) -> None:
    """Check the .sig with the committed public key, exactly as the app will."""
    import base64
    raw = base64.b64decode(public_b64)
    der = raw if der else bytes.fromhex("302a300506032b6570032100") + raw
    with tempfile.NamedTemporaryFile(suffix=".der", dir=sums.parent) as pub:
        pub.write(der)
        pub.flush()
        subprocess.run(["openssl", "pkeyutl", "-verify", "-pubin", "-keyform", "DER", "-inkey", pub.name,
                        "-rawin", "-in", str(sums), "-sigfile", str(signature)],
                       check=True, stdout=subprocess.DEVNULL)


# ── Signed apt repository (served from GitHub Pages) ────────────────────

def deb_fields(deb: Path) -> str:
    return subprocess.run(["dpkg-deb", "-f", str(deb)], check=True, capture_output=True, text=True).stdout.rstrip("\n")


TRANSITIONAL = "super-md"


def build_transitional_deb(reze_deb: Path, pool: Path) -> Path:
    """An empty super-md package that depends on reze, so `apt upgrade` on a
    machine with Super MD's package moves it to Reze (Super MD's old name,
    kept in the repository only, for the release after the rename)."""
    version = subprocess.run(["dpkg-deb", "-f", str(reze_deb), "Version"], check=True, capture_output=True,
                             text=True).stdout.strip()
    with tempfile.TemporaryDirectory() as work:
        root = Path(work) / "root"
        (root / "DEBIAN").mkdir(parents=True)
        (root / "DEBIAN/control").write_text("\n".join([
            f"Package: {TRANSITIONAL}",
            f"Version: {version}",
            "Architecture: all",
            f"Maintainer: {MAINTAINER}",
            f"Depends: reze (>= {version})",
            "Section: oldlibs",
            "Priority: optional",
            f"Homepage: {HOMEPAGE}",
            "Description: transitional package: Super MD is now Reze",
            " This empty package installs reze and can be removed afterwards.",
        ]) + "\n")
        out = pool / f"{TRANSITIONAL}_{version.replace('~', '-')}_all.deb"
        subprocess.run(["dpkg-deb", "--root-owner-group", "-Zxz", "--build", str(root), str(out)], check=True,
                       capture_output=True)
    return out


def build_apt_repo(args) -> Path:
    repo: Path = args.repo
    pool = repo / "pool/main/r/reze"
    pool.mkdir(parents=True, exist_ok=True)
    for deb in sorted(args.debs.glob("reze_*_amd64.deb")):
        shutil.copy2(deb, pool / deb.name)
    debs = sorted(pool.glob("reze_*_amd64.deb"), key=lambda p: version_key(p.name))
    for old in debs[: -args.keep]:
        old.unlink()
    debs = debs[-args.keep:]
    if not debs:
        sys.exit("No .deb files to publish")
    for old in pool.glob(f"{TRANSITIONAL}_*_all.deb"):
        old.unlink()
    if args.transitional:
        debs.append(build_transitional_deb(debs[-1], pool))

    entries = []
    for deb in debs:
        data = deb.read_bytes()
        entries.append("\n".join([
            deb_fields(deb),
            f"Filename: {deb.relative_to(repo).as_posix()}",
            f"Size: {len(data)}",
            f"MD5sum: {hashlib.md5(data).hexdigest()}",
            f"SHA256: {hashlib.sha256(data).hexdigest()}",
        ]))
    packages = ("\n\n".join(entries) + "\n").encode()
    binary = repo / "dists/stable/main/binary-amd64"
    binary.mkdir(parents=True, exist_ok=True)
    (binary / "Packages").write_bytes(packages)
    buffer = io.BytesIO()
    with gzip.GzipFile(fileobj=buffer, mode="wb", mtime=0) as handle:
        handle.write(packages)
    (binary / "Packages.gz").write_bytes(buffer.getvalue())

    dist = repo / "dists/stable"
    files = [p for p in sorted(dist.rglob("*")) if p.is_file() and p.name not in ("Release", "InRelease", "Release.gpg")]
    import email.utils
    lines = [
        "Origin: Reze", "Label: Reze", "Suite: stable", "Codename: stable",
        "Architectures: amd64", "Components: main", f"Description: {SUMMARY}",
        f"Date: {email.utils.formatdate(usegmt=True)}",
        "SHA256:",
    ]
    for path in files:
        data = path.read_bytes()
        lines.append(f" {hashlib.sha256(data).hexdigest()} {len(data):>10} {path.relative_to(dist).as_posix()}")
    release = dist / "Release"
    release.write_text("\n".join(lines) + "\n")
    gpg = ["gpg", "--batch", "--yes", "--local-user", args.key_id]
    if args.passphrase_file:
        gpg += ["--pinentry-mode", "loopback", "--passphrase-file", str(args.passphrase_file)]
    subprocess.run([*gpg, "--clearsign", "--output", str(dist / "InRelease"), str(release)], check=True)
    subprocess.run([*gpg, "--armor", "--detach-sign", "--output", str(dist / "Release.gpg"), str(release)], check=True)
    subprocess.run(["gpg", "--batch", "--yes", "--export", "--output", str(repo / "reze-archive-keyring.gpg"), args.key_id],
                   check=True)
    (repo / "reze.sources").write_text(
        "Types: deb\n"
        f"URIs: {args.url}\n"
        "Suites: stable\nComponents: main\nArchitectures: amd64\n"
        "Signed-By: /usr/share/keyrings/reze-archive-keyring.gpg\n"
    )
    return repo


# ── Signed pacman and dnf repositories (served from GitHub Pages) ───────

PACMAN_PACKAGE = re.compile(r"reze-(\d+\.\d+\.\d+(?:[A-Za-z][0-9A-Za-z.]*)?)-(\d+)-x86_64\.pkg\.tar\.zst$")
RPM_PACKAGE = re.compile(r"reze-(\d+\.\d+\.\d+(?:~[0-9A-Za-z.]+)?)-(\d+)\.[^.]+\.x86_64\.rpm$")


def pacman_key(name: str) -> tuple:
    """Order reze-<pkgver>-<pkgrel>-x86_64.pkg.tar.zst like vercmp (0.7.0beta.1 < 0.7.0)."""
    match = PACMAN_PACKAGE.match(name)
    if not match:
        return (0,)
    base, pre = re.fullmatch(r"(\d+\.\d+\.\d+)(.*)", match.group(1)).groups()
    try:
        return (1, staging.version_key(f"{base}-{pre}" if pre else base), int(match.group(2)))
    except ValueError:
        return (0,)


def rpm_key(name: str) -> tuple:
    """Order reze-<version>-<release>.<dist>.x86_64.rpm like rpm (0.7.0~beta.1 < 0.7.0)."""
    match = RPM_PACKAGE.match(name)
    if not match:
        return (0,)
    try:
        return (1, staging.version_key(match.group(1).replace("~", "-", 1)), int(match.group(2)))
    except ValueError:
        return (0,)


def gpg_command(args) -> list[str]:
    command = ["gpg", "--batch", "--yes", "--local-user", args.key_id]
    if getattr(args, "passphrase_file", None):
        command += ["--pinentry-mode", "loopback", "--passphrase-file", str(args.passphrase_file)]
    return command


def collect(source: Path, repo: Path, pattern: re.Pattern, key, keep: int) -> tuple[list[Path], list[Path]]:
    """Copy new packages into repo, drop all but the newest `keep`; (kept, added)."""
    repo.mkdir(parents=True, exist_ok=True)
    added = []
    for package in sorted(source.iterdir()):
        if pattern.match(package.name):
            shutil.copy2(package, repo / package.name)
            added.append(repo / package.name)
    packages = sorted((p for p in repo.iterdir() if pattern.match(p.name)), key=lambda p: key(p.name))
    for old in packages[:-keep]:
        old.unlink()
        for leftover in (old.with_name(old.name + ".sig"),):
            leftover.unlink(missing_ok=True)
    packages = packages[-keep:]
    if not packages:
        sys.exit(f"No packages to publish from {source}")
    return packages, [p for p in added if p in packages]


def build_pacman_repo(args) -> Path:
    repo: Path = args.repo
    packages, added = collect(args.pkgs, repo, PACMAN_PACKAGE, pacman_key, args.keep)
    for package in packages:
        signature = package.with_name(package.name + ".sig")
        if package in added or not signature.is_file():
            subprocess.run([*gpg_command(args), "--detach-sign", "--no-armor", "--output", str(signature), str(package)],
                           check=True)
    for old in repo.glob(f"{TRANSITIONAL}-[0-9]*.pkg.tar.zst*"):
        old.unlink()  # Super MD's packages; reze replaces them
    # The database lists the newest package; older files stay for downgrades.
    for old in repo.glob(f"{args.name}.db*"):
        old.unlink()
    for old in repo.glob(f"{args.name}.files*"):
        old.unlink()
    env = dict(os.environ, GPGKEY=args.key_id)
    subprocess.run(["repo-add", "--sign", "--key", args.key_id, str(repo / f"{args.name}.db.tar.gz"), str(packages[-1])],
                   check=True, env=env)
    # GitHub Pages does not serve symlinks: replace them with copies.
    for link in [p for p in repo.iterdir() if p.is_symlink()]:
        target = link.resolve()
        link.unlink()
        shutil.copy2(target, link)
    # A pacman.conf still naming Super MD's [super-md] section reads the same
    # database under that name; reze replaces=('super-md'), so -Syu moves it.
    for alias in args.alias:
        for suffix in (".db", ".db.sig", ".db.tar.gz", ".db.tar.gz.sig", ".files", ".files.sig",
                       ".files.tar.gz", ".files.tar.gz.sig"):
            source = repo / f"{args.name}{suffix}"
            if source.is_file():
                shutil.copy2(source, repo / f"{alias}{suffix}")
    return repo


def build_rpm_repo(args) -> Path:
    repo: Path = args.repo
    packages, added = collect(args.rpms, repo, RPM_PACKAGE, rpm_key, args.keep)
    if added:
        subprocess.run(["rpmsign", "--addsign", "--define", f"_gpg_name {args.key_id}", *map(str, added)], check=True)
    # Super MD's packages: reze obsoletes them, and the index lists every file.
    for old in repo.glob(f"{TRANSITIONAL}-[0-9]*.rpm"):
        old.unlink()
    shutil.rmtree(repo / "repodata", ignore_errors=True)
    subprocess.run(["createrepo_c", "--quiet", str(repo)], check=True)
    repomd = repo / "repodata/repomd.xml"
    subprocess.run([*gpg_command(args), "--armor", "--detach-sign", "--output", str(repomd) + ".asc", str(repomd)],
                   check=True)
    (args.repo_file or repo.parent.parent / "reze.repo").write_text(
        "[reze]\n"
        "name=Reze\n"
        f"baseurl={args.url}\n"
        "enabled=1\n"
        "gpgcheck=1\n"
        "repo_gpgcheck=1\n"
        f"gpgkey={args.key_url}\n"
        "metadata_expire=6h\n"
    )
    return repo


def build_repo_key(args) -> Path:
    subprocess.run(["gpg", "--batch", "--yes", "--armor", "--export", "--output", str(args.out_file), args.key_id], check=True)
    return args.out_file


def version_key(name: str) -> tuple:
    """Sort reze_<cargo version>_amd64.deb by version, betas before their release."""
    match = re.match(r"reze_([^_]+)_amd64\.deb$", name)
    try:
        return (1, staging.version_key(match.group(1).replace("~", "-", 1))) if match else (0,)
    except ValueError:
        return (0,)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    commands = parser.add_subparsers(dest="command", required=True)

    def command(name: str, *, needs_binaries: bool = False, out: bool = True) -> argparse.ArgumentParser:
        sub = commands.add_parser(name)
        if out:
            sub.add_argument("--out", type=Path, default=ROOT / "dist/linux")
        if needs_binaries:
            sub.add_argument("--gtk", type=Path)
            sub.add_argument("--engine", type=Path)
        return sub

    command("deb", needs_binaries=True)
    appimage = command("appimage", needs_binaries=True)
    appimage.add_argument("--tool", type=Path, help="appimagetool")
    appimage.add_argument("--runtime", type=Path, help="AppImage type2 runtime (otherwise appimagetool fetches it)")
    appimage.add_argument("--gtk-runtime", dest="runtime_prefix", type=Path,
                          help="bundle this GTK runtime (bundled/build-runtime.sh's PREFIX) for older systems")
    command("tarball", needs_binaries=True)
    command("rpm-spec")
    for name in ("pkgbuild", "flatpak"):
        command(name).add_argument("--sha256", help="tarball SHA-256 (default: hash dist's tarball)")
    sums = command("sums", out=False)
    sums.add_argument("--dir", type=Path, default=ROOT / "dist/linux")
    sums.add_argument("--key", help="Ed25519 private key (PEM) to sign with; or $SUPERMD_UPDATE_SIGNING_KEY_FILE")
    sums.add_argument("--public", help="check against this DER public key (base64) instead of the release key; for tests")
    apt = command("apt-repo", out=False)
    apt.add_argument("--debs", type=Path, default=ROOT / "dist/linux")
    apt.add_argument("--repo", type=Path, required=True, help="the apt/ folder of the Pages site")
    apt.add_argument("--key-id", required=True, help="GPG key that signs the repository")
    apt.add_argument("--passphrase-file", type=Path)
    apt.add_argument("--keep", type=int, default=3, help="versions to keep in the pool")
    apt.add_argument("--url", default="https://yashmahawa.github.io/reze/apt")
    apt.add_argument("--no-transitional", dest="transitional", action="store_false",
                     help="leave out the transitional super-md package (once the rename is a release behind)")
    pacman = command("pacman-repo", out=False)
    pacman.add_argument("--pkgs", type=Path, default=ROOT / "dist/linux", help="folder with reze-*.pkg.tar.zst")
    pacman.add_argument("--repo", type=Path, required=True, help="the arch/x86_64/ folder of the Pages site")
    pacman.add_argument("--name", default="reze", help="repository name ([reze] in pacman.conf)")
    pacman.add_argument("--alias", action="append", default=["super-md"],
                        help="also serve the database under this repository name (Super MD's, for one release)")
    rpm = command("rpm-repo", out=False)
    rpm.add_argument("--rpms", type=Path, default=ROOT / "dist/linux", help="folder with reze-*.x86_64.rpm")
    rpm.add_argument("--repo", type=Path, required=True, help="the rpm/fedora/x86_64/ folder of the Pages site")
    rpm.add_argument("--repo-file", type=Path, help="where to write reze.repo (default: rpm/reze.repo)")
    rpm.add_argument("--url", default=f"{PAGES}/rpm/fedora/x86_64")
    rpm.add_argument("--key-url", default=f"{PAGES}/reze.asc")
    for sub in (pacman, rpm):
        sub.add_argument("--key-id", required=True, help="GPG key that signs the packages and metadata")
        sub.add_argument("--passphrase-file", type=Path)
        sub.add_argument("--keep", type=int, default=3, help="versions to keep")
    key = command("repo-key", out=False)
    key.add_argument("--key-id", required=True)
    key.add_argument("--out", dest="out_file", type=Path, required=True, help="armoured public key to write")
    args = parser.parse_args(argv)

    if getattr(args, "out", None):
        args.out.mkdir(parents=True, exist_ok=True)
        args.out = args.out.resolve()
    built = {
        "deb": build_deb, "appimage": build_appimage, "tarball": build_tarball, "rpm-spec": build_rpm_spec,
        "pkgbuild": build_pkgbuild, "flatpak": build_flatpak, "sums": build_sums, "apt-repo": build_apt_repo,
        "pacman-repo": build_pacman_repo, "rpm-repo": build_rpm_repo, "repo-key": build_repo_key,
    }[args.command](args)
    print(built)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
