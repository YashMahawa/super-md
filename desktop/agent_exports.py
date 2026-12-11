"""Headless exports through Super MD's native engine; never loads Qt or executes code."""
from __future__ import annotations

import base64
import hashlib
import html
import json
import os
import re
import shutil
import subprocess
import stat
import sys
import tempfile
import urllib.parse
from pathlib import Path
from typing import Any

from core.paths import DESKTOP_DIR, SOURCE_ROOT, child_environment, resource_root

try:
    from . import documents
    from .agent_documents import AgentDocumentError, DocumentStore, RevisionConflict, _scan_read_only, _symlink_component
    from .frontmatter import strip_frontmatter
except ImportError:
    import documents
    from agent_documents import AgentDocumentError, DocumentStore, RevisionConflict, _scan_read_only, _symlink_component
    from frontmatter import strip_frontmatter

DEFAULT_PDF_OPTIONS = {
    "pageSize": "a4", "margin": 14, "fontSize": 10.5, "lineHeight": 1.5,
    "paragraphSpacing": 0.65, "fontFamily": "Manrope", "pageNumbers": True,
    "themed": False, "themeAccent": "#386a57",
}
PAGE_SIZES = {"a3", "a4", "a5", "a6", "iso-b4", "iso-b5", "iso-b6", "letter", "legal", "tabloid", "executive"}
MAX_PDF = 250_000_000
MAX_EXPORT_REQUEST = 120_000_000
_INLINE_IMAGE = re.compile(r"!\[(?:\\.|[^\]\n])*\]\(\s*(?:<([^>\n]+)>|([^\s)]+))")
_IMAGE_LABEL = re.compile(r"!\[(?:\\.|[^\]\n])*\](?:\s*\[([^\]\n]*)\])?")
_REFERENCE = re.compile(r"(?m)^ {0,3}\[([^\]\n]+)\]:\s*(?:<([^>\n]+)>|(\S+))")
_OBSIDIAN_IMAGE = re.compile(r"!\[\[([^\[\r\n\]|]+)(?:\|[^\r\n\]]+)?\]\]")
_HTML_COMMENT = re.compile(r"<!--[\s\S]*?-->")
_INLINE_CODE = re.compile(r"(`+)(?!`)(.*?)(?<!`)\1(?!`)")
_FENCE = re.compile(r"^\s{0,3}(`{3,}|~{3,})")


def _scan_html_tag(text: str, start: int) -> tuple[str, bool, int, dict[str, str]] | None:
    length = len(text)
    if start >= length or text[start] != "<":
        return None
    pos = start + 1
    closing = False
    if pos < length and text[pos] == "/":
        closing = True
        pos += 1
    if pos >= length or not text[pos].isascii() or not text[pos].isalpha():
        return None
    name_start = pos
    pos += 1
    while pos < length and text[pos].isascii() and (text[pos].isalnum() or text[pos] == "-"):
        pos += 1
    name = text[name_start:pos].lower()
    attrs: dict[str, str] = {}
    if closing:
        while pos < length and text[pos].isspace():
            pos += 1
        return (name, True, pos + 1, attrs) if pos < length and text[pos] == ">" else None
    if pos < length and not (text[pos].isspace() or text[pos] in "/>"):
        return None
    while pos < length:
        while pos < length and text[pos].isspace():
            pos += 1
        if pos >= length:
            return None
        if text[pos] == ">":
            return (name, False, pos + 1, attrs)
        if text[pos] == "/" and pos + 1 < length and text[pos + 1] == ">":
            return (name, False, pos + 2, attrs)
        if text[pos] == "/":
            pos += 1
            continue
        attr_start = pos
        while pos < length and text[pos].isascii() and (text[pos].isalnum() or text[pos] in "_.:-"):
            pos += 1
        if pos == attr_start or not (text[attr_start].isalpha() or text[attr_start] in "_:"):
            return None
        attr_name = text[attr_start:pos].lower()
        while pos < length and text[pos].isspace():
            pos += 1
        attr_val = ""
        if pos < length and text[pos] == "=":
            pos += 1
            while pos < length and text[pos].isspace():
                pos += 1
            if pos >= length:
                return None
            quote = text[pos]
            if quote in ('"', "'"):
                close_idx = text.find(quote, pos + 1)
                if close_idx < 0:
                    return None
                attr_val = html.unescape(text[pos + 1:close_idx])
                pos = close_idx + 1
            else:
                val_start = pos
                while (pos < length and not text[pos].isspace() and text[pos] not in "\"'=<>`"
                       and not (text[pos] == "/" and pos + 1 < length and text[pos + 1] == ">")):
                    pos += 1
                if pos == val_start:
                    return None
                attr_val = html.unescape(text[val_start:pos])
        if attr_name not in attrs:
            attrs[attr_name] = attr_val
    return None


