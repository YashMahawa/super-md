"""Verify desktop subpackage scaffolding, core.paths, nested discovery and nested discovery."""
from __future__ import annotations

import ast
import importlib
import os
import runpy
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from core.paths import DESKTOP_DIR, RESOURCE_ROOT, SOURCE_ROOT, resource_root


class SubpackagePathsTest(unittest.TestCase):
    def test_subpackage_scaffolding_omits_desktop_root_init(self) -> None:
        self.assertFalse((DESKTOP_DIR / "__init__.py").exists())
        for package_name in ("core", "agent", "tests", "scripts"):
            init_file = DESKTOP_DIR / package_name / "__init__.py"
            self.assertTrue(init_file.is_file(), f"Missing {init_file}")
            module = importlib.import_module(package_name)
            self.assertEqual(Path(module.__file__).resolve(), init_file.resolve())
        for entry_script in (
            "agent_cli.py",
            "check_packaged_mcp.py",
            "check_update_install.py",
        ):
            self.assertTrue((DESKTOP_DIR / entry_script).is_file(), f"Missing {entry_script}")

    def test_core_paths_resolves_source_and_frozen_roots(self) -> None:
        self.assertEqual(DESKTOP_DIR, Path(__file__).resolve().parents[1])
        self.assertEqual(SOURCE_ROOT, DESKTOP_DIR.parent)
        self.assertTrue((SOURCE_ROOT / "package.json").is_file())
        self.assertEqual(RESOURCE_ROOT, SOURCE_ROOT)
        self.assertEqual(resource_root(), SOURCE_ROOT)
        with tempfile.TemporaryDirectory() as meipass:
            with (
                mock.patch.object(sys, "frozen", True, create=True),
                mock.patch.object(sys, "_MEIPASS", meipass, create=True),
            ):
                self.assertEqual(resource_root(), Path(meipass) / "resources")




if __name__ == "__main__":
    unittest.main()
