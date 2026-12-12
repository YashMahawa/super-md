"""Python packages on demand: nothing ships with the app.

Android wheels come from Chaquopy's index (the same builds the app used to bundle),
checked against the SHA-256 digests pinned in reze_wheel_hashes (Chaquopy publishes
none, and the runner loads their native libraries); pure-Python ones come from PyPI,
checked against the SHA-256 PyPI publishes. Downloads only follow HTTPS to these
hosts, and every file a wheel unpacks must stay inside the private folder the
runner puts on sys.path.
"""
import email.parser
import hashlib
import html.parser
import json
import os
import re
import shutil
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
import zipfile

from reze_wheel_hashes import CHAQUOPY_SHA256

CHAQUOPY = "https://chaquo.com/pypi-13.1/"
PYPI = "https://pypi.org/pypi/{}/json"
AGENT = {"User-Agent": "Reze-Android"}
# Import names that differ from the package that provides them.
PROVIDERS = {
    "PIL": "pillow", "sklearn": "scikit-learn", "yaml": "pyyaml", "cv2": "opencv-python",
    "bs4": "beautifulsoup4", "dateutil": "python-dateutil", "skimage": "scikit-image",
}


# Pins that keep pure-Python dependencies in step with the older Android
# builds (matplotlib 3.8 calls pyparsing APIs that 3.2+ warns about).
CONSTRAINTS = {"pyparsing": "<3.2"}


def normalize(name):
    return re.sub(r"[-_.]+", "-", name).lower()


def provider(module):
    return PROVIDERS.get(module, module)


HOSTS = {"chaquo.com", "pypi.org", "files.pythonhosted.org"}
# A wheel may unpack to at most this much (the largest Android build is ~60 MB).
MAX_UNPACKED = 1024 * 1024 * 1024
OFFLINE = "Couldn't reach the package index. Check the connection and try again."


def _allowed(url):
    parts = urllib.parse.urlsplit(url)
    return parts.scheme == "https" and (parts.hostname or "").lower() in HOSTS


class _Redirects(urllib.request.HTTPRedirectHandler):
    """Every redirect hop stays on HTTPS and on the package hosts."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if not _allowed(newurl):
            raise ValueError("refused a redirect to " + urllib.parse.urlsplit(newurl).netloc)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


_OPENER = urllib.request.build_opener(_Redirects)


def _fetch(url, limit=400 * 1024 * 1024):
    if not _allowed(url):
        raise ValueError("refused to download from " + urllib.parse.urlsplit(url).netloc)
    with _OPENER.open(urllib.request.Request(url, headers=AGENT), timeout=60) as response:
        data = response.read(limit + 1)
    if len(data) > limit:
        raise ValueError("download is too large")
    return data


def _index(url):
    """An index page, None when the package isn't there (404); offline raises."""
    try:
        return _fetch(url)
    except urllib.error.HTTPError as error:
        if error.code in (404, 410):
            return None
        raise ConnectionError(OFFLINE) from error
    except (urllib.error.URLError, OSError) as error:
        raise ConnectionError(OFFLINE) from error


def _tools(home):
    """`packaging` reads versions and markers; it lives apart from the user's packages."""
    tools = os.path.join(home, "tools")
    if tools not in sys.path:
        sys.path.insert(0, tools)
    try:
        import packaging.requirements  # noqa: F401
    except ImportError:
        os.makedirs(tools, exist_ok=True)
        _install_file(_pypi_wheel("packaging", None), tools, home)
        import importlib
        importlib.invalidate_caches()
        import packaging.requirements  # noqa: F401


