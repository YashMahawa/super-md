# PyInstaller spec for the frozen agent tools (the agent CLI, MCP server and
# Cloud MCP quick tunnel). Windows ships super-md-cli.exe beside Reze.exe and
# smd-engine.exe; macOS ships it as `reze` inside Reze.app (REZE_AGENT_NAME=reze,
# see packaging/macos/make-dmg.sh). One directory, no self-extraction on start.
#   pip install --require-hashes -r packaging/linux/agent-requirements.lock
#   pip install --require-hashes -r packaging/linux/agent-build-requirements.lock
#   pyinstaller --noconfirm desktop/agent-cli.spec
import os
from pathlib import Path
from PyInstaller.utils.hooks import collect_data_files, collect_submodules, copy_metadata

root = Path(SPECPATH).parent
name = os.environ.get("REZE_AGENT_NAME") or "super-md-cli"
data = [(str(root / "docs/skills/super-md"), "resources/docs/skills/super-md"),
        (str(root / "docs/AUTHORING.md"), "resources/docs"),
        (str(root / "docs/AGENT-INTERFACE.md"), "resources/docs")]
if (root / "LICENSE").exists():
    data.append((str(root / "LICENSE"), "resources/licenses"))
hidden = collect_submodules("mcp", filter=lambda name: name != "mcp.__main__" and not name.startswith("mcp.cli"))
hidden += collect_submodules("websockets") + ["certifi"]
# The agent imports many of its own modules lazily: take them all (not tests).
desktop = root / "desktop"
hidden += [p.stem for p in desktop.glob("*.py") if not p.stem.startswith(("test_", "check_"))]
hidden += ["core." + p.stem for p in (desktop / "core").glob("*.py") if not p.stem.startswith("test_")]
data += collect_data_files("mcp") + collect_data_files("certifi", includes=["cacert.pem"])
data += copy_metadata("mcp", recursive=True) + copy_metadata("websockets", recursive=True)

analysis = Analysis([str(root / "desktop/agent_cli.py")], pathex=[str(root / "desktop")],
    datas=data, hiddenimports=hidden, excludes=["tkinter", "PySide6", "matplotlib", "numpy"])
pyz = PYZ(analysis.pure)
exe = EXE(pyz, analysis.scripts, [], exclude_binaries=True, name=name,
    debug=False, strip=False, upx=False, console=True)
COLLECT(exe, analysis.binaries, analysis.datas, strip=False, upx=False, name=name)
