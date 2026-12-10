"""Safe, bounded document operations shared by the Super MD agent CLI and MCP.

This module deliberately depends only on the Python standard library and the
Qt-free :mod:`documents` format helpers.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import stat
import sys
import tempfile
import threading
from collections import OrderedDict
from contextlib import contextmanager
from dataclasses import dataclass, field
from pathlib import Path
from typing import Iterator

try:  # package import and direct-script import are both supported
    from . import documents, frontmatter
except ImportError:
    import documents
    import frontmatter

try:
    from .agent.source_ops import (
        MAX_OUTLINE_PAGE, MAX_PAGE_CHARS, MAX_QUERY_CHARS, MAX_SEARCH_RESULTS,
        AgentDocumentError, RevisionConflict, _BRACED_FENCE_HEAD, _DIAGRAM_FENCE_LANGUAGES,
        _FENCE, _FencedSpan, _HEADING, _INLINE_SVG_CLOSE, _INLINE_SVG_OPEN, _OpenFence,
        _SVG_FENCE_LANGUAGES, _ambiguous_heading, _elide_svg_page, _heading_sections,
        _heading_slug, _headings, _prose_page_end, _read_headings_and_svg_spans,
        _scan_read_only, _step_fence_boundary, _svg_spans, _word_character, diagram_spans,
        normalize_fence_language, outline_source, read_source, resolve_heading,
        search_source,
    )
except ImportError:
    from agent.source_ops import (
        MAX_OUTLINE_PAGE, MAX_PAGE_CHARS, MAX_QUERY_CHARS, MAX_SEARCH_RESULTS,
        AgentDocumentError, RevisionConflict, _BRACED_FENCE_HEAD, _DIAGRAM_FENCE_LANGUAGES,
        _FENCE, _FencedSpan, _HEADING, _INLINE_SVG_CLOSE, _INLINE_SVG_OPEN, _OpenFence,
        _SVG_FENCE_LANGUAGES, _ambiguous_heading, _elide_svg_page, _heading_sections,
        _heading_slug, _headings, _prose_page_end, _read_headings_and_svg_spans,
        _scan_read_only, _step_fence_boundary, _svg_spans, _word_character, diagram_spans,
        normalize_fence_language, outline_source, read_source, resolve_heading,
        search_source,
    )

try:
    from .core.workspace_links import WorkspaceLinkError, resolve_workspace_link
except ImportError:
    from core.workspace_links import WorkspaceLinkError, resolve_workspace_link

MAX_ASSET_BYTES = documents.MAX_IMAGE
MAX_ENVELOPE_CACHE_BYTES = 128 * 1024 * 1024
_LOCK_GUARD = threading.Lock()


@dataclass
class _CachedEnvelope:
    stat_key: tuple[int, int, int, int] | None
    path_str: str
    text: str
    assets: dict[str, str]
    portable: bool
    revision: str
    raw_size: int
    envelope_bytes: int = 0
    decoded_bytes: int = 0
    decoded_assets: OrderedDict[str, tuple[str, bytes, str]] = field(default_factory=OrderedDict)

    def __post_init__(self) -> None:
        if self.envelope_bytes <= 0:
            self.envelope_bytes = (
                sys.getsizeof(self.text)
                + sys.getsizeof(self.revision)
                + sum(sys.getsizeof(name) + sys.getsizeof(data) for name, data in self.assets.items())
            )

    @property
    def total_bytes(self) -> int:
        return self.envelope_bytes + self.decoded_bytes


def digest_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def validate_patch_operations(operations: list[dict]) -> None:
    """Validate the transport-independent patch envelope before either backend applies it."""
    if not isinstance(operations, list) or not 1 <= len(operations) <= 100:
        raise AgentDocumentError("Provide 1–100 patch operations")
    try:
        if len(json.dumps(operations, ensure_ascii=False, separators=(",", ":")).encode("utf-8")) > 64_000:
            raise AgentDocumentError("Patch operations exceed 64 KB")
    except (TypeError, UnicodeError) as exc:
        raise AgentDocumentError("Patch operations must contain valid JSON text") from exc
    for index, operation in enumerate(operations):
        fail = lambda message: AgentDocumentError(f"operations[{index}]: {message}")
        if not isinstance(operation, dict):
            raise fail("Each patch operation must be an object")
        kind = operation.get("type")
        allowed = ({"type", "old", "new", "count", "expectedCount"} if kind == "replace" else
                   {"type", "start_line", "end_line", "text"} if kind == "lines" else
                   {"type", "line", "text"} if kind == "insert" else {"type"})
        unknown = next((key for key in operation if key not in allowed), None)
        if unknown is not None:
            expected = ", ".join(sorted(allowed))
            raise fail(f"Unknown field '{unknown}'; expected {expected}")
        if kind == "replace":
            old, new = operation.get("old"), operation.get("new")
            if not isinstance(old, str) or not old:
                raise fail("replace.old must be non-empty text")
            if not isinstance(new, str):
                raise fail("replace.new must be text")
            expected_count = operation.get("expectedCount")
            if "expectedCount" in operation and (not isinstance(expected_count, int) or isinstance(expected_count, bool) or expected_count < 1):
                raise fail("replace.expectedCount must be a positive integer")
            count = operation.get("count", "all" if isinstance(expected_count, int) and not isinstance(expected_count, bool) and expected_count > 1 else 1)
            if not ((isinstance(count, int) and not isinstance(count, bool) and count == 1) or count == "all"):
                raise fail("replace.count must be 1 or 'all'")
        elif kind == "lines":
            start, end, replacement = operation.get("start_line"), operation.get("end_line"), operation.get("text")
            if (not isinstance(start, int) or isinstance(start, bool) or
                    not isinstance(end, int) or isinstance(end, bool) or start < 1 or end < start):
                raise fail("Line range must be 1-based, inclusive, with end_line >= start_line")
            if not isinstance(replacement, str):
                raise fail("lines.text must be text")
        elif kind == "insert":
            line, replacement = operation.get("line"), operation.get("text")
            if not isinstance(line, int) or isinstance(line, bool) or line < 1:
                raise fail("insert.line must be a positive 1-based line number")
            if not isinstance(replacement, str):
                raise fail("insert.text must be text")
        else:
            raise fail("Patch type must be 'replace', 'lines' or 'insert'")


def apply_patch_operations_detailed(source: str, operations: list[dict]) -> tuple[str, list[dict]]:
    """Apply a validated batch sequentially and report Unicode code-point ranges."""
    validate_patch_operations(operations)
    edited = source
    summaries = []
    for index, operation in enumerate(operations):
        previous = edited
        kind = operation["type"]
        if kind == "replace":
            old, replacement = operation["old"], operation["new"]
            expected_count = operation.get("expectedCount")
            count = operation.get("count", "all" if isinstance(expected_count, int) and expected_count > 1 else 1)
            occurrences = edited.count(old)
            if occurrences < 1 or (count == 1 and occurrences != 1) or (expected_count is not None and occurrences != expected_count):
                expected = expected_count if expected_count is not None else ("one" if count == 1 else "at least one")
                raise AgentDocumentError(f"operations[{index}]: Exact replacement expected {expected} match; found {occurrences}")
            start_index = edited.index(old)
            last_index = edited.rfind(old) if count == "all" else start_index
            start_offset, end_offset = start_index, last_index + len(old)
            edited = edited.replace(old, replacement, 1 if count == 1 else -1)
        else:
            parts = edited.splitlines(keepends=True)
            if not parts and edited == "":
                parts = []
            if kind == "insert":
                start = operation["line"]
                if start > len(parts) + 1:
                    raise AgentDocumentError(f"operations[{index}]: insert.line must be between 1 and {len(parts) + 1}")
                end = start
                replacement = operation["text"]
                if start == len(parts) + 1 and parts and not re.search(r"[\r\n\v\f\x85\u2028\u2029]$", parts[-1]):
                    delimiter = re.search(r"\r\n|[\r\n\v\f\x85\u2028\u2029]", edited)
                    replacement = (delimiter.group(0) if delimiter else "\n") + replacement
                start_offset = sum(map(len, parts[:start - 1]))
                end_offset = start_offset
                edited = "".join(parts[:start - 1]) + replacement + "".join(parts[start - 1:])
            else:
                start, end, replacement = operation["start_line"], operation["end_line"], operation["text"]
                if start > len(parts) + 1 or end > len(parts) + 1:
                    raise AgentDocumentError(f"operations[{index}]: Line range must be 1-based, inclusive, with end_line <= line_count + 1")
                start_offset = sum(map(len, parts[:start - 1]))
                end_offset = sum(map(len, parts[:min(end, len(parts))]))
                replacement_parts = replacement.splitlines(keepends=True)
                if replacement and not replacement.endswith(("\n", "\r")) and end <= len(parts):
                    target = parts[start - 1:min(end, len(parts))]
                    if target and target[-1].endswith("\n"):
                        replacement_parts[-1] += "\n"
                edited = "".join(parts[:start - 1] + replacement_parts + parts[min(end, len(parts)):])
        if len(edited.encode("utf-8")) > 20_000_000:
            raise AgentDocumentError(f"operations[{index}]: Edited Markdown exceeds the 20 MB limit")
        summaries.append({"operationIndex": index, "type": kind, "startOffset": start_offset,
                          "endOffset": end_offset, "deltaChars": len(edited) - len(previous)})
    return edited, summaries


def _symlink_component(path: Path) -> Path | None:
    """Find a symlink in an absolute path without resolving through it."""
    absolute = Path(os.path.abspath(path))
    current = Path(absolute.anchor)
    for component in absolute.parts[1:]:
        current /= component
        try:
            if stat.S_ISLNK(current.lstat().st_mode):
                return current
        except FileNotFoundError:
            break
    return None


class DocumentStore:
    """A collection of explicitly allowed roots and bounded note operations."""

    MAX_CACHE_BYTES = MAX_ENVELOPE_CACHE_BYTES

    def __init__(self, roots: list[str | os.PathLike[str]], *, allow_empty: bool = False,
                 max_cache_bytes: int | None = None):
        if not roots and not allow_empty:
            raise AgentDocumentError("At least one explicit workspace root is required")
        normalized: list[Path] = []
        aliases: list[tuple[Path, Path]] = []
        for value in roots:
            supplied = Path(os.path.abspath(Path(value).expanduser()))
            root = supplied.resolve(strict=True)
            if not root.is_dir():
                raise AgentDocumentError(f"Workspace root is not a directory: {root}")
            if root not in normalized:
                normalized.append(root)
            if supplied != root:
                aliases.append((supplied, root))
        self.roots = tuple(normalized)
        self._root_aliases = tuple(sorted(aliases, key=lambda pair: len(pair[0].parts), reverse=True))
        self._cache_lock = threading.Lock()
        self._cache: OrderedDict[tuple[int, int, int, int], _CachedEnvelope] = OrderedDict()
        self._cache_bytes = 0
        self._max_cache_bytes = self.MAX_CACHE_BYTES if max_cache_bytes is None else max(0, max_cache_bytes)

    def resolve(self, value: str | os.PathLike[str], *, must_exist: bool = True) -> Path:
        """Resolve a caller path under one configured root; reject symlinks and hidden entries."""
        raw = Path(value).expanduser()
        if not raw.is_absolute() and any(part not in (".", "..") and part.startswith(".") for part in raw.parts):
            raise AgentDocumentError("Hidden files and directories are not allowed")
        candidates = [raw] if raw.is_absolute() else [root / raw for root in self.roots]
        for candidate in candidates:
            absolute = Path(os.path.abspath(candidate))
            # macOS exposes /var through /private/var. Preserve the caller's
            # explicitly configured root spelling without permitting symlinks
            # inside that workspace or following a root retargeted afterward.
            for alias, canonical in self._root_aliases:
                if absolute == alias or alias in absolute.parents:
                    absolute = canonical / absolute.relative_to(alias)
                    break
            root = next((r for r in self.roots if absolute == r or r in absolute.parents), None)
            if root is None:
                continue
            linked = _symlink_component(absolute)
            if linked is not None:
                raise AgentDocumentError(f"Symlink paths are not allowed: {linked}")
            if any(part.startswith(".") for part in absolute.relative_to(root).parts):
                raise AgentDocumentError("Hidden files and directories are not allowed")
            if must_exist and not absolute.exists():
                continue
            if not must_exist and not absolute.parent.is_dir():
                continue
            # Recheck after existence and require lexical containment too. The
            # parent folders are deliberately not created by agent writes.
            try:
                resolved = absolute.resolve(strict=must_exist)
            except (OSError, RuntimeError):
                continue
            if resolved == root or root in resolved.parents:
                if any(part.startswith(".") for part in resolved.relative_to(root).parts):
                    raise AgentDocumentError("Hidden files and directories are not allowed")
                return absolute
        raise AgentDocumentError("Path is outside the configured workspace roots or does not exist")

    @staticmethod
    def _read_raw(path: Path) -> bytes:
        try:
            with path.open("rb") as stream:
                data = stream.read(documents.MAX_FILE + 1)
        except OSError as exc:
            raise AgentDocumentError(f"Could not read document: {exc.strerror or 'I/O error'}") from exc
        if len(data) > documents.MAX_FILE:
            raise AgentDocumentError("Document exceeds the 120 MB file limit")
        return data

    @staticmethod
    def _try_stat_key(path: Path) -> tuple[int, int, int, int] | None:
        try:
            info = os.stat(path, follow_symlinks=False)
        except OSError:
            return None
        if not stat.S_ISREG(info.st_mode):
            return None
        return (info.st_dev, info.st_ino, info.st_mtime_ns, info.st_size)

    def _evict_key_locked(self, key: tuple[int, int, int, int]) -> None:
        removed = self._cache.pop(key, None)
        if removed is not None:
            self._cache_bytes -= removed.total_bytes

    def _invalidate_path_locked(self, path: Path, extra_key: tuple[int, int, int, int] | None = None) -> None:
        path_str = str(path)
        if extra_key is not None:
            self._evict_key_locked(extra_key)
        for key, entry in list(self._cache.items()):
            if entry.path_str == path_str:
                self._evict_key_locked(key)

    def _enforce_cache_budget_locked(self, *, preserve: _CachedEnvelope | None = None) -> None:
        budget = max(0, self._max_cache_bytes)
        if self._cache_bytes <= budget:
            return
        for key in list(self._cache.keys()):
            if self._cache_bytes <= budget:
                return
            entry = self._cache[key]
            if entry is preserve:
                continue
            self._evict_key_locked(key)
        if preserve is not None and preserve.stat_key in self._cache and self._cache_bytes > budget:
            while preserve.decoded_assets and self._cache_bytes > budget:
                _, (_, payload, _) = preserve.decoded_assets.popitem(last=False)
                delta = len(payload)
                preserve.decoded_bytes -= delta
                self._cache_bytes -= delta
            if self._cache_bytes > budget:
                self._evict_key_locked(preserve.stat_key)

    def _cache_put_locked(self, entry: _CachedEnvelope) -> None:
        key = entry.stat_key
        if key is None:
            return
        self._invalidate_path_locked(Path(entry.path_str), key)
        budget = max(0, self._max_cache_bytes)
        if entry.envelope_bytes > budget:
            return
        self._cache[key] = entry
        self._cache_bytes += entry.total_bytes
        self._enforce_cache_budget_locked(preserve=entry)

    def _cache_lookup(self, path: Path, key: tuple[int, int, int, int] | None) -> _CachedEnvelope | None:
        if key is None:
            return None
        with self._cache_lock:
            entry = self._cache.get(key)
            if entry is None:
                return None
            if key[1] == 0 and entry.path_str != str(path):
                return None
            self._cache.move_to_end(key)
            return entry

    def _load_entry(self, path: Path) -> _CachedEnvelope:
        before_stat = self._try_stat_key(path)
        if before_stat is not None and before_stat[3] > documents.MAX_FILE:
            raise AgentDocumentError("Document exceeds the 120 MB file limit")
        cached = self._cache_lookup(path, before_stat)
        if cached is not None:
            return cached
        raw = self._read_raw(path)
        after_stat = self._try_stat_key(path)
        try:
            text, assets, portable = documents.decode_note_bytes(raw, path, decode_assets=False)
        except (ValueError, OSError, UnicodeError) as exc:
            raise AgentDocumentError(str(exc)) from exc
        revision = digest_bytes(raw)
        stable = before_stat is not None and after_stat == before_stat and len(raw) == before_stat[3]
        entry = _CachedEnvelope(
            stat_key=before_stat if stable else None,
            path_str=str(path),
            text=text,
            assets=dict(assets),
            portable=portable,
            revision=revision,
            raw_size=len(raw),
        )
        with self._cache_lock:
            if stable:
                self._cache_put_locked(entry)
            else:
                self._invalidate_path_locked(path, before_stat)
                if after_stat is not None:
                    self._evict_key_locked(after_stat)
        return entry

    def _decode_entry_asset(self, entry: _CachedEnvelope, asset_name: str) -> tuple[str, bytes, str]:
        with self._cache_lock:
            cached = entry.decoded_assets.get(asset_name)
            if cached is not None:
                entry.decoded_assets.move_to_end(asset_name)
                if entry.stat_key is not None and self._cache.get(entry.stat_key) is entry:
                    self._cache.move_to_end(entry.stat_key)
                return cached
        mime, payload = documents.image_data(entry.assets[asset_name])
        record = (mime, payload, digest_bytes(payload))
        with self._cache_lock:
            existing = entry.decoded_assets.get(asset_name)
            if existing is not None:
                entry.decoded_assets.move_to_end(asset_name)
                return existing
            in_cache = entry.stat_key is not None and self._cache.get(entry.stat_key) is entry
            entry.decoded_assets[asset_name] = record
            entry.decoded_bytes += len(payload)
            if in_cache:
                self._cache.move_to_end(entry.stat_key)
                self._cache_bytes += len(payload)
                self._enforce_cache_budget_locked(preserve=entry)
        return record

    def _entry_asset_metadata(self, entry: _CachedEnvelope, *, offset: int = 0, limit: int = 50) -> list[dict]:
        result = []
        for name in list(entry.assets.keys())[offset:offset + limit]:
            try:
                mime, payload, sha256 = self._decode_entry_asset(entry, name)
                result.append(_asset_record(name, mime, len(payload), sha256))
            except (ValueError, TypeError):
                result.append(_asset_record(name, invalid=True))
        return result

    def _record_written_snapshot(
        self,
        path: Path,
        *,
        old_stat: tuple[int, int, int, int] | None,
        text: str,
        assets: dict[str, str],
        portable: bool,
        data: bytes,
        revision: str,
        prior_decoded: dict[str, tuple[str, bytes, str]] | None = None,
    ) -> None:
        new_stat = self._try_stat_key(path)
        can_cache = (
            new_stat is not None
            and new_stat[3] == len(data)
            and (portable or not text.lstrip().startswith("{"))
        )
        decoded_map: OrderedDict[str, tuple[str, bytes, str]] = OrderedDict()
        decoded_bytes = 0
        if can_cache and prior_decoded:
            for name, record in prior_decoded.items():
                if name in assets:
                    decoded_map[name] = record
                    decoded_bytes += len(record[1])
        with self._cache_lock:
            self._invalidate_path_locked(path, old_stat)
            if can_cache:
                entry = _CachedEnvelope(
                    stat_key=new_stat,
                    path_str=str(path),
                    text=text,
                    assets=dict(assets),
                    portable=portable,
                    revision=revision,
                    raw_size=len(data),
                    decoded_bytes=decoded_bytes,
                    decoded_assets=decoded_map,
                )
                self._cache_put_locked(entry)

    def _commit_write(self, path: Path, entry: _CachedEnvelope, *, expected_revision: str,
                      text: str, assets: dict[str, str], portable: bool, data: bytes,
                      conflict_message: str,
                      decoded_asset: tuple[str, tuple[str, bytes, str]] | None = None) -> str:
        # Recheck immediately before atomic replace to catch ordinary
        # external writers that do not participate in our lock protocol.
        if digest_bytes(self._read_raw(path)) != expected_revision:
            with self._cache_lock:
                self._invalidate_path_locked(path, entry.stat_key)
            raise RevisionConflict(conflict_message)
        _atomic_replace(path, data)
        with self._cache_lock:
            prior_decoded = dict(entry.decoded_assets)
        if decoded_asset is not None:
            prior_decoded[decoded_asset[0]] = decoded_asset[1]
        new_revision = digest_bytes(data)
        self._record_written_snapshot(
            path, old_stat=entry.stat_key, text=text, assets=assets,
            portable=portable, data=data, revision=new_revision, prior_decoded=prior_decoded,
        )
        return new_revision

    def _load(self, path: Path) -> tuple[str, dict[str, str], bool, bytes]:
        with _path_lock(path):
            before_stat = self._try_stat_key(path)
            cached = self._cache_lookup(path, before_stat)
            raw = self._read_raw(path)
            after_stat = self._try_stat_key(path)
            if (cached is not None and before_stat is not None and after_stat == before_stat
                    and len(raw) == cached.raw_size and digest_bytes(raw) == cached.revision):
                if cached.portable:
                    try:
                        documents.validate({
                            "format": "supermd-smd", "version": 1,
                            "markdown": cached.text, "assets": cached.assets,
                        })
                    except ValueError as exc:
                        raise AgentDocumentError(str(exc)) from exc
                return cached.text, dict(cached.assets), cached.portable, raw
            try:
                text, assets, portable = documents.decode_note_bytes(raw, path)
            except (ValueError, OSError, UnicodeError) as exc:
                raise AgentDocumentError(str(exc)) from exc
            stable = before_stat is not None and after_stat == before_stat and len(raw) == before_stat[3]
            with self._cache_lock:
                if stable:
                    entry = _CachedEnvelope(
                        stat_key=before_stat,
                        path_str=str(path),
                        text=text,
                        assets=dict(assets),
                        portable=portable,
                        revision=digest_bytes(raw),
                        raw_size=len(raw),
                    )
                    self._cache_put_locked(entry)
                else:
                    self._invalidate_path_locked(path, before_stat)
                    if after_stat is not None:
                        self._evict_key_locked(after_stat)
            return text, dict(assets), portable, raw

    def read_markdown(self, path_value: str) -> str:
        path = self.resolve(path_value)
        with _path_lock(path):
            return self._load_entry(path).text

    def inspect(self, path_value: str) -> dict:
        path = self.resolve(path_value)
        with _path_lock(path):
            entry = self._load_entry(path)
            assets = self._entry_asset_metadata(entry, limit=40)
        fm_end, props = frontmatter.parse_frontmatter(entry.text)
        outline = outline_source(entry.text, _fm_end=fm_end)
        headings = outline["headings"]
        result = {
            "path": self.display_path(path), "format": "smd" if entry.portable or path.suffix.lower() in (".reze", ".smd") else "markdown",
            "portable": entry.portable, "revision": entry.revision, "sha256": entry.revision,
            "bytes": entry.raw_size, "characters": len(entry.text), "lines": len(entry.text.splitlines()),
            "heading_count": outline["total"], "headings": headings,
            "headings_truncated": outline["truncated"], "next_heading_offset": outline["nextOffset"],
            "assets": assets, "asset_count": len(entry.assets),
        }
        if props is not None:
            result["properties"] = props
        return result

    def outline(self, path_value: str, *, offset: int = 0, limit: int = MAX_OUTLINE_PAGE) -> dict:
        path = self.resolve(path_value)
        with _path_lock(path):
            entry = self._load_entry(path)
        return {"path": self.display_path(path), "revision": entry.revision, **outline_source(entry.text, offset, limit)}

    def read(self, path_value: str, *, offset: int = 0, limit: int = MAX_PAGE_CHARS,
             heading: int | str | None = None, view: str = "prose") -> dict:
        path = self.resolve(path_value)
        with _path_lock(path):
            entry = self._load_entry(path)
        page = read_source(entry.text, offset=offset, limit=limit, heading=heading, view=view)
        page.pop("heading", None)
        return {"path": self.display_path(path), "revision": entry.revision, **page}

    def search(self, path_value: str, query: str, *, limit: int = 10, context: int = 100,
               offset: int = 0, case_sensitive: bool = False, whole_word: bool = False,
               regex: bool = False, exclude_diagrams: bool = False) -> dict:
        path = self.resolve(path_value)
        with _path_lock(path):
            entry = self._load_entry(path)
        result = search_source(entry.text, query, limit, context, offset, case_sensitive, whole_word, regex, exclude_diagrams)
        return {"path": self.display_path(path), "revision": entry.revision, "query": query, **result}

    def create(self, path_value: str, content: str, *, expected_absent: bool = True) -> dict:
        path = self.resolve(path_value, must_exist=False)
        if not isinstance(content, str) or len(content.encode("utf-8")) > 20_000_000:
            raise AgentDocumentError("content must be UTF-8 text no larger than 20 MB")
        if path.exists():
            raise RevisionConflict("A file already exists at this path; creation never overwrites")
        portable = path.suffix.lower() in (".reze", ".smd")
        data = _serialize(path, content, {}, portable=portable)
        revision = digest_bytes(data)
        with _path_lock(path):
            if path.exists():
                raise RevisionConflict("A file was created at this path while this request was running")
            _create_once(path, data)
            self._record_written_snapshot(
                path, old_stat=None, text=content, assets={}, portable=portable, data=data, revision=revision,
            )
        return {"path": self.display_path(path), "revision": revision, "sha256": revision,
                "bytes": len(data), "characters": len(content), "created": True}

    def patch(self, path_value: str, *, expected_revision: str, operations: list[dict]) -> dict:
        path = self.resolve(path_value)
        if not expected_revision or not re.fullmatch(r"[0-9a-f]{64}", expected_revision):
            raise AgentDocumentError("expected_revision must be the 64-character SHA-256 from inspect/read")
        validate_patch_operations(operations)
        with _path_lock(path):
            entry = self._load_entry(path)
            actual = entry.revision
            if actual != expected_revision:
                raise RevisionConflict("Document changed since it was read; inspect it again before editing")
            edited, operation_results = apply_patch_operations_detailed(entry.text, operations)
            if len(edited.encode("utf-8")) > 20_000_000:
                raise AgentDocumentError("Edited Markdown exceeds the 20 MB limit")
            data = _serialize(path, edited, entry.assets, portable=entry.portable)
            new_revision = self._commit_write(
                path, entry, expected_revision=expected_revision, text=edited, assets=entry.assets,
                portable=entry.portable, data=data, conflict_message="Document changed during the edit; no changes were saved",
            )
        return {"path": self.display_path(path), "previous_revision": actual,
                "revision": new_revision, "sha256": new_revision, "bytes": len(data),
                "characters": len(edited), "operations": len(operations), "applied": len(operation_results),
                "operation_results": operation_results, "saved": True}

    def assets(self, path_value: str, *, offset: int = 0, limit: int = 50) -> dict:
        path = self.resolve(path_value)
        with _path_lock(path):
            entry = self._load_entry(path)
            if not isinstance(offset, int) or not isinstance(limit, int) or offset < 0 or not 1 <= limit <= 50:
                raise AgentDocumentError("asset offset must be nonnegative and limit must be 1–50")
            page = self._entry_asset_metadata(entry, offset=offset, limit=limit)
        next_offset = offset + len(page)
        total = len(entry.assets)
        return {"path": self.display_path(path), "revision": entry.revision, "assets": page,
                "total": total, "next_offset": next_offset if next_offset < total else None}

    def read_asset(self, path_value: str, asset_name: str, *, expected_revision: str) -> dict:
        """Return explicitly requested embedded bytes, never part of metadata reads."""
        path = self.resolve(path_value)
        with _path_lock(path):
            entry = self._load_entry(path)
            revision = entry.revision
            if revision != expected_revision:
                raise RevisionConflict("Document changed since it was read; inspect again before extracting")
            if asset_name not in entry.assets:
                raise AgentDocumentError("Asset not found; call document_assets for exact names")
            try:
                mime, payload, sha256 = self._decode_entry_asset(entry, asset_name)
            except ValueError as exc:
                raise AgentDocumentError(str(exc)) from exc
            return {"asset": asset_name, "mime_type": mime, "data": payload,
                    "bytes": len(payload), "sha256": sha256, "revision": revision}

    def attach_asset(self, path_value: str, asset_path_value: str, *, expected_revision: str,
                     name: str | None = None) -> dict:
        path = self.resolve(path_value)
        asset_path = self.resolve(asset_path_value)
        if asset_path.stat().st_size > MAX_ASSET_BYTES:
            raise AgentDocumentError("Asset exceeds 25 MB")
        raw_asset = self._read_raw(asset_path)
        if len(raw_asset) > MAX_ASSET_BYTES:
            raise AgentDocumentError("Asset exceeds 25 MB")
        ext = asset_path.suffix.lower().lstrip(".")
        mime = documents.MIMES.get(ext)
        if mime is None:
            raise AgentDocumentError("Asset type must be PNG, JPEG, SVG, GIF, WebP, or AVIF")
        if mime != "image/svg+xml" and sniff_image(raw_asset) != mime:
            raise AgentDocumentError("Asset contents do not match its extension; convert or rename the image first")
        filename = name or asset_path.name
        asset_sha = digest_bytes(raw_asset)
        if name is None and not documents.is_valid_asset_filename(filename):
            original_ext = Path(filename).suffix
            stem = re.sub(r"[^A-Za-z0-9._-]+", "-", Path(filename).stem).strip(".-_") or "asset"
            filename = f"{stem[:120]}-{asset_sha[:8]}{original_ext}"
        if not documents.is_valid_asset_filename(filename):
            raise AgentDocumentError("Asset name must be a simple filename (letters, digits, dot, underscore, hyphen)")
        named_ext = Path(filename).suffix.lower().lstrip(".")
        if not named_ext:
            filename += "." + ext
            if not documents.is_valid_asset_filename(filename):
                raise AgentDocumentError("Asset name must be a simple filename (letters, digits, dot, underscore, hyphen)")
        elif documents.MIMES.get(named_ext) != mime:
            raise AgentDocumentError("Asset name extension must match the image type")
        asset_key = "assets/" + filename
        with _path_lock(path):
            entry = self._load_entry(path)
            if entry.revision != expected_revision:
                raise RevisionConflict("Document changed since it was read; inspect it again before editing")
            if not entry.portable:
                # Markdown notes keep images in an `assets` folder beside the
                # note, as the editors do; the note text is unchanged.
                return self._attach_beside(path, filename, mime, raw_asset, asset_sha, expected_revision,
                                           alt=Path(name or asset_path.name).stem)
        data_url = f"data:{mime};base64," + documents.encode_base64_chunked(raw_asset)
        documents._cache_validated_asset(data_url, mime, len(raw_asset))
        with _path_lock(path):
            entry = self._load_entry(path)
            if entry.revision != expected_revision:
                raise RevisionConflict("Document changed since it was read; inspect it again before editing")
            if asset_key in entry.assets:
                raise AgentDocumentError(f"An asset named {asset_key} already exists; choose another name")
            updated = dict(entry.assets)
            updated[asset_key] = data_url
            data = _serialize(path, entry.text, updated, portable=True)
            new_revision = self._commit_write(
                path, entry, expected_revision=expected_revision, text=entry.text, assets=updated, portable=True,
                data=data, conflict_message="Document changed during the edit; no changes were saved",
                decoded_asset=(asset_key, (mime, raw_asset, asset_sha)),
            )
        return {"path": self.display_path(path), "asset": _asset_record(asset_key, mime, len(raw_asset), asset_sha),
                "previous_revision": expected_revision, "revision": new_revision, "saved": True,
                "link": asset_key, "markdown": _image_markdown(Path(name or asset_path.name).stem, asset_key),
                **_gif_info(mime, raw_asset)}

    def _attach_beside(self, path: Path, filename: str, mime: str, raw_asset: bytes, asset_sha: str,
                       revision: str, *, alt: str) -> dict:
        folder = path.parent / "assets"
        if folder.exists() and (folder.is_symlink() or not folder.is_dir()):
            raise AgentDocumentError("The note's assets path is not a plain folder")
        folder.mkdir(exist_ok=True)
        target = self.resolve(folder / filename, must_exist=False)
        try:
            _create_once(target, raw_asset)
        except FileExistsError as exc:
            raise AgentDocumentError(f"An asset named assets/{filename} already exists; choose another name") from exc
        link = "assets/" + filename
        return {"path": self.display_path(path), "asset": _asset_record(link, mime, len(raw_asset), asset_sha),
                "file": self.display_path(target), "previous_revision": revision, "revision": revision,
                "saved": True, "link": link, "markdown": _image_markdown(alt, link),
                **_gif_info(mime, raw_asset)}

    def links(self, path_value: str, *, offset: int = 0, limit: int = 50) -> dict:
        """The note's links to other notes ([[wikilinks]] and relative
        Markdown links) with where each resolves inside the roots."""
        if offset < 0 or not 1 <= limit <= 200:
            raise AgentDocumentError("links offset must be nonnegative and limit must be 1–200")
        path = self.resolve(path_value)
        entry = self._load_entry(path)
        found = note_links(entry.text)
        root = next((r for r in self.roots if r == path or r in path.parents), path.parent)
        page = []
        for link in found[offset:offset + limit]:
            record = dict(link)
            try:
                target = resolve_workspace_link(link["target"], wikilink=link["kind"] == "wikilink",
                                                note_path=path, workspace_folder=root)
                record["resolved"] = self.display_path(Path(target))
            except (WorkspaceLinkError, OSError, ValueError):
                record["resolved"] = None
            page.append(record)
        next_offset = offset + limit if offset + limit < len(found) else None
        return {"path": self.display_path(path), "revision": entry.revision, "links": page,
                "total": len(found), "next_offset": next_offset}

    def replace_asset(self, path_value: str, asset_id: str, asset_path_value: str, *,
                      expected_revision: str) -> dict:
        """Replace bytes for one stable asset reference without changing note text or other assets."""
        path = self.resolve(path_value)
        asset_path = self.resolve(asset_path_value)
        if asset_path.stat().st_size > MAX_ASSET_BYTES:
            raise AgentDocumentError("Replacement asset exceeds 25 MB")
        raw_asset = self._read_raw(asset_path)
        if len(raw_asset) > MAX_ASSET_BYTES:
            raise AgentDocumentError("Replacement asset exceeds 25 MB")
        mime = documents.MIMES.get(asset_path.suffix.lower().lstrip("."))
        if mime is None:
            raise AgentDocumentError("Replacement type must be PNG, JPEG, SVG, GIF, WebP, or AVIF")
        if not isinstance(asset_id, str) or not asset_id or len(asset_id) > 256:
            raise AgentDocumentError("asset_id must be an exact ID or asset name from document_assets")
        with _path_lock(path):
            entry = self._load_entry(path)
            revision = entry.revision
            if revision != expected_revision:
                raise RevisionConflict("Document changed since it was read; inspect again before replacing an asset")
            asset_name = _resolve_asset_id(entry.assets, asset_id)
            if not entry.portable:
                raise AgentDocumentError("Asset replacement requires a portable .smd note")
            extension_mime = documents.MIMES.get(asset_name.rsplit(".", 1)[-1].lower())
            if extension_mime != mime:
                raise AgentDocumentError("Replacement image must keep the current asset MIME type and extension")
            try:
                old_mime, old_data, old_sha = self._decode_entry_asset(entry, asset_name)
            except ValueError as exc:
                raise AgentDocumentError(str(exc)) from exc
            if old_mime != mime:
                raise AgentDocumentError("Asset reference MIME type is inconsistent with its extension")
            if old_data == raw_asset:
                return {"path": self.display_path(path), "asset": _asset_record(asset_name, old_mime, len(old_data), old_sha),
                        "previous_revision": revision, "revision": revision, "saved": False, "changed": False}
            updated = dict(entry.assets)
            new_url = f"data:{mime};base64," + documents.encode_base64_chunked(raw_asset)
            documents._cache_validated_asset(new_url, mime, len(raw_asset))
            updated[asset_name] = new_url
            data = _serialize(path, entry.text, updated, portable=True)
            new_sha = digest_bytes(raw_asset)
            new_revision = self._commit_write(
                path, entry, expected_revision=expected_revision, text=entry.text, assets=updated, portable=True,
                data=data, conflict_message="Document changed during replacement; no changes were saved",
                decoded_asset=(asset_name, (mime, raw_asset, new_sha)),
            )
        return {"path": self.display_path(path), "asset": _asset_record(asset_name, mime, len(raw_asset), new_sha),
                "previous_revision": revision, "revision": new_revision, "saved": True, "changed": True}

    def extract_asset(self, path_value: str, asset_name: str, output_value: str, *,
                      expected_revision: str) -> dict:
        path = self.resolve(path_value)
        output = self.resolve(output_value, must_exist=False)
        if output == path:
            raise AgentDocumentError("Extraction output must be a separate path")
        with _path_lock(path):
            entry = self._load_entry(path)
            if entry.revision != expected_revision:
                raise RevisionConflict("Document changed since it was read; inspect it again before extracting")
            if asset_name not in entry.assets:
                raise AgentDocumentError("Asset not found; call document_assets for exact names")
            try:
                _, payload, sha256 = self._decode_entry_asset(entry, asset_name)
            except ValueError as exc:
                raise AgentDocumentError(str(exc)) from exc
            if len(payload) > MAX_ASSET_BYTES:
                raise AgentDocumentError("Asset exceeds 25 MB")
        with _path_lock(output):
            if output.exists():
                raise RevisionConflict("Extraction never overwrites an existing file")
            _create_once(output, payload)
        return {"path": self.display_path(output), "asset": asset_name, "bytes": len(payload),
                "sha256": sha256, "extracted": True}

    def display_path(self, path: Path) -> str:
        for root in self.roots:
            try:
                return str(path.relative_to(root))
            except ValueError:
                pass
        return str(path)


_WIKILINK = re.compile(r"(!?)\[\[([^\[\]\n|#^]*)((?:#\^?[^\[\]\n|]*)?)(?:\|([^\[\]\n]*))?\]\]")
_MD_LINK = re.compile(r"(?<!!)\[([^\[\]\n]*)\]\(<?([^()<>\s]+|[^()<>\n]+?)>?\)")
_CODE = re.compile(r"(?ms)^(`{3,}|~{3,})[^\n]*\n.*?^\1[ \t]*$|`[^`\n]+`")


def note_links(text: str) -> list[dict]:
    """[[Wikilinks]] (with #heading, #^block and |alias) and relative
    Markdown links to notes, in order, outside code."""
    code = [match.span() for match in _CODE.finditer(text)]

    def in_code(at: int) -> bool:
        return any(start <= at < end for start, end in code)

    links: list[tuple[int, dict]] = []
    for match in _WIKILINK.finditer(text):
        if in_code(match.start()) or match.group(1):
            continue
        target, fragment, alias = match.group(2).strip(), match.group(3), match.group(4)
        record = {"kind": "wikilink", "target": target, "source": match.group(0), "offset": match.start()}
        if fragment.startswith("#^"):
            record["block"] = fragment[2:]
        elif fragment.startswith("#"):
            record["heading"] = fragment[1:]
        if alias:
            record["alias"] = alias
        if target:
            links.append((match.start(), record))
    for match in _MD_LINK.finditer(text):
        destination = match.group(2).strip()
        if in_code(match.start()) or re.match(r"[A-Za-z][A-Za-z0-9+.-]*:", destination) or destination.startswith("#"):
            continue
        target, _, fragment = destination.partition("#")
        if Path(target).suffix.lower() not in (".md", ".reze", ".smd", ".fmd", ".markdown", ".txt"):
            continue
        record = {"kind": "markdown", "target": target, "source": match.group(0), "offset": match.start()}
        if fragment:
            record["heading"] = fragment
        links.append((match.start(), record))
    return [record for _, record in sorted(links, key=lambda pair: pair[0])]


def sniff_image(data: bytes) -> str | None:
    """The raster type the bytes declare (magic numbers); None otherwise."""
    if data.startswith(b"\x89PNG\r\n\x1a\n"):
        return "image/png"
    if data.startswith(b"\xff\xd8\xff"):
        return "image/jpeg"
    if data.startswith((b"GIF87a", b"GIF89a")):
        return "image/gif"
    if len(data) >= 12 and data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return "image/webp"
    if len(data) >= 12 and data[4:8] == b"ftyp" and data[8:12] in (b"avif", b"avis"):
        return "image/avif"
    return None


def gif_frames(data: bytes) -> int | None:
    """Frames in a GIF from its block structure (no pixel decoding)."""
    if not data.startswith((b"GIF87a", b"GIF89a")) or len(data) < 13:
        return None

    def table(flags: int) -> int:
        return 3 << ((flags & 7) + 1) if flags & 0x80 else 0

    def skip_sub_blocks(at: int) -> int:
        while True:
            if at >= len(data):
                raise IndexError
            size = data[at]
            at += 1 + size
            if size == 0:
                return at

    at, frames = 13 + table(data[10]), 0
    try:
        while True:
            block = data[at]
            if block == 0x21:
                at = skip_sub_blocks(at + 2)
            elif block == 0x2C:
                at = skip_sub_blocks(at + 10 + table(data[at + 9]) + 1)
                frames += 1
            elif block == 0x3B:
                return frames or None
            else:
                return None
    except IndexError:
        return None


def _gif_info(mime: str, data: bytes) -> dict:
    if mime != "image/gif":
        return {}
    frames = gif_frames(data)
    return {"frames": frames, "animated": bool(frames and frames > 1)}


def _image_markdown(stem: str, link: str) -> str:
    alt = re.sub(r"[-_]+", " ", stem).strip() or "Image"
    alt = alt.replace("[", "(").replace("]", ")")
    return f"![{alt}]({link})"


def _asset_record(
    name: str,
    mime: str | None = None,
    size: int | None = None,
    sha256: str | None = None,
    *,
    invalid: bool = False,
) -> dict:
    record = {
        "id": hashlib.sha256(name.encode("utf-8")).hexdigest(),
        "name": name,
        "mime": mime,
        "bytes": size,
        "sha256": sha256,
    }
    if invalid:
        record["invalid"] = True
    return record


def _asset_metadata(assets: dict[str, str], *, offset: int = 0, limit: int = 50) -> list[dict]:
    result = []
    for name, data in list(assets.items())[offset:offset + limit]:
        try:
            mime, payload = documents.image_data(data)
            result.append(_asset_record(name, mime, len(payload), digest_bytes(payload)))
        except (ValueError, TypeError):
            result.append(_asset_record(name, invalid=True))
    return result


def _resolve_asset_id(assets: dict[str, str], asset_id: str) -> str:
    if asset_id in assets:
        return asset_id
    matches = [name for name in assets if hashlib.sha256(name.encode("utf-8")).hexdigest() == asset_id]
    if len(matches) != 1:
        raise AgentDocumentError("Asset ID is not present in the current document")
    return matches[0]


def _serialize(path: Path, text: str, assets: dict[str, str], *, portable: bool | None = None) -> bytes:
    use_portable = (path.suffix.lower() in (".reze", ".smd")) if portable is None else portable
    if use_portable:
        try:
            return documents.compressed_bundle(text, assets)
        except ValueError as exc:
            raise AgentDocumentError(str(exc)) from exc
    if assets:
        raise AgentDocumentError("A Markdown file cannot embed portable assets")
    return text.encode("utf-8")


@contextmanager
def _path_lock(path: Path) -> Iterator[None]:
    """Stable inter-process advisory lock outside user workspaces."""
    uid = str(getattr(os, "getuid", lambda: "user")())
    folder = Path(tempfile.gettempdir()) / f"supermd-agent-locks-{uid}"
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    if folder.is_symlink():
        raise AgentDocumentError("Unsafe agent lock directory")
    if os.name == "posix" and folder.stat().st_uid != os.getuid():
        raise AgentDocumentError("Agent lock directory is owned by another user")
    try:
        folder.chmod(0o700)
    except OSError:
        pass
    lock_path = folder / (hashlib.sha256(os.fsencode(path)).hexdigest() + ".lock")
    flags = os.O_RDWR | os.O_CREAT
    if hasattr(os, "O_NOFOLLOW"):
        flags |= os.O_NOFOLLOW
    try:
        with _LOCK_GUARD:
            descriptor = os.open(lock_path, flags, 0o600)
        handle = os.fdopen(descriptor, "r+b")
    except OSError as exc:
        raise AgentDocumentError("Could not acquire the document edit lock") from exc
    try:
        if os.name == "nt":
            import msvcrt
            handle.seek(0)
            if handle.read(1) == b"":
                handle.write(b"0"); handle.flush()
            handle.seek(0)
            msvcrt.locking(handle.fileno(), msvcrt.LK_LOCK, 1)
        else:
            import fcntl
            fcntl.flock(handle.fileno(), fcntl.LOCK_EX)
        yield
    finally:
        if os.name == "nt":
            import msvcrt
            handle.seek(0); msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
        else:
            import fcntl
            fcntl.flock(handle.fileno(), fcntl.LOCK_UN)
        handle.close()


def _atomic_replace(path: Path, data: bytes) -> None:
    handle, temporary = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".agent-tmp", dir=path.parent)
    try:
        with os.fdopen(handle, "wb") as stream:
            if path.exists() and hasattr(os, "fchmod"):
                # Keep the note's permissions but never its execute bits: an
                # agent edit must not leave a runnable program behind.
                os.fchmod(stream.fileno(), stat.S_IMODE(path.stat().st_mode) & ~0o111)
            stream.write(data); stream.flush(); os.fsync(stream.fileno())
        # Symlink may have appeared after initial path validation.
        if _symlink_component(path) is not None:
            raise AgentDocumentError("Refusing to replace a symlink path")
        os.replace(temporary, path)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


def _create_once(path: Path, data: bytes) -> None:
    handle, temporary = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".agent-new", dir=path.parent)
    try:
        with os.fdopen(handle, "wb") as stream:
            stream.write(data); stream.flush(); os.fsync(stream.fileno())
        if _symlink_component(path) is not None:
            raise AgentDocumentError("Refusing to create through a symlink path")
        # A hard-link publishes the fully written temporary file atomically and
        # fails if another process created the target in the meantime.
        os.link(temporary, path)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


_PEER_MODULE = (
    "agent_documents"
    if __name__ == "desktop.agent_documents"
    else ("desktop.agent_documents" if __name__ == "agent_documents" else None)
)
if _PEER_MODULE and _PEER_MODULE in sys.modules:
    sys.modules[__name__] = sys.modules[_PEER_MODULE]