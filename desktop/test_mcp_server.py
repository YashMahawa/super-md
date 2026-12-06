import base64
import importlib.util
import json
import os
import shutil
import sys
import tempfile
import unittest
import urllib.error
import urllib.request
from pathlib import Path
from unittest.mock import Mock, patch

from mcp_server import BearerAuth
from agent_live_client import MultiSessionLiveClient

# These drive the Qt desktop's studio bridge. The Linux packages ship the
# agent without Qt, so they run only where PySide6 is installed.
QT_STUDIO = unittest.skipUnless(importlib.util.find_spec("PySide6"), "needs the Qt desktop (PySide6)")


class BearerAuthTest(unittest.IsolatedAsyncioTestCase):
    async def test_http_requires_constant_time_bearer_before_dispatch(self):
        calls = []
        async def app(scope, receive, send):
            calls.append(scope["path"])
            await send({"type": "http.response.start", "status": 204, "headers": []})
            await send({"type": "http.response.body", "body": b""})
        protected = BearerAuth(app, "a" * 40)
        sent = []
        async def receive(): return {"type": "http.request", "body": b"", "more_body": False}
        async def send(message): sent.append(message)
        scope = {"type": "http", "path": "/mcp", "headers": []}
        await protected(scope, receive, send)
        self.assertEqual(sent[0]["status"], 401)
        self.assertEqual(calls, [])
        sent.clear()
        scope["headers"] = [(b"authorization", b"Bearer " + b"a" * 40)]
        await protected(scope, receive, send)
        self.assertEqual(sent[0]["status"], 204)
        self.assertEqual(calls, ["/mcp"])


    async def test_path_token_is_opt_in_constant_time_and_stripped(self):
        calls = []
        async def app(scope, receive, send):
            calls.append((scope["path"], scope.get("raw_path")))
            await send({"type": "http.response.start", "status": 204, "headers": []})
            await send({"type": "http.response.body", "body": b""})
        token = "T" * 43
        sent = []
        async def receive(): return {"type": "http.request", "body": b"", "more_body": False}
        async def send(message): sent.append(message)
        scope = {"type": "http", "path": f"/s/{token}/mcp", "raw_path": f"/s/{token}/mcp".encode(), "headers": []}
        await BearerAuth(app, token)(scope, receive, send)
        self.assertEqual(sent[-1 - 1]["status"], 401, "path tokens stay off unless enabled")
        protected = BearerAuth(app, token, path_token=True)
        for wrong in (f"/s/{token[:-1]}/mcp", f"/s/{token}x/mcp", f"/s/{token}", "/s//mcp", "/mcp"):
            sent.clear()
            await protected({"type": "http", "path": wrong, "headers": []}, receive, send)
            self.assertEqual(sent[0]["status"], 401, wrong)
        self.assertEqual(calls, [])
        sent.clear()
        await protected(scope, receive, send)
        self.assertEqual(sent[0]["status"], 204)
        self.assertEqual(calls, [("/mcp", b"/mcp")])

    def test_public_tunnel_hosts_accept_only_plain_hostnames(self):
        from mcp_server import public_tunnel_hosts, public_tunnel_origins
        hosts = public_tunnel_hosts(["Notes.Example.com."])
        self.assertIn("notes.example.com", hosts)
        self.assertIn("127.0.0.1:*", hosts)
        self.assertIn("https://notes.example.com", public_tunnel_origins(["notes.example.com"]))
        for bad in ("http://x.com", "x.com/path", "*.example.com", "localhost", "a b.com", ""):
            with self.assertRaises(ValueError, msg=bad):
                public_tunnel_hosts([bad])


class QuickTunnelTest(unittest.TestCase):
    def test_quick_tunnel_url_is_parsed_strictly(self):
        from mcp_server import quick_tunnel_url
        line = "2026-12-05T06:00:00Z INF |  https://able-baker-charlie.trycloudflare.com                    |"
        self.assertEqual(quick_tunnel_url(line), "https://able-baker-charlie.trycloudflare.com")
        for bad in ("INF Requesting new quick Tunnel on https://api.trycloudflare.com...",
                    "see https://developers.cloudflare.com/cloudflare-one",
                    "https://evil.trycloudflare.com.example.org", "no url here"):
            self.assertIsNone(quick_tunnel_url(bad), bad)

    def test_quick_tunnel_command_ignores_user_config_and_pins_host_header(self):
        from mcp_server import quick_tunnel_command
        argv = quick_tunnel_command("/bin/cloudflared", 8123)
        self.assertEqual(argv[:5], ["/bin/cloudflared", "tunnel", "--no-autoupdate", "--config", "/dev/null"])
        self.assertIn("http://127.0.0.1:8123", argv)
        self.assertEqual(argv[-2:], ["--http-host-header", "127.0.0.1:8123"])

    def test_quick_tunnel_makes_a_token_and_forces_path_token_on_loopback(self):
        import argparse
        from mcp_server import _token, main
        with patch.dict(os.environ, {"SUPERMD_MCP_TOKEN": ""}):
            token = _token(argparse.Namespace(token_file=None, quick_tunnel=True))
            self.assertGreaterEqual(len(token), 32)
            self.assertNotEqual(token, _token(argparse.Namespace(token_file=None, quick_tunnel=True)))
            with self.assertRaises(ValueError):
                _token(argparse.Namespace(token_file=None, quick_tunnel=False))
        with self.assertRaises(SystemExit):
            main(["--quick-tunnel", "--host", "0.0.0.0", "--root", "."])


class CloudflaredSetupTest(unittest.TestCase):
    def setUp(self):
        import cloudflared_setup
        self.setup = cloudflared_setup
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.home = Path(self.folder.name)
        patcher = patch.dict(os.environ, {"XDG_DATA_HOME": str(self.home / "data"),
                                          "SUPERMD_CLOUDFLARED_SEARCH_PATH": str(self.home / "empty"),
                                          "HOME": str(self.home)})
        patcher.start()
        self.addCleanup(patcher.stop)
        # A stand-in binary that answers --version like cloudflared.
        self.binary = b"#!/bin/sh\necho 'cloudflared version 2026.12.0 (built test)'\n"
        self.digest = __import__("hashlib").sha256(self.binary).hexdigest()

    def release(self, digest=None, noted=None, tag="2026.12.0"):
        asset = self.setup.asset_name("x86_64")
        body = f"### SHA256 Checksums:\n```\n{asset}: {noted}\n```\n" if noted else ""
        return {"tag_name": tag, "body": body,
                "assets": [{"name": asset, "digest": f"sha256:{digest}" if digest else None}]}

    def opener(self, data):
        import io
        class Response(io.BytesIO):
            headers = {"Content-Length": str(len(data))}
        return lambda url, timeout: Response(data)

    def test_asset_names_follow_the_processor(self):
        self.assertEqual(self.setup.asset_name("x86_64"), "cloudflared-linux-amd64")
        self.assertEqual(self.setup.asset_name("aarch64"), "cloudflared-linux-arm64")
        with self.assertRaises(self.setup.SetupError):
            self.setup.asset_name("mips")

    def test_lookup_prefers_path_then_local_bin_then_data_dir(self):
        self.assertIsNone(self.setup.find())
        installed = self.setup.data_bin_dir() / "cloudflared"
        installed.parent.mkdir(parents=True)
        installed.write_bytes(self.binary); installed.chmod(0o755)
        self.assertEqual(self.setup.find(), installed)
        on_path = self.home / "empty" / "cloudflared"
        on_path.parent.mkdir()
        on_path.write_bytes(self.binary); on_path.chmod(0o755)
        self.assertEqual(self.setup.find(), on_path)

    def test_install_verifies_checksum_and_version(self):
        progress = []
        path = self.setup.install(lambda done, total: progress.append((done, total)), machine="x86_64",
                                  fetch=lambda url: self.release(self.digest, self.digest),
                                  opener=self.opener(self.binary))
        self.assertEqual(path, self.setup.data_bin_dir() / "cloudflared")
        self.assertTrue(os.access(path, os.X_OK))
        self.assertEqual(progress[-1], (len(self.binary), len(self.binary)))
        self.assertEqual(self.setup.find(), path)
        self.assertEqual(list(path.parent.glob(".*partial")), [])

    def test_install_refuses_a_mismatch_or_missing_checksum(self):
        cases = [(self.release("0" * 64), "checksum"),
                 (self.release(self.digest, "1" * 64), "disagree"),
                 (self.release(), "no checksum"),
                 (self.release(self.digest, tag="../../x"), "unreadable")]
        for release, words in cases:
            with self.assertRaises(self.setup.SetupError) as caught:
                self.setup.install(machine="x86_64", fetch=lambda url, r=release: r,
                                   opener=self.opener(self.binary))
            self.assertIn(words, str(caught.exception))
            self.assertIsNone(self.setup.find())
            self.assertEqual(list(self.setup.data_bin_dir().glob("*")) if self.setup.data_bin_dir().exists() else [], [])

    def test_offline_is_reported_plainly(self):
        def offline(url, timeout):
            raise self.setup.SetupError("Could not reach GitHub to download cloudflared.", "offline")
        with patch.object(self.setup, "_open", offline):
            with self.assertRaises(self.setup.SetupError) as caught:
                self.setup.install(machine="x86_64")
        self.assertEqual(caught.exception.kind, "offline")