def _html_img_sources(visible: str) -> list[str]:
    sources: list[str] = []
    pos = 0
    length = len(visible)
    while True:
        lt = visible.find("<", pos)
        if lt < 0 or lt >= length:
            break
        if visible.startswith("<!--", lt):
            end = visible.find("-->", lt + 4)
            pos = length if end < 0 else end + 3
            continue
        parsed = _scan_html_tag(visible, lt)
        if parsed is None:
            pos = lt + 1
            continue
        name, closing, end_pos, attrs = parsed
        if not closing and name == "img":
            src = attrs.get("src", "").strip()
            if src:
                sources.append(src)
        pos = end_pos
    return sources


def validate_pdf_options(value: dict[str, Any] | None) -> dict[str, Any]:
    options = {**DEFAULT_PDF_OPTIONS, **(value or {})}
    allowed = set(DEFAULT_PDF_OPTIONS)
    unknown = set(options) - allowed
    if unknown:
        raise AgentDocumentError("Unsupported PDF option(s): " + ", ".join(sorted(unknown)))
    if options["pageSize"] not in PAGE_SIZES:
        raise AgentDocumentError("pageSize must be a supported A, ISO B, Letter, Legal, Tabloid, or Executive size")
    for key, low, high in (("margin", 4, 60), ("fontSize", 5, 24),
                           ("lineHeight", 0.9, 2.2), ("paragraphSpacing", 0, 3)):
        number = options[key]
        if isinstance(number, bool) or not isinstance(number, (int, float)) or not low <= number <= high:
            raise AgentDocumentError(f"{key} must be between {low} and {high}")
    if not isinstance(options["fontFamily"], str) or not options["fontFamily"].strip() or len(options["fontFamily"]) > 120:
        raise AgentDocumentError("fontFamily must be a non-empty name up to 120 characters")
    if not isinstance(options["pageNumbers"], bool) or not isinstance(options["themed"], bool):
        raise AgentDocumentError("pageNumbers and themed must be booleans")
    if not isinstance(options["themeAccent"], str) or not re.fullmatch(r"#[0-9A-Fa-f]{6}", options["themeAccent"]):
        raise AgentDocumentError("themeAccent must be a six-digit hexadecimal color")
    return options


ENGINE_NAMES = ("smd-engine", "smd-engine.exe")


def trusted_engine(path: Path) -> Path:
    """Check a caller-named engine before running it.

    ``--engine`` comes from the command line an agent writes, so it must name
    a real, already-executable smd-engine that only its owner (or root) can
    change. Files the agent CLI itself writes are never executable, so an
    agent cannot plant an engine and then run it.
    """
    candidate = path.expanduser().resolve(strict=True)
    if candidate.name.lower() not in ENGINE_NAMES:
        raise AgentDocumentError("--engine must be an smd-engine executable")
    info = candidate.stat()
    if not stat.S_ISREG(info.st_mode):
        raise AgentDocumentError("Native export engine is not a file")
    if os.name != "nt":
        if not info.st_mode & stat.S_IXUSR or not os.access(candidate, os.X_OK):
            raise AgentDocumentError("Native export engine is not executable")
        if info.st_mode & 0o022:
            raise AgentDocumentError("Native export engine must not be writable by other users")
        if info.st_uid not in (0, os.getuid()):
            raise AgentDocumentError("Native export engine must belong to you or to the system")
    return candidate


