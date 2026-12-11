"""Find cloudflared, or install Cloudflare's official static binary without sudo.

Shared by the desktop app (Settings › AI agents › Cloud MCP runs
``super-md agent cloudflared --install --progress``) and the HTTP MCP server's
``--quick-tunnel`` mode, so both look in the same places and install to the
same private folder:

1. ``cloudflared`` on PATH (``SUPERMD_CLOUDFLARED_SEARCH_PATH`` replaces PATH
   for this lookup, which lets tests point it at an empty folder);
2. ``~/.local/bin/cloudflared``;
3. ``$XDG_DATA_HOME/super-md/bin/cloudflared`` (where this module installs).

The download comes from Cloudflare's GitHub releases. Its SHA-256 must match
the digest GitHub reports for the release asset and, when present, the
checksum Cloudflare lists in the release notes; the binary must then run
``--version``. Nothing is installed system-wide.
"""
from __future__ import annotations

import hashlib
import json
import os
import platform
import re
import socket
import ssl
import stat
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path
from typing import Callable

RELEASE_API = "https://api.github.com/repos/cloudflare/cloudflared/releases/latest"
DOWNLOAD = "https://github.com/cloudflare/cloudflared/releases/download/{tag}/{asset}"
_ARCHES = {"x86_64": "amd64", "amd64": "amd64", "aarch64": "arm64", "arm64": "arm64",
           "armv7l": "arm", "armv6l": "arm", "i686": "386", "i386": "386"}
_TAG = re.compile(r"^[0-9A-Za-z.\-]{1,40}$")
_MAX_BINARY = 200 * 1024 * 1024
_USER_AGENT = "super-md-cloudflared-setup"


class SetupError(RuntimeError):
    """A readable reason the install failed; ``kind`` is offline, verify or other."""

    def __init__(self, message: str, kind: str = "other"):
        super().__init__(message)
        self.kind = kind


def binary_name() -> str:
    return "cloudflared.exe" if sys.platform == "win32" else "cloudflared"


def data_bin_dir() -> Path:
    if sys.platform == "win32":
        base = Path(os.environ.get("LOCALAPPDATA") or Path.home() / "AppData/Local")
        return base / "Super MD" / "bin"
    base = os.environ.get("XDG_DATA_HOME") or os.path.join(os.path.expanduser("~"), ".local/share")
    return Path(base) / "super-md" / "bin"


def asset_name(machine: str | None = None) -> str:
    machine = (machine or platform.machine()).lower()
    arch = _ARCHES.get(machine)
    if arch is None:
        raise SetupError(f"Cloudflare does not publish cloudflared for this processor ({machine}).")
    if sys.platform == "win32":
        arch = {"amd64": "amd64", "386": "386", "arm64": "amd64"}.get(arch)
        if arch is None:
            raise SetupError(f"Cloudflare does not publish cloudflared for this processor ({machine}).")
        return f"cloudflared-windows-{arch}.exe"
    return f"cloudflared-linux-{arch}"


def _executable(path: Path) -> bool:
    """A cloudflared the tunnel may run: an executable regular file named
    cloudflared (after following links) that only its owner or root can change,
    so a binary planted by another user, or a world-writable one, is skipped."""
    try:
        target = path.resolve(strict=True)
        info = target.stat()
    except (OSError, RuntimeError):
        return False
    if not stat.S_ISREG(info.st_mode) or not target.name.lower().startswith("cloudflared"):
        return False
    if not os.access(target, os.X_OK):
        return False
    if sys.platform != "win32":
        if info.st_mode & 0o022 or info.st_uid not in (0, os.getuid()):
            return False
        link = path.lstat()
        if stat.S_ISLNK(link.st_mode) and link.st_uid not in (0, os.getuid()):
            return False
    return True


def candidates() -> list[Path]:
    search = os.environ.get("SUPERMD_CLOUDFLARED_SEARCH_PATH")
    dirs = (search if search is not None else os.environ.get("PATH", "")).split(os.pathsep)
    name = binary_name()
    # Relative PATH entries ("", ".", "bin") name whatever folder the agent
    # happens to run in: never search them, on any platform.
    found = [Path(d) / name for d in dirs if d and Path(d).is_absolute()]
    if sys.platform != "win32":
        found.append(Path.home() / ".local/bin" / name)
    found.append(data_bin_dir() / name)
    return found


def find() -> Path | None:
    for path in candidates():
        if _executable(path):
            return path
    return None


def version(path: Path, timeout: float = 15) -> str:
    try:
        out = subprocess.run([str(path), "--version"], capture_output=True, text=True, timeout=timeout,
                             stdin=subprocess.DEVNULL)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise SetupError(f"The downloaded cloudflared does not run: {error}", "verify") from None
    text = (out.stdout or out.stderr).strip().splitlines()
    if out.returncode != 0 or not text or not text[0].startswith("cloudflared version"):
        raise SetupError("The downloaded cloudflared does not run on this computer.", "verify")
    return text[0]


def _context() -> ssl.SSLContext:
    try:
        try:
            from .network_tls import client_context
        except ImportError:
            from network_tls import client_context
        return client_context()
    except ImportError:  # certifi missing: the platform's roots still verify GitHub
        return ssl.create_default_context()


def _open(url: str, timeout: float):
    request = urllib.request.Request(url, headers={"User-Agent": _USER_AGENT,
                                                   "Accept": "application/vnd.github+json"
                                                   if url.startswith("https://api.") else "*/*"})
    opener = urllib.request.build_opener(urllib.request.HTTPSHandler(context=_context()))
    try:
        return opener.open(request, timeout=timeout)
    except urllib.error.HTTPError as error:
        if error.code in (403, 429):
            raise SetupError("GitHub is limiting downloads from this network right now. Try again in a few minutes.") from None
        raise SetupError(f"GitHub answered HTTP {error.code} for {url}.") from None
    except (urllib.error.URLError, socket.timeout, TimeoutError, ConnectionError) as error:
        reason = getattr(error, "reason", error)
        raise SetupError(
            f"Could not reach GitHub to download cloudflared. Check your internet connection. ({reason})",
            "offline") from None


