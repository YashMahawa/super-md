"""Workspace full-text search, folder visibility probing, and directory tree helpers."""
from __future__ import annotations

import json
import os
import threading
from pathlib import Path

from PySide6.QtCore import QUrl

if __package__:
    from . import folder_ops
    from .workspace_search import (
        MAX_FOLDER_DEPTH,
        canonical_note_key,
        is_searchable_note_name,
        stream_text_search,
    )
else:
    import folder_ops
    from workspace_search import (
        MAX_FOLDER_DEPTH,
        canonical_note_key,
        is_searchable_note_name,
        stream_text_search,
    )

FOLDER_TREE_NOTE_SUFFIXES = frozenset({".md", ".smd", ".txt"})
FOLDER_TREE_SCAN_BUDGET = 25000

def _call_optional(obj, attr: str, *args):
    fn = getattr(obj, attr, None)
    return fn(*args) if callable(fn) else None
def _call_method(studio_obj, attr: str, fallback, *args, **fallback_kwargs):
    fn = getattr(studio_obj, attr, None)
    return fn(*args) if callable(fn) else fallback(studio_obj, *args, **fallback_kwargs)
def _clear_pinned_visible_dirs(studio_obj) -> None: _call_optional(getattr(studio_obj, "_pinned_visible_dirs", None), "clear")

def _default_seeded_find_bounds(data: dict) -> dict:
    start, end = data.get("sourceStart"), data.get("sourceEnd")
    if isinstance(start, int) and not isinstance(start, bool) and isinstance(end, int) and not isinstance(end, bool) and 0 <= start <= end:
        match_text = data.get("matchText")
        return {"sourceStart": start, "sourceEnd": end, **({"matchText": match_text} if isinstance(match_text, str) and match_text else {})}
    return {}

def _default_raw_local_path(value, *, fops=folder_ops) -> str:
    if not isinstance(value, str) or not value.strip(): return ""
    url = QUrl(value)
    raw = url.toLocalFile() if url.isLocalFile() else value
    return fops.strip_extended_length_prefix(os.path.expanduser(raw)) if raw and raw.strip() else ""

def _default_canonical_approved_dir(raw_value, *, fops=folder_ops) -> Path | None:
    if raw_value is None or not isinstance(raw_value, (str, os.PathLike)): return None
    raw = fops.strip_extended_length_prefix(os.fspath(raw_value) if isinstance(raw_value, os.PathLike) else raw_value)
    if not raw or not raw.strip() or "\0" in raw or len(raw) > 4096: return None
    try:
        expanded = Path(os.path.expanduser(raw))
        if fops._is_link_or_junction(expanded): return None
        aliased = Path(os.path.abspath(expanded))
        for raw_alias, raw_canon in (("/var", "/private/var"), ("/tmp", "/private/tmp"), ("/etc", "/private/etc")) if os.name == "posix" else ():
            alias, canon = Path(raw_alias), Path(raw_canon)
            if alias.is_symlink() and alias.resolve(strict=True) == canon.resolve(strict=True) and (aliased == alias or alias in aliased.parents):
                aliased = canon / aliased.relative_to(alias); break
        cur = Path(aliased.anchor)
        for part in aliased.parts[1:]:
            cur = cur / part
            if fops._is_link_or_junction(cur): return None
        resolved = Path(fops.strip_extended_length_prefix(str(aliased.resolve(strict=True))))
    except (OSError, RuntimeError, ValueError):
        return None
    return resolved if resolved.is_dir() else None

def _classify_scandir_entry(entry, fops, note_pred) -> tuple[bool, Path] | None:
    if entry.name.startswith("."): return None
    try:
        if entry.is_symlink(): return None
        is_dir = entry.is_dir(follow_symlinks=False)
        if not is_dir and not (entry.is_file(follow_symlinks=False) and note_pred(entry.name)): return None
        entry_path = Path(entry.path)
        return None if fops._is_link_or_junction(entry_path) else (is_dir, entry_path)
    except OSError:
        return None

