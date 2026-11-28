"""Admission rules for the experimental Qt text surface.

Keep this a conservative filter, not a second Markdown parser. The full
renderer owns document extensions and any input that can reference resources.
"""
import re

MAX_SOURCE_CHARS = 240_000
MAX_SOURCE_LINES = 3_000
REQUIRES_FULL_READER = re.compile(
    r'[\[\]<>$\\|~^\x00-\x08\x0b\x0c\x0e-\x1f]|\x60{3,}|'
    r'^(?: {4}|\t)|%%|==|:::|\b(?:www\.|[a-z][a-z0-9+.-]*://)|'
    r'[\w.+-]+@[\w.-]+\.[a-z]{2,}',
    re.IGNORECASE | re.MULTILINE,
)


def supports_native_read(source: str) -> bool:
    return (
        len(source) <= MAX_SOURCE_CHARS
        and source.count("\n") <= MAX_SOURCE_LINES
        and not source.lstrip("\ufeff\r\n").startswith(("---", "+++"))
        and not REQUIRES_FULL_READER.search(source)
    )
