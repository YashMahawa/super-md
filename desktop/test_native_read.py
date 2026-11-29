import unittest

from PySide6.QtGui import QTextCursor, QTextDocument
from PySide6.QtWidgets import QApplication

from native_read import MAX_SOURCE_CHARS, MAX_SOURCE_LINES, NativeSourceDocument, style_native_document, supports_native_read


class NativeReadAdmissionTests(unittest.TestCase):
    def test_plain_notes_and_basic_markdown(self):
        for source in ["", "# Design notes\n\nA **bold** thought.\n\n- One\n- Two\n", "हिन्दी 日本語 🧭"]:
            with self.subTest(source=source):
                self.assertTrue(supports_native_read(source))

    def test_rich_syntax_and_resource_bearing_documents_use_full_reader(self):
        for source in [
            "**Normal** and $x^2$", "![image](local.png)", "[Site](https://example.org)",
            "[[note]]", "%% hidden %%", ">>> Quote", ":::callout info", "==highlight==",
            "---\nsubject: RF\n---\n", "<svg />", "see www.example.org",
            "```python\nprint(1)\n```", "    indented code", "me@example.org", "a | b",
        ]:
            with self.subTest(source=source):
                self.assertFalse(supports_native_read(source))

    def test_caps_work_for_long_documents_and_single_unbroken_lines(self):
        self.assertFalse(supports_native_read("a" * (MAX_SOURCE_CHARS + 1)))
        self.assertFalse(supports_native_read("a\n" * (MAX_SOURCE_LINES + 1)))

    def test_reading_style_preserves_text_and_heading_positions(self):
        app = QApplication.instance() or QApplication([])
        document = QTextDocument()
        document.setMarkdown("# Heading\n\nA **styled** paragraph.\n\n## Second heading")
        plain = document.toPlainText()
        outline = style_native_document(document, size=18, line_height=1.65)

        self.assertIsNotNone(app)
        self.assertEqual(document.toPlainText(), plain)
        self.assertEqual([(heading["title"], heading["level"]) for heading in outline],
                         [("Heading", 1), ("Second heading", 2)])
        self.assertEqual(outline[1]["offset"], plain.index("Second heading"))
        self.assertEqual(document.firstBlock().next().blockFormat().lineHeight(), 165)

    def test_native_editor_preserves_unicode_whitespace_and_undo(self):
        app = QApplication.instance() or QApplication([])
        source = "# Té 🧭\n\nUne\u00a0ligne\u2028deux"
        document = NativeSourceDocument(None, source)
        cursor = QTextCursor(document)
        cursor.movePosition(QTextCursor.MoveOperation.End)
        cursor.insertText("\nThree 🪶")
        edited = source + "\nThree 🪶"
        self.assertEqual(document.edited_source(), edited)
        document.update_source(edited)
        document.undo()
        self.assertEqual(document.edited_source(), source)
        document.update_source("# Changed outside Super MD")
        self.assertFalse(document.isUndoAvailable())