def is_folder_tree_note_name(filename: str, *, suffixes=FOLDER_TREE_NOTE_SUFFIXES) -> bool:
    return bool(filename) and not filename.startswith(".") and Path(filename).suffix.lower() in suffixes

def probe_directory_visible_note(
    dir_path: Path, *, depth: int, max_depth: int = MAX_FOLDER_DEPTH, budget: list[int] | None = None,
    memo: dict[str, bool] | None = None, folder_ops_mod=None, scandir_fn=None, is_note_fn=None, probe_fn=None,
) -> bool | None:
    """Return True if a visible note exists, False if confirmed absent, or None if scan bounds stopped early."""
    fops = folder_ops if folder_ops_mod is None else folder_ops_mod
    scandir = os.scandir if scandir_fn is None else scandir_fn
    is_note = is_folder_tree_note_name if is_note_fn is None else is_note_fn
    key = fops.normalize_path_key(dir_path)
    if memo is not None and key in memo: return memo[key]
    if depth > max_depth or (budget is not None and budget[0] <= 0): return None
    def remember(val: bool) -> bool:
        if memo is not None: memo[key] = val
        return val
    subdirs: list[Path] = []
    found = unresolved = saw_entry = False
    try:
        with scandir(dir_path) as it:
            for entry in it:
                saw_entry = True
                if budget is not None and budget[0] <= 0: unresolved = True; break
                if budget is not None: budget[0] -= 1
                kind = _classify_scandir_entry(entry, fops, is_note)
                if kind is None: continue
                if kind[0]: subdirs.append(kind[1])
                else: found = True; break
        if not saw_entry and budget is not None: budget[0] -= 1
    except OSError:
        return remember(False)
    if found: return remember(True)
    if unresolved: return None
    for subdir in subdirs:
        sub_result = (
            probe_fn(subdir, depth=depth + 1, max_depth=max_depth, budget=budget, memo=memo) if probe_fn is not None
            else probe_directory_visible_note(subdir, depth=depth + 1, max_depth=max_depth, budget=budget, memo=memo, folder_ops_mod=fops, scandir_fn=scandir, is_note_fn=is_note)
        )
        if sub_result is True: return remember(True)
        if sub_result is None:
            unresolved = True
            if budget is not None and budget[0] <= 0: break
    return None if unresolved else remember(False)

def directory_has_visible_note(dir_path: Path, *, depth: int, max_depth: int = MAX_FOLDER_DEPTH, budget: list[int] | None = None, memo: dict[str, bool] | None = None, probe_fn=None) -> bool:
    return (probe_directory_visible_note if probe_fn is None else probe_fn)(dir_path, depth=depth, max_depth=max_depth, budget=budget, memo=memo) is not False

def _invalidate_workspace_links(studio_obj, folder_path: str) -> None:
    links = getattr(getattr(studio_obj, "session", None), "workspace_links", None) if folder_path else None
    if links is not None: links.invalidate(folder_path)

def _list_visible_dir_entries(dir_path: str | os.PathLike[str], *, fops, is_searchable, scandir_fn=None) -> list[tuple[bool, str, str]]:
    scandir = os.scandir if scandir_fn is None else scandir_fn
    raw_entries: list[tuple[bool, str, str]] = []
    try:
        with scandir(dir_path) as it:
            for entry in it:
                kind = _classify_scandir_entry(entry, fops, is_searchable)
                if kind is not None: raw_entries.append((kind[0], entry.name, fops.canonical_path_str(kind[1])))
    except OSError: return []
    raw_entries.sort(key=lambda item: (not item[0], item[1].lower()))
    return raw_entries

def _submit_task(studio_obj, action, done) -> None:
    submit = getattr(studio_obj, "_submit", None)
    if callable(submit): submit(action, done, False); return
    try: value, error = action(), None
    except (OSError, RuntimeError, ValueError) as exc: value, error = None, str(exc)
    done(value, error); _call_optional(studio_obj, "_emit", False)