def release_info(asset: str, fetch: Callable[[str], dict] | None = None) -> tuple[str, str]:
    """The latest release tag and the asset's expected SHA-256 (hex)."""
    if fetch is None:
        def fetch(url):
            with _open(url, 20) as response:
                return json.loads(response.read(2_000_000).decode("utf-8"))
    try:
        data = fetch(RELEASE_API)
    except (ValueError, UnicodeError):
        raise SetupError("GitHub returned an unreadable release list.") from None
    tag = data.get("tag_name") if isinstance(data, dict) else None
    if not isinstance(tag, str) or not _TAG.match(tag):
        raise SetupError("GitHub returned an unreadable release list.")
    digest = None
    for item in data.get("assets") or ():
        if isinstance(item, dict) and item.get("name") == asset:
            value = str(item.get("digest") or "")
            if value.startswith("sha256:"):
                digest = value[7:].lower()
    body = str(data.get("body") or "")
    match = re.search(rf"(?m)^\s*{re.escape(asset)}:\s*([0-9a-fA-F]{{64}})\s*$", body)
    noted = match.group(1).lower() if match else None
    if digest and noted and digest != noted:
        raise SetupError("The release's published checksums disagree; not installing.", "verify")
    expected = digest or noted
    if not expected or not re.fullmatch(r"[0-9a-f]{64}", expected):
        raise SetupError(f"Cloudflare's release {tag} lists no checksum for {asset}; not installing.", "verify")
    return tag, expected


def install(progress: Callable[[int, int], None] | None = None, machine: str | None = None,
            fetch: Callable[[str], dict] | None = None, opener: Callable[[str, float], object] | None = None) -> Path:
    """Download, verify and install cloudflared into ``data_bin_dir()``."""
    asset = asset_name(machine)
    tag, expected = release_info(asset, fetch)
    target_dir = data_bin_dir()
    target_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    if sys.platform != "win32":
        # Only this user may replace the binary the tunnel runs.
        os.chmod(target_dir, 0o700)
    target = target_dir / binary_name()
    suffix = ".exe" if sys.platform == "win32" else ""
    partial = target_dir / f".cloudflared.{os.getpid()}.partial{suffix}"
    digest = hashlib.sha256()
    try:
        with (opener or _open)(DOWNLOAD.format(tag=tag, asset=asset), 60) as response, \
                open(partial, "wb") as out:
            total = int(response.headers.get("Content-Length") or 0)
            done = 0
            if progress:
                progress(0, total)
            while True:
                try:
                    chunk = response.read(256 * 1024)
                except (OSError, socket.timeout) as error:
                    raise SetupError(f"The download stopped: {error}. Check your connection and try again.",
                                     "offline") from None
                if not chunk:
                    break
                done += len(chunk)
                if done > _MAX_BINARY:
                    raise SetupError("The download is far larger than cloudflared should be; stopped.", "verify")
                digest.update(chunk)
                out.write(chunk)
                if progress:
                    progress(done, total)
            out.flush()
            os.fsync(out.fileno())
        if total and done != total:
            raise SetupError("The download was cut short. Check your connection and try again.", "offline")
        if digest.hexdigest() != expected:
            raise SetupError("The downloaded cloudflared does not match Cloudflare's checksum; deleted it.", "verify")
        partial.chmod(stat.S_IRWXU | stat.S_IRGRP | stat.S_IXGRP | stat.S_IROTH | stat.S_IXOTH)
        version(partial)
        os.replace(partial, target)
    finally:
        partial.unlink(missing_ok=True)
    return target


def ensure(progress: Callable[[int, int], None] | None = None) -> tuple[Path, bool]:
    """``(path, installed_now)``: an existing cloudflared, or a fresh install."""
    found = find()
    if found is not None:
        return found, False
    return install(progress), True


def main(argv: list[str] | None = None) -> int:
    """``super-md agent cloudflared [--install] [--progress]``: one JSON line on stdout."""
    import argparse
    parser = argparse.ArgumentParser(prog="super-md agent cloudflared",
                                     description="Find cloudflared, or install it into Super MD's data folder")
    parser.add_argument("--install", action="store_true", help="Download it from Cloudflare's GitHub releases if missing")
    parser.add_argument("--progress", action="store_true", help="Write 'progress DONE TOTAL' lines to stderr")
    args = parser.parse_args(argv)

    last = [-1]

    def report(done: int, total: int) -> None:
        step = done * 100 // total if total else done // (1024 * 1024)
        if step != last[0]:
            last[0] = step
            print(f"progress {done} {total}", file=sys.stderr, flush=True)

    try:
        if args.install:
            path, installed = ensure(report if args.progress else None)
        else:
            path, installed = find(), False
            if path is None:
                print(json.dumps({"ok": False, "error": {"kind": "missing", "message": "cloudflared is not installed"}}))
                return 1
        result = {"ok": True, "path": str(path), "installed": installed, "version": version(path)}
    except SetupError as error:
        print(json.dumps({"ok": False, "error": {"kind": error.kind, "message": str(error)}}))
        return 1
    except OSError as error:
        print(json.dumps({"ok": False, "error": {"kind": "other", "message": f"Could not install cloudflared: {error}"}}))
        return 1
    print(json.dumps(result))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