def find_engine(explicit: str | os.PathLike[str] | None = None) -> Path:
    if explicit:
        return trusted_engine(Path(explicit))
    executable = "smd-engine.exe" if os.name == "nt" else "smd-engine"
    # A frozen agent (Windows' super-md-cli.exe) sits beside Reze.exe and the engine.
    packaged = (resource_root() / "desktop" / executable, Path(sys.executable).parent / executable) if getattr(sys, "frozen", False) else ()
    # Installed layouts keep the engine beside the launchers, one level above
    # the agent sources: ~/.local/opt/super-md-*/, /usr/lib/super-md/ and the
    # AppImage's $APPDIR/usr/lib/super-md/.
    environment = tuple(Path(value) for value in (os.environ.get("SUPERMD_ENGINE"),) if value)
    appdir = tuple(Path(value) / "usr" / "lib" / "super-md" / executable for value in (os.environ.get("APPDIR"),) if value)
    on_path = tuple(Path(found) for found in (shutil.which(executable),) if found)
    candidates = (*packaged, *environment, SOURCE_ROOT.parent / executable, *appdir, DESKTOP_DIR / executable,
                  SOURCE_ROOT / "smd-core" / "target" / "release" / executable,
                  SOURCE_ROOT / "smd-core" / "target" / "debug" / executable,
                  Path("/usr/lib/super-md") / executable, Path("/opt/super-md") / executable, *on_path)
    for candidate in candidates:
        if not candidate.is_file():
            continue
        # Every fallback passes the same name, ownership and writability
        # checks as --engine: a planted or world-writable binary is never run.
        if candidate in environment:
            return trusted_engine(candidate)
        try:
            return trusted_engine(candidate)
        except (AgentDocumentError, OSError):
            continue
    raise AgentDocumentError("Native PDF/SMD export engine is unavailable; provide --engine or build smd-core's smd-engine")


def default_font_dir(engine: Path) -> Path | None:
    """Extra fonts shipped beside the engine; its own fonts are built in."""
    directory = engine.parent / "fonts"
    return directory if directory.is_dir() and not directory.is_symlink() else None


def _clean_markdown_images(markdown: str) -> str:
    """Drop fenced code before discovering image sources for offline packaging."""
    kept = []
    fence_char: str | None = None
    fence_size = 0
    for line in markdown.splitlines(keepends=True):
        match = _FENCE.match(line.rstrip("\r\n"))
        if match:
            marker = match.group(1)
            if fence_char is None:
                fence_char, fence_size = marker[0], len(marker)
            elif marker[0] == fence_char and len(marker) >= fence_size:
                fence_char = None
            kept.append("\n" if line.endswith("\n") else "")
        elif fence_char is None:
            kept.append(_INLINE_CODE.sub(" ", line))
        else:
            kept.append("\n" if line.endswith("\n") else "")
    return _HTML_COMMENT.sub("", "".join(kept))


# Matches smd_document::MAX_STEP_NESTING_DEPTH: decks nested deeper fail to
# render natively, and recursing further would let a crafted note exhaust
# Python's recursion limit.
MAX_STEP_NESTING_DEPTH = 8


def _image_destinations(markdown: str, depth: int = 0) -> list[str]:
    markdown = strip_frontmatter(markdown)
    visible = _clean_markdown_images(markdown)
    references = {}
    for match in _REFERENCE.finditer(visible):
        label = " ".join(match.group(1).casefold().split())
        references[label] = match.group(2) or match.group(3)
    sources = [match.group(1) or match.group(2) for match in _INLINE_IMAGE.finditer(visible)]
    sources.extend(match.group(1) for match in _OBSIDIAN_IMAGE.finditer(visible))
    sources.extend(_html_img_sources(visible))
    for match in _IMAGE_LABEL.finditer(visible):
        label = match.group(1) or re.search(r"!\[([^\]]*)\]", match.group(0)).group(1)
        normalized = " ".join(label.casefold().split())
        if normalized in references:
            sources.append(references[normalized])
    # Image sequences are fenced JSON, not Markdown image nodes. Include every
    # frame for offline PDF export, while ignoring fences containing examples.
    marker = None
    language = ""
    body = []
    for line in markdown.splitlines():
        fence = _FENCE.match(line)
        if marker is None:
            if fence:
                marker = fence.group(1)
                language = line[fence.end():].strip()
                body = []
        elif fence and fence.group(1)[0] == marker[0] and len(fence.group(1)) >= len(marker) and not line[fence.end():].strip():
            if language.lower().startswith("reze-"):
                language = "smd-" + language[5:].lower()
            if language in ("smd-steps", "smd-step-grid") and depth >= MAX_STEP_NESTING_DEPTH:
                pass
            elif language in ("smd-steps", "smd-step-grid") and not "\n".join(body).lstrip().startswith("{"):
                # A Markdown deck: its steps are ordinary Markdown.
                sources.extend(_image_destinations("\n".join(body), depth + 1))
            elif language in ("smd-steps", "smd-step-grid"):
                try:
                    deck = json.loads("\n".join(body))
                    steps = deck.get("steps", []) if isinstance(deck, dict) else []
                    if isinstance(steps, list):
                        for step in steps:
                            if not isinstance(step, dict):
                                continue
                            if isinstance(step.get("image"), str):
                                sources.append(step["image"])
                            if isinstance(step.get("markdown"), str):
                                sources.extend(_image_destinations(step["markdown"], depth + 1))
                except (ValueError, TypeError):
                    pass  # The native renderer reports invalid step JSON.
            marker = None
        else:
            body.append(line)
    # Stable unique sequence keeps request sizes down while preserving lookup keys.
    return list(dict.fromkeys(source for source in sources if source))