def _entry_dict(name: str, path: str, *, directory: bool, depth: int, expanded: bool) -> dict[str, object]:
    return {"name": name, "path": path, "directory": directory, "depth": depth, "expanded": expanded}

def folder_search_state(studio_obj) -> dict:
    flush_op = getattr(studio_obj, "flush_operation", None)
    pending = bool(getattr(studio_obj, "_folder_search_pending", False))
    sync_pending = bool(studio_obj._folder_search_open and studio_obj._folder_search_query.strip() and flush_op and flush_op.get("action") == "sync_for_search")
    return {
        "open": studio_obj._folder_search_open, "query": studio_obj._folder_search_query,
        "caseSensitive": studio_obj._folder_search_case_sensitive, "includeDiagrams": studio_obj._folder_search_include_diagrams,
        "matches": studio_obj._folder_search_matches, "pending": pending,
        "scanning": studio_obj._folder_search_scanning or pending or sync_pending,
        "scannedFiles": studio_obj._folder_search_scanned_files, "truncated": studio_obj._folder_search_truncated,
        "hasFolder": bool(getattr(studio_obj, "folder", "")),
    }

def search_snapshots(studio_obj, *, canon_key_fn=None):
    canon_key = canonical_note_key if canon_key_fn is None else canon_key_fn
    is_dirty = getattr(studio_obj, "_is_dirty", None)
    tabs_snap = [{"id": t["id"], "name": t["name"], "path": t["path"], "content": t["content"], "dirty": is_dirty(t) if callable(is_dirty) else bool(t.get("dirty"))} for t in studio_obj.tabs]
    pinned_keys = {canon_key(p) for p in (getattr(getattr(studio_obj, "session", None), "pinned", ()) or ()) if p}
    recent_snap = [{"path": p, "name": Path(p).name, "pinned": canon_key(p) in pinned_keys} for p in getattr(studio_obj, "recent", ()) if p]
    return tabs_snap, recent_snap, (Path(studio_obj.folder) if getattr(studio_obj, "folder", "") else None), getattr(studio_obj, "active", "")

def cancel_folder_search(studio_obj, close: bool = False) -> int:
    current = getattr(studio_obj, "_folder_search_cancel", None)
    if current is not None:
        current.set(); studio_obj._folder_search_cancel = None
    generation = getattr(studio_obj, "_folder_search_generation", 0) + 1
    studio_obj._folder_search_generation = generation
    studio_obj._folder_search_scanning = studio_obj._folder_search_pending = studio_obj._folder_search_truncated = False
    studio_obj._folder_search_matches, studio_obj._folder_search_scanned_files, studio_obj._folder_search_tabs_sig = [], 0, None
    if close:
        studio_obj._folder_search_open = False
        flush_op = getattr(studio_obj, "flush_operation", None)
        if flush_op and flush_op.get("action") == "sync_for_search":
            studio_obj.flush_operation = None
            _call_optional(getattr(studio_obj, "flush_timer", None), "stop")
    return generation

def apply_folder_search_query(studio_obj, query: str, case_sensitive: bool = False, include_diagrams: bool = False, *, pending: bool = False, stream_search_fn=None, canon_key_fn=None) -> None:
    if getattr(studio_obj, "retired", False): return
    studio_obj._folder_search_query = query if isinstance(query, str) else ""
    studio_obj._folder_search_case_sensitive, studio_obj._folder_search_include_diagrams = bool(case_sensitive), bool(include_diagrams)
    if not studio_obj._folder_search_open: studio_obj._folder_search_open = True
    if pending and studio_obj._folder_search_query.strip():
        _call_method(studio_obj, "_cancel_folder_search", cancel_folder_search, False)
        studio_obj._folder_search_pending = True
        studio_obj.workspaceSearchChanged.emit(); return
    _call_method(studio_obj, "_start_folder_search", start_folder_search, stream_search_fn=stream_search_fn, canon_key_fn=canon_key_fn)

