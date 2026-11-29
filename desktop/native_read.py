"""Admission and presentation for the experimental Qt text surface."""
import re
from unicodedata import normalize

from PySide6.QtGui import QFont, QTextBlockFormat, QTextCharFormat, QTextCursor, QTextDocument

MAX_SOURCE_CHARS = 240_000
MAX_SOURCE_LINES = 3_000
# Qt Quick lays out the whole source document. Keep long notes on the
# virtualized editor until the native surface can match its time to open.
MAX_NATIVE_EDIT_CHARS = 64_000
REQUIRES_FULL_READER = re.compile(
    r'[<>$\\^\x00-\x08\x0b\x0c\x0e-\x1f]|\x60{3,}|~{3,}|[!\[]\[|\[!|'
    r'^(?: {4}|\t)|%%|==|:::',
    re.IGNORECASE | re.MULTILINE,
)
# Direct export skips browser preparation. Keep the existing admitted subset
# until the extra syntax has been checked against the export formats.
NEEDS_EXPORT_PREPARATION = re.compile(
    r'[\[\]|~]|\b(?:www\.|[a-z][a-z0-9+.-]*://)|[\w.+-]+@[\w.-]+\.[a-z]{2,}',
    re.IGNORECASE,
)


def supports_native_read(source: str) -> bool:
    return (
        len(source) <= MAX_SOURCE_CHARS
        and source.count("\n") <= MAX_SOURCE_LINES
        and not source.lstrip("\ufeff\r\n").startswith(("---", "+++"))
        and not REQUIRES_FULL_READER.search(source)
    )


def supports_direct_export(source: str) -> bool:
    return supports_native_read(source) and not NEEDS_EXPORT_PREPARATION.search(source)


def heading_slug(title: str) -> str:
    normalized = normalize("NFKC", title).lower()
    clean = "".join(char for char in normalized if char.isalnum() or char.isspace() or char in "_-")
    return re.sub(r"\s", "-", clean.strip()) or "section"


def heading_position(entries: list[dict], fragment: str) -> int | None:
    if not fragment.strip():
        return None
    fragment = fragment.strip()
    for value in (fragment, heading_slug(fragment)):
        for entry in entries:
            if entry.get("slug") == value:
                return entry["offset"]
    return None


class NativeSourceDocument(QTextDocument):
    """Keep the native undo stack with the tab and make the draft authoritative."""

    def __init__(self, parent, source):
        super().__init__(parent)
        self.source = source
        self.setPlainText(source)

    def update_source(self, source):
        if source == self.source:
            self.source = source
            return
        self.source = source
        self.setPlainText(source)

    def edited_source(self):
        # Qt stores newlines as paragraph separators. toPlainText() would also
        # replace literal NBSPs and Unicode line separators in the note.
        self.source = self.toRawText().replace("\u2029", "\n")
        return self.source


def style_native_document(document: QTextDocument, size: float, line_height: float) -> list[dict]:
    """Apply note typography and index headings in one pass through Qt's layout."""
    document.setUndoRedoEnabled(False)
    cursor = QTextCursor(document)
    heading_format = QTextCharFormat()
    heading_format.setFontWeight(QFont.Weight.Bold)
    proportional = QTextBlockFormat.LineHeightTypes.ProportionalHeight.value
    headings = []
    slug_counts = {}
    cursor.beginEditBlock()
    try:
        block = document.firstBlock()
        while block.isValid():
            style = block.blockFormat()
            level = style.headingLevel()
            is_list_item = block.textList() is not None
            style.setLineHeight(round(100 * (1.23 if level else line_height)), proportional)
            style.setTopMargin(size * 1.25 if level and block.blockNumber() else 0)
            style.setBottomMargin(size * (0.25 if is_list_item else 0.72))
            position = block.position()
            cursor.setPosition(position)
            cursor.setBlockFormat(style)
            if level:
                if len(headings) < 2000:
                    title = block.text()
                    slug = heading_slug(title)
                    count = slug_counts.get(slug, 0)
                    slug_counts[slug] = count + 1
                    headings.append({"id": f"native:{position}", "title": title, "level": level,
                                     "offset": position, "slug": f"{slug}-{count}" if count else slug})
                cursor.movePosition(QTextCursor.MoveOperation.EndOfBlock, QTextCursor.MoveMode.KeepAnchor)
                cursor.mergeCharFormat(heading_format)
            block = block.next()
    finally:
        cursor.endEditBlock()
    return headings