def _contains_unsupported_diagrams(markdown: str) -> bool:
    _, fences = _scan_read_only(strip_frontmatter(markdown), collect_fences=True)
    return any(span.language in ("mermaid", "smd-chart") for span in fences)


def _resolve_image_assets(store: DocumentStore, note: Path, markdown: str,
                          embedded: dict[str, str]) -> dict[str, str]:
    # Portable SMD stores complete data URLs, whereas export-json accepts raw
    # base64. Send only referenced images, preserving their decoded bytes and
    # avoiding unrelated portable assets in the typesetter request.
    assets: dict[str, str] = {}
    note_dir = note.parent.resolve(strict=True)
    for source in _image_destinations(markdown):
        if source in embedded:
            _mime, payload = documents.image_data(embedded[source])
            assets[source] = base64.b64encode(payload).decode("ascii")
            continue
        if source.startswith("data:"):
            documents.image_data(source)
            assets[source] = source.split(",", 1)[1]
            continue
        if source.lower().startswith(("http://", "https://", "//")):
            raise AgentDocumentError(f"PDF export cannot fetch remote image {source[:180]!r}; embed it first in the app")
        if "://" in source:
            raise AgentDocumentError(f"Unsupported image URL scheme in {source[:160]!r}")
        relative = urllib.parse.unquote(source.split("#", 1)[0].split("?", 1)[0])
        if not relative or Path(relative).is_absolute() or re.match(r"[A-Za-z]:", relative):
            raise AgentDocumentError("Image path must be relative to its note")
        if any(part.startswith(".") and part not in (".", "..") for part in re.split(r"[\\/]", relative)):
            # Same rule as DocumentStore: hidden files and folders stay private.
            raise AgentDocumentError(f"Hidden image paths are not allowed: {source[:160]!r}")
        candidate = (note_dir / relative).absolute()
        if _symlink_component(candidate):
            raise AgentDocumentError(f"Symlink image paths are not allowed: {source[:160]!r}")
        try:
            image = candidate.resolve(strict=True)
        except OSError as exc:
            raise AgentDocumentError(f"Local image is unavailable: {source[:160]!r}") from exc
        if image != note_dir and note_dir not in image.parents:
            raise AgentDocumentError("Image is outside the note's folder")
        if not image.is_file() or image.stat().st_size > documents.MAX_IMAGE:
            raise AgentDocumentError("Local image is missing or exceeds 25 MB")
        mime = documents.MIMES.get(image.suffix.lower().lstrip("."))
        if mime is None:
            raise AgentDocumentError("Local image type must be PNG, JPEG, SVG, GIF, WebP, or AVIF")
        payload = image.read_bytes()
        if len(payload) > documents.MAX_IMAGE:
            raise AgentDocumentError("Local image exceeds 25 MB")
        assets[source] = base64.b64encode(payload).decode("ascii")
    return assets


def _check_local_images(note: Path, markdown: str, embedded: dict[str, str]) -> None:
    """Refuse a note whose local images the native engine would read from
    hidden folders, through symlinks or outside the note's folder; the same
    limits PDF export applies. Remote and embedded images are left alone."""
    note_dir = note.parent.resolve(strict=True)
    for source in _image_destinations(markdown):
        if source in embedded or source.startswith("data:") or "://" in source or source.startswith("//"):
            continue
        relative = urllib.parse.unquote(source.split("#", 1)[0].split("?", 1)[0])
        if not relative:
            continue
        if Path(relative).is_absolute() or re.match(r"[A-Za-z]:", relative):
            raise AgentDocumentError("Image path must be relative to its note")
        if any(part.startswith(".") and part not in (".", "..") for part in re.split(r"[\\/]", relative)):
            raise AgentDocumentError(f"Hidden image paths are not allowed: {source[:160]!r}")
        candidate = (note_dir / relative).absolute()
        if _symlink_component(candidate):
            raise AgentDocumentError(f"Symlink image paths are not allowed: {source[:160]!r}")
        resolved = candidate.resolve(strict=False)
        if resolved != note_dir and note_dir not in resolved.parents:
            raise AgentDocumentError("Image is outside the note's folder")