def open_folder_search(studio_obj, *, stream_search_fn=None, canon_key_fn=None) -> None:
    if getattr(studio_obj, "retired", False): return
    studio_obj._folder_search_open, studio_obj._folder_search_pending, studio_obj._folder_search_tabs_sig = True, False, None
    if getattr(studio_obj, "ready", False) and studio_obj.tabs and not getattr(studio_obj, "flush_operation", None):
        studio_obj._flush("sync_for_search"); studio_obj.workspaceSearchChanged.emit(); return
    studio_obj.workspaceSearchChanged.emit()
    if studio_obj._folder_search_query.strip():
        _call_method(studio_obj, "_start_folder_search", start_folder_search, stream_search_fn=stream_search_fn, canon_key_fn=canon_key_fn)

def prepare_folder_search(studio_obj, query: str, case_sensitive: bool = False, include_diagrams: bool = False, *, stream_search_fn=None, canon_key_fn=None) -> None:
    fn = getattr(studio_obj, "_apply_folder_search_query", None)
    fn(query, case_sensitive, include_diagrams, pending=True) if callable(fn) else apply_folder_search_query(studio_obj, query, case_sensitive, include_diagrams, pending=True, stream_search_fn=stream_search_fn, canon_key_fn=canon_key_fn)

def update_folder_search(studio_obj, query: str, case_sensitive: bool = False, include_diagrams: bool = False, *, stream_search_fn=None, canon_key_fn=None) -> None:
    fn = getattr(studio_obj, "_apply_folder_search_query", None)
    fn(query, case_sensitive, include_diagrams, pending=False) if callable(fn) else apply_folder_search_query(studio_obj, query, case_sensitive, include_diagrams, pending=False, stream_search_fn=stream_search_fn, canon_key_fn=canon_key_fn)

def start_folder_search(studio_obj, *, stream_search_fn=None, canon_key_fn=None) -> None:
    stream_fn = stream_text_search if stream_search_fn is None else stream_search_fn
    generation = _call_method(studio_obj, "_cancel_folder_search", cancel_folder_search, False)
    if generation is None: generation = getattr(studio_obj, "_folder_search_generation", 0)
    query = studio_obj._folder_search_query
    if not query or not query.strip():
        studio_obj.workspaceSearchChanged.emit(); return
    cancel_event = threading.Event()
    studio_obj._folder_search_cancel, studio_obj._folder_search_scanning = cancel_event, True
    is_dirty = getattr(studio_obj, "_is_dirty", None)
    studio_obj._folder_search_tabs_sig = [(t["id"], t["content"], is_dirty(t) if callable(is_dirty) else bool(t.get("dirty"))) for t in studio_obj.tabs]
    studio_obj.workspaceSearchChanged.emit()
    tabs_snap, recent_snap, folder_path, active_id = _call_method(studio_obj, "_search_snapshots", search_snapshots, canon_key_fn=canon_key_fn)
    case_sensitive, exclude_diagrams = studio_obj._folder_search_case_sensitive, not studio_obj._folder_search_include_diagrams
    def emit_batch(batch: list[dict], scanned: int, truncated: bool, done: bool) -> None:
        if not getattr(studio_obj, "retired", False) and not cancel_event.is_set():
            studio_obj.workspaceSearchBatch.emit(generation, batch, scanned, truncated, done)
    def worker() -> None:
        stream_fn(query, tabs_snap, recent_snap, folder_path, active_id=active_id, case_sensitive=case_sensitive, exclude_diagrams=exclude_diagrams, cancel_event=cancel_event, on_batch=emit_batch)
    search_pool = getattr(studio_obj, "_search_pool", None)
    if search_pool is None: return worker()
    try: search_pool.submit(worker)
    except RuntimeError:
        studio_obj._folder_search_scanning = False; studio_obj.workspaceSearchChanged.emit()