class MultiSessionLiveClientTest(unittest.TestCase):
    def test_missing_discovery_folder_is_created_private(self):
        with tempfile.TemporaryDirectory() as folder:
            directory = Path(folder) / "share" / "agent-sessions"
            live = MultiSessionLiveClient(directory)
            self.assertTrue(directory.is_dir())
            if os.name == "posix":
                self.assertEqual(directory.stat().st_mode & 0o077, 0)
            self.assertEqual(live.list_tabs()["tabs"], [])

    def test_explicit_discovery_is_mapped_to_a_session_qualified_tab_without_token_output(self):
        with tempfile.TemporaryDirectory() as folder:
            directory = Path(folder)
            if os.name == "posix":
                directory.chmod(0o700)
            (directory / "one.json").write_text(json.dumps({"version": 1, "sessionId": "session-one",
                                                              "host": "127.0.0.1", "port": 32123,
                                                              "token": "x" * 48}), encoding="utf-8")
            if os.name == "posix":
                (directory / "one.json").chmod(0o600)
            fake = Mock()
            fake.list_tabs.return_value = {"tabs": [{"id": "tab-local", "windowId": "window-a",
                                                       "title": "Draft", "format": "smd", "isDirty": True, "active": True}]}
            fake.read_tab.return_value = {"tabId": "tab-local", "revision": "a" * 64,
                                          "markdown": "unsaved source", "offset": 0, "totalLength": 14}
            with patch("agent_live_client.LiveTabClient", return_value=fake):
                live = MultiSessionLiveClient(directory)
                tabs = live.list_tabs()["tabs"]
                self.assertEqual(tabs[0]["id"], "session-one:window-a:tab-local")
                self.assertTrue(tabs[0]["active"])
                result = live.read_tab(tabs[0]["id"], offset=0, limit=200)
                self.assertEqual(result["markdown"], "unsaved source")
                fake.read_tab.assert_called_once_with("tab-local", offset=0, limit=200, window_id="window-a",
                                                      asset_offset=0, asset_limit=0, view="prose")
                fake.search_tab.return_value = {"revision": "a" * 64, "matches": []}
                live.search_tab(tabs[0]["id"], "needle", offset=50, case_sensitive=True,
                                whole_word=True, regex=True, exclude_diagrams=True)
                fake.search_tab.assert_called_once_with("tab-local", query="needle", limit=10, context=100,
                                                        offset=50, case_sensitive=True, whole_word=True,
                                                        regex=True, exclude_diagrams=True, window_id="window-a")

    def test_live_export_job_id_stays_scoped_to_its_session_while_polling(self):
        with tempfile.TemporaryDirectory() as folder:
            directory = Path(folder)
            if os.name == "posix": directory.chmod(0o700)
            (directory / "one.json").write_text(json.dumps({"version": 1, "sessionId": "session-one",
                                                              "host": "127.0.0.1", "port": 32123,
                                                              "token": "x" * 48}), encoding="utf-8")
            if os.name == "posix": (directory / "one.json").chmod(0o600)
            fake = Mock()
            fake.list_tabs.return_value = {"tabs": [{"id": "tab-local", "windowId": "window-a"}]}
            fake.document_action.side_effect = [
                {"jobId": "native-123", "status": "running"},
                {"jobId": "native-123", "status": "completed", "bytes": 123},
                {"tabId": "new-tab", "windowId": "window-a", "title": "Draft", "revision": "c" * 64},
            ]
            with patch("agent_live_client.LiveTabClient", return_value=fake):
                live = MultiSessionLiveClient(directory)
                tab = live.list_tabs()["tabs"][0]["id"]
                queued = live.document_action(tab, "export_document", format="pdf", expected_revision="a" * 64)
                self.assertEqual(queued["jobId"], "session-one:native-123")
                done = live.document_action(None, "job_status", job_id=queued["jobId"])
                self.assertEqual(done["jobId"], queued["jobId"])
                self.assertEqual(done["status"], "completed")
                calls = fake.document_action.call_args_list
                self.assertEqual(calls[0].args, ("tab-local", "export_document"))
                self.assertEqual(calls[0].kwargs["window_id"], "window-a")
                self.assertEqual(calls[1].args, ("tab-local", "job_status"))
                self.assertEqual(calls[1].kwargs["window_id"], "window-a")
                self.assertEqual(calls[1].kwargs["job_id"], "native-123")
                created = live.document_action(None, "create_document", content="# Draft", format="smd",
                                               device_id="local")
                self.assertEqual(created["target"], "tab:session-one:window-a:new-tab")
                self.assertEqual(fake.document_action.call_args_list[2].args, ("", "create_document"))

    def test_async_open_job_id_stays_scoped_and_returns_qualified_tab(self):
        with tempfile.TemporaryDirectory() as folder:
            directory = Path(folder)
            if os.name == "posix": directory.chmod(0o700)
            (directory / "one.json").write_text(json.dumps({"version": 1, "sessionId": "session-one",
                                                              "host": "127.0.0.1", "port": 32123,
                                                              "token": "x" * 48}), encoding="utf-8")
            if os.name == "posix": (directory / "one.json").chmod(0o600)
            fake = Mock()
            fake.list_tabs.return_value = {"tabs": []}
            fake.document_action.side_effect = [
                {"status": "opening", "jobId": "native-open", "windowId": "window-a",
                 "path": "/notes/open.md", "active": False},
                {"status": "completed", "jobId": "native-open", "tabId": "opened-tab",
                 "windowId": "window-a", "path": "/notes/open.md", "revision": "f" * 64,
                 "sourceLength": 12, "active": False},
            ]
            with patch("agent_live_client.LiveTabClient", return_value=fake):
                live = MultiSessionLiveClient(directory)
                opened = live.document_action(None, "open_document", filename="/notes/open.md", background=True)
                self.assertEqual(opened["jobId"], "session-one:native-open")
                done = live.document_action(None, "job_status", job_id=opened["jobId"])
                self.assertEqual(done["target"], "tab:session-one:window-a:opened-tab")
                self.assertEqual(done["revision"], "f" * 64)
                self.assertFalse(done["active"])
                self.assertEqual(fake.document_action.call_args_list[1].kwargs["window_id"], "window-a")
                fake.list_tabs.return_value = {"tabs": [{"id": "opened-tab", "windowId": "window-a"}]}
                routed, local_id, window_id = live._route(done["target"])
                self.assertIs(routed, fake)
                self.assertEqual((local_id, window_id), ("opened-tab", "window-a"))
                live.patch_tab(done["target"], "f" * 64, [])
                fake.patch_tab.assert_called_once_with("opened-tab", expected_revision="f" * 64,
                                                       operations=[], window_id="window-a")

    def test_export_chunk_alias_survives_completed_job_poll(self):
        with tempfile.TemporaryDirectory() as folder:
            directory = Path(folder)
            if os.name == "posix": directory.chmod(0o700)
            (directory / "one.json").write_text(json.dumps({"version": 1, "sessionId": "session-one",
                                                              "host": "127.0.0.1", "port": 32123,
                                                              "token": "x" * 48}), encoding="utf-8")
            if os.name == "posix": (directory / "one.json").chmod(0o600)
            fake = Mock()
            fake.list_tabs.return_value = {"tabs": [{"id": "tab-local", "windowId": "window-a"}]}
            fake.document_action.side_effect = [
                {"jobId": "native-export", "status": "running"},
                {"jobId": "native-export", "status": "completed", "downloadable": True},
                {"jobId": "native-export", "filename": "whole note.pdf", "format": "pdf",
                 "mimeType": "application/pdf", "bytes": 3, "sha256": "a" * 64,
                 "offset": 0, "nextOffset": None, "body": "eHl6"},
            ]
            with patch("agent_live_client.LiveTabClient", return_value=fake):
                live = MultiSessionLiveClient(directory)
                tab = live.list_tabs()["tabs"][0]["id"]
                started = live.document_action(tab, "export_document", format="pdf",
                                               expected_revision="b" * 64)
                self.assertEqual(started["jobId"], "session-one:native-export")
                status = live.document_action(None, "job_status", job_id=started["jobId"])
                self.assertEqual(status["status"], "completed")
                chunk = live.document_action(None, "export_chunk", job_id=started["jobId"], offset=0, limit=3)
                self.assertEqual(chunk["body"], "eHl6")
                self.assertEqual(fake.document_action.call_args_list[2].args, ("", "export_chunk"))
                self.assertEqual(fake.document_action.call_args_list[2].kwargs,
                                 {"window_id": "window-a", "job_id": "native-export", "offset": 0, "limit": 3})


