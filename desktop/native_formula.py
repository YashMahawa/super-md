"""Render native formula fragments without giving the text view resource access."""
import json
import re
import subprocess

from PySide6.QtCore import QByteArray, Qt, QUrl
from PySide6.QtGui import QColor, QImage, QPainter, QTextBlockFormat, QTextCursor, QTextDocument, QTextFormat, QTextImageFormat
from PySide6.QtSvg import QSvgRenderer

from native_read import supports_native_read

MATH_CANDIDATE = re.compile(r"(?<!\\)\$\$[\s\S]+?\$\$|(?<![\\$])\$(?!\$)[^\n]+?\$")
FORMULA_TEXT = QTextFormat.Property.UserProperty.value


def supports_formula_candidate(source):
    return "$" in source and len(source) <= 240_000 and supports_native_read(MATH_CANDIDATE.sub("formula", source))


def prepare_formulas(engine, source):
    result = subprocess.run(
        [str(engine), "formula-json"], input=source.encode("utf-8"), capture_output=True, check=True, timeout=12,
    )
    document = json.loads(result.stdout)
    if not supports_native_read(document["markdown"]):
        raise ValueError("This note needs additional Markdown extensions")
    return document


def project_live_formulas(source, blocks, prepared):
    encoded = source.encode("utf-16-le")
    formulas = iter(prepared["spans"])
    current = next(formulas, None)
    for block in blocks:
        start, end = block["start"], block["end"]
        if current is None or current["start"] >= end:
            continue
        parts = []
        spans = []
        cursor = start
        while current is not None and current["start"] < end:
            if not cursor <= current["start"] < current["end"] <= end:
                raise ValueError("Formula crosses a Live editing block")
            parts.append(encoded[cursor * 2:current["start"] * 2].decode("utf-16-le"))
            token = current["token"]
            parts.append(f"\n\n{token}\n\n" if current["display"] else token)
            cursor = current["end"]
            spans.append(current)
            current = next(formulas, None)
        parts.append(encoded[cursor * 2:end * 2].decode("utf-16-le"))
        block["presentation"] = "".join(parts)
        block["formulaSpans"] = spans
    if current is not None:
        raise ValueError("Formula outside a Live editing block")


def _image(svg, width, height, color):
    renderer = QSvgRenderer(QByteArray(svg.encode("utf-8")))
    if not renderer.isValid():
        return None
    image = QImage(max(1, round(width * 2)), max(1, round(height * 2)), QImage.Format.Format_ARGB32_Premultiplied)
    if image.isNull():
        return None
    image.fill(Qt.GlobalColor.transparent)
    painter = QPainter(image)
    try:
        renderer.render(painter)
        painter.setCompositionMode(QPainter.CompositionMode.CompositionMode_SourceIn)
        painter.fillRect(image.rect(), QColor(color))
    finally:
        painter.end()
    return image


def place_formulas(document, prepared, size, color):
    existing = {}
    images = {}
    margin = document.textWidth()
    max_width = min(1200, margin) if margin > 40 else 1200
    cursor = QTextCursor(document)
    batch = QTextCursor(document)
    batch.beginEditBlock()
    try:
        for span in prepared["spans"]:
            token = span["token"]
            name = "smd-formula:" + token
            selected = document.find(token, cursor.position())
            if selected.isNull():
                existing[name] = span
                continue
            cursor.setPosition(selected.selectionStart())
            cursor.setPosition(selected.selectionEnd(), QTextCursor.MoveMode.KeepAnchor)
            if not _set_formula(document, cursor, prepared, span, size, max_width, color, images):
                cursor.insertText(span["original"])
        if existing:
            # Zoom or theme can change without re-parsing the same Markdown.
            position = 0
            while True:
                cursor = document.find("\ufffc", position)
                if cursor.isNull():
                    break
                position = cursor.selectionEnd()
                span = existing.get(cursor.charFormat().toImageFormat().name())
                if span is not None:
                    _set_formula(document, cursor, prepared, span, size, max_width, color, images)
    finally:
        batch.endEditBlock()


def _set_formula(document, cursor, prepared, span, size, max_width, color, images):
    index = span["image"]
    item = prepared["images"][index]
    if item["width"] <= 0 or item["height"] <= 0:
        return False
    scale = min(size / 18, max_width / item["width"], 420 / item["height"])
    width, height = item["width"] * scale, item["height"] * scale
    if index not in images:
        budget = sum(existing.sizeInBytes() for existing in images.values() if existing is not None)
        images[index] = _image(item["svg"], width, height, color) if budget + width * height * 16 <= 48_000_000 else None
    image = images[index]
    if image is None:
        return False
    name = "smd-formula:" + span["token"]
    document.addResource(QTextDocument.ResourceType.ImageResource, QUrl(name), image)
    image_format = QTextImageFormat()
    image_format.setName(name)
    image_format.setWidth(width)
    image_format.setHeight(height)
    image_format.setProperty(FORMULA_TEXT, span["original"])
    cursor.insertImage(image_format)
    if span["display"]:
        block_style = QTextBlockFormat(cursor.blockFormat())
        block_style.setAlignment(Qt.AlignmentFlag.AlignHCenter)
        cursor.setBlockFormat(block_style)
    return True


def selected_formula_text(document, start, end):
    pieces = []
    found = False
    selected = QTextCursor(document)
    selected.setPosition(start)
    selected.setPosition(end, QTextCursor.MoveMode.KeepAnchor)
    text = selected.selectedText()
    utf16 = start
    for ch in text:
        if ch == "\ufffc":
            selected.setPosition(utf16)
            selected.setPosition(utf16 + 1, QTextCursor.MoveMode.KeepAnchor)
            source = selected.charFormat().property(FORMULA_TEXT)
            if isinstance(source, str):
                ch = source
                found = True
            utf16 += 1
        else:
            utf16 += 2 if ord(ch) > 0xFFFF else 1
        pieces.append("\n" if ch == "\u2029" else ch)
    return "".join(pieces) if found else None