def _read_font_assets(font_dir: str | os.PathLike[str] | None) -> dict[str, str]:
    if not font_dir:
        return {}
    directory = Path(font_dir).expanduser().resolve(strict=True)
    if not directory.is_dir():
        raise AgentDocumentError("font-dir must be a directory")
    files = sorted([path for path in directory.iterdir() if path.suffix.lower() in (".ttf", ".otf")])
    if len(files) > 32:
        raise AgentDocumentError("PDF font directory exceeds 32 font files")
    total, result = 0, {}
    for path in files:
        if path.is_symlink() or not path.is_file():
            raise AgentDocumentError("PDF font directories cannot contain symlink fonts")
        size = path.stat().st_size
        total += size
        if size <= 0 or size > 20_000_000 or total > 64_000_000:
            raise AgentDocumentError("PDF font assets exceed the per-file or 64 MB total limit")
        result["__font_" + path.name] = base64.b64encode(path.read_bytes()).decode("ascii")
    return result


def _sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def _publish_create_only(stage: Path, target: Path, *, max_size: int) -> dict:
    size = stage.stat().st_size
    if size <= 0 or size > max_size:
        raise AgentDocumentError(f"Generated output must be between 1 byte and {max_size // 1_000_000} MB")
    if target.exists():
        raise RevisionConflict("Export never overwrites an existing file")
    if _symlink_component(target):
        raise AgentDocumentError("Refusing to publish through a symlink path")
    try:
        os.link(stage, target)
    except FileExistsError as exc:
        raise RevisionConflict("An output file was created while export was running") from exc
    except OSError as exc:
        raise AgentDocumentError("Could not atomically publish export; choose a same-volume output folder") from exc
    return {"path": str(target), "bytes": size, "sha256": _sha256_file(target), "saved": True}


def export_smd(store: DocumentStore, source_value: str, output_value: str, *, engine=None) -> dict:
    source = store.resolve(source_value)
    target = store.resolve(output_value, must_exist=False)
    if source == target:
        raise AgentDocumentError("SMD export output must be a separate file")
    if target.suffix.lower() not in (".reze", ".smd"):
        raise AgentDocumentError("Portable export output must use the .reze or .smd extension")
    if target.exists():
        raise RevisionConflict("Export never overwrites an existing file")
    markdown, assets, portable, _raw = store._load(source)
    _check_local_images(source, markdown, assets)
    sources = _image_destinations(markdown)
    unresolved = [item for item in sources if item not in assets and not item.startswith("data:")]
    if not unresolved:
        data = documents.compressed_bundle(markdown, assets)
        fd, stage_name = tempfile.mkstemp(prefix=f".{target.name}.", suffix=".stage", dir=target.parent)
        try:
            with os.fdopen(fd, "wb") as stream:
                stream.write(data); stream.flush(); os.fsync(stream.fileno())
            result = _publish_create_only(Path(stage_name), target, max_size=documents.MAX_FILE)
        finally:
            Path(stage_name).unlink(missing_ok=True)
        return {**result, "source": store.display_path(source), "format": "supermd-smd", "assets": len(assets)}
    executable = find_engine(engine)
    fd, stage_name = tempfile.mkstemp(prefix=f".{target.name}.", suffix=".stage.smd", dir=target.parent)
    os.close(fd)
    stage = Path(stage_name)
    stage.unlink(missing_ok=True)
    try:
        completed = subprocess.run([str(executable), "pack", str(source), str(stage)],
                                   stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   timeout=120, check=False, shell=False, env=child_environment())
        if completed.returncode:
            message = completed.stderr.decode("utf-8", errors="replace")[:1000].strip()
            raise AgentDocumentError(message or "Native SMD packing failed")
        result = _publish_create_only(stage, target, max_size=documents.MAX_FILE)
        return {**result, "source": store.display_path(source), "format": "supermd-smd"}
    except subprocess.TimeoutExpired as exc:
        raise AgentDocumentError("SMD export timed out after 120 seconds") from exc
    finally:
        stage.unlink(missing_ok=True)


