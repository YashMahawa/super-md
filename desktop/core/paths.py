"""Centralized filesystem roots for source checkouts and frozen desktop bundles."""
from __future__ import annotations

import sys
from pathlib import Path

DESKTOP_DIR = Path(__file__).resolve().parents[1]
SOURCE_ROOT = DESKTOP_DIR.parent


def resource_root() -> Path:
    if getattr(sys, "frozen", False):
        return Path(sys._MEIPASS) / "resources"
    return SOURCE_ROOT


RESOURCE_ROOT = resource_root()


# Agent credentials a Reze process may hold in its environment. Programs it
# starts (the export engine, cloudflared, Python) never need them.
SECRET_ENVIRONMENT = ("SUPERMD_MCP_TOKEN", "REZE_MCP_TOKEN", "TUNNEL_TOKEN")


def child_environment() -> dict[str, str]:
    """This process's environment without agent credentials, for child processes."""
    import os
    return {key: value for key, value in os.environ.items() if key not in SECRET_ENVIRONMENT}
