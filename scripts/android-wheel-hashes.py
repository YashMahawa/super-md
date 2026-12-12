#!/usr/bin/env python3
"""Rewrite android/app/src/main/python/reze_wheel_hashes.py from Chaquopy's index.

Downloads every Python 3.13 (or pure py3) Android wheel for arm64-v8a and
x86_64 (about 240 MB) and records its SHA-256. Review the diff before
committing: a changed digest for an existing file name means the index
served different bytes.

    python3 scripts/android-wheel-hashes.py
"""
import hashlib
import re
import sys
import urllib.request
from pathlib import Path

INDEX = "https://chaquo.com/pypi-13.1/"
OUT = Path(__file__).resolve().parent.parent / "android/app/src/main/python/reze_wheel_hashes.py"
AGENT = {"User-Agent": "Reze-build"}
import os
PY_TAG = os.environ.get("REZE_PY_TAG", "cp313")
ABIS = os.environ.get("REZE_WHEEL_ABIS", "arm64_v8a|x86_64")


def get(url):
    with urllib.request.urlopen(urllib.request.Request(url, headers=AGENT), timeout=120) as response:
        return response.read()


def wheels():
    for package in re.findall(r'href="([^"/]+)/"', get(INDEX).decode()):
        for name in re.findall(r'href="([^"]+\.whl)"', get(INDEX + package + "/").decode()):
            parts = name[:-4].split("-")
            if len(parts) == 6 and parts[3] in (PY_TAG, "py3", "py2.py3") \
                    and re.fullmatch(r"android_\d+_(" + ABIS + ")", parts[5]):
                yield package, name


def main():
    digests = {}
    for package, name in wheels():
        digests[name] = hashlib.sha256(get(INDEX + package + "/" + name)).hexdigest()
        print(name, file=sys.stderr)
    head = OUT.read_text().split("CHAQUOPY_SHA256 = {")[0]
    body = "".join('    "{}": "{}",\n'.format(name, digests[name]) for name in sorted(digests, key=str.lower))
    OUT.write_text(head + "CHAQUOPY_SHA256 = {\n" + body + "}\n")


if __name__ == "__main__":
    main()