def export_obsidian(store: DocumentStore, source_value: str, output_value: str, *, engine=None) -> dict:
    """An Obsidian-ready ZIP: one plain .md plus assets/, made by the native engine."""
    source = store.resolve(source_value)
    target = store.resolve(output_value, must_exist=False)
    if target.suffix.lower() != ".zip":
        raise AgentDocumentError("Obsidian export output must use the .zip extension")
    if target.exists():
        raise RevisionConflict("Export never overwrites an existing file")
    markdown, assets, _portable, _raw = store._load(source)
    _check_local_images(source, markdown, assets)
    executable = find_engine(engine)
    fd, stage_name = tempfile.mkstemp(prefix=f".{target.name}.", suffix=".stage.zip", dir=target.parent)
    os.close(fd)
    stage = Path(stage_name)
    stage.unlink(missing_ok=True)
    try:
        completed = subprocess.run([str(executable), "obsidian", str(stage), str(source)],
                                   stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   timeout=120, check=False, shell=False, env=child_environment())
        if completed.returncode:
            message = completed.stderr.decode("utf-8", errors="replace")[:1000].strip()
            raise AgentDocumentError(message or "Obsidian export failed")
        try:
            report = json.loads(completed.stdout.decode("utf-8", errors="replace"))
        except json.JSONDecodeError:
            report = {}
        result = _publish_create_only(stage, target, max_size=documents.MAX_FILE)
        return {**result, "source": store.display_path(source), "format": "obsidian-zip",
                "assets": report.get("assets", 0)}
    except subprocess.TimeoutExpired as exc:
        raise AgentDocumentError("Obsidian export timed out after 120 seconds") from exc
    finally:
        stage.unlink(missing_ok=True)


def export_pdf(store: DocumentStore, source_value: str, output_value: str, *, options=None,
               engine=None, font_dir=None) -> dict:
    source = store.resolve(source_value)
    target = store.resolve(output_value, must_exist=False)
    if source == target:
        raise AgentDocumentError("PDF output must be a separate file")
    if target.suffix.lower() != ".pdf":
        raise AgentDocumentError("PDF output must use the .pdf extension")
    if target.exists():
        raise RevisionConflict("Export never overwrites an existing file")
    normalized = validate_pdf_options(options)
    markdown, embedded, _, _raw = store._load(source)
    # The engine draws Mermaid and smd-chart blocks itself (static snapshots).
    assets = _resolve_image_assets(store, source, markdown, embedded)
    executable = find_engine(engine)
    # A caller's font folder is read like any other input: inside the roots.
    assets.update(_read_font_assets(store.resolve(font_dir) if font_dir else default_font_dir(executable)))
    request = {"content": markdown, "assets": assets, "options": normalized}
    try:
        encoded = json.dumps(request, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    except (TypeError, UnicodeError) as exc:
        raise AgentDocumentError("PDF request must be valid JSON text") from exc
    if len(encoded) > MAX_EXPORT_REQUEST:
        raise AgentDocumentError("PDF request exceeds the 120 MB native engine input limit")
    fd, stage_name = tempfile.mkstemp(prefix=f".{target.name}.", suffix=".stage.pdf", dir=target.parent)
    os.close(fd)
    Path(stage_name).unlink(missing_ok=True)
    try:
        completed = subprocess.run([str(executable), "export-json", stage_name], input=encoded,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=120,
                                   check=False, shell=False, env=child_environment())
        if completed.returncode:
            message = completed.stderr.decode("utf-8", errors="replace")[:1000].strip()
            raise AgentDocumentError(message or "Native PDF export failed")
        stage = Path(stage_name)
        with stage.open("rb") as stream:
            if stream.read(5) != b"%PDF-":
                raise AgentDocumentError("Native PDF export produced an invalid PDF")
        result = _publish_create_only(stage, target, max_size=MAX_PDF)
        return {**result, "source": store.display_path(source), "format": "pdf", "options": normalized}
    except subprocess.TimeoutExpired as exc:
        raise AgentDocumentError("PDF export timed out after 120 seconds") from exc
    finally:
        Path(stage_name).unlink(missing_ok=True)
