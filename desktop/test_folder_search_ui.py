"""Check the real FolderSidebar empty state as workspaces change."""
import os
import time
import unittest
from pathlib import Path

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
os.environ.setdefault("QT_QUICK_BACKEND", "software")
from PySide6.QtCore import QEvent, QObject, QUrl
from PySide6.QtGui import QGuiApplication
from PySide6.QtQml import QQmlComponent, QQmlEngine
from PySide6.QtQuickControls2 import QQuickStyle
from PySide6.QtTest import QTest
from studio import Session
from test_qml_chrome_harness import build_chrome_harness
from test_studio import QuietStudio


class FolderSearchUiTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if QGuiApplication.instance() is None:
            QQuickStyle.setStyle("Material")
        cls.app = QGuiApplication.instance() or QGuiApplication(["Folder search UI tests"])

    def setUp(self):
        self.session = Session(True)
        self.session.settings.update(theme="dark", accent="blue", motion=False, welcomed=True)
        self.studio = QuietStudio(True, self.session)
        self.workspace = self.studio.data / "StudyVault"
        (self.workspace / "Courses" / "Linear Algebra").mkdir(parents=True)
        (self.workspace / "Courses" / "Linear Algebra" / "1.2 Eigenvalues.md").write_text("# Eigenvalues")
        (self.workspace / "Courses" / "Calculus").mkdir(parents=True)
        (self.workspace / "Courses" / "Calculus" / "Limits.txt").write_text("Limits")
        (self.workspace / "Archive").mkdir(parents=True)
        (self.workspace / "Overview.md").write_text("# Overview")

        self.engine = QQmlEngine()
        self.engine.rootContext().setContextProperty("studio", self.studio)
        self.component = QQmlComponent(self.engine)
        self.component.setData(build_chrome_harness(width=960, sidebar_width=300), QUrl.fromLocalFile(str(Path(__file__).parent / "qml/folder-search-test.qml")))
        self.assertFalse(self.component.isError(), str(self.component.errors()))
        self.window = self.component.create()
        self.assertIsNotNone(self.window, str(self.component.errors()))
        QTest.qWait(50)

    def tearDown(self):
        self.window.close()
        self.window.deleteLater()
        self.app.sendPostedEvents(None, QEvent.Type.DeferredDelete)
        self.engine.deleteLater()
        self.app.sendPostedEvents(None, QEvent.Type.DeferredDelete)
        self.studio.stop()
        self.studio.pool.shutdown(wait=True)
        self.studio._search_pool.shutdown(wait=True, cancel_futures=True)
        self.session.writes.shutdown(wait=True)

    def items(self, item=None):
        item = item or self.window.contentItem()
        yield item
        for child in item.childItems():
            yield from self.items(child)

    def named(self, name):
        found = self.window.findChild(QObject, name)
        if found is not None:
            return found
        for item in self.items():
            if item.objectName() == name:
                return item
            found = item.findChild(QObject, name)
            if found is not None:
                return found
        return None

    def wait_until(self, predicate, timeout=3.0):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            self.app.processEvents()
            if predicate():
                return
            QTest.qWait(15)
        self.app.processEvents()
        self.assertTrue(predicate())

    def test_qml_sidebar_empty_state_tracks_folder_switch_and_close(self):
        self.studio.openFolder(str(self.workspace))
        self.wait_until(lambda: len(self.studio.files) == 2)
        # Empty Archive is hidden by default when hideNonNoteFolders is enabled.
        self.assertEqual([f["name"] for f in self.studio.files], ["Courses", "Overview.md"])

        # Toggling hideNonNoteFolders off shows Archive; toggling back on hides it again.
        self.studio.setting("hideNonNoteFolders", "false")
        self.wait_until(lambda: [f["name"] for f in self.studio.files] == ["Archive", "Courses", "Overview.md"])
        self.studio.setting("hideNonNoteFolders", "true")
        self.wait_until(lambda: [f["name"] for f in self.studio.files] == ["Courses", "Overview.md"])

        empty_state = self.named("folderEmptyState")
        self.assertFalse(empty_state.property("visible"))

        other = self.studio.data / "SecondVault"
        other.mkdir()
        self.studio.openFolder(str(other))
        self.wait_until(lambda: empty_state.property("visible"))
        self.assertEqual(empty_state.property("text"), "No notes in this folder")

        self.studio.openFolder(str(self.workspace))
        self.wait_until(lambda: not empty_state.property("visible") and len(self.studio.files) == 2)
        self.studio.closeFolder()
        self.wait_until(lambda: not empty_state.property("visible") and not self.studio.files)


if __name__ == "__main__":
    unittest.main()
