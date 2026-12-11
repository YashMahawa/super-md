"""Connect Super MD to the AI agents installed for this user.

``super-md agent integrations detect|install|uninstall|sync-skills``

For each supported client this installs the portable ``super-md`` skill
(where the client reads skills from a folder) and a ``super-md`` stdio MCP
server entry in the client's own configuration file. Every change is
recorded in ``~/.config/super-md/agent-integrations.json`` so that

* ``sync-skills`` can refresh the installed skill copies after an app
  update (the app runs it at startup, so skills follow the app), and
* ``uninstall`` removes exactly what Super MD added, nothing else.

Existing configuration is never clobbered: a file that does not parse is
left alone and reported, an MCP entry named ``super-md`` that Super MD did
not write is kept, and every edited file gets a one-time backup.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import stat
import sys
import uuid
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable

if __package__:
    from .core.paths import resource_root
else:
    from core.paths import resource_root

SERVER_NAME = "super-md"
RECORD_VERSION = 1
TOML_BEGIN = "# >>> super-md (managed by Super MD; `super-md agent integrations uninstall` removes it)"
TOML_END = "# <<< super-md"
PRESERVED = "references/local-preferences.md"


class IntegrationError(ValueError):
    pass


def _env_path(name: str, default: Path) -> Path:
    value = os.environ.get(name)
    return Path(value).expanduser() if value else default


def home() -> Path:
    return Path(os.environ.get("HOME") or Path.home())


def config_home() -> Path:
    return _env_path("XDG_CONFIG_HOME", home() / ".config")


def data_home() -> Path:
    return _env_path("XDG_DATA_HOME", home() / ".local" / "share")


def sessions_dir() -> Path:
    """The private live-session discovery folder the desktop apps write."""
    if os.name == "nt" and not os.environ.get("XDG_DATA_HOME"):
        # Windows' app writes %LOCALAPPDATA%\Reze\agent-sessions (bridge.rs).
        local = os.environ.get("LOCALAPPDATA")
        base = Path(local) if local and Path(local).is_absolute() else home() / "AppData" / "Local"
        return base / "Reze" / "agent-sessions"
    return data_home() / "SuperMD" / "super-md" / "qt-studio" / "agent-sessions"


def record_path() -> Path:
    return config_home() / "super-md" / "agent-integrations.json"


def skill_source() -> Path:
    root = resource_root()
    for candidate in (root / "dist" / "super-md-skill", root / "docs" / "skills" / "super-md"):
        if (candidate / "SKILL.md").is_file():
            return candidate
    raise IntegrationError("The Super MD skill is missing from this installation")


@dataclass(frozen=True)
class Client:
    key: str
    name: str
    detect: Callable[[], bool]
    skill_dir: Callable[[], Path | None]
    config_file: Callable[[], Path]
    config_kind: str  # "json" (mcpServers object) or "codex-toml"


def _claude_dir() -> Path:
    return _env_path("CLAUDE_CONFIG_DIR", home() / ".claude")


def _claude_code_config() -> Path:
    # Claude Code keeps user-scoped MCP servers in ~/.claude.json, or in
    # $CLAUDE_CONFIG_DIR/.claude.json when that variable is set.
    configured = os.environ.get("CLAUDE_CONFIG_DIR")
    return Path(configured).expanduser() / ".claude.json" if configured else home() / ".claude.json"


def _codex_dir() -> Path:
    return _env_path("CODEX_HOME", home() / ".codex")


def _gemini_dir() -> Path:
    return _env_path("GEMINI_CLI_HOME", home()) / ".gemini"


def _cursor_dir() -> Path:
    return _env_path("CURSOR_HOME", home() / ".cursor")


def _on_path(command: str) -> bool:
    return shutil.which(command) is not None


CLIENTS: tuple[Client, ...] = (
    Client("claude-code", "Claude Code",
           lambda: _claude_dir().is_dir() or _claude_code_config().is_file() or _on_path("claude"),
           lambda: _claude_dir() / "skills" / SERVER_NAME, _claude_code_config, "json"),
    Client("claude-desktop", "Claude Desktop",
           lambda: (config_home() / "Claude").is_dir(),
           # Claude Desktop installs skills from an uploaded .zip, not a folder.
           lambda: None, lambda: config_home() / "Claude" / "claude_desktop_config.json", "json"),
    Client("codex", "Codex",
           lambda: _codex_dir().is_dir() or _on_path("codex"),
           lambda: _codex_dir() / "skills" / SERVER_NAME, lambda: _codex_dir() / "config.toml", "codex-toml"),
    Client("antigravity", "Antigravity",
           lambda: (_gemini_dir() / "antigravity").is_dir() or _on_path("antigravity"),
           lambda: _gemini_dir() / "antigravity" / "skills" / SERVER_NAME,
           lambda: _gemini_dir() / "antigravity" / "mcp_config.json", "json"),
    Client("gemini", "Gemini CLI",
           lambda: (_gemini_dir() / "settings.json").is_file() or _on_path("gemini"),
           lambda: _gemini_dir() / "skills" / SERVER_NAME, lambda: _gemini_dir() / "settings.json", "json"),
    Client("cursor", "Cursor",
           lambda: _cursor_dir().is_dir() or _on_path("cursor"),
           lambda: _cursor_dir() / "skills" / SERVER_NAME, lambda: _cursor_dir() / "mcp.json", "json"),
)


def client(key: str) -> Client:
    for item in CLIENTS:
        if item.key == key:
            return item
    raise IntegrationError(f"Unknown agent {key!r}; choose from: {', '.join(c.key for c in CLIENTS)}")


def default_launcher() -> str:
    """The stable `reze` command (Super MD's `super-md` before the rename) to
    put in MCP configs (not resolved, so an AppImage swapped in place by an
    update keeps working)."""
    for command in ("reze", "super-md"):
        found = shutil.which(command)
        if found:
            # The PATH match goes into every client's config too: hold it to
            # the same checks as an explicit --launcher.
            try:
                return validate_launcher(str(Path(found).absolute()))
            except IntegrationError:
                continue
    raise IntegrationError("The reze command is not on PATH; pass --launcher")


_LAUNCHER_NAME = re.compile(r"(?i)(reze|super-md)(\.exe)?|super-md-cli\.exe|(reze|super-md|supermd)[-_.\w]*\.appimage")


def validate_launcher(launcher: str) -> str:
    """An explicit --launcher goes into every AI client's MCP config, which
    those clients run on their next start: accept only a Reze command that
    is already an executable file only its owner (or root) can change."""
    if not os.path.isabs(launcher):
        raise IntegrationError("--launcher must be an absolute path")
    path = Path(launcher)
    if not _LAUNCHER_NAME.fullmatch(path.name):
        raise IntegrationError("--launcher must be the reze command (reze, super-md or a Reze AppImage)")
    try:
        target = path.resolve(strict=True)
        info = target.stat()
        link = path.lstat()
    except OSError as error:
        raise IntegrationError("--launcher does not exist") from error
    # A `reze` symlink is only as good as what it points at: the target must
    # be a Reze command too (an installed binary or AppImage), not any program.
    if not _LAUNCHER_NAME.fullmatch(target.name):
        raise IntegrationError("--launcher must be the reze command (reze, super-md or a Reze AppImage)")
    if not stat.S_ISREG(info.st_mode):
        raise IntegrationError("--launcher must be a file")
    if os.name != "nt":
        if not os.access(target, os.X_OK):
            raise IntegrationError("--launcher must be executable")
        if info.st_mode & 0o022 or info.st_uid not in (0, os.getuid()):
            raise IntegrationError("--launcher must belong to you or the system and not be writable by others")
        if stat.S_ISLNK(link.st_mode) and link.st_uid not in (0, os.getuid()):
            raise IntegrationError("--launcher must belong to you or the system and not be writable by others")
    return launcher


def server_entry(launcher: str) -> dict[str, Any]:
    return {"command": launcher, "args": ["agent", "mcp", "--live-sessions-dir", str(sessions_dir())]}


# ── Records ────────────────────────────────────────────────────────────────

def load_record() -> dict[str, Any]:
    path = record_path()
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return {"version": RECORD_VERSION, "clients": {}}
    except (OSError, ValueError) as error:
        raise IntegrationError(f"{path} is unreadable: {error}") from None
    if not isinstance(value, dict) or not isinstance(value.get("clients"), dict):
        raise IntegrationError(f"{path} is not a Super MD integration record")
    return value


def _atomic_write(path: Path, text: str, mode: int | None = None) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temp = path.with_name(f".{path.name}.{uuid.uuid4().hex}.tmp")
    try:
        with open(temp, "w", encoding="utf-8") as handle:
            handle.write(text)
            handle.flush()
            os.fsync(handle.fileno())
        if mode is not None:
            os.chmod(temp, mode)
        elif path.exists():
            os.chmod(temp, path.stat().st_mode & 0o777)
        os.replace(temp, path)
    finally:
        if temp.exists():
            temp.unlink()


def save_record(record: dict[str, Any]) -> None:
    _atomic_write(record_path(), json.dumps(record, indent=2, sort_keys=True) + "\n", 0o600)


def _backup_once(path: Path) -> None:
    backup = path.with_name(path.name + ".before-super-md")
    if path.is_file() and not backup.exists():
        shutil.copy2(path, backup)


# ── Skill copies ───────────────────────────────────────────────────────────

def _skill_files(folder: Path) -> list[Path]:
    files = []
    for path in sorted(folder.rglob("*")):
        relative = path.relative_to(folder)
        if any(part.startswith(".") for part in relative.parts) or relative.as_posix() == PRESERVED:
            continue
        if path.is_file() and not path.is_symlink():
            files.append(relative)
    return files


def skill_hash(folder: Path) -> str:
    digest = hashlib.sha256()
    for relative in _skill_files(folder):
        digest.update(relative.as_posix().encode() + b"\0")
        digest.update((folder / relative).read_bytes() + b"\0")
    return digest.hexdigest()


def install_skill_copy(destination: Path, source: Path | None = None) -> str:
    """Replace `destination` with the bundled skill, keeping the person's
    local-preferences.md. Returns the installed content hash."""
    source = source or skill_source()
    if destination.is_symlink():
        raise IntegrationError(f"{destination} is a symbolic link; Super MD leaves it alone")
    stage = destination.with_name(f".{destination.name}.{uuid.uuid4().hex}.new")
    stage.parent.mkdir(parents=True, exist_ok=True)
    try:
        for relative in _skill_files(source):
            target = stage / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source / relative, target)
        preferences = destination / PRESERVED
        # Never follow a link: the preferences file is copied, not its target.
        if preferences.is_file() and not preferences.is_symlink() and not preferences.parent.is_symlink():
            (stage / PRESERVED).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(preferences, stage / PRESERVED)
        old = None
        if destination.exists():
            old = destination.with_name(f".{destination.name}.{uuid.uuid4().hex}.old")
            destination.rename(old)
        stage.rename(destination)
        if old is not None:
            shutil.rmtree(old, ignore_errors=True)
    finally:
        if stage.exists():
            shutil.rmtree(stage, ignore_errors=True)
    return skill_hash(destination)


# ── MCP configuration files ────────────────────────────────────────────────

def _read_json(path: Path) -> dict[str, Any]:
    if not path.exists():
        return {}
    try:
        value = json.loads(path.read_text(encoding="utf-8") or "{}")
    except ValueError as error:
        raise IntegrationError(f"{path} is not plain JSON ({error.__class__.__name__}); add Super MD by hand") from None
    if not isinstance(value, dict):
        raise IntegrationError(f"{path} does not contain a JSON object")
    return value


def _ours(entry: Any, launcher: str | None) -> bool:
    return (isinstance(entry, dict) and isinstance(entry.get("args"), list) and entry["args"][:2] == ["agent", "mcp"]
            and (launcher is None or entry.get("command") == launcher))


def _toml_string(value: str) -> str:
    return json.dumps(value, ensure_ascii=False)


def codex_block(entry: dict[str, Any]) -> str:
    args = ", ".join(_toml_string(arg) for arg in entry["args"])
    return (f"{TOML_BEGIN}\n[mcp_servers.{SERVER_NAME}]\ncommand = {_toml_string(entry['command'])}\n"
            f"args = [{args}]\n{TOML_END}\n")


_TOML_MANAGED = re.compile(re.escape(TOML_BEGIN) + r".*?" + re.escape(TOML_END) + r"\n?", re.S)


def _codex_has_foreign_entry(text: str) -> bool:
    unmanaged = _TOML_MANAGED.sub("", text)
    return re.search(r"^\s*\[\s*mcp_servers\s*\.\s*[\"']?super-md[\"']?\s*\]", unmanaged, re.M) is not None


def add_mcp(item: Client, launcher: str) -> tuple[Path, str]:
    """Add the Super MD server to the client's config. Returns (file, outcome)."""
    path = item.config_file()
    entry = server_entry(launcher)
    if item.config_kind == "codex-toml":
        text = path.read_text(encoding="utf-8") if path.exists() else ""
        if _codex_has_foreign_entry(text):
            return path, "kept-existing"
        try:
            import tomllib
            tomllib.loads(text)
        except ImportError:
            pass
        except ValueError as error:
            raise IntegrationError(f"{path} is not valid TOML ({error}); add Super MD by hand") from None
        block = codex_block(entry)
        if _TOML_MANAGED.search(text):
            updated = _TOML_MANAGED.sub(lambda _: block, text, count=1)
        else:
            updated = text + ("" if not text or text.endswith("\n") else "\n") + ("\n" if text else "") + block
        if updated == text:
            return path, "unchanged"
        _backup_once(path)
        _atomic_write(path, updated)
        return path, "added"
    config = _read_json(path)
    servers = config.setdefault("mcpServers", {})
    if not isinstance(servers, dict):
        raise IntegrationError(f"{path}: mcpServers is not an object")
    existing = servers.get(SERVER_NAME)
    if existing is not None and not _ours(existing, None):
        return path, "kept-existing"
    if existing == entry:
        return path, "unchanged"
    servers[SERVER_NAME] = entry
    _backup_once(path)
    _atomic_write(path, json.dumps(config, indent=2, ensure_ascii=False) + "\n")
    return path, "added"


def remove_mcp(item: Client, launcher: str | None) -> str:
    path = item.config_file()
    if not path.exists():
        return "absent"
    if item.config_kind == "codex-toml":
        text = path.read_text(encoding="utf-8")
        updated = _TOML_MANAGED.sub("", text)
        if updated == text:
            return "absent"
        _atomic_write(path, re.sub(r"\n{3,}", "\n\n", updated))
        return "removed"
    config = _read_json(path)
    servers = config.get("mcpServers")
    if not isinstance(servers, dict) or not _ours(servers.get(SERVER_NAME), launcher):
        return "absent"
    del servers[SERVER_NAME]
    _atomic_write(path, json.dumps(config, indent=2, ensure_ascii=False) + "\n")
    return "removed"


# ── Commands ───────────────────────────────────────────────────────────────

def detect() -> list[dict[str, Any]]:
    record = load_record()["clients"]
    out = []
    for item in CLIENTS:
        skill = item.skill_dir()
        out.append({
            "client": item.key,
            "name": item.name,
            "detected": bool(item.detect()),
            "installed": item.key in record,
            "skillDir": str(skill) if skill else None,
            "configFile": str(item.config_file()),
        })
    return out


def install(keys: list[str], launcher: str, *, skill: bool = True, mcp: bool = True) -> list[dict[str, Any]]:
    record = load_record()
    results = []
    for key in keys:
        item = client(key)
        entry = dict(record["clients"].get(key) or {})
        result: dict[str, Any] = {"client": key, "name": item.name}
        try:
            folder = item.skill_dir()
            if skill and folder is not None:
                entry["skillHash"] = install_skill_copy(folder)
                entry["skillDir"] = str(folder)
                result["skill"] = str(folder)
            if mcp:
                path, outcome = add_mcp(item, launcher)
                result["mcp"] = outcome
                result["configFile"] = str(path)
                if outcome in ("added", "unchanged"):
                    entry["configFile"] = str(path)
                    entry["launcher"] = launcher
        except (IntegrationError, OSError) as error:
            result["error"] = str(error)[:500]
        if entry:
            record["clients"][key] = entry
        results.append(result)
    save_record(record)
    return results


def _read_preferences(preferences: Path) -> bytes | None:
    """The person's local-preferences.md, never through a symbolic link (a
    planted link would copy some other file out of their home)."""
    if preferences.parent.is_symlink() or preferences.is_symlink() or not preferences.is_file():
        return None
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_BINARY", 0)
    try:
        descriptor = os.open(preferences, flags)
    except OSError:
        return None
    with os.fdopen(descriptor, "rb") as handle:
        if not stat.S_ISREG(os.fstat(handle.fileno()).st_mode):
            return None
        return handle.read(1024 * 1024)


def _replace_file(destination: Path, data: bytes) -> None:
    """Write `data` to `destination` by renaming a fresh file over it, so a
    symbolic link already at `destination` is replaced, never followed."""
    stage = destination.with_name(f".{destination.name}.{uuid.uuid4().hex}.new")
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_BINARY", 0)
    descriptor = os.open(stage, flags, 0o600)
    try:
        with os.fdopen(descriptor, "wb") as handle:
            handle.write(data)
        os.replace(stage, destination)
    finally:
        if stage.exists():
            stage.unlink()


def uninstall(keys: list[str] | None) -> list[dict[str, Any]]:
    record = load_record()
    results = []
    for key in list(keys or record["clients"].keys()):
        entry = record["clients"].get(key)
        if entry is None:
            results.append({"client": key, "skipped": "not installed by Super MD"})
            continue
        item = client(key)
        result: dict[str, Any] = {"client": key}
        try:
            if entry.get("configFile"):
                result["mcp"] = remove_mcp(item, entry.get("launcher"))
            folder = Path(entry["skillDir"]) if entry.get("skillDir") else None
            if folder is not None and folder.is_dir() and not folder.is_symlink():
                preferences = folder / PRESERVED
                kept = _read_preferences(preferences)
                if kept is not None:
                    keep = folder.with_name(f"{folder.name}-local-preferences.md")
                    _replace_file(keep, kept)
                    result["keptPreferences"] = str(keep)
                shutil.rmtree(folder)
                result["skill"] = "removed"
            del record["clients"][key]
        except (IntegrationError, OSError) as error:
            result["error"] = str(error)[:500]
        results.append(result)
    save_record(record)
    return results


def sync_skills(source: Path | None = None) -> list[dict[str, Any]]:
    """Refresh installed skill copies whose bundled source changed."""
    path = record_path()
    if not path.exists():
        return []
    record = load_record()
    source = source or skill_source()
    wanted = skill_hash(source)
    results = []
    changed = False
    for key, entry in record["clients"].items():
        folder = entry.get("skillDir")
        if not folder:
            continue
        folder = Path(folder)
        if entry.get("skillHash") == wanted and folder.is_dir():
            continue
        if not folder.parent.is_dir():
            results.append({"client": key, "skipped": "agent folder removed"})
            continue
        try:
            entry["skillHash"] = install_skill_copy(folder, source)
            changed = True
            results.append({"client": key, "updated": str(folder)})
        except (IntegrationError, OSError) as error:
            results.append({"client": key, "error": str(error)[:500]})
    if changed:
        save_record(record)
    return results


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="super-md agent integrations", description=__doc__.split("\n\n")[0])
    sub = parser.add_subparsers(dest="action", required=True)
    sub.add_parser("detect", help="List supported agents and whether they are installed")
    add = sub.add_parser("install", help="Install the skill and MCP config into agents")
    add.add_argument("--client", action="append", default=[], help="Agent key (repeatable)")
    add.add_argument("--all-detected", action="store_true", help="Every agent found on this computer")
    add.add_argument("--launcher", help="Absolute path of the super-md command for MCP configs")
    add.add_argument("--no-skill", action="store_true")
    add.add_argument("--no-mcp", action="store_true")
    remove = sub.add_parser("uninstall", help="Remove exactly what Super MD added")
    remove.add_argument("--client", action="append", default=[])
    sub.add_parser("sync-skills", help="Refresh installed skills after an app update")
    args = parser.parse_args(argv)
    try:
        if args.action == "detect":
            result: Any = detect()
        elif args.action == "install":
            keys = list(args.client)
            if args.all_detected:
                keys += [item.key for item in CLIENTS if item.detect() and item.key not in keys]
            if not keys:
                raise IntegrationError("Choose --client KEY or --all-detected")
            launcher = validate_launcher(args.launcher) if args.launcher else default_launcher()
            result = install(keys, launcher, skill=not args.no_skill, mcp=not args.no_mcp)
        elif args.action == "uninstall":
            result = uninstall(args.client or None)
        else:
            result = sync_skills()
    except (IntegrationError, OSError) as error:
        print(json.dumps({"ok": False, "error": {"type": type(error).__name__, "message": str(error)[:1000]}}))
        return 2
    print(json.dumps({"ok": True, "result": result}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