@unittest.skipUnless(importlib.util.find_spec("mcp"), "install desktop/requirements-agent.txt for official SDK transport tests")
class OfficialMCPClientTest(unittest.IsolatedAsyncioTestCase):
    async def test_live_prose_cursor_uses_consumed_svg_range_not_returned_text_length(self):
        from mcp import Client
        from mcp_server import build_mcp_server

        class Live:
            def list_tabs(self):
                return {"tabs": [{"id": "session:window:tab", "title": "Large SVG"}]}
            def read_tab(self, tab_id, offset=0, limit=12000, view="prose"):
                if offset == 0:
                    return {"revision": "a" * 64, "start": 0, "end": 633_278,
                            "markdown": "# Figure\n[SVG omitted: 633201 chars]\nAfter the drawing.",
                            "totalLength": 700_000, "total_chars": 700_000,
                            "next_offset": 633_278, "view": view,
                            "omissions": [{"source_start": 16, "source_end": 633_217}]}
                return {"revision": "a" * 64, "start": offset, "end": offset + 20,
                        "markdown": "After the drawing.\n", "totalLength": 700_000,
                        "total_chars": 700_000, "next_offset": None, "view": view}

        server, _ = build_mcp_server([], live_client=Live())
        async with Client(server) as client:
            page = await client.call_tool("document_read", {"path": "tab:session:window:tab",
                                                                "offset": 0, "limit": 12_000})
            self.assertEqual(page.structured_content["end"], 633_278)
            self.assertEqual(page.structured_content["next_offset"], 633_278)
            self.assertIn("[SVG omitted:", page.structured_content["markdown"])
            following = await client.call_tool("document_read", {"path": "tab:session:window:tab",
                                                                     "offset": page.structured_content["next_offset"],
                                                                     "limit": 12_000})
            self.assertEqual(following.structured_content["markdown"], "After the drawing.\n")
            self.assertNotIn("[SVG omitted:", following.structured_content["markdown"])

    async def test_live_tab_tools_use_bridge_revisions_and_return_mcp_image_blocks(self):
        import base64
        from mcp_server import build_mcp_server

        class FakeLive:
            def __init__(self): self.edits = []; self.actions = []
            def list_tabs(self):
                return {"tabs": [{"id": "session:window:tab", "title": "Unsaved", "isDirty": True,
                                  "format": "smd", "revision": "a" * 64, "active": True}]}
            def read_tab(self, tab_id, offset=0, limit=12000, view="prose", heading=None):
                self.read_call = {"tab_id": tab_id, "offset": offset, "limit": limit,
                                  "view": view, "heading": heading}
                return {"tabId": tab_id, "revision": "a" * 64, "markdown": "# Unsaved\nbody\n"[offset:offset + limit],
                        "offset": offset, "totalLength": 15, "title": "Unsaved", "view": view,
                        **({"heading": {"index": 0, "level": 1, "title": "Unsaved", "line": 1},
                            "sectionStart": 0, "sectionEnd": 15, "documentLength": 15} if heading is not None else {})}
            def outline_tab(self, tab_id, offset=0, limit=80):
                self.outline_call = {"tab_id": tab_id, "offset": offset, "limit": limit}
                headings = [{"index": 0, "level": 1, "title": "Unsaved", "line": 1, "start": 0}]
                return {"revision": "a" * 64, "headings": headings[offset:offset + limit],
                        "offset": offset, "total": len(headings), "nextOffset": None,
                        "truncated": False, "sourceLength": 15}
            def search_tab(self, tab_id, query, limit=10, context=100, offset=0,
                           case_sensitive=False, whole_word=False, regex=False, exclude_diagrams=False):
                self.search_call = {"tab_id": tab_id, "query": query, "limit": limit, "context": context,
                                    "offset": offset, "case_sensitive": case_sensitive,
                                    "whole_word": whole_word, "regex": regex,
                                    "exclude_diagrams": exclude_diagrams}
                return {"revision": "a" * 64, "matches": [{"line": 2, "text": "body"}]}
            def patch_tab(self, tab_id, expected_revision, operations):
                self.edits.append((tab_id, expected_revision, operations))
                return {"revision": "b" * 64, "previous_revision": expected_revision, "saved": True}
            def render_tab(self, tab_id, width=1600, image_format="png"):
                self.render_calls = getattr(self, "render_calls", [])
                self.render_calls.append((tab_id, width, image_format))
                rev = getattr(self, "render_revision", "a" * 64)
                context = {
                    "tabId": "tab",
                    "revision": rev,
                    "sourceLength": 42,
                    "mode": "reader",
                    "reading": {"offset": 0, "heading": "Current view", "visibleText": "Slide 3 notes visible"},
                    "activeStep": {"deckTitle": "Walkthrough", "stepLabel": "Step 3", "stepIndex": 2,
                                   "stepCount": 3, "activeStep": True, "expanded": True},
                    "selection": {"text": "highlighted phrase"},
                    "visibleSource": {"text": "# Current view", "start": 0, "end": 14,
                                      "total_chars": 42, "next_offset": 14, "truncated": True},
                    "diagrams": [
                        {"id": "diagram:step:15:2", "kind": "smd-diagram", "sourceStart": 15, "sourceEnd": 40,
                         "sourceChars": 25, "preview": "Walkthrough — Step 3", "deckTitle": "Walkthrough",
                         "stepLabel": "Step 3", "stepIndex": 2, "stepCount": 3, "activeStep": True,
                         "assetReference": "data:image/png;base64,secret"},
                        {"id": "diagram:python:40:0", "kind": "python-figure", "sourceStart": 40, "sourceEnd": 42,
                         "sourceChars": 2, "preview": "Python cell 1 — Figure 1",
                         "assetReference": "(embedded image)"},
                    ],
                    "pythonCells": [{"ordinal": 0, "sourceStart": 40, "sourceEnd": 42, "ok": True,
                                     "stdout": "42\n", "stderr": "", "figureIds": ["diagram:python:40:0"]}],
                }
                if image_format == "jpeg":
                    jpeg_bytes = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00\xff\xd9"
                    return {**context, "data": jpeg_bytes, "mime_type": "image/jpeg", "width": min(width, 640), "height": 360}
                return {**context,
                        "data": base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO6pX+0AAAAASUVORK5CYII="),
                        "mime_type": "image/png", "width": 1, "height": 1}
            def get_tab_image(self, tab_id, asset_name, expected_revision):
                return {"data": b"<svg xmlns='http://www.w3.org/2000/svg'></svg>",
                        "mime_type": "image/svg+xml", "asset": asset_name,
                        "revision": expected_revision, "bytes": 42, "sha256": "b" * 64}
            def document_action(self, tab_id, action, **params):
                self.actions.append((tab_id, action, params))
                if action == "export_document":
                    return {"jobId": "job-1", "status": "running", "filename": "Unsaved.pdf", "format": "pdf"}
                if action == "job_status":
                    return {"jobId": params["job_id"], "status": "completed", "format": "pdf", "bytes": 100,
                            **({"tabId": "opened-tab", "revision": "f" * 64, "path": "/notes/open.md",
                               "sourceLength": 12, "active": False} if params["job_id"] == "open-job" else {})}
                if action == "create_document":
                    return {"tabId": "new-tab", "windowId": "window", "title": params.get("title"),
                            "revision": "c" * 64, "isDirty": True, "format": params.get("format") or "md",
                            "active": not params.get("background", False), "sourceLength": 6, "path": ""}
                if action == "open_document":
                    return {"status": "opening", "jobId": "open-job", "windowId": "window",
                            "path": params.get("filename", ""), "active": not params.get("background", False)}
                if action in ("save_document", "activate_document", "close_document"):
                    return {"status": "ok", "pathChanged": False, "active": True}
                if action == "list_diagrams":
                    return {"revision": "a" * 64, "diagrams": [{"id": "diagram:12", "kind": "mermaid",
                                                                     "sourceStart": 12, "sourceEnd": 30,
                                                                     "sourceChars": 18, "preview": "graph TD"}]}
                if action == "get_diagram":
                    return {"revision": params["expected_revision"], "diagramId": params["diagram_id"],
                            "source": "graph TD\n  A-->B\n", "start": params["offset"],
                            "end": 18, "next_offset": None, "truncated": False}
                if action == "get_diagram_image":
                    return {"data": base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO6pX+0AAAAASUVORK5CYII="),
                            "mime_type": "image/png", "revision": params["expected_revision"],
                            "diagramId": params["diagram_id"], "width": 1, "height": 1, "bytes": 68}
                if action == "replace_tab_asset":
                    return {"asset": params["asset_name"], "assetId": params["asset_name"],
                            "revision": "d" * 64, "previous_revision": params["expected_revision"],
                            "saved": True, "changed": True}
                if action == "get_context":
                    return {"revision": "a" * 64, "visibleSource": {"text": "# Current view", "start": 0,
                                                                         "end": 14, "next_offset": None,
                                                                         "truncated": False},
                            "diagrams": [{"id": "diagram:12", "kind": "mermaid"}]}
                if action == "latex_review":
                    return {"revision": "a" * 64, "repairs": [{"index": 0, "before": "$x", "after": "$x$",
                                                                   "reason": "unclosed math"}], "total": 1}
                if action == "latex_apply":
                    return {"revision": "e" * 64, "applied": params["repair_indices"]}
                return {"status": "ok"}

        live = FakeLive()
        with tempfile.TemporaryDirectory() as asset_root:
            replacement_path = Path(asset_root) / "replacement.svg"
            replacement_path.write_bytes(b"<svg xmlns='http://www.w3.org/2000/svg'></svg>")
            server, _ = build_mcp_server([asset_root], live_client=live)
            await self._exercise_live_tool_surface(server, live, replacement_path)

    async def _exercise_live_tool_surface(self, server, live, replacement_path):
        import base64
        from mcp import Client
        from mcp.types import ImageContent
        async with Client(server) as client:
            tools = await client.list_tools()
            self.assertLessEqual(len(tools.tools), 10)
            self.assertIn("view_current", {tool.name for tool in tools.tools})
            tabs = await client.call_tool("list_sessions", {})
            target = tabs.structured_content["sessions"][0]["target"]
            self.assertEqual(target, "tab:session:window:tab")
            self.assertTrue(tabs.structured_content["sessions"][0]["active"])
            read = await client.call_tool("document_read", {"path": target, "offset": 0, "limit": 5})
            self.assertEqual(read.structured_content["markdown"], "# Uns")
            selected_read = await client.call_tool("document_read", {
                "path": target, "heading": "Unsaved", "view": "source"})
            self.assertEqual(live.read_call["heading"], "Unsaved")
            self.assertEqual(selected_read.structured_content["markdown"], "# Unsaved\nbody\n")
            self.assertEqual(selected_read.structured_content["heading"]["title"], "Unsaved")
            self.assertEqual(selected_read.structured_content["sectionEnd"], 15)
            outline = await client.call_tool("document_action", {
                "action": "outline", "path": target, "offset": 2, "limit": 7})
            self.assertEqual(outline.structured_content["target"], target)
            self.assertEqual((live.outline_call["offset"], live.outline_call["limit"]), (2, 7))
            await client.call_tool("document_search", {
                "path": target, "query": "body", "limit": 3, "context": 10, "offset": 5,
                "case_sensitive": True, "whole_word": True, "regex": False, "exclude_diagrams": True,
            })
            self.assertEqual(live.search_call["offset"], 5)
            self.assertTrue(live.search_call["case_sensitive"])
            self.assertTrue(live.search_call["whole_word"])
            self.assertTrue(live.search_call["exclude_diagrams"])
            patch = await client.call_tool("document_patch", {
                "path": target, "expected_revision": "a" * 64,
                "operations": [{"type": "replace", "old": "body", "new": "edited"}],
            })
            self.assertTrue(patch.structured_content["saved"])
            self.assertEqual(live.edits[0][0], "session:window:tab")
            image = await client.call_tool("document_view", {"path": target, "width": 500})
            block = next(block for block in image.content if isinstance(block, ImageContent))
            self.assertEqual(block.mime_type, "image/png")
            self.assertEqual(base64.b64decode(block.data), base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO6pX+0AAAAASUVORK5CYII="))
            asset = await client.call_tool("document_assets", {"path": target, "action": "extract",
                                                                 "asset_name": "assets/diagram.svg",
                                                                 "expected_revision": "a" * 64})
            self.assertFalse(asset.is_error, asset.content)
            self.assertFalse(any(isinstance(block, ImageContent) for block in asset.content))
            svg_page = json.loads(asset.content[0].text)
            self.assertEqual(svg_page["mime_type"], "image/svg+xml")
            self.assertEqual(svg_page["source"], "<svg xmlns='http://www.w3.org/2000/svg'></svg>")
            self.assertIsNone(svg_page["next_offset"])
            first_page = await client.call_tool("document_assets", {"path": target, "action": "extract",
                "asset_name": "assets/diagram.svg", "expected_revision": "a" * 64,
                "source_offset": 0, "source_limit": 12})
            self.assertFalse(first_page.is_error, first_page.content)
            first = json.loads(first_page.content[0].text)
            self.assertEqual(first["source"], "<svg xmlns='")
            second_page = await client.call_tool("document_assets", {"path": target, "action": "extract",
                "asset_name": "assets/diagram.svg", "expected_revision": "a" * 64,
                "source_offset": first["next_offset"], "source_limit": 12000})
            self.assertEqual(first["source"] + json.loads(second_page.content[0].text)["source"], svg_page["source"])
            exported = await client.call_tool("document_action", {"action": "export", "path": target,
                                                                     "format": "pdf", "expected_revision": "a" * 64,
                                                                     "options": {"section": "Unsaved"}})
            job_id = exported.structured_content["jobId"]
            self.assertEqual(live.actions[-1][2]["options"], {"section": "Unsaved"})
            status = await client.call_tool("document_action", {"action": "job_status", "job_id": job_id})
            self.assertEqual(status.structured_content["status"], "completed")
            created = await client.call_tool("document_action", {"action": "create_document", "content": "# New",
                                                                    "filename": "New.smd", "background": True})
            self.assertEqual(created.structured_content["tabId"], "new-tab")
            self.assertFalse(created.structured_content["active"])
            self.assertEqual(live.actions[-1][2]["filename"], "New.smd")
            self.assertTrue(live.actions[-1][2]["background"])
            saved = await client.call_tool("document_action", {"action": "save_document", "path": target,
                                                                  "expected_revision": "a" * 64,
                                                                  "filename": "saved.md", "save_as": True})
            self.assertEqual(saved.structured_content["status"], "ok")
            self.assertTrue(live.actions[-1][2]["save_as"])
            self.assertIsNone(live.actions[-1][2]["format"])
            activated = await client.call_tool("document_action", {"action": "open_document", "path": target})
            self.assertTrue(activated.structured_content["opened"])
            opened = await client.call_tool("document_action", {"action": "open_document",
                                                                   "filename": "/notes/open.md", "background": True})
            self.assertEqual(opened.structured_content["status"], "opening")
            self.assertTrue(opened.structured_content["active"] is False)
            done = await client.call_tool("document_action", {"action": "job_status", "job_id": "open-job"})
            self.assertEqual(done.structured_content["tabId"], "opened-tab")
            self.assertFalse(done.structured_content["active"])
            await client.call_tool("document_action", {"action": "activate_document", "path": target})
            self.assertEqual(live.actions[-1][1], "activate_document")
            await client.call_tool("document_action", {"action": "close_document", "path": target,
                                                          "expected_revision": "a" * 64, "discard_changes": True})
            self.assertEqual(live.actions[-1][1], "close_document")
            self.assertTrue(live.actions[-1][2]["discard_changes"])
            diagrams = await client.call_tool("document_action", {"action": "list_diagrams", "path": target,
                                                                    "expected_revision": "a" * 64})
            diagram_id = diagrams.structured_content["diagrams"][0]["id"]
            self.assertEqual(live.actions[-1][2]["offset"], 0)
            self.assertEqual(live.actions[-1][2]["limit"], 80)
            self.assertEqual(live.actions[-1][2]["expected_revision"], "a" * 64)
            paged_diagrams = await client.call_tool("document_action", {
                "action": "list_diagrams", "path": target, "offset": 14, "limit": 6})
            self.assertEqual(paged_diagrams.structured_content["diagrams"][0]["id"], diagram_id)
            self.assertEqual((live.actions[-1][2]["offset"], live.actions[-1][2]["limit"]), (14, 6))
            invalid_diagrams = await client.call_tool("document_action", {
                "action": "list_diagrams", "path": target, "limit": 81})
            self.assertTrue(invalid_diagrams.is_error)
            diagram = await client.call_tool("document_action", {"action": "get_diagram", "path": target,
                                                                     "diagram_id": diagram_id,
                                                                     "expected_revision": "a" * 64,
                                                                     "offset": 0, "limit": 12000})
            self.assertEqual(diagram.structured_content["source"], "graph TD\n  A-->B\n")
            diagram_image = await client.call_tool("document_view", {"path": target, "diagram_id": diagram_id,
                                                                       "expected_revision": "a" * 64, "width": 500})
            image_block = next(block for block in diagram_image.content if isinstance(block, ImageContent))
            self.assertEqual(image_block.mime_type, "image/png")
            context = await client.call_tool("document_action", {"action": "get_context", "path": target})
            self.assertEqual(context.structured_content["visibleSource"]["text"], "# Current view")
            current_default = await client.call_tool("view_current", {})
            self.assertFalse(current_default.is_error, current_default.content)
            jpeg_block = next(block for block in current_default.content if isinstance(block, ImageContent))
            self.assertEqual(jpeg_block.mime_type, "image/jpeg")
            current_payload = json.loads(next(block.text for block in current_default.content if hasattr(block, "text")))
            self.assertEqual(current_payload["target"], target)
            self.assertEqual(current_payload["quality"], "standard")
            self.assertEqual(current_payload["readingContextSource"], "viewport_capture")
            self.assertEqual(current_payload["readingContext"]["activeStep"]["stepIndex"], 2)
            self.assertEqual(current_payload["readingContext"]["activeStep"]["deckTitle"], "Walkthrough")
            self.assertTrue(current_payload["readingContext"]["activeStep"]["activeStep"])
            self.assertEqual(current_payload["readingContext"]["diagrams"][0]["stepIndex"], 2)
            self.assertTrue(current_payload["readingContext"]["diagrams"][0]["activeStep"])
            self.assertNotIn("assetReference", current_payload["readingContext"]["diagrams"][0])
            self.assertEqual(current_payload["readingContext"]["pythonCells"][0]["figureIds"], ["diagram:python:40:0"])
            current_high = await client.call_tool("view_current", {"includeImage": True, "quality": "high", "width": 800})
            self.assertFalse(current_high.is_error, current_high.content)
            png_block = next(block for block in current_high.content if isinstance(block, ImageContent))
            self.assertEqual(png_block.mime_type, "image/png")
            render_count_before = len(live.render_calls)
            current_text_only = await client.call_tool("view_current", {"includeImage": False})
            self.assertFalse(current_text_only.is_error, current_text_only.content)
            self.assertFalse(any(isinstance(block, ImageContent) for block in current_text_only.content))
            self.assertEqual(len(live.render_calls), render_count_before)
            text_only_payload = json.loads(current_text_only.content[0].text)
            self.assertEqual(text_only_payload["readingContextSource"], "context_read")
            self.assertEqual(text_only_payload["readingContext"]["visibleSource"]["text"], "# Current view")
            live.render_revision = "f" * 64
            stale_current = await client.call_tool("view_current", {"path": target})
            self.assertTrue(stale_current.is_error)
            live.render_revision = "a" * 64
            review = await client.call_tool("document_action", {"action": "latex_review", "path": target})
            applied = await client.call_tool("document_action", {"action": "latex_apply", "path": target,
                                                                     "expected_revision": review.structured_content["revision"],
                                                                     "repair_indices": [0]})
            self.assertEqual(applied.structured_content["applied"], [0])
            replaced_asset = await client.call_tool("document_assets", {"path": target, "action": "replace",
                                                                           "asset_id": "assets/diagram.svg",
                                                                           "asset_path": str(replacement_path),
                                                                           "expected_revision": "a" * 64})
            self.assertFalse(replaced_asset.is_error, replaced_asset.content[0].text if replaced_asset.content else "")
            replacement_status = (replaced_asset.structured_content if replaced_asset.structured_content is not None
                                  else json.loads(replaced_asset.content[0].text))
            self.assertTrue(replacement_status["saved"])

    async def test_stdio_uses_official_client_and_keeps_stdout_protocol_clean(self):
        from mcp import Client
        from mcp.client.stdio import StdioServerParameters
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            note = root / "notes.md"
            svg = "<svg>" + ("<path/>" * 1000) + "</svg>"
            source = "# Protocol proof\n```svg\n" + svg + "\n```\n"
            note.write_bytes(source.encode("utf-8"))
            server_script = Path(__file__).with_name("agent_cli.py")
            params = StdioServerParameters(command=sys.executable,
                                           args=[str(server_script), "mcp", "--root", str(root)])
            async with Client(params) as client:
                tools = await client.list_tools()
                self.assertIn("document_inspect", {tool.name for tool in tools.tools})
                result = await client.call_tool("document_inspect", {"path": "notes.md"})
                self.assertFalse(result.is_error)
                links = await client.call_tool("document_action", {"action": "links", "path": "notes.md"})
                self.assertFalse(links.is_error, links.content[0].text if links.content else "")
                self.assertEqual(links.structured_content["total"], 0)
                self.assertEqual(result.structured_content["characters"], len(source))
                prose = await client.call_tool("document_read", {"path": "notes.md", "limit": 12000})
                self.assertNotIn("<svg>", prose.structured_content["text"])
                exact = await client.call_tool("document_read", {"path": "notes.md", "limit": 12000, "view": "source"})
                self.assertIn("<svg>", exact.structured_content["text"])

    async def test_streamable_http_uses_official_client_and_rejects_missing_auth(self):
        import socket
        import threading
        import time
        import httpx2
        import uvicorn
        from mcp import Client
        from mcp.client.streamable_http import streamable_http_client
        from mcp_server import BearerAuth, build_mcp_server

        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "http.md").write_text("# HTTP\n", encoding="utf-8")
            server, _ = build_mcp_server([str(root)])
            token = "test-token-" + "x" * 48
            app = BearerAuth(server.streamable_http_app(max_request_body_size=2 * 1024 * 1024), token)
            with socket.socket() as sock:
                sock.bind(("127.0.0.1", 0)); port = sock.getsockname()[1]
            uv_server = uvicorn.Server(uvicorn.Config(app, host="127.0.0.1", port=port, log_level="critical", access_log=False))
            thread = threading.Thread(target=uv_server.run, daemon=True)
            thread.start()
            try:
                response_status = None
                for _ in range(100):
                    try:
                        try:
                            urllib.request.urlopen(f"http://127.0.0.1:{port}/mcp", timeout=0.2)
                        except urllib.error.HTTPError as error:
                            response_status = error.code
                            break
                    except Exception:
                        time.sleep(0.02)
                self.assertEqual(response_status, 401)
                async with httpx2.AsyncClient(headers={"Authorization": f"Bearer {token}"}) as http_client:
                    transport = streamable_http_client(f"http://127.0.0.1:{port}/mcp", http_client=http_client)
                    async with Client(transport) as client:
                        result = await client.call_tool("document_inspect", {"path": "http.md"})
                        self.assertFalse(result.is_error)
                        self.assertEqual(result.structured_content["format"], "markdown")
            finally:
                uv_server.should_exit = True
                thread.join(timeout=5)

    async def test_cold_portable_asset_extract_and_md_export_avoid_redundant_work(self):
        import base64
        import hashlib
        import documents
        from mcp import Client
        from mcp.types import ImageContent
        from mcp_server import build_mcp_server

        valid_png = base64.b64decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO6pX+0AAAAASUVORK5CYII="
        )
        valid_svg = b"<svg xmlns='http://www.w3.org/2000/svg'><rect width='4' height='4'/></svg>"
        assets = {
            f"assets/extra_{i}.png": "data:image/png;base64," + base64.b64encode(valid_png).decode("ascii")
            for i in range(12)
        }
        assets["assets/target.png"] = "data:image/png;base64," + base64.b64encode(valid_png).decode("ascii")
        assets["assets/diagram.svg"] = "data:image/svg+xml;base64," + base64.b64encode(valid_svg).decode("ascii")
        markdown = "# Report\n\n" + ("Prose paragraph line.\n" * 400)

        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            note = root / "report.smd"
            packed = documents.compressed_bundle(markdown, assets)
            note.write_bytes(packed)
            expected_rev = hashlib.sha256(packed).hexdigest()

            # Cold extraction on a fresh MCP server performs 1 GZIP inflation and 1 base64 decode.
            server, _ = build_mcp_server([str(root)])
            real_b64decode = base64.b64decode
            doc_decode_calls = []

            def counting_b64decode(data, *args, **kwargs):
                doc_decode_calls.append(1)
                return real_b64decode(data, *args, **kwargs)

            async with Client(server) as client:
                with (
                    patch.object(documents.base64, "b64decode", side_effect=counting_b64decode),
                    patch.object(documents, "_gzip_json_input", wraps=documents._gzip_json_input) as gzip_spy,
                ):
                    extracted = await client.call_tool("document_assets", {
                        "path": "report.smd",
                        "action": "extract",
                        "asset_name": "assets/target.png",
                        "expected_revision": expected_rev,
                    })
                    self.assertFalse(extracted.is_error, extracted.content)
                    self.assertTrue(any(isinstance(b, ImageContent) for b in extracted.content))
                    self.assertEqual(gzip_spy.call_count, 1)
                    self.assertEqual(len(doc_decode_calls), 1)

                    # Stale revision is rejected atomically.
                    stale = await client.call_tool("document_assets", {
                        "path": "report.smd",
                        "action": "extract",
                        "asset_name": "assets/target.png",
                        "expected_revision": "0" * 64,
                    })
                    self.assertTrue(stale.is_error)

                # Fresh server for paginated reads + Markdown export: 1 GZIP inflation and 0 asset decodes.
            read_server, _ = build_mcp_server([str(root)])
            doc_decode_calls.clear()
            async with Client(read_server) as client:
                with (
                    patch.object(documents.base64, "b64decode", side_effect=counting_b64decode),
                    patch.object(documents, "_gzip_json_input", wraps=documents._gzip_json_input) as gzip_spy,
                ):
                    first = await client.call_tool("document_read", {"path": "report.smd", "offset": 0, "limit": 1000})
                    second = await client.call_tool("document_read", {
                        "path": "report.smd", "offset": first.structured_content["next_offset"], "limit": 1000
                    })
                    exported = await client.call_tool("document_action", {
                        "action": "export", "path": "report.smd", "output_path": "exported.md", "format": "md"
                    })
                    self.assertFalse(first.is_error)
                    self.assertFalse(second.is_error)
                    self.assertFalse(exported.is_error, exported.content)
                    self.assertEqual((root / "exported.md").read_text(encoding="utf-8"), markdown)
                    self.assertEqual(gzip_spy.call_count, 1)
                    self.assertEqual(len(doc_decode_calls), 0)

                # Malformed base64, invalid PNG magic bytes, and non-SVG XML are rejected on extract.
                import gzip
                bad_note = root / "malformed.smd"
                bad_note.write_bytes(gzip.compress(json.dumps({
                    "format": "supermd-smd",
                    "version": 1,
                    "markdown": "# Bad\n",
                    "assets": {
                        "assets/bad_b64.png": "data:image/png;base64,@@@@",
                        "assets/fake_magic.png": "data:image/png;base64," + base64.b64encode(b"not-a-png").decode("ascii"),
                        "assets/not_svg.svg": "data:image/svg+xml;base64," + base64.b64encode(b"<html></html>").decode("ascii"),
                    },
                }).encode("utf-8")))
                bad_rev = hashlib.sha256(bad_note.read_bytes()).hexdigest()
                for bad_asset in ("assets/bad_b64.png", "assets/fake_magic.png", "assets/not_svg.svg"):
                    res = await client.call_tool("document_assets", {
                        "path": "malformed.smd",
                        "action": "extract",
                        "asset_name": bad_asset,
                        "expected_revision": bad_rev,
                    })
                    self.assertTrue(res.is_error, f"Expected error for {bad_asset}")

    @QT_STUDIO
    async def test_disabled_live_access_reports_available_false_and_reason_in_sessions_and_devices(self):
        import asyncio
        from mcp import Client
        from PySide6.QtGui import QGuiApplication
        from agent_live_client import MultiSessionLiveClient
        from agent_live import create_qt_bridge
        from mcp_server import build_mcp_server
        from studio import Session, Studio

        app = QGuiApplication.instance() or QGuiApplication([])

        async def call_with_qt(coro):
            task = asyncio.create_task(coro)
            while not task.done():
                app.processEvents()
                await asyncio.sleep(0.01)
            return await task

        with tempfile.TemporaryDirectory() as offline_root:
            no_live_server, _ = build_mcp_server([offline_root], live_client=None)
            async with Client(no_live_server) as client:
                sessions = await client.call_tool("list_sessions", {})
                self.assertFalse(sessions.structured_content["available"])
                self.assertTrue(sessions.structured_content.get("reason"))
                devices = await client.call_tool("document_action", {"action": "list_devices"})
                self.assertFalse(devices.structured_content["available"])
                self.assertTrue(devices.structured_content.get("reason"))

        session = Session(isolated=True)
        session.settings["python"] = sys.executable
        bridge = create_qt_bridge(session, session.data)
        session.agent_bridge = bridge

        class QuietStudio(Studio):
            def _refresh_theme(self):
                self.system_dark = True

        studio = QuietStudio(True, session)

        def handle_native_request(raw):
            request = json.loads(raw)
            try:
                if request["action"] == "flush_current":
                    result = {"flushed": True}
                elif request["action"] == "asset_action":
                    result = studio._attach_tab_asset_native(request)
                else:
                    result = studio._agent_document_action(request)
                bridge.complete(request["requestId"], result, window_id=studio.window_id)
            except Exception as error:
                bridge.complete(request["requestId"], None, str(error), window_id=studio.window_id)

        studio.agentRequest.connect(handle_native_request)
        try:
            studio.setAgentAccessEnabled(True)
            live_client = MultiSessionLiveClient(bridge.discovery_dir)
            server, _ = build_mcp_server([], live_client=live_client)
            async with Client(server) as client:
                on_sessions = await call_with_qt(client.call_tool("list_sessions", {}))
                self.assertTrue(on_sessions.structured_content["available"])
                self.assertGreaterEqual(on_sessions.structured_content["count"], 1)

                on_devices = await call_with_qt(client.call_tool("document_action", {"action": "list_devices"}))
                self.assertTrue(on_devices.structured_content["available"])
                self.assertTrue(on_devices.structured_content["devices"][0]["available"])

                studio.setAgentAccessEnabled(False)
                disabled_sessions = await call_with_qt(client.call_tool("list_sessions", {}))
                self.assertFalse(disabled_sessions.structured_content["available"])
                self.assertEqual(disabled_sessions.structured_content["count"], 0)
                self.assertIn("Live Agent Access", disabled_sessions.structured_content["reason"])

                disabled_devices = await call_with_qt(client.call_tool("document_action", {"action": "list_devices"}))
                self.assertFalse(disabled_devices.structured_content["available"])
                self.assertFalse(disabled_devices.structured_content["devices"][0]["available"])
                self.assertEqual(disabled_devices.structured_content["count"], 0)
                self.assertIn("Live Agent Access", disabled_devices.structured_content["reason"])

                studio.setAgentAccessEnabled(True)
                restored_sessions = await call_with_qt(client.call_tool("list_sessions", {}))
                self.assertTrue(restored_sessions.structured_content["available"])
                self.assertGreaterEqual(restored_sessions.structured_content["count"], 1)
        finally:
            from PySide6.QtCore import QEvent
            studio.stop()
            studio.pool.shutdown(wait=True, cancel_futures=True)
            bridge.stop()
            session.writes.shutdown(wait=True)
            studio.deleteLater()
            app.sendPostedEvents(None, QEvent.Type.DeferredDelete)
            app.processEvents()
            shutil.rmtree(session.data, ignore_errors=True)

    @QT_STUDIO
    async def test_empty_mcp_roots_delegate_live_smd_asset_bounds_to_studio_and_reject_outside_paths(self):
        import asyncio
        import base64
        from mcp import Client
        from PySide6.QtCore import QEvent
        from PySide6.QtGui import QGuiApplication
        from agent_live_client import MultiSessionLiveClient
        from agent_live import create_qt_bridge
        from documents import open_note, write_portable
        from mcp_server import build_mcp_server
        from studio import Session, Studio

        app = QGuiApplication.instance() or QGuiApplication([])

        class QuietStudio(Studio):
            def _refresh_theme(self):
                self.system_dark = True

        async def call_with_qt(coro):
            task = asyncio.create_task(coro)
            while not task.done():
                app.processEvents()
                await asyncio.sleep(0.01)
            return await task

        with tempfile.TemporaryDirectory() as folder:
            base = Path(folder)
            note_dir = base / "note-folder"
            outside_dir = base / "outside-folder"
            note_dir.mkdir()
            outside_dir.mkdir()
            smd_path = note_dir / "study.smd"
            markdown = "# Study note\n"
            write_portable(smd_path, markdown, {})

            first_svg = note_dir / "figure.svg"
            first_svg.write_bytes(b"<svg xmlns='http://www.w3.org/2000/svg'><circle r='4'/></svg>")
            replacement_svg = note_dir / "figure-v2.svg"
            replacement_svg.write_bytes(b"<svg xmlns='http://www.w3.org/2000/svg'><rect width='8' height='8'/></svg>")
            outside_svg = outside_dir / "secret.svg"
            outside_svg.write_bytes(b"<svg xmlns='http://www.w3.org/2000/svg'><path d='M0 0'/></svg>")
            if os.name == "posix":
                escape_link = note_dir / "escape.svg"
                escape_link.symlink_to(outside_svg)

            session = Session(isolated=True)
            session.settings["python"] = sys.executable
            bridge = create_qt_bridge(session, session.data)
            session.agent_bridge = bridge
            studio = QuietStudio(True, session)
            note = studio._note(smd_path.name, markdown, str(smd_path.resolve()), markdown, {}, True)
            studio.tabs = [note]
            studio.active = note["id"]
            studio.mode = "live"

            def handle_native_request(raw):
                request = json.loads(raw)
                try:
                    if request["action"] == "flush_current":
                        result = {"flushed": True}
                    elif request["action"] == "asset_action":
                        result = studio._attach_tab_asset_native(request)
                    else:
                        result = studio._agent_document_action(request)
                    bridge.complete(request["requestId"], result, window_id=studio.window_id)
                except Exception as error:
                    bridge.complete(request["requestId"], None, str(error), window_id=studio.window_id)

            studio.agentRequest.connect(handle_native_request)
            try:
                studio.setAgentAccessEnabled(True)

                live_client = MultiSessionLiveClient(bridge.discovery_dir)
                server, _ = build_mcp_server([], live_client=live_client)
                async with Client(server) as client:
                    sessions = await call_with_qt(client.call_tool("list_sessions", {}))
                    smd_entry = next(item for item in sessions.structured_content["sessions"] if item.get("path") == str(smd_path.resolve()))
                    target = smd_entry["target"]
                    revision = smd_entry["revision"]

                    closed_call = await call_with_qt(client.call_tool("document_inspect", {"path": str(smd_path)}))
                    self.assertTrue(closed_call.is_error)

                    outside_attach = await call_with_qt(client.call_tool("document_attach_asset", {
                        "path": target,
                        "asset_path": str(outside_svg),
                        "expected_revision": revision,
                    }))
                    self.assertTrue(outside_attach.is_error)

                    if os.name == "posix":
                        symlink_attach = await call_with_qt(client.call_tool("document_attach_asset", {
                            "path": target,
                            "asset_path": str(escape_link),
                            "expected_revision": revision,
                        }))
                        self.assertTrue(symlink_attach.is_error)

                    attached = await call_with_qt(client.call_tool("document_attach_asset", {
                        "path": target,
                        "asset_path": str(first_svg),
                        "expected_revision": revision,
                        "name": "diagram.svg",
                    }))
                    self.assertFalse(attached.is_error, attached.content[0].text if attached.content else "")
                    self.assertEqual(attached.structured_content["asset"]["name"], "assets/diagram.svg")

                    outside_replace = await call_with_qt(client.call_tool("document_assets", {
                        "path": target,
                        "action": "replace",
                        "asset_id": "assets/diagram.svg",
                        "asset_path": str(outside_svg),
                        "expected_revision": revision,
                    }))
                    self.assertTrue(outside_replace.is_error)

                    replaced = await call_with_qt(client.call_tool("document_assets", {
                        "path": target,
                        "action": "replace",
                        "asset_id": "assets/diagram.svg",
                        "asset_path": str(replacement_svg),
                        "expected_revision": revision,
                    }))
                    self.assertFalse(replaced.is_error, replaced.content[0].text if replaced.content else "")
                    replacement_status = (replaced.structured_content if replaced.structured_content is not None
                                          else json.loads(replaced.content[0].text))
                    self.assertTrue(replacement_status["changed"])
                    self.assertTrue(replacement_status["saved"])

                _, saved_assets, _ = open_note(smd_path)
                self.assertIn("assets/diagram.svg", saved_assets)
                self.assertIn("rect width='8'", base64.b64decode(saved_assets["assets/diagram.svg"].split(",", 1)[1]).decode("utf-8"))
            finally:
                studio.stop()
                studio.pool.shutdown(wait=True, cancel_futures=True)
                bridge.stop()
                session.writes.shutdown(wait=True)
                studio.deleteLater()
                app.sendPostedEvents(None, QEvent.Type.DeferredDelete)
                app.processEvents()
                shutil.rmtree(session.data, ignore_errors=True)

    @unittest.skipUnless(os.name == "posix", "POSIX symlinks required for system alias simulation")
    @QT_STUDIO
    def test_validate_local_tab_asset_path_handles_system_temp_aliases_and_rejects_symlinks(self):
        from studio import _validate_local_tab_asset_path

        with tempfile.TemporaryDirectory() as folder:
            base = Path(folder).resolve(strict=True)
            canonical_var = base / "private" / "var"
            note_dir = canonical_var / "folders" / "note-folder"
            outside_dir = canonical_var / "folders" / "outside-folder"
            note_dir.mkdir(parents=True)
            outside_dir.mkdir(parents=True)

            alias_var = base / "var"
            alias_var.symlink_to(canonical_var)

            canonical_note = note_dir / "study.smd"
            canonical_note.write_text("# Study\n", encoding="utf-8")
            figure = note_dir / "figure.svg"
            figure.write_bytes(b"<svg xmlns='http://www.w3.org/2000/svg'/>")
            outside_svg = outside_dir / "secret.svg"
            outside_svg.write_bytes(b"<svg xmlns='http://www.w3.org/2000/svg'/>")
            escape_svg = note_dir / "escape.svg"
            escape_svg.symlink_to(outside_svg)

            alias_figure = alias_var / "folders" / "note-folder" / "figure.svg"
            alias_outside = alias_var / "folders" / "outside-folder" / "secret.svg"
            alias_escape = alias_var / "folders" / "note-folder" / "escape.svg"
            system_aliases = ((str(alias_var), str(canonical_var)),)

            resolved = _validate_local_tab_asset_path(
                str(alias_figure),
                canonical_note,
                [],
                unavailable_message="unavailable",
                outside_message="outside",
                _system_aliases=system_aliases,
            )
            self.assertEqual(resolved, figure.resolve(strict=True))

            with self.assertRaisesRegex(ValueError, "outside"):
                _validate_local_tab_asset_path(
                    str(alias_outside),
                    canonical_note,
                    [],
                    unavailable_message="unavailable",
                    outside_message="outside",
                    _system_aliases=system_aliases,
                )

            with self.assertRaisesRegex(ValueError, "outside"):
                _validate_local_tab_asset_path(
                    str(alias_escape),
                    canonical_note,
                    [],
                    unavailable_message="unavailable",
                    outside_message="outside",
                    _system_aliases=system_aliases,
                )

            with self.assertRaisesRegex(ValueError, "unavailable"):
                _validate_local_tab_asset_path(
                    str(alias_var / "folders" / "note-folder" / "missing.svg"),
                    canonical_note,
                    [],
                    unavailable_message="unavailable",
                    outside_message="outside",
                    _system_aliases=system_aliases,
                )

            # Simulate Windows 8.3 short-path ancestors (e.g. RUNNER~1 -> runneradmin) where
            # tab["path"] is canonical, os.path.abspath preserves RUNNER~1, is_symlink() is False
            # on the 8.3 segment, and Path.resolve(strict=True) expands to the canonical root.
            short_user = base / "RUNNER~1"
            short_user.symlink_to(canonical_var)
            orig_is_symlink = Path.is_symlink
            with patch.object(Path, "is_symlink", lambda self_path: False if self_path == short_user else orig_is_symlink(self_path)):
                resolved_short = _validate_local_tab_asset_path(
                    str(short_user / "folders" / "note-folder" / "figure.svg"),
                    canonical_note,
                    [],
                    unavailable_message="unavailable",
                    outside_message="outside",
                    _system_aliases=(),
                )
                self.assertEqual(resolved_short, figure.resolve(strict=True))

                with self.assertRaisesRegex(ValueError, "outside"):
                    _validate_local_tab_asset_path(
                        str(short_user / "folders" / "outside-folder" / "secret.svg"),
                        canonical_note,
                        [],
                        unavailable_message="unavailable",
                        outside_message="outside",
                        _system_aliases=(),
                    )

                with self.assertRaisesRegex(ValueError, "outside"):
                    _validate_local_tab_asset_path(
                        str(short_user / "folders" / "note-folder" / "escape.svg"),
                        canonical_note,
                        [],
                        unavailable_message="unavailable",
                        outside_message="outside",
                        _system_aliases=(),
                    )

    async def test_document_inspect_and_view_current_expose_bounded_displayed_properties_and_redact_hidden_fields(self):
        from mcp import Client
        from mcp_server import build_mcp_server

        png_1x1 = (
            b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01"
            b"\x08\x02\x00\x00\x00\x90wS\xde\x00\x00\x00\x0cIDATx\x9cc\xf8\xcf\xc0"
            b"\x00\x00\x03\x01\x01\x00\xc9\xfe\x92\xef\x00\x00\x00\x00IEND\xaeB`\x82"
        )
        jpeg_1x1 = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00\xff\xd9"
        revision = "a" * 64
        expected_props = {
            "title": "Path Integrals & Symmetries",
            "author": "Richard Feynman, Emmy Noether",
            "authors": ["Richard Feynman", "Emmy Noether"],
            "tags": ["quantum", "physics"],
        }

        class FakeLiveClient:
            def __init__(self):
                self.capture_has_props = True
                self.capture_revision = revision
                self.context_revision = revision
                self.oversized_props = False

            def _raw_props(self):
                if self.oversized_props:
                    return {
                        "title": "T" * 450,
                        "author": "A" * 700,
                        "authors": [f"Author {i} " + ("X" * 240) for i in range(25)],
                        "tags": [f"tag-{i}-" + ("y" * 140) for i in range(60)],
                        "subtitle": "Redacted subtitle",
                        "date": "2026-03-15",
                        "description": "Redacted description",
                        "aliases": ["RedactedAlias"],
                        "customSecret": "ignored",
                    }
                return {
                    **expected_props,
                    "subtitle": "Redacted subtitle",
                    "date": "2026-03-15",
                    "description": "Redacted description",
                    "aliases": ["RedactedAlias"],
                    "customSecret": "ignored",
                }

            def list_sessions(self):
                return {"available": True, "sessions": [{"windowId": "win1", "available": True}]}

            def list_tabs(self, window_id=None):
                return {
                    "available": True,
                    "tabs": [{
                        "id": "win1:tab1",
                        "windowId": "win1",
                        "title": "Path Integrals",
                        "path": None,
                        "isActive": True,
                        "revision": revision,
                    }],
                }

            def read_tab(self, tab_id, offset=0, limit=1, **kwargs):
                return {
                    "id": tab_id,
                    "windowId": "win1",
                    "title": "Path Integrals",
                    "path": None,
                    "format": "markdown",
                    "isDirty": True,
                    "sourceLength": 64,
                    "revision": revision,
                    "assets": [],
                    "assetCount": 0,
                    "properties": self._raw_props(),
                }

            def outline_tab(self, tab_id, offset=0, limit=80):
                return {
                    "revision": revision,
                    "headings": [{"index": 0, "level": 1, "title": "Lecture 1", "slug": "lecture-1", "offset": 44}],
                    "total": 1,
                    "truncated": False,
                }

            def document_action(self, tab_id, action, **kwargs):
                if action != "get_context":
                    raise AssertionError(f"Unexpected document_action: {action}")
                return {
                    "tabId": tab_id,
                    "revision": revision,
                    "sourceLength": 64,
                    "mode": "reader",
                    "properties": self._raw_props(),
                    "reading": {"offset": 0, "heading": "Path Integrals & Symmetries", "visibleText": "Path Integrals & Symmetries"},
                    "visibleSource": {"text": "---\ntitle: Path Integrals & Symmetries\n---\n", "start": 0, "end": 43, "total_chars": 64, "next_offset": 43, "truncated": True},
                }

            def render_tab(self, tab_id, window_id=None, width=None, image_format="jpeg"):
                ctx = {
                    "tabId": tab_id,
                    "revision": self.context_revision,
                    "sourceLength": 64,
                    "mode": "reader",
                    "reading": {"offset": 0, "heading": "Path Integrals & Symmetries", "visibleText": "Path Integrals & Symmetries"},
                    "visibleSource": {"text": "---\ntitle: Path Integrals & Symmetries\n---\n", "start": 0, "end": 43, "total_chars": 64, "next_offset": 43, "truncated": True},
                }
                if self.capture_has_props:
                    ctx["properties"] = self._raw_props()
                use_jpeg = image_format == "jpeg"
                return {
                    "tabId": tab_id,
                    "revision": self.capture_revision,
                    "mime_type": "image/jpeg" if use_jpeg else "image/png",
                    "data": jpeg_1x1 if use_jpeg else png_1x1,
                    "width": 1,
                    "height": 1,
                    "context": ctx,
                }

        def assert_only_allowed_properties(props):
            self.assertEqual(set(props.keys()), {"title", "author", "authors", "tags"})
            for hidden_key in ("subtitle", "date", "description", "aliases", "customSecret"):
                self.assertNotIn(hidden_key, props)

        with tempfile.TemporaryDirectory() as folder:
            note_path = Path(folder) / "study.md"
            note_path.write_text(
                "---\n"
                'title: "Path Integrals & Symmetries"\n'
                "subtitle: Hidden Subtitle\n"
                "author: [Richard Feynman, Emmy Noether]\n"
                "date: 2026-03-15\n"
                "description: Hidden Description\n"
                "aliases: [HiddenAlias]\n"
                "customSecret: HiddenSecret\n"
                "tags: [quantum, physics, quantum]\n"
                "---\n\n# Lecture 1\n",
                encoding="utf-8",
            )
            fake_live = FakeLiveClient()
            server, _ = build_mcp_server([folder], live_client=fake_live)
            async with Client(server) as client:
                inspected = await client.call_tool("document_inspect", {"path": "study.md"})
                self.assertFalse(inspected.is_error, inspected.content)
                self.assertEqual(inspected.structured_content["properties"], expected_props)
                assert_only_allowed_properties(inspected.structured_content["properties"])

                live_inspected = await client.call_tool("document_inspect", {"path": "tab:win1:tab1"})
                self.assertFalse(live_inspected.is_error, live_inspected.content)
                self.assertEqual(live_inspected.structured_content["properties"], expected_props)
                assert_only_allowed_properties(live_inspected.structured_content["properties"])

                no_img = await client.call_tool("view_current", {"tabId": "win1:tab1", "includeImage": False})
                self.assertFalse(no_img.is_error, no_img.content)
                no_img_payload = json.loads(no_img.content[0].text)
                self.assertEqual(no_img_payload["readingContextSource"], "context_read")
                self.assertEqual(no_img_payload["readingContext"]["properties"], expected_props)
                assert_only_allowed_properties(no_img_payload["readingContext"]["properties"])

                with_img = await client.call_tool("view_current", {"tabId": "win1:tab1", "includeImage": True})
                self.assertFalse(with_img.is_error, with_img.content)
                with_img_payload = json.loads(with_img.content[1].text)
                self.assertEqual(with_img_payload["readingContextSource"], "viewport_capture")
                self.assertTrue(with_img_payload["readingContextAlignedWithCapture"])
                self.assertEqual(with_img_payload["readingContext"]["properties"], expected_props)
                self.assertEqual(with_img_payload["captureContext"]["properties"], expected_props)
                assert_only_allowed_properties(with_img_payload["readingContext"]["properties"])
                assert_only_allowed_properties(with_img_payload["captureContext"]["properties"])

                high_img = await client.call_tool(
                    "view_current", {"tabId": "win1:tab1", "includeImage": True, "quality": "high"}
                )
                self.assertFalse(high_img.is_error, high_img.content)
                high_payload = json.loads(high_img.content[1].text)
                self.assertEqual(high_payload["imagePreview"]["mimeType"], "image/png")
                self.assertEqual(high_payload["readingContext"]["properties"], expected_props)

                # When viewport capture omits properties, view_current preserves reading_context.properties.
                fake_live.capture_has_props = False
                fallback_img = await client.call_tool("view_current", {"tabId": "win1:tab1", "includeImage": True})
                self.assertFalse(fallback_img.is_error, fallback_img.content)
                fallback_payload = json.loads(fallback_img.content[1].text)
                self.assertEqual(fallback_payload["readingContext"]["properties"], expected_props)
                assert_only_allowed_properties(fallback_payload["readingContext"]["properties"])
                fake_live.capture_has_props = True

                # Oversized metadata values are bounded while hidden fields remain redacted.
                fake_live.oversized_props = True
                bounded_img = await client.call_tool("view_current", {"tabId": "win1:tab1", "includeImage": True})
                self.assertFalse(bounded_img.is_error, bounded_img.content)
                bounded_payload = json.loads(bounded_img.content[1].text)
                bounded_props = bounded_payload["readingContext"]["properties"]
                assert_only_allowed_properties(bounded_props)
                self.assertEqual(len(bounded_props["title"]), 300)
                self.assertEqual(len(bounded_props["author"]), 500)
                self.assertEqual(len(bounded_props["authors"]), 20)
                self.assertTrue(all(len(a) <= 200 for a in bounded_props["authors"]))
                self.assertEqual(len(bounded_props["tags"]), 50)
                self.assertTrue(all(len(t) <= 100 for t in bounded_props["tags"]))
                fake_live.oversized_props = False

                # When nested capture context revision differs from the tab revision, keep context_read without promoting stale capture context.
                fake_live.context_revision = "b" * 64
                unaligned_img = await client.call_tool("view_current", {"tabId": "win1:tab1", "includeImage": True})
                self.assertFalse(unaligned_img.is_error, unaligned_img.content)
                unaligned_payload = json.loads(unaligned_img.content[1].text)
                self.assertEqual(unaligned_payload["readingContextSource"], "context_read")
                self.assertFalse(unaligned_payload["captureContext"]["contextRevisionMatches"])
                self.assertFalse(unaligned_payload["readingContextAlignedWithCapture"])
                self.assertEqual(unaligned_payload["readingContext"]["properties"], expected_props)
                fake_live.context_revision = revision

                # When the rendered capture revision itself differs from the context revision, mcp_server rejects the stale capture.
                fake_live.capture_revision = "c" * 64
                stale_img = await client.call_tool("view_current", {"tabId": "win1:tab1", "includeImage": True})
                self.assertTrue(stale_img.is_error)


if __name__ == "__main__":
    unittest.main()