def on_workspace_search_batch(studio_obj, generation: int, batch, scanned: int, truncated: bool, done: bool) -> None:
    if getattr(studio_obj, "retired", False) or not studio_obj._folder_search_open or generation != studio_obj._folder_search_generation: return
    if batch: studio_obj._folder_search_matches = studio_obj._folder_search_matches + list(batch)
    studio_obj._folder_search_scanned_files, studio_obj._folder_search_truncated = scanned, bool(truncated)
    if done: studio_obj._folder_search_scanning = False
    studio_obj.workspaceSearchChanged.emit()

def close_folder_search(studio_obj) -> None:
    if getattr(studio_obj, "_folder_search_open", False) or getattr(studio_obj, "_folder_search_scanning", False) or getattr(studio_obj, "_folder_search_pending", False):
        _call_method(studio_obj, "_cancel_folder_search", cancel_folder_search, True)
        _call_optional(getattr(studio_obj, "workspaceSearchChanged", None), "emit")

def cancel_workspace_search(studio_obj) -> None:
    changed = getattr(studio_obj, "_folder_search_open", False) or getattr(studio_obj, "_folder_search_scanning", False) or getattr(studio_obj, "_folder_search_pending", False)
    _call_method(studio_obj, "_cancel_folder_search", cancel_folder_search, True)
    if changed: _call_optional(getattr(studio_obj, "workspaceSearchChanged", None), "emit")

def open_folder_search_match(
    studio_obj, tab_id: str, path: str, query: str, case_sensitive: bool = False,
    source_start: int = -1, source_end: int = -1, match_text: str = "", *, seeded_find_bounds_fn=None,
) -> None:
    if getattr(studio_obj, "retired", False) or getattr(studio_obj, "_folder_search_pending", False): return
    _call_method(studio_obj, "_cancel_folder_search", cancel_folder_search, True)
    studio_obj.workspaceSearchChanged.emit()
    bounds_fn = seeded_find_bounds_fn or getattr(studio_obj, "_seeded_find_bounds", None) or _default_seeded_find_bounds
    bounds = bounds_fn({"sourceStart": source_start, "sourceEnd": source_end, "matchText": match_text})
    studio_obj._flush("open_search_match", json.dumps({"tabId": tab_id or "", "path": path or "", "query": query or "", "caseSensitive": bool(case_sensitive), **bounds}))

def restore_workspace_folder(studio_obj, folder_path: str, expanded_paths: list[str] | None = None, *, canonical_approved_dir_fn=None, folder_ops_mod=None) -> None:
    fops = folder_ops if folder_ops_mod is None else folder_ops_mod
    canon_dir = (lambda v: _default_canonical_approved_dir(v, fops=fops)) if canonical_approved_dir_fn is None else canonical_approved_dir_fn
    root = canon_dir(folder_path)
    if root is None: return
    root_str = str(root)
    _clear_pinned_visible_dirs(studio_obj)
    valid_expanded = {root_str}
    for raw in expanded_paths or []:
        resolved = canon_dir(raw)
        if resolved is not None and fops.matches_path_prefix(str(resolved), root_str, is_directory=True):
            valid_expanded.add(str(resolved))
    studio_obj.folder, studio_obj.expanded = root_str, valid_expanded
    _invalidate_workspace_links(studio_obj, studio_obj.folder)
    window_workspaces = getattr(getattr(studio_obj, "session", None), "window_workspaces", None)
    if isinstance(window_workspaces, dict) and hasattr(studio_obj, "window_id"):
        current_fn = getattr(studio_obj, "_current", None)
        window_workspaces[studio_obj.window_id] = {
            "folder": studio_obj.folder, "expanded": sorted(studio_obj.expanded),
            "active": current_fn()["path"] if callable(current_fn) else "", "activeId": getattr(studio_obj, "active", ""),
        }
    _call_optional(studio_obj, "_watch_notes")
    _call_method(studio_obj, "_load_tree", load_tree, folder_ops_mod=fops)

