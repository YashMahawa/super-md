"""Place a torn-off tab at the drop target, with optional Wayland workspace support."""
from __future__ import annotations

from dataclasses import dataclass
import json
import os
import re
import subprocess

from PySide6.QtCore import QPoint, QTimer
from PySide6.QtGui import QCursor, QGuiApplication


@dataclass(frozen=True)
class TabPlacement:
    point: QPoint
    screen_name: str = ""
    workspace: str = ""


def _hyprctl(*args):
    try:
        result = subprocess.run(
            ["hyprctl", *args], capture_output=True, text=True, timeout=0.25, check=False,
        )
        if result.returncode == 0:
            return result.stdout.strip()
    except (OSError, subprocess.TimeoutExpired):
        pass
    return ""


def _monitor_at(monitors, point):
    for monitor in monitors:
        scale = monitor["scale"]
        width, height = monitor["width"], monitor["height"]
        if monitor["transform"] % 2:
            width, height = height, width
        x, y = monitor["x"], monitor["y"]
        if scale > 0 and x <= point.x() < x + width / scale and y <= point.y() < y + height / scale:
            return monitor
    return None


def _workspace(monitor) -> str:
    special = monitor.get("specialWorkspace", {}).get("name", "")
    if re.fullmatch(r"special:[\w.-]+", special):
        return special
    active = monitor["activeWorkspace"]
    if type(active.get("id")) is int and active["id"] > 0:
        return str(active["id"])
    name = active.get("name", "")
    return f"name:{name}" if re.fullmatch(r"[\w.-]+", name) else ""


def capture_tab_placement() -> TabPlacement:
    point = QCursor.pos()
    desktop = os.environ.get("XDG_CURRENT_DESKTOP", "").lower().split(":")
    if QGuiApplication.platformName().startswith("wayland") and "hyprland" in desktop:
        try:
            cursor = json.loads(_hyprctl("-j", "cursorpos"))
            point = QPoint(int(cursor["x"]), int(cursor["y"]))
            monitor = _monitor_at(json.loads(_hyprctl("-j", "monitors")), point)
            if monitor:
                return TabPlacement(point, monitor["name"], _workspace(monitor))
        except (ValueError, KeyError, TypeError):
            pass
    screen = QGuiApplication.screenAt(point)
    return TabPlacement(point, screen.name() if screen else "")


def place_detached_window(window, placement: TabPlacement):
    screen = next((screen for screen in QGuiApplication.screens() if screen.name() == placement.screen_name), None)
    if screen is None:
        screen = QGuiApplication.screenAt(placement.point)
    if screen is None:
        return
    window.setScreen(screen)
    geometry = screen.availableGeometry()
    width, height = min(window.width(), geometry.width()), min(window.height(), geometry.height())
    window.resize(width, height)
    x = min(max(placement.point.x() - width // 3, geometry.x()), geometry.x() + geometry.width() - width)
    y = min(max(placement.point.y() - 38, geometry.y()), geometry.y() + geometry.height() - height)
    window.setPosition(x, y)


def place_hyprland_workspace(window, placement: TabPlacement, title: str):
    """Wait for the compositor to map this window before moving its exact address."""
    workspace = placement.workspace
    if not workspace:
        return

    def place(attempt=0):
        try:
            if not window.isVisible():
                window.setProperty("placementTitle", "")
                return
            clients = json.loads(_hyprctl("-j", "clients"))
        except RuntimeError:
            return
        except ValueError:
            window.setProperty("placementTitle", "")
            return
        for client in clients if isinstance(clients, list) else ():
            if not isinstance(client, dict) or client.get("pid") != os.getpid() or client.get("title") != title:
                continue
            address = client.get("address", "")
            if not re.fullmatch(r"0x[0-9a-fA-F]+", address):
                continue
            current = client.get("workspace", {})
            if workspace not in (str(current.get("id")), current.get("name"), f'name:{current.get("name")}'):
                command = f'hl.dsp.window.move({{window="address:{address}",workspace="{workspace}",follow=false}})'
                if _hyprctl("dispatch", command) != "ok":
                    _hyprctl("dispatch", "movetoworkspacesilent", f"{workspace},address:{address}")
            window.setProperty("placementTitle", "")
            return
        if attempt < 10:
            QTimer.singleShot(50, window, lambda: place(attempt + 1))
        else:
            window.setProperty("placementTitle", "")

    QTimer.singleShot(0, window, place)
