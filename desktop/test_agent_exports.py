import base64
import contextlib
import io
import json
import os
import struct
import tempfile
import unittest
import zlib
from pathlib import Path
from unittest.mock import patch

import agent_exports
import documents
from agent_documents import AgentDocumentError, DocumentStore, RevisionConflict
from agent_cli import main as agent_cli_main
from agent_exports import DEFAULT_PDF_OPTIONS, export_obsidian, export_pdf, export_smd, find_engine, validate_pdf_options
from documents import open_note


class AgentExportsTest(unittest.TestCase):
    def test_frozen_export_engine_is_resolved_from_bundled_resources(self):
        import sys
        from unittest.mock import patch
        engine = self.root / "resources" / "desktop" / ("smd-engine.exe" if os.name == "nt" else "smd-engine")
        engine.parent.mkdir(parents=True);engine.write_bytes(b"test executable");engine.chmod(0o755)
        with patch.object(sys, "frozen", True, create=True), patch.object(sys, "_MEIPASS", str(self.root), create=True):
            self.assertEqual(find_engine(), engine.resolve())

    @unittest.skipIf(os.name == "nt", "POSIX ownership and mode checks")
    def test_fallback_engines_pass_the_same_trust_checks_as_engine_flag(self):
        from unittest.mock import patch
        from agent_documents import AgentDocumentError
        tool = self.root / "custom-tool.sh"
        tool.write_text("#!/bin/sh\n"); tool.chmod(0o777)
        shared = self.root / "shared" / "smd-engine"
        shared.parent.mkdir(); shared.write_text("#!/bin/sh\n"); shared.chmod(0o777)
        link = self.root / "link" / "smd-engine"
        link.parent.mkdir(); link.symlink_to("/bin/true")
        for planted in (tool, shared, link):
            with patch.dict(os.environ, {"SUPERMD_ENGINE": str(planted)}):
                with self.assertRaises(AgentDocumentError, msg=str(planted)):
                    find_engine()
        # An untrusted engine on PATH is skipped, never returned.
        with patch.dict(os.environ, {"SUPERMD_ENGINE": "", "APPDIR": "", "PATH": str(shared.parent)}):
            try:
                found = find_engine()
            except AgentDocumentError:
                found = None
            self.assertNotEqual(found, shared.resolve())
        trusted = self.root / "trusted" / "smd-engine"
        trusted.parent.mkdir(); trusted.write_text("#!/bin/sh\n"); trusted.chmod(0o755)
        with patch.dict(os.environ, {"SUPERMD_ENGINE": str(trusted)}):
            self.assertEqual(find_engine(), trusted.resolve())

    @classmethod
    def setUpClass(cls):
        cls.engine = find_engine()

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.store = DocumentStore([self.root])

    def tearDown(self):
        self.temp.cleanup()

    def test_sequence_assets_are_included_but_code_examples_are_not(self):
        from agent_exports import _image_destinations
        deck = json.dumps({"title": "Process", "steps": [{"label": "One", "image": "assets/one.svg"}, {"label": "Two", "image": "assets/two.svg"}]})
        markdown = "```smd-steps\n" + deck + "\n```\n\n![Normal](three.svg)"
        self.assertEqual(_image_destinations(markdown), ["three.svg", "assets/one.svg", "assets/two.svg"])
        self.assertEqual(_image_destinations("````text\n" + markdown + "\n````"), [])
        self.assertEqual(_image_destinations("````smd-steps\n## One\n\n![a](a.gif)\n````\n"), ["a.gif"])

    def test_deeply_nested_step_decks_stop_at_the_nesting_limit(self):
        from agent_exports import MAX_STEP_NESTING_DEPTH, _image_destinations

        def nested(depth):
            inner = "## Leaf\n\n![leaf](leaf.svg)\n"
            for level in range(depth):
                fence = "`" * (level + 3)
                inner = f"## Step {level}\n\n{fence}smd-steps\n{inner}{fence}\n"
            fence = "`" * (depth + 3)
            return f"{fence}smd-steps\n{inner}{fence}\n"

        def nested_json(depth):
            markdown = "![leaf](leaf.svg)"
            for _ in range(depth):
                markdown = "```smd-steps\n" + json.dumps({"title": "T", "steps": [{"label": "A", "markdown": markdown}, {"label": "B", "description": "b"}]}) + "\n```\n"
            return markdown

        self.assertEqual(_image_destinations(nested(2)), ["leaf.svg"])
        self.assertEqual(_image_destinations(nested_json(2)), ["leaf.svg"])
        # Far past Python's recursion limit: must neither raise nor recurse.
        self.assertEqual(_image_destinations(nested(MAX_STEP_NESTING_DEPTH + 2)), [])
        self.assertEqual(_image_destinations(nested(1200)), [])

    def test_pdf_options_cover_all_desktop_controls_and_reject_invalid_values(self):
        options = validate_pdf_options({"pageSize": "letter", "margin": 22, "fontSize": 12,
                                        "lineHeight": 1.6, "paragraphSpacing": 1.2,
                                        "fontFamily": "Manrope", "pageNumbers": False,
                                        "themed": True, "themeAccent": "#123456"})
        self.assertEqual(set(options), set(DEFAULT_PDF_OPTIONS))
        self.assertEqual(options["pageSize"], "letter")
        with self.assertRaises(AgentDocumentError):
            validate_pdf_options({"fontSize": 100})
        with self.assertRaises(AgentDocumentError):
            validate_pdf_options({"unrecognized": True})

    def test_pack_md_to_smd_preserves_markdown_and_local_svg_bytes(self):
        svg = "<svg xmlns='http://www.w3.org/2000/svg'><text>Export λ</text></svg>".encode("utf-8")
        (self.root / "diagram.svg").write_bytes(svg)
        (self.root / "source.md").write_bytes(b"# Export\n\n![diagram](diagram.svg)\n")
        result = export_smd(self.store, "source.md", "portable.smd", engine=self.engine)
        markdown, assets, portable = open_note(self.root / "portable.smd")
        self.assertTrue(portable)
        self.assertEqual(markdown, "# Export\n\n![diagram](<assets/image-1.svg>)\n")
        self.assertEqual(base64.b64decode(assets["assets/image-1.svg"].split(",", 1)[1]), svg)
        self.assertGreater(result["bytes"], 0)
        self.assertEqual(result["format"], "supermd-smd")

    def test_obsidian_zip_has_plain_markdown_steps_callouts_and_resolving_assets(self):
        import zipfile
        gif = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;"
        (self.root / "anim.gif").write_bytes(gif)
        (self.root / "source.md").write_text(
            "---\ntags: [dsa]\n---\n# Heaps\n\nSee [[Other.smd]] and [x](Other.smd).\n\n"
            "````smd-steps\n# Insert\n\n## Append\n\n![leaf](anim.gif)\n\n$$i = n$$\n\n"
            "## Sift up\n\n```smd-tree\n{\"values\":[\"9\",\"4\"]}\n```\n````\n", encoding="utf-8")
        export_smd(self.store, "source.md", "packed.smd", engine=self.engine)
        result = export_obsidian(self.store, "packed.smd", "vault.zip", engine=self.engine)
        self.assertEqual(result["format"], "obsidian-zip")
        with zipfile.ZipFile(self.root / "vault.zip") as archive:
            names = set(archive.namelist())
            markdown = archive.read("packed.md").decode("utf-8")
            self.assertEqual(archive.read("assets/image-1.gif"), gif)
        self.assertTrue(markdown.startswith("---\ntags: [dsa]\n---\n"))
        self.assertIn("> [!example]- Step 1 of 2: Append\n> ![leaf](assets/image-1.gif)", markdown)
        self.assertIn("[[Other]]", markdown)
        self.assertIn("](Other.md)", markdown)
        self.assertNotIn("```smd-", markdown)
        for target in __import__("re").findall(r"!\[[^\]]*\]\(([^)]+)\)", markdown):
            self.assertIn(target, names)
        with self.assertRaises(RevisionConflict):
            export_obsidian(self.store, "packed.smd", "vault.zip", engine=self.engine)

    def test_native_pdf_export_passes_options_and_does_not_execute_python(self):
        source = self.root / "report.md"
        marker = self.root / "python-executed.txt"
        code = f"from pathlib import Path\nPath({str(marker)!r}).write_text('bad')"
        source.write_text("# Report\n\nText.\n\n```python\n" + code + "\n```\n", encoding="utf-8")
        options = {**DEFAULT_PDF_OPTIONS, "pageSize": "letter", "margin": 20, "fontSize": 12,
                   "lineHeight": 1.7, "paragraphSpacing": 1.3, "fontFamily": "Manrope",
                   "pageNumbers": False, "themed": True, "themeAccent": "#123456"}
        result = export_pdf(self.store, "report.md", "report.pdf", options=options, engine=self.engine)
        pdf = self.root / "report.pdf"
        self.assertTrue(pdf.read_bytes().startswith(b"%PDF-"))
        self.assertFalse(marker.exists())
        self.assertEqual(result["options"], options)
        self.assertEqual(result["format"], "pdf")

    def test_engine_flag_runs_only_a_trusted_smd_engine(self):
        (self.root / "note.md").write_text("# Note\n", encoding="utf-8")
        marker = self.root / "ran"
        script = f"#!/bin/sh\ntouch '{marker}'\n"
        planted = self.root / "payload"
        planted.write_text(script); planted.chmod(0o755)
        not_executable = self.root / "tools" / "smd-engine"
        not_executable.parent.mkdir()
        not_executable.write_text(script); not_executable.chmod(0o644)
        shared = self.root / "shared" / "smd-engine"
        shared.parent.mkdir()
        shared.write_text(script); shared.chmod(0o777)
        candidates = [planted, not_executable] + ([shared] if os.name == "posix" else [])
        for engine in candidates:
            for export in ("pdf", "smd", "obsidian"):
                output = {"pdf": "out.pdf", "smd": "out.smd", "obsidian": "out.zip"}[export]
                stdout = io.StringIO()
                with contextlib.redirect_stdout(stdout):
                    status = agent_cli_main(["--root", str(self.root), "export", "note.md", export, output,
                                             "--engine", str(engine)])
                if export != "smd":  # a note without local images packs without the engine
                    self.assertEqual(status, 2, (engine, export, stdout.getvalue()))
        self.assertFalse(marker.exists(), "a caller-named program never runs")
        self.assertEqual(agent_exports.trusted_engine(self.engine), self.engine.resolve())

    def test_font_dir_and_local_images_stay_inside_the_roots(self):
        with tempfile.TemporaryDirectory() as outside:
            Path(outside, "Face.ttf").write_bytes(b"\x00\x01\x00\x00font")
            (self.root / "note.md").write_text("# Note\n", encoding="utf-8")
            with self.assertRaises(AgentDocumentError):
                export_pdf(self.store, "note.md", "fonts.pdf", font_dir=outside, engine=self.engine)
            self.assertFalse((self.root / "fonts.pdf").exists())
        hidden = self.root / ".private"
        hidden.mkdir()
        hidden.joinpath("face.png").write_bytes(base64.b64decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="))
        (self.root / "hidden.md").write_text("# Hidden\n\n![x](.private/face.png)\n", encoding="utf-8")
        for export, output in ((export_pdf, "hidden.pdf"), (export_smd, "hidden.smd"), (export_obsidian, "hidden.zip")):
            with self.assertRaises(AgentDocumentError):
                export(self.store, "hidden.md", output, engine=self.engine)
            self.assertFalse((self.root / output).exists(), output)

    def test_headless_cli_exports_json_result_and_creates_pdf(self):
        (self.root / "cli.md").write_text("# CLI export\n", encoding="utf-8")
        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            status = agent_cli_main(["--root", str(self.root), "export", "cli.md", "pdf", "cli.pdf",
                                     "--engine", str(self.engine)])
        self.assertEqual(status, 0)
        result = json.loads(stdout.getvalue())
        self.assertTrue(result["ok"])
        self.assertEqual(result["result"]["format"], "pdf")
        self.assertTrue((self.root / "cli.pdf").read_bytes().startswith(b"%PDF-"))

    def test_pdf_export_keeps_exact_svg_bytes_renders_diagrams_and_refuses_overwrite(self):
        svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><rect width='40' height='20'/></svg>"
        (self.root / "asset.svg").write_bytes(svg)
        source = self.root / "asset.md"
        source.write_text("# Art\n\n![art](asset.svg)\n", encoding="utf-8")
        result = export_pdf(self.store, "asset.md", "art.pdf", engine=self.engine)
        self.assertTrue((self.root / "art.pdf").read_bytes().startswith(b"%PDF-"))
        self.assertGreater(result["bytes"], 0)
        with self.assertRaises(RevisionConflict):
            export_pdf(self.store, "asset.md", "art.pdf", engine=self.engine)
        chart = self.root / "chart.md"
        for body in (
            "```mermaid\ngraph TD; A-->B\n```\n",
            "```{mermaid}\ngraph TD; A-->B\n```\n",
            "```{.mermaid}\ngraph TD; A-->B\n```\n",
            "```{mermaid, fig-width=6}\ngraph TD; A-->B\n```\n",
            "~~~{.mermaid echo=false}\ngraph TD; A-->B",
            '```smd-chart\n{"series":[{"expression":"a*x"}],"sliders":[{"name":"a","min":0,"max":2,"value":1}]}\n```\n',
        ):
            # The engine draws diagrams and charts as static snapshots.
            chart.write_text(body, encoding="utf-8")
            export_pdf(self.store, "chart.md", "chart.pdf", engine=self.engine)
            self.assertTrue((self.root / "chart.pdf").read_bytes().startswith(b"%PDF-"))
            (self.root / "chart.pdf").unlink()
        chart.write_text("```{mermaid\nplain code with unclosed brace\n```\n", encoding="utf-8")
        export_pdf(self.store, "chart.md", "unclosed-brace.pdf", engine=self.engine)
        self.assertTrue((self.root / "unclosed-brace.pdf").read_bytes().startswith(b"%PDF-"))

    def test_pdf_export_discovers_html_and_obsidian_images_and_renders_standalone_diagrams_and_breaks(self):
        from agent_exports import _image_destinations
        svg_a = b"<svg xmlns='http://www.w3.org/2000/svg' width='120' height='40'><rect width='120' height='40' fill='#386a57'/></svg>"
        svg_b = b"<svg xmlns='http://www.w3.org/2000/svg' width='100' height='50'><circle cx='50' cy='25' r='20' fill='#2463b3'/></svg>"
        svg_c = b"<svg xmlns='http://www.w3.org/2000/svg' width='160' height='40'><rect width='160' height='40' fill='#9a461a'/></svg>"
        (self.root / "obsidian.svg").write_bytes(svg_a)
        (self.root / "html.svg").write_bytes(svg_b)
        (self.root / "assets").mkdir()
        (self.root / "assets" / "plot.svg").write_bytes(svg_c)
        markdown = "\n".join([
            "# Agent Export",
            "",
            "Prose ![[obsidian.svg|240]] and `<img src=\"ignored.svg\" />` plus `![[ignored2.svg]]`.",
            "",
            "<img src=\"html.svg\" width=\"160px\" style=\"zoom:50%\" />",
            "",
            "<img alt=\"A > B\" title='Ratio > 1 & \"quoted\"' src=\"assets/plot.svg\" width=\"300\">",
            "",
            "```smd-tree",
            '{"values":["10","5","15"]}',
            "```",
            "",
            "```smd-diagram",
            '{"width":240,"height":100,"nodes":[{"id":"a","label":"A","x":60,"y":50},{"id":"b","label":"B","x":180,"y":50}],"edges":[{"from":"a","to":"b"}]}',
            "```",
            "",
            "```svg",
            "<svg viewBox='0 0 60 30'><rect width='60' height='30' fill='#ffb367'/></svg>",
            "```",
            "",
            "{{< pagebreak >}}",
            "",
            "Second page content.",
        ])
        self.assertEqual(_image_destinations(markdown), ["obsidian.svg", "html.svg", "assets/plot.svg"])
        (self.root / "complete.md").write_text(markdown, encoding="utf-8")
        result = export_pdf(self.store, "complete.md", "complete.pdf", engine=self.engine)
        pdf_bytes = (self.root / "complete.pdf").read_bytes()
        self.assertTrue(pdf_bytes.startswith(b"%PDF-"))
        self.assertNotIn(b"/Subtype /Image", pdf_bytes)
        self.assertGreater(result["bytes"], 1000)

    def test_compressed_portable_pdf_uses_referenced_raw_assets_and_preserves_source(self):
        svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><text x='1' y='14'>Portable \xce\xbb</text></svg>"

        def png_chunk(kind, payload):
            body = kind + payload
            return struct.pack(">I", len(payload)) + body + struct.pack(">I", zlib.crc32(body) & 0xffffffff)

        png = (b"\x89PNG\r\n\x1a\n" +
               png_chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0)) +
               png_chunk(b"IDAT", zlib.compress(b"\x00\xff\x20\x10")) +
               png_chunk(b"IEND", b""))

        def data_uri(mime, raw):
            return f"data:{mime};base64," + base64.b64encode(raw).decode("ascii")

        svg_uri, png_uri = data_uri("image/svg+xml", svg), data_uri("image/png", png)
        unused_uri = data_uri("image/svg+xml", b"<svg xmlns='http://www.w3.org/2000/svg'/>")
        markdown = "# Portable artwork\n\n![vector](<assets/diagram.svg>)\n\n![pixel](<assets/pixel.png>)\n"
        source = self.root / "portable.smd"
        source.write_bytes(documents.compressed_bundle(markdown, {
            "assets/diagram.svg": svg_uri,
            "assets/pixel.png": png_uri,
            "assets/unused.svg": unused_uri,
        }))
        original_source = source.read_bytes()

        captured = {}
        real_run = agent_exports.subprocess.run

        def capture_and_run(*args, **kwargs):
            captured["request"] = json.loads(kwargs["input"].decode("utf-8"))
            return real_run(*args, **kwargs)

        with patch.object(agent_exports.subprocess, "run", side_effect=capture_and_run):
            result = export_pdf(self.store, source.name, "portable.pdf", engine=self.engine)

        self.assertEqual(result["format"], "pdf")
        self.assertTrue((self.root / "portable.pdf").read_bytes().startswith(b"%PDF-"))
        request_assets = captured["request"]["assets"]
        self.assertEqual(set(request_assets), {"assets/diagram.svg", "assets/pixel.png"})
        self.assertEqual(base64.b64decode(request_assets["assets/diagram.svg"], validate=True), svg)
        self.assertEqual(base64.b64decode(request_assets["assets/pixel.png"], validate=True), png)
        self.assertNotIn("data:", request_assets["assets/diagram.svg"])
        self.assertNotIn("data:", request_assets["assets/pixel.png"])
        self.assertEqual(source.read_bytes(), original_source)

        revision = self.store.inspect(source.name)["revision"]
        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            status = agent_cli_main(["--root", str(self.root), "extract", source.name,
                                     "assets/diagram.svg", "extracted.svg", "--revision", revision])
        self.assertEqual(status, 0)
        self.assertEqual((self.root / "extracted.svg").read_bytes(), svg)
        self.assertEqual(source.read_bytes(), original_source)

    def test_pdf_export_embeds_custom_fonts_with_uppercase_ttf_and_otf_extensions(self):
        repo_root = Path(__file__).resolve().parent.parent
        raw_ttf = (repo_root / "smd-core" / "fonts" / "NotoSans-Regular.ttf").read_bytes()

        def rename_sfnt(raw: bytes, family: str, postscript: str) -> bytes:
            num_tables = struct.unpack(">H", raw[4:6])[0]
            entries = [
                (1, family), (2, "Regular"), (3, postscript),
                (4, f"{family} Regular"), (6, postscript),
                (16, family), (17, "Regular"),
            ]
            header_len = 6 + len(entries) * 12
            records = bytearray()
            strings = bytearray()
            for name_id, value in entries:
                encoded = value.encode("utf-16-be")
                records += struct.pack(">6H", 3, 1, 0x0409, name_id, len(encoded), len(strings))
                strings += encoded
            name_table = struct.pack(">3H", 0, len(entries), header_len) + bytes(records) + bytes(strings)
            padded_table = name_table + b"\x00" * ((4 - len(name_table) % 4) % 4)
            checksum = sum(struct.unpack(f">{len(padded_table) // 4}I", padded_table)) & 0xFFFFFFFF
            out = bytearray(raw)
            out += b"\x00" * ((4 - len(out) % 4) % 4)
            offset = len(out)
            out += padded_table
            for idx in range(num_tables):
                rec = 12 + idx * 16
                if out[rec:rec + 4] == b"name":
                    out[rec + 4:rec + 16] = struct.pack(">3I", checksum, offset, len(name_table))
                    break
            return bytes(out)

        font_dir = self.root / "custom-fonts"
        font_dir.mkdir()
        (font_dir / "HeadlineFace.TTF").write_bytes(rename_sfnt(raw_ttf, "AgentUpperTtf", "AgentUpperTtf-Regular"))
        (font_dir / "SecondaryFace.OTF").write_bytes(rename_sfnt(raw_ttf, "AgentUpperOtf", "AgentUpperOtf-Regular"))

        (self.root / "fonts-note.md").write_text("# Custom Font Export\n\nBody text.\n", encoding="utf-8")
        ttf_opts = {**DEFAULT_PDF_OPTIONS, "fontFamily": "AgentUpperTtf"}
        export_pdf(self.store, "fonts-note.md", "ttf.pdf", options=ttf_opts, font_dir=font_dir, engine=self.engine)
        self.assertIn(b"AgentUpperTtf-Regular", (self.root / "ttf.pdf").read_bytes())

        otf_opts = {**DEFAULT_PDF_OPTIONS, "fontFamily": "AgentUpperOtf"}
        export_pdf(self.store, "fonts-note.md", "otf.pdf", options=otf_opts, font_dir=font_dir, engine=self.engine)
        self.assertIn(b"AgentUpperOtf-Regular", (self.root / "otf.pdf").read_bytes())

    def test_pdf_and_markdown_exports_handle_yaml_frontmatter_variations_and_populate_pdf_properties(self):
        from frontmatter import frontmatter_end, mask_frontmatter, strip_frontmatter

        for raw, expected_body in (
            ("\ufeff---\ntitle: BOM\n---\nBody", "Body"),
            ("---  \ntitle: Dots\n...  \nBody", "Body"),
            ("---\n---\nBody", "Body"),
            ("---\ntitle: EOF\n---", ""),
        ):
            self.assertGreater(frontmatter_end(raw), 0)
            self.assertEqual(strip_frontmatter(raw), expected_body)
            self.assertEqual(len(mask_frontmatter(raw)), len(raw))

        for non_fm in (
            "---\ntitle: Unclosed\n\n# Body",
            "+++\ntitle = 'TOML'\n+++\n# Body",
            "---\nPlain sentence between thematic breaks.\n---\n",
        ):
            self.assertEqual(frontmatter_end(non_fm), 0)

        note = (
            "\ufeff---  \n"
            'title: "Hamiltonian Systems"\n'
            'author: "William Rowan Hamilton"\n'
            'description: "Phase space and ![not-an-image](missing.png) plus ```mermaid"\n'
            "tags: [mechanics, symplectic]\n"
            "date: 2026-03-15\n"
            "...  \n\n"
            "# Phase Space\n\n"
            "Canonical coordinates $(q, p)$.\n"
        )
        (self.root / "hamilton.md").write_text(note, encoding="utf-8")

        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            status = agent_cli_main([
                "--root", str(self.root), "export", "hamilton.md", "pdf", "hamilton.pdf",
                "--engine", str(self.engine),
            ])
        self.assertEqual(status, 0)
        pdf_bytes = (self.root / "hamilton.pdf").read_bytes()
        self.assertTrue(pdf_bytes.startswith(b"%PDF-"))

        corpus = pdf_bytes.decode("latin1")
        idx = 0
        while (pos := pdf_bytes.find(b"stream", idx)) != -1:
            start = pos + 6
            if pdf_bytes[start:start + 2] == b"\r\n":
                start += 2
            elif pdf_bytes[start:start + 1] == b"\n":
                start += 1
            else:
                idx = start
                continue
            end = pdf_bytes.find(b"endstream", start)
            if end == -1:
                break
            chunk = pdf_bytes[start:end].rstrip(b"\r\n")
            try:
                corpus += "\n" + zlib.decompress(chunk).decode("utf-8", errors="replace")
            except zlib.error:
                pass
            idx = end + 9

        for expected in (
            "Hamiltonian Systems",
            "William Rowan Hamilton",
            "Phase space and ![not-an-image](missing.png)",
            "symplectic",
        ):
            self.assertIn(expected, corpus)
        self.assertTrue("2026-03-15" in corpus or "D:20260315" in corpus)


if __name__ == "__main__":
    unittest.main()