def open_folder(studio_obj, value, *, raw_local_path_fn=None, canonical_approved_dir_fn=None, folder_ops_mod=None) -> None:
    fops = folder_ops if folder_ops_mod is None else folder_ops_mod
    raw_fn = (lambda v: _default_raw_local_path(v, fops=fops)) if raw_local_path_fn is None else raw_local_path_fn
    canon_dir = (lambda v: _default_canonical_approved_dir(v, fops=fops)) if canonical_approved_dir_fn is None else canonical_approved_dir_fn
    path = canon_dir(raw_fn(value))
    if path is None:
        studio_obj.message = "Choose an existing local folder."
        _call_optional(studio_obj, "_emit", False); return
    path_str = str(path)
    if getattr(studio_obj, "folder", "") != path_str:
        studio_obj.folder = path_str
        _call_method(studio_obj, "closeFolderSearch", close_folder_search)
    _invalidate_workspace_links(studio_obj, studio_obj.folder)
    if isinstance(getattr(studio_obj, "settings", None), dict): studio_obj.settings["welcomed"] = True
    _clear_pinned_visible_dirs(studio_obj)
    studio_obj.expanded = {studio_obj.folder}
    _call_optional(studio_obj, "_preferences"); _call_optional(studio_obj, "_recover"); _call_optional(studio_obj, "_emit", False)
    _call_method(studio_obj, "_load_tree", load_tree, folder_ops_mod=fops)

def is_within_open_folder(studio_obj, candidate, *, folder_ops_mod=None) -> bool:
    folder = getattr(studio_obj, "folder", "")
    if not folder or not candidate: return False
    fops = folder_ops if folder_ops_mod is None else folder_ops_mod
    try: return fops.matches_path_prefix(str(candidate), folder, is_directory=True)
    except (OSError, ValueError): return False

def refresh_open_folder_trees(studio_obj, *candidates, is_within_fn=None, folder_ops_mod=None) -> None:
    if not candidates: return
    fops = folder_ops if folder_ops_mod is None else folder_ops_mod
    session = getattr(studio_obj, "session", None)
    windows = tuple(session.windows.values()) if session is not None and hasattr(session, "windows") else (studio_obj,)
    for window in windows:
        if not getattr(window, "retired", False) and hasattr(window, "_load_tree"):
            win_within = getattr(window, "_is_within_open_folder", None)
            check = win_within if callable(win_within) else ((lambda c, w=window: is_within_fn(w, c)) if callable(is_within_fn) else (lambda c, w=window: is_within_open_folder(w, c, folder_ops_mod=fops)))
            if any(check(c) for c in candidates if c):
                window._load_tree()

