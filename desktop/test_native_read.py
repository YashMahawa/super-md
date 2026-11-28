import unittest

from native_read import MAX_SOURCE_CHARS, MAX_SOURCE_LINES, supports_native_read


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