class _Links(html.parser.HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = []

    def handle_starttag(self, tag, attrs):
        if tag == "a":
            href = dict(attrs).get("href") or ""
            if href.endswith(".whl"):
                self.links.append(href)


def _chaquopy_wheel(name, specifier, abi, sdk):
    from packaging.version import Version, InvalidVersion
    page = _index(CHAQUOPY + normalize(name) + "/")
    if page is None:
        return None
    page = page.decode("utf-8", "replace")
    parser = _Links()
    parser.feed(page)
    platform = abi.replace("-", "_")
    best = None
    for link in parser.links:
        parts = link[:-4].split("-")
        if len(parts) != 6:
            continue
        _, version, build, python, _, tag = parts
        level = re.fullmatch(r"android_(\d+)_" + re.escape(platform), tag)
        if not level or int(level.group(1)) > sdk or python not in ("cp{}{}".format(*sys.version_info[:2]), "py3", "py2.py3"):
            continue
        try:
            key = (Version(version), int(build))
        except (InvalidVersion, ValueError):
            continue
        if specifier is not None and not specifier.contains(key[0], prereleases=False):
            continue
        unverified = link not in CHAQUOPY_SHA256
        if best is None or (not unverified, key) > (not best[2], best[0]):
            best = (key, link, unverified)
    if best is None:
        return None
    if best[2]:
        # Newer than this version of Reze knows: never load an unchecked native build.
        raise LookupError("{} {} for Android has no verified checksum in this version of Reze yet.".format(name, best[0][0]))
    return {"url": CHAQUOPY + normalize(name) + "/" + best[1], "sha256": CHAQUOPY_SHA256[best[1]], "file": best[1]}


def _pypi_wheel(name, specifier):
    page = _index(PYPI.format(urllib.parse.quote(normalize(name))))
    if page is None:
        return None
    try:
        data = json.loads(page)
    except ValueError:
        return None
    try:
        from packaging.version import Version, InvalidVersion
    except ImportError:  # bootstrapping packaging itself: take the newest release
        files = data["urls"]
        versions = None
    else:
        versions = []
        for text, files in data.get("releases", {}).items():
            try:
                version = Version(text)
            except InvalidVersion:
                continue
            if version.is_prerelease or (specifier is not None and not specifier.contains(version)):
                continue
            versions.append((version, files))
        versions.sort(key=lambda item: item[0], reverse=True)
    for files in [files] if versions is None else [files for _, files in versions]:
        for item in files:
            if item.get("yanked") or item.get("packagetype") != "bdist_wheel":
                continue
            tags = item["filename"][:-4].split("-")[-3:]
            if tags[1] == "none" and tags[2] == "any" and tags[0] in ("py3", "py2.py3"):
                return {"url": item["url"], "sha256": item["digests"]["sha256"], "file": item["filename"]}
    return None


def _install_file(wheel, target, home):
    if wheel is None:
        raise LookupError("not found")
    if not wheel.get("sha256"):
        raise ValueError("{} has no checksum to verify".format(wheel.get("file", "the download")))
    try:
        data = _fetch(wheel["url"])
    except urllib.error.URLError as error:
        raise ConnectionError(OFFLINE) from error
    if hashlib.sha256(data).hexdigest() != wheel["sha256"]:
        raise ValueError("the download didn't match its checksum")
    root = os.path.realpath(target)
    scratch = tempfile.mkdtemp(dir=home)
    try:
        path = os.path.join(scratch, "wheel.whl")
        with open(path, "wb") as file:
            file.write(data)
        with zipfile.ZipFile(path) as archive:
            members = archive.infolist()
            if sum(member.file_size for member in members) > MAX_UNPACKED:
                raise ValueError("unsafe wheel: it unpacks too large")
            # Every entry is checked before anything is written, so a bad
            # wheel leaves the package folder as it was.
            plan, info = [], None
            for member in members:
                name = member.filename.replace("\\", "/")
                if name.startswith("/") or ".." in name.split("/") or ":" in name.split("/")[0]:
                    raise ValueError("unsafe wheel")
                if (member.external_attr >> 16) & 0o170000 == 0o120000:
                    raise ValueError("unsafe wheel: it holds a symbolic link")
                parts = name.split("/")
                if parts[0].endswith(".data"):
                    if len(parts) < 3 or parts[1] not in ("purelib", "platlib"):
                        continue
                    name = "/".join(parts[2:])
                if not name.strip("/"):
                    continue
                if parts[0].endswith(".dist-info") and parts[-1] == "METADATA":
                    info = archive.read(member).decode("utf-8", "replace")
                destination = os.path.realpath(os.path.join(target, name))
                if destination == root or os.path.commonpath([root, destination]) != root:
                    raise ValueError("unsafe wheel: {} leaves the package folder".format(member.filename))
                plan.append((member, destination))
            for member, destination in plan:
                if member.is_dir():
                    os.makedirs(destination, exist_ok=True)
                    continue
                os.makedirs(os.path.dirname(destination), exist_ok=True)
                with archive.open(member) as source, open(destination, "wb") as out:
                    shutil.copyfileobj(source, out)
        return email.parser.Parser().parsestr(info or "")
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


def installed(site):
    found = {}
    if not os.path.isdir(site):
        return found
    for entry in os.listdir(site):
        if not entry.endswith(".dist-info"):
            continue
        try:
            with open(os.path.join(site, entry, "METADATA"), encoding="utf-8", errors="replace") as file:
                meta = email.parser.Parser().parse(file, headersonly=True)
        except OSError:
            continue
        found[normalize(meta.get("Name", entry))] = (meta.get("Name", entry), meta.get("Version", ""), entry)
    return found


def _resolve(requirement, site, home, abi, sdk, done, log):
    from packaging.requirements import Requirement
    from packaging.version import Version
    wanted = Requirement(requirement)
    key = normalize(wanted.name)
    if key in done:
        return
    done.add(key)
    have = installed(site).get(key)
    if have and (not wanted.specifier or wanted.specifier.contains(Version(have[1]), prereleases=True)):
        return
    from packaging.specifiers import SpecifierSet
    specifier = wanted.specifier & SpecifierSet(CONSTRAINTS.get(key, "")) if key in CONSTRAINTS else wanted.specifier
    specifier = specifier or None
    wheel = _chaquopy_wheel(wanted.name, specifier, abi, sdk) or _pypi_wheel(wanted.name, specifier)
    if wheel is None:
        raise LookupError("{} isn't available for Android yet.".format(wanted.name))
    if have:
        remove(have[0], site)
    log.append("Downloading " + wheel["file"])
    meta = _install_file(wheel, site, home)
    import importlib
    importlib.invalidate_caches()
    for dependency in meta.get_all("Requires-Dist") or []:
        needed = Requirement(dependency)
        if needed.marker is not None and not needed.marker.evaluate({"extra": ""}):
            continue
        _resolve(dependency, site, home, abi, sdk, done, log)


def remove(name, site):
    entry = installed(site).get(normalize(name))
    if entry is None:
        raise LookupError("{} isn't installed.".format(name))
    info = os.path.join(site, entry[2])
    try:
        with open(os.path.join(info, "RECORD"), encoding="utf-8") as file:
            files = [line.split(",")[0] for line in file if line.strip()]
    except OSError:
        files = []
    root = os.path.realpath(site)
    folders = set()
    for relative in files:
        path = os.path.realpath(os.path.join(site, relative))
        if not path.startswith(root + os.sep):
            continue
        folders.add(os.path.dirname(path))
        try:
            os.remove(path)
        except OSError:
            pass
    shutil.rmtree(info, ignore_errors=True)
    for folder in sorted(folders, key=len, reverse=True):
        while folder.startswith(root + os.sep):
            try:
                os.rmdir(folder)
            except OSError:
                break
            folder = os.path.dirname(folder)


def handle(request, home, abi, sdk):
    """One request from the app: {"op": "list" | "install" | "remove", "spec": ...}."""
    site = os.path.join(home, "site")
    os.makedirs(site, exist_ok=True)
    op = request.get("op")
    spec = (request.get("spec") or "").strip()
    log = []
    try:
        if op == "install":
            if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*(\[[A-Za-z0-9,._-]+\])?\s*([<>=!~]=?\s*[A-Za-z0-9.*+!-]+\s*,?\s*)*", spec):
                raise ValueError("Enter a package name, e.g. pandas.")
            _tools(home)
            _resolve(spec, site, home, abi, sdk, set(), log)
        elif op == "update":
            _tools(home)
            have = installed(site).get(normalize(spec))
            if have is None:
                raise LookupError("{} isn't installed.".format(spec))
            from packaging.version import Version
            from packaging.specifiers import SpecifierSet
            wheel_spec = SpecifierSet(">" + have[1])
            wheel = _chaquopy_wheel(have[0], wheel_spec, abi, sdk) or _pypi_wheel(have[0], wheel_spec)
            if wheel is not None:
                _resolve("{}>{}".format(have[0], have[1]), site, home, abi, sdk, set(), log)
        elif op == "remove":
            remove(spec, site)
        ok, error = True, ""
    except Exception as failure:  # reported to the person, never raised into the app
        ok, error = False, str(failure) or type(failure).__name__
    packages = sorted(
        ({"name": name, "version": version} for name, version, _ in installed(site).values()
         if not normalize(name).startswith("chaquopy-")),
        key=lambda item: item["name"].lower(),
    )
    return json.dumps({"ok": ok, "error": error, "log": log, "packages": packages})