def load_tree(studio_obj, *, folder_ops_mod=None, is_searchable_fn=None, scandir_fn=None, has_visible_note_fn=None, max_depth: int = MAX_FOLDER_DEPTH, default_scan_budget: int = FOLDER_TREE_SCAN_BUDGET) -> None:
    fops = folder_ops if folder_ops_mod is None else folder_ops_mod
    is_searchable = is_searchable_note_name if is_searchable_fn is None else is_searchable_fn
    studio_obj._tree_generation = getattr(studio_obj, "_tree_generation", 0) + 1
    generation = studio_obj._tree_generation
    if not getattr(studio_obj, "folder", ""): studio_obj.files = []; return
    folder, expanded = studio_obj.folder, set(getattr(studio_obj, "expanded", ()))
    settings = getattr(studio_obj, "settings", None)
    hide_non_note = bool(settings.get("hideNonNoteFolders", True)) if isinstance(settings, dict) else True
    expanded_keys = {fops.normalize_path_key(item) for item in expanded if item}
    pinned_keys = {fops.normalize_path_key(item) for item in getattr(studio_obj, "_pinned_visible_dirs", ()) if item}
    custom_budget = getattr(studio_obj, "_folder_tree_scan_budget", None)
    initial_budget = default_scan_budget if custom_budget is None else max(0, int(custom_budget))
    has_visible_note = (lambda p, **kw: directory_has_visible_note(p, **kw, probe_fn=lambda sub, **pkw: probe_directory_visible_note(sub, folder_ops_mod=fops, scandir_fn=scandir_fn, **pkw))) if has_visible_note_fn is None else has_visible_note_fn
    def scan():
        entries, note_memo, scan_budget = [], {}, [initial_budget]
        def visit(path, depth):
            if depth > 256: return
            for directory, name, child_str in _list_visible_dir_entries(path, fops=fops, is_searchable=is_searchable, scandir_fn=scandir_fn):
                if len(entries) >= 3000: return
                if not directory: entries.append(_entry_dict(name, child_str, directory=False, depth=depth, expanded=False)); continue
                child_key = fops.normalize_path_key(child_str)
                if hide_non_note and child_key not in pinned_keys and not has_visible_note(Path(child_str), depth=depth + 1, max_depth=max_depth, budget=scan_budget, memo=note_memo): continue
                is_expanded = child_key in expanded_keys
                entries.append(_entry_dict(name, child_str, directory=True, depth=depth, expanded=is_expanded))
                if is_expanded: visit(child_str, depth + 1)
        visit(folder, 0)
        return entries
    def finished(result, error):
        if not getattr(studio_obj, "retired", False) and not error and result is not None and generation == getattr(studio_obj, "_tree_generation", 0) and fops.same_path(folder, studio_obj.folder):
            studio_obj.files = result; _call_optional(studio_obj, "_watch_notes")
    _submit_task(studio_obj, scan, finished)

def toggle_directory(studio_obj, path, *, raw_local_path_fn=None, canonical_approved_dir_fn=None, folder_ops_mod=None) -> None:
    if not getattr(studio_obj, "folder", ""): return
    fops = folder_ops if folder_ops_mod is None else folder_ops_mod
    raw_fn = (lambda v: _default_raw_local_path(v, fops=fops)) if raw_local_path_fn is None else raw_local_path_fn
    canon_dir = (lambda v: _default_canonical_approved_dir(v, fops=fops)) if canonical_approved_dir_fn is None else canonical_approved_dir_fn
    raw = raw_fn(os.fspath(path) if isinstance(path, os.PathLike) else path)
    if not raw: return
    resolved = canon_dir(raw)
    canon = str(resolved) if resolved is not None else fops.canonical_path_str(raw)
    if not canon: return
    existing = [item for item in studio_obj.expanded if fops.same_path(item, canon)]
    if existing:
        for item in existing: studio_obj.expanded.discard(item)
        pinned = getattr(studio_obj, "_pinned_visible_dirs", None)
        for item in ([p for p in pinned if fops.same_path(p, canon)] if pinned is not None else ()): pinned.discard(item)
    else:
        if resolved is None: return
        studio_obj.expanded.add(canon)
    _call_optional(studio_obj, "_recover"); _call_optional(studio_obj, "_emit", False)
    _call_method(studio_obj, "_load_tree", load_tree, folder_ops_mod=fops)

def close_folder(studio_obj) -> None:
    studio_obj._tree_generation = getattr(studio_obj, "_tree_generation", 0) + 1
    _invalidate_workspace_links(studio_obj, getattr(studio_obj, "folder", ""))
    studio_obj.folder = ""
    _call_method(studio_obj, "closeFolderSearch", close_folder_search)
    studio_obj.files = []
    _clear_pinned_visible_dirs(studio_obj)
    _call_optional(getattr(studio_obj, "expanded", None), "clear")
    _call_optional(studio_obj, "_watch_notes"); _call_optional(studio_obj, "_recover"); _call_optional(studio_obj, "_emit", False)
