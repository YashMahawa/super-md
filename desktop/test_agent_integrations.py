"""Agent integrations: skill copies and MCP entries for each AI client."""
import json
import os
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest.mock import patch

import agent_integrations as ai

LAUNCHER = "/home/test/.local/bin/super-md"


class IntegrationTest(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.home = Path(self.folder.name)
        env = {"HOME": str(self.home), "XDG_CONFIG_HOME": str(self.home / ".config"),
               "XDG_DATA_HOME": str(self.home / ".local/share"), "PATH": "/nonexistent"}
        for name in ("CLAUDE_CONFIG_DIR", "CODEX_HOME", "GEMINI_CLI_HOME", "CURSOR_HOME"):
            env[name] = ""
        self.env = patch.dict(os.environ, env)
        self.env.start()
        for name in ("CLAUDE_CONFIG_DIR", "CODEX_HOME", "GEMINI_CLI_HOME", "CURSOR_HOME"):
            del os.environ[name]

    def tearDown(self):
        self.env.stop()
        self.folder.cleanup()

    def test_detects_only_present_agents(self):
        (self.home / ".codex").mkdir()
        (self.home / ".config/Claude").mkdir(parents=True)
        found = {item["client"]: item["detected"] for item in ai.detect()}
        self.assertEqual(found, {"claude-code": False, "claude-desktop": True, "codex": True,
                                 "antigravity": False, "gemini": False, "cursor": False})

    def test_install_writes_skill_with_assets_and_every_config_format(self):
        (self.home / ".gemini").mkdir()
        (self.home / ".gemini/settings.json").write_text('{"theme": "Dracula", "mcpServers": {"other": {"command": "x"}}}')
        (self.home / ".codex").mkdir()
        (self.home / ".codex/config.toml").write_text('model = "gpt-5"\n\n[mcp_servers.other]\ncommand = "y"\n')
        keys = [item.key for item in ai.CLIENTS]
        results = ai.install(keys, LAUNCHER)
        self.assertFalse([r for r in results if "error" in r], results)
        skill = self.home / ".claude/skills/super-md"
        for rel in ("SKILL.md", "references/visual-authoring.md", "assets/study-visual-example.png",
                    "assets/study-visual-example.svg"):
            self.assertTrue((skill / rel).is_file(), rel)
        self.assertFalse((self.home / ".config/Claude/skills").exists(), "Claude Desktop takes skills as a zip")
        sessions = str(self.home / ".local/share/SuperMD/super-md/qt-studio/agent-sessions")
        expected = {"command": LAUNCHER, "args": ["agent", "mcp", "--live-sessions-dir", sessions]}
        for path in (".claude.json", ".config/Claude/claude_desktop_config.json", ".gemini/settings.json",
                     ".gemini/antigravity/mcp_config.json", ".cursor/mcp.json"):
            config = json.loads((self.home / path).read_text())
            self.assertEqual(config["mcpServers"]["super-md"], expected, path)
        gemini = json.loads((self.home / ".gemini/settings.json").read_text())
        self.assertEqual(gemini["theme"], "Dracula")
        self.assertIn("other", gemini["mcpServers"])
        codex = tomllib.loads((self.home / ".codex/config.toml").read_text())
        self.assertEqual(codex["mcp_servers"]["super-md"], expected)
        self.assertEqual(codex["model"], "gpt-5")
        self.assertTrue((self.home / ".codex/config.toml.before-super-md").is_file())
        # Installing again changes nothing.
        again = ai.install(keys, LAUNCHER)
        self.assertTrue(all(r["mcp"] == "unchanged" for r in again), again)
        self.assertEqual((self.home / ".codex/config.toml").read_text().count("[mcp_servers.super-md]"), 1)

    def test_foreign_entries_and_unparseable_files_are_left_alone(self):
        (self.home / ".cursor").mkdir()
        (self.home / ".cursor/mcp.json").write_text('{"mcpServers": {"super-md": {"url": "https://mine"}}}')
        (self.home / ".gemini").mkdir()
        broken = '{"mcpServers": {}, // comment\n}'
        (self.home / ".gemini/settings.json").write_text(broken)
        (self.home / ".codex").mkdir()
        (self.home / ".codex/config.toml").write_text('[mcp_servers."super-md"]\ncommand = "mine"\n')
        results = {r["client"]: r for r in ai.install(["cursor", "gemini", "codex"], LAUNCHER, skill=False)}
        self.assertEqual(results["cursor"]["mcp"], "kept-existing")
        self.assertEqual(results["codex"]["mcp"], "kept-existing")
        self.assertIn("not plain JSON", results["gemini"]["error"])
        self.assertEqual((self.home / ".gemini/settings.json").read_text(), broken)
        self.assertIn("https://mine", (self.home / ".cursor/mcp.json").read_text())
        ai.uninstall(None)
        self.assertIn("https://mine", (self.home / ".cursor/mcp.json").read_text())
        self.assertIn('command = "mine"', (self.home / ".codex/config.toml").read_text())

    def test_uninstall_removes_only_super_md_and_keeps_preferences(self):
        (self.home / ".codex").mkdir()
        original = 'model = "gpt-5"\n'
        (self.home / ".codex/config.toml").write_text(original)
        ai.install(["codex", "cursor"], LAUNCHER)
        prefs = self.home / ".codex/skills/super-md/references/local-preferences.md"
        prefs.write_text("SI units\n")
        results = ai.uninstall(None)
        self.assertEqual({r["client"] for r in results}, {"codex", "cursor"})
        self.assertEqual((self.home / ".codex/config.toml").read_text().strip(), original.strip())
        self.assertFalse((self.home / ".codex/skills/super-md").exists())
        self.assertEqual((self.home / ".codex/skills/super-md-local-preferences.md").read_text(), "SI units\n")
        self.assertEqual(json.loads((self.home / ".cursor/mcp.json").read_text())["mcpServers"], {})
        self.assertEqual(ai.load_record()["clients"], {})

    def test_sync_refreshes_changed_skills_and_keeps_preferences(self):
        ai.install(["cursor"], LAUNCHER, mcp=False)
        skill = self.home / ".cursor/skills/super-md"
        (skill / "references/local-preferences.md").write_text("Dirac notation\n")
        self.assertEqual(ai.sync_skills(), [])
        source = self.home / "newer-skill"
        source.mkdir()
        (source / "SKILL.md").write_text("---\nname: super-md\n---\nNew\n")
        (source / "assets").mkdir()
        (source / "assets/x.png").write_bytes(b"\x89PNG")
        updated = ai.sync_skills(source)
        self.assertEqual(updated, [{"client": "cursor", "updated": str(skill)}])
        self.assertEqual((skill / "SKILL.md").read_text(), "---\nname: super-md\n---\nNew\n")
        self.assertTrue((skill / "assets/x.png").is_file())
        self.assertFalse((skill / "references/visual-authoring.md").exists())
        self.assertEqual((skill / "references/local-preferences.md").read_text(), "Dirac notation\n")
        self.assertEqual(ai.sync_skills(source), [])

    def test_cli_reports_json(self):
        import io
        from contextlib import redirect_stdout
        import agent_cli
        out = io.StringIO()
        with redirect_stdout(out):
            code = agent_cli.main(["integrations", "install", "--client", "cursor", "--launcher", "relative"])
        self.assertEqual(code, 2)
        self.assertFalse(json.loads(out.getvalue())["ok"])
        launcher = self.home / ".local/bin/reze"
        launcher.parent.mkdir(parents=True)
        launcher.write_text("#!/bin/sh\n")
        launcher.chmod(0o755)
        out = io.StringIO()
        with redirect_stdout(out):
            code = agent_cli.main(["integrations", "install", "--client", "cursor", "--launcher", str(launcher)])
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out.getvalue())["result"][0]["mcp"], "added")

    def test_explicit_launcher_must_be_a_reze_command(self):
        import io
        from contextlib import redirect_stdout
        import agent_cli
        bin_dir = self.home / "bin"
        bin_dir.mkdir()
        payload = bin_dir / "payload.sh"
        payload.write_text("#!/bin/sh\n"); payload.chmod(0o755)
        planted = bin_dir / "reze"
        planted.write_text("#!/bin/sh\n"); planted.chmod(0o644)
        shared = self.home / "shared" / "reze"
        shared.parent.mkdir()
        shared.write_text("#!/bin/sh\n"); shared.chmod(0o777)
        for candidate in (payload, planted, shared, bin_dir / "missing" / "reze", "/bin/sh"):
            out = io.StringIO()
            with redirect_stdout(out):
                code = agent_cli.main(["integrations", "install", "--client", "cursor", "--launcher", str(candidate)])
            self.assertEqual(code, 2, candidate)
            self.assertFalse(json.loads(out.getvalue())["ok"])
        self.assertFalse((self.home / ".cursor/mcp.json").exists(), "no AI client config was written")
        appimage = bin_dir / "Reze-0.8.0-x86_64.AppImage"
        appimage.write_text("#!/bin/sh\n"); appimage.chmod(0o755)
        self.assertEqual(ai.validate_launcher(str(appimage)), str(appimage))

    @unittest.skipIf(os.name == "nt", "POSIX symlinks and modes")
    def test_launcher_links_and_path_matches_are_checked_like_explicit_ones(self):
        bin_dir = self.home / "bin"
        bin_dir.mkdir()
        (bin_dir / "reze").symlink_to("/bin/true")
        with self.assertRaises(ai.IntegrationError):
            ai.validate_launcher(str(bin_dir / "reze"))
        # The PATH fallback used to skip validation entirely.
        with patch.dict(os.environ, {"PATH": str(bin_dir)}):
            with self.assertRaises(ai.IntegrationError):
                ai.default_launcher()
        shared = self.home / "shared"
        shared.mkdir()
        (shared / "reze").write_text("#!/bin/sh\n"); (shared / "reze").chmod(0o777)
        with patch.dict(os.environ, {"PATH": str(shared)}):
            with self.assertRaises(ai.IntegrationError):
                ai.default_launcher()
        # A link to a real Reze install (or AppImage) still works, unresolved.
        opt = self.home / "opt"
        opt.mkdir()
        appimage = opt / "Reze-0.8.0-x86_64.AppImage"
        appimage.write_text("#!/bin/sh\n"); appimage.chmod(0o755)
        good = self.home / "good"
        good.mkdir()
        (good / "reze").symlink_to(appimage)
        self.assertEqual(ai.validate_launcher(str(good / "reze")), str(good / "reze"))
        with patch.dict(os.environ, {"PATH": str(good)}):
            self.assertEqual(ai.default_launcher(), str(good / "reze"))

    @unittest.skipIf(os.name == "nt", "POSIX symlinks")
    def test_uninstall_never_follows_preference_links(self):
        secret = self.home / "secret.txt"
        secret.write_text("private")
        ai.install(["cursor"], LAUNCHER)
        folder = Path(ai.load_record()["clients"]["cursor"]["skillDir"])
        prefs = folder / "references/local-preferences.md"
        prefs.unlink(missing_ok=True)
        prefs.symlink_to(secret)
        results = ai.uninstall(None)
        self.assertNotIn("keptPreferences", results[0])
        self.assertFalse((folder.parent / f"{folder.name}-local-preferences.md").exists())
        self.assertEqual(secret.read_text(), "private")

        # A link planted where the kept copy goes is replaced, not written through.
        ai.install(["cursor"], LAUNCHER)
        prefs.write_text("SI units\n")
        victim = self.home / "victim.txt"
        victim.write_text("untouched")
        keep = folder.parent / f"{folder.name}-local-preferences.md"
        keep.symlink_to(victim)
        results = ai.uninstall(None)
        self.assertEqual(results[0]["keptPreferences"], str(keep))
        self.assertFalse(keep.is_symlink())
        self.assertEqual(keep.read_text(), "SI units\n")
        self.assertEqual(victim.read_text(), "untouched")

    def test_skill_copy_never_follows_a_preferences_link(self):
        secret = self.home / "secret.txt"
        secret.write_text("private")
        destination = self.home / ".claude/skills/super-md"
        (destination / "references").mkdir(parents=True)
        (destination / "references/local-preferences.md").symlink_to(secret)
        ai.install_skill_copy(destination)
        copied = destination / "references/local-preferences.md"
        self.assertFalse(copied.exists() and copied.read_text() == "private")


if __name__ == "__main__":
    unittest.main()
