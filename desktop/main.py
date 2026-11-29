"""Super MD's native Qt Quick desktop entry point (no Tauri window host)."""
import argparse
import os
import sys
import subprocess
from pathlib import Path

if __name__ == "__main__" and len(sys.argv) > 1 and sys.argv[1] == "agent":
    # Ordinary agent operations stay lightweight; explicit preview/service commands load their runtime lazily.
    from agent_cli import main as agent_main
    sys.exit(agent_main(sys.argv[2:]))

if __name__ == "__main__" and len(sys.argv) > 1 and sys.argv[1] == "--python-cell":
    # The frozen app doubles as the built-in Python for cells. Skip Qt entirely.
    from python_runtime import run_bundled_cell
    sys.exit(run_bundled_cell(sys.argv[2:]))
if __name__ == "__main__" and len(sys.argv) == 3 and sys.argv[1] == "--tls-probe":
    # A trust-store check must not start Qt or the optional scientific runtime.
    import json
    import ssl
    from network_tls import client_context
    context = client_context()
    Path(sys.argv[2]).write_text(json.dumps({
        **context.cert_store_stats(), "checkHostname": context.check_hostname,
        "verifyRequired": context.verify_mode == ssl.CERT_REQUIRED,
    }), encoding="utf-8")
    sys.exit(0)
ENGINE_COMMANDS = (
    "read", "inspect", "assets", "extract", "unpack", "pack",
    "export", "export-json", "doctor", "validate-theme", "reader-json", "formula-json",
)

if __name__ == "__main__":
    from graphics_runtime import configure, probe
    if len(sys.argv) > 1 and sys.argv[1] == "--graphics-probe":
        sys.exit(probe(Path(sys.argv[2]) if len(sys.argv) > 2 else None))
    # CLI/identity queries never need a display or a graphics probe.
    commands = {*ENGINE_COMMANDS, "--version", "--help", "-h"}
    if len(sys.argv) == 1 or sys.argv[1] not in commands:
        configure(safe="--safe-graphics" in sys.argv)
from PySide6.QtCore import QFile, QIODevice, QUrl, QTimer, QMetaObject, Q_ARG, QObject, QEvent, Signal, QPointF
from PySide6.QtGui import QGuiApplication, QIcon, QFont, QFontDatabase
from PySide6.QtWidgets import QApplication
from PySide6.QtQml import QQmlApplicationEngine
from PySide6.QtQuickControls2 import QQuickStyle
from PySide6.QtWebEngineQuick import QtWebEngineQuick
from PySide6.QtWebEngineCore import QWebEngineProfile
from studio import Session, Studio, ROOT
from external_open import ExternalOpenRouter
from agent_live import create_qt_bridge
from reader_assets import READER_SCHEME, ReaderAssetSchemeHandler, ReaderBundleSchemeHandler, SCHEME, reader_bundle_url, register_reader_schemes
from instance import InstanceBroker
from reader_gestures import ReaderGestures
import native_frame
from tab_placement import place_detached_window, place_hyprland_workspace

class StudioApplication(QApplication):
    openRequested = Signal(str)
    reopenRequested = Signal()

    def event(self, event):
        # Native macOS open events target the application. Do not install a
        # Python global event filter over Qt Quick/WebEngine's internal objects:
        # PySide's wrapper creation can itself send events and recurse.
        if event.type() == QEvent.Type.FileOpen:
            path = event.file() or (event.url().toLocalFile() if event.url().isLocalFile() else "")
            if path:
                self.openRequested.emit(path)
                return True
        elif sys.platform == "darwin" and event.type() == QEvent.Type.ApplicationActivate:
            self.reopenRequested.emit()
        return super().event(event)

def main():
    if len(sys.argv) > 1 and sys.argv[1] in ENGINE_COMMANDS:
        executable = "smd-engine.exe" if sys.platform == "win32" else "smd-engine"
        candidates = (ROOT / "desktop" / executable, ROOT / "smd-core/target/release" / executable,
                      ROOT / "smd-core/target/debug" / executable)
        engine = next((path for path in candidates if path.is_file()), None)
        if engine is None:
            print("Native PDF/portable engine is missing from this installation", file=sys.stderr)
            return 1
        return subprocess.call([str(engine), *sys.argv[1:]])
    parser = argparse.ArgumentParser(description="Super MD native Qt desktop")
    parser.add_argument("note", nargs="?")
    parser.add_argument("--background",action="store_true",help="Start the background service without showing a window")
    parser.add_argument("--agent-access",action="store_true",help="Enable private local agent access for this process")
    parser.add_argument("--test-state", action="store_true", help="Isolated preferences and recovery for UI tests")
    parser.add_argument("--quit-after", type=int, default=0, help=argparse.SUPPRESS)
    parser.add_argument("--smoke", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--visual-smoke", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--smoke-report", type=Path, help=argparse.SUPPRESS)
    parser.add_argument("--smoke-theme", type=Path, help=argparse.SUPPRESS)
    parser.add_argument("--native-reader", action="store_true", help="Enable the experimental Qt Read surface")
    parser.add_argument("--native-source", action="store_true", help="Enable experimental Qt Read and Source surfaces")
    parser.add_argument("--version", action="store_true")
    parser.add_argument("--safe-graphics", action="store_true", help="Use software graphics for Qt and the document renderer")
    args = parser.parse_args()
    args.native_reader |= args.native_source
    if args.version:
        import json
        metadata=ROOT/"desktop/build-info.json" if getattr(sys,"frozen",False) else ROOT/"package.json"
        print("Super MD " + json.loads(metadata.read_text(encoding="utf-8"))["version"] if metadata.exists() else "Super MD native development")
        return 0
    if args.visual_smoke:
        args.smoke = True
        args.test_state = True
    if args.smoke_theme and not (args.smoke and args.test_state):parser.error("Theme smoke checks require isolated test state")
    QGuiApplication.setApplicationName("super-md-qt" if args.test_state else "super-md")
    QGuiApplication.setOrganizationName("SuperMD")
    desktop_id = "dev.supermd.studio"
    if args.test_state:
        desktop_id = "dev.supermd.studio-test"
    elif args.native_reader:
        desktop_id = "dev.supermd.stitch-preview"
    QGuiApplication.setDesktopFileName(desktop_id)
    if not args.test_state and (args.background or args.agent_access):
        from PySide6.QtCore import QStandardPaths
        if __package__:
            from .core.headless_approval import HEADLESS_APPROVAL_REQUIRED_ERROR, is_headless_startup_approved
        else:
            from core.headless_approval import HEADLESS_APPROVAL_REQUIRED_ERROR, is_headless_startup_approved
        appdata_root = Path(QStandardPaths.writableLocation(QStandardPaths.StandardLocation.AppDataLocation)).resolve()
        fresh_log = os.environ.get("SUPERMD_FRESH_SERVICE_LOG") == "1"
        if not (appdata_root / "native-instance.lock").exists() and not is_headless_startup_approved(
            appdata_root, fresh_service_log=fresh_log
        ):
            os.environ.pop("SUPERMD_FRESH_SERVICE_LOG", None)
            print(HEADLESS_APPROVAL_REQUIRED_ERROR, file=sys.stderr)
            return 2
    if sys.platform.startswith("linux"):
        # Let Qt use the desktop's portal chooser (including its Wayland parent
        # handle), not a toolkit-built file/folder browser. The plugin is bundled.
        os.environ["QT_QPA_PLATFORMTHEME"] = "xdgdesktopportal"
    QQuickStyle.setStyle("Material")
    # Animated wheel scrolling, as in Chromium elsewhere, for
    # mouse wheels. Respect flags a user or packager already set.
    flags = os.environ.get("QTWEBENGINE_CHROMIUM_FLAGS", "")
    for flag in ("--enable-smooth-scrolling",):
        if flag not in flags:
            flags += " " + flag
    os.environ["QTWEBENGINE_CHROMIUM_FLAGS"] = flags.strip()
    # The reader and raster image schemes are deliberately not local-file access
    # schemes; they serve only packaged reader assets and per-note capabilities.
    register_reader_schemes()
    QtWebEngineQuick.initialize()
    app = StudioApplication(sys.argv)
    for file in (ROOT / "smd-core" / "fonts").glob("*.ttf"):
        QFontDatabase.addApplicationFont(str(file))
    app.setFont(QFont("Noto Sans",11))
    app.setWindowIcon(QIcon(str(ROOT / "public" / "brand-mark-fixed.svg")))
    global _TEARDOWN_COMPLETED
    _TEARDOWN_COMPLETED = False
    broker = None if args.test_state else InstanceBroker(app)
    if broker and not broker.claim_or_forward(
        args.note,
        defer_listen=True,
        open_existing=not (args.background and not args.note),
    ):
        return 0
    if not args.test_state and (args.background or args.agent_access):
        from PySide6.QtCore import QStandardPaths
        if __package__:
            from .core.headless_approval import HEADLESS_APPROVAL_REQUIRED_ERROR, is_headless_startup_approved
        else:
            from core.headless_approval import HEADLESS_APPROVAL_REQUIRED_ERROR, is_headless_startup_approved
        appdata_root = Path(QStandardPaths.writableLocation(QStandardPaths.StandardLocation.AppDataLocation)).resolve()
        fresh_log = os.environ.get("SUPERMD_FRESH_SERVICE_LOG") == "1"
        if not is_headless_startup_approved(appdata_root, fresh_service_log=fresh_log):
            os.environ.pop("SUPERMD_FRESH_SERVICE_LOG", None)
            if broker:
                broker.close()
            print(HEADLESS_APPROVAL_REQUIRED_ERROR, file=sys.stderr)
            return 2
    if broker:
        try:
            broker.hold_process_exit_lock()
        except BaseException:
            broker.close()
            raise
    channel = QFile(":/qtwebchannel/qwebchannel.js")
    if not channel.open(QIODevice.OpenModeFlag.ReadOnly):
        raise RuntimeError("Qt WebChannel runtime is unavailable")
    channel_script = bytes(channel.readAll()).decode()
    engines, studios = [], []
    session = Session(args.test_state)
    os.environ.pop("SUPERMD_FRESH_SERVICE_LOG", None)
    cli_started_agent_access = bool(args.agent_access and not session.settings.get("agentAccessEnabled"))
    if args.agent_access:session.settings["agentAccessEnabled"]=True
    session.agent_bridge = create_qt_bridge(session, session.data)
    app.aboutToQuit.connect(session.agent_bridge.stop)
    asset_handler = ReaderAssetSchemeHandler(session.reader_assets, app)
    bundle_handler = ReaderBundleSchemeHandler(ROOT / "dist", app)
    reader_profile_ready = {"initialized": False}
    def ensure_reader_profile():
        if reader_profile_ready["initialized"]:
            return
        profile = QWebEngineProfile.defaultProfile()
        profile.installUrlSchemeHandler(SCHEME.encode("ascii"), asset_handler)
        profile.installUrlSchemeHandler(READER_SCHEME.encode("ascii"), bundle_handler)
        reader_profile_ready["initialized"] = True
    session.ensure_reader_profile = ensure_reader_profile
    def detach_window(source_id, tab_id):
        source = session.windows.get(source_id)
        if not source or not source._can_move(): return
        try:
            placement = getattr(source, "tab_detach_placement", None)
            source.tab_detach_placement = None
            destination = create_window(detach_placement=placement, detach_mode=source.mode)
        except Exception as error:
            source.message = f"Could not create a window: {error}"
            source._emit(False)
            return
        welcome, active = destination.tabs, destination.active
        destination.tabs = []
        if source._move_tab(destination, tab_id, 0):
            show_detached_window(destination, placement)
        else:
            destination.tabs, destination.active = welcome, active
            QTimer.singleShot(0, destination.allowClose.emit)
    def show_detached_window(studio, placement):
        window = studio.host_window
        window.show()
        external_router.mark_active(studio)
        if placement and placement.workspace:
            place_hyprland_workspace(window, placement, window.property("placementTitle"))

    def create_window(note=None, *, show_window=True, detach_placement=None, detach_mode=None):
        engine = QQmlApplicationEngine()
        studio = Studio(args.test_state,session)
        studio._experimental_native_reader = args.native_reader and not args.smoke
        studio._experimental_native_source = args.native_source and not args.smoke
        studio._experimental_opening_note = bool(note and studio.experimentalNativeReader)
        if studio.experimentalNativeReader and note:
            studio.mode = "reader"
        if detach_mode is not None:
            studio.mode = detach_mode
        show_window = show_window and detach_mode is None
        if show_window and not studio.experimentalNativeReader:
            ensure_reader_profile()
        if not show_window:
            studio._defer_reader_activation = True
        if args.smoke:
            studio.settings["welcomed"] = True
            studio.mode = "reader"
            # Only the disposable smoke workspace: verify the lazy renderer
            # in the packaged Qt WebEngine, then its self-contained PDF SVG.
            smoke_note=next(tab for tab in studio.tabs if tab['id']==studio.active)
            smoke_note['content']=smoke_note['content'].replace(
                '\n',
                '\n\n```mermaid\nflowchart LR\n Read --> Understand\n```\n\n'
                '```mermaid\ngantt\n title Study plan\n dateFormat YYYY-MM-DD\n Read :a1, 2026-10-01, 2d\n Review :after a1, 2d\n```\n',
                1,
            )
            smoke_note['saved']=smoke_note['content']
            if args.smoke_theme:
                studio.settings["theme"]="light"
                studio.importCustomTheme(str(args.smoke_theme))
        studio.newWindowRequested.connect(create_window)
        studio.detachedWindowRequested.connect(detach_window)
        engine.rootContext().setContextProperty("studio", studio)
        engine.rootContext().setContextProperty("readerUrl", reader_bundle_url())
        engine.rootContext().setContextProperty("channelScript", channel_script)
        engine.rootContext().setContextProperty("brandUrl", QUrl.fromLocalFile(str(ROOT / "public" / "brand-mark-fixed.svg")))
        engine.load(QUrl.fromLocalFile(str(ROOT / "desktop" / "qml" / "Main.qml")))
        if not engine.rootObjects():
            studio.stop()
            studio.pool.shutdown(wait=False, cancel_futures=True)
            studio._search_pool.shutdown(wait=False, cancel_futures=True)
            engine.deleteLater()
            raise RuntimeError("Native QML window could not be loaded")
        # The user's laptop screen is preferred without changing active desktop focus.
        window = engine.rootObjects()[0]
        studio.host_window = window
        def attach_reader_gestures(reader):
            previous = getattr(studio, "reader_gestures", None)
            if previous is not None:
                window.removeEventFilter(previous)
                previous.deleteLater()
                studio.reader_gestures = None
            if reader is not None:
                # Filter this window only, never the application's global QObject
                # stream (PySide wrapper creation can recursively generate events).
                studio.reader_gestures = ReaderGestures(window, reader, studio.readerCall.emit)
        window.readerViewChanged.connect(attach_reader_gestures)
        attach_reader_gestures(window.findChild(QObject, "documentReader"))
        window.visibleChanged.connect(
            lambda: QTimer.singleShot(
                0,
                lambda: session.background.handle_window_visibility(studio, engines=engines, studios=studios, engine=engine)
                if getattr(session, "background", None) is not None
                else None,
            )
        )
        remembered = session.settings.get("window") or {}
        if not args.smoke and isinstance(remembered, dict):
            try:
                window.setWidth(max(760, int(remembered.get("width", window.width()))))
                window.setHeight(max(520, int(remembered.get("height", window.height()))))
            except (TypeError, ValueError):
                remembered = {}
            screen = window.screen() or app.primaryScreen()
            if screen is not None:
                available = screen.availableGeometry()
                if available.width() > 0 and available.height() > 0:
                    window.setWidth(min(window.width(), available.width()))
                    window.setHeight(min(window.height(), available.height()))
        laptop = next((s for s in app.screens() if s.name().startswith(("eDP", "LVDS"))), None)
        if detach_mode is not None:
            if detach_placement is not None:
                place_detached_window(window, detach_placement)
                if detach_placement.workspace:
                    import uuid
                    window.setProperty("placementTitle", f"Super MD · {uuid.uuid4().hex}")
        elif laptop:
            window.setScreen(laptop)
            rect = laptop.availableGeometry()
            window.setPosition(rect.x() + max(0,(rect.width()-window.width())//2), rect.y()+max(0,(rect.height()-window.height())//2))
        if show_window:
            if not args.smoke and isinstance(remembered, dict) and remembered.get("maximized"):
                window.showMaximized()
            else:
                window.show()
        frame_state = {}
        def sync_frame(*_):
            key = (int(window.winId()), studio._dark(), tuple(sorted(studio._colors().items())))
            if frame_state.get("key") != key:
                frame_state["key"] = key
                native_frame.apply(window, key[1], studio._colors())
        if sys.platform == "win32":
            studio.changed.connect(sync_frame)
            window.visibilityChanged.connect(lambda *_: QTimer.singleShot(0, sync_frame))
            sync_frame()
        engines.append(engine)
        studios.append(studio)
        external_router.register_window(studio, activated=show_window)
        if args.smoke:
            import time
            smoke_deadline = time.monotonic() + 30
            visual_steps = []
            visual_started = False
            def at(milliseconds, action):
                visual_steps.append((milliseconds, action))
            def start_visual():
                nonlocal visual_started
                if visual_started:return
                visual_started=True
                def advance(previous=10000):
                    if not visual_steps:return
                    when, action=visual_steps.pop(0)
                    def step():
                        action()
                        advance(when)
                    # A busy renderer must not execute open/capture/close
                    # timers as one overdue batch. Every phase gets its own
                    # settling interval after the preceding action completes.
                    QTimer.singleShot(max(0,when-previous),step)
                advance()
            def verify():
                script = "window.SuperMD?.post('smoke','export_failed',JSON.stringify({error:'SMOKE:'+JSON.stringify({headings:document.querySelectorAll('h1').length,math:document.querySelectorAll('.katex').length,charts:document.querySelectorAll('.interactive-chart svg').length,surfaces:document.querySelectorAll('.surface-chart').length,answers:document.querySelectorAll('details.callout').length,pele:Array.from(document.querySelectorAll('.mermaid img')).filter(i=>i.complete&&i.naturalWidth>0&&decodeURIComponent(i.src).includes('data-diagram-engine=\\\"pele\\\"')).length,mermaid:Array.from(document.querySelectorAll('.mermaid img')).filter(i=>i.complete&&i.naturalWidth>0&&decodeURIComponent(i.src).includes('data-diagram-engine=\\\"mermaid\\\"')).length,themePattern:getComputedStyle(document.querySelector('.android-reading')).backgroundImage.includes('radial-gradient'),themeArt:getComputedStyle(document.querySelector('.android-reading')).backgroundImage.includes('data:image/svg+xml'),themeWeight:document.documentElement.style.getPropertyValue('--custom-heading-weight'),zoom:getComputedStyle(document.documentElement).getPropertyValue('--workspace-scale')})}))"
                QMetaObject.invokeMethod(window,"runDocumentScript",Q_ARG("QVariant",script))
            def result():
                if studio.message.startswith("SMOKE:"):
                    reader = window.findChild(QObject, "documentReader")
                    print(studio.message,flush=True)
                    window.grabWindow().save("/tmp/supermd-qt-smoke.png")
                    valid = all(value in studio.message for value in ('"headings":1','"math":1','"charts":1','"surfaces":0','"answers":1','"pele":1','"mermaid":1'))
                    if args.smoke_theme:valid=valid and studio.customThemeActive and '"themePattern":true' in studio.message and '"themeWeight":"800"' in studio.message
                    zoom = window.findChild(QObject,"zoomPercentage")
                    valid = valid and zoom is not None and zoom.property("height") == 36
                    fullscreen = window.findChild(QObject,"fullscreenButton")
                    valid = valid and fullscreen is not None and fullscreen.property("text") == "" and fullscreen.property("availableHeight") >= 24
                    loading = window.findChild(QObject, "readerLoadingOverlay")
                    # A painted placeholder/spinner is not a painted document.
                    valid = valid and loading is not None and not loading.property("visible")
                    if fullscreen:
                        print(f"FULLSCREEN ICON: availableHeight={fullscreen.property('availableHeight')} padding={fullscreen.property('topPadding')}/{fullscreen.property('bottomPadding')}",flush=True)
                    # DOM readiness alone is not proof of working graphics. A
                    # software fallback must paint the WebEngine reader too.
                    image = window.grabWindow()
                    colors = set()
                    if reader is not None and not image.isNull():
                        point = reader.mapToScene(QPointF(0, 0))
                        ratio = image.width() / max(1, window.width())
                        left, top = int(point.x()*ratio), int(point.y()*ratio)
                        right = min(image.width(), int((point.x()+reader.property('width'))*ratio))
                        bottom = min(image.height(), int((point.y()+reader.property('height'))*ratio))
                        for y in range(max(0,top)+12,bottom-12,5):
                            for x in range(max(0,left)+12,right-12,5):
                                colors.add(image.pixelColor(x,y).rgb())
                    valid = valid and len(colors) > 20
                    print(f"READER PIXELS: {len(colors)} distinct colors",flush=True)
                    if valid and args.smoke_report:
                        import json
                        args.smoke_report.write_text(json.dumps({"ok":True,"readerColors":len(colors),
                            "software":os.environ.get('QT_QUICK_BACKEND')=='software',
                            "content":studio.message,"theme":studio.customThemeName if studio.customThemeActive else None}),encoding='utf-8')
                    if not valid and time.monotonic() < smoke_deadline:
                        QTimer.singleShot(300, poll_smoke)
                        return
                    if not valid or not args.visual_smoke:
                        app.exit(0 if valid else 2)
                    elif args.visual_smoke:
                        start_visual()
                else:
                    if time.monotonic() < smoke_deadline:
                        QTimer.singleShot(300, poll_smoke)
                        return
                    print(f"SMOKE FAILED: reader ready={studio.ready}",flush=True)
                    app.exit(2)
            def poll_smoke():
                # Slow, cold-started mounted installers must present real
                # document pixels, not merely beat a fixed ten-second timer.
                if studio.ready and (not args.smoke_theme or studio.customThemeActive):
                    verify()
                    QTimer.singleShot(300, result)
                elif time.monotonic() >= smoke_deadline:
                    result()
                else:
                    QTimer.singleShot(200, poll_smoke)
            QTimer.singleShot(200,poll_smoke)
            if args.visual_smoke:
                # Exercise presented Qt pixels, not just generated tokens or QML parsing.
                def capture(name):
                    if not window.grabWindow().save(f"/tmp/supermd-qt-{name}.png"):
                        app.exit(2)
                at(10500,lambda:studio.setting("theme",'"light"'))
                at(12000,lambda:capture("light"))
                at(12500,lambda:window.setProperty("settingsOpen",True))
                at(14000,lambda:capture("light-settings"))
                def dropdown():
                    page = window.findChild(QObject,"settingsPage")
                    if page is not None:
                        page.setProperty("section", "reading")
                    choice = window.findChild(QObject,"readingFontChoice")
                    if choice is None:
                        app.exit(2)
                    else:
                        scroll = window.findChild(QObject,"settingsScroll")
                        viewport = scroll.property("contentItem")
                        top = choice.mapToItem(viewport,QPointF()).y() + viewport.property("contentY")
                        viewport.setProperty("contentY",max(0,min(top - viewport.property("height")/2,
                            viewport.property("contentHeight") - viewport.property("height"))))
                        def reveal():
                            if not QMetaObject.invokeMethod(choice,"revealChoices"):
                                app.exit(2)
                        QTimer.singleShot(50,reveal)
                at(14500,dropdown)
                def capture_dropdown():
                    popup = window.findChild(QObject,"readingFontChoicePopup")
                    scroll = window.findChild(QObject,"settingsScroll")
                    choice = window.findChild(QObject,"readingFontChoice")
                    capture("font-dropdown")
                    if popup is None or not popup.property("visible"):
                        print("DROPDOWN SMOKE FAILED: menu is not visible",flush=True)
                        app.exit(2)
                        return
                    overlay = popup.property("parent")
                    if popup.property("y") < 16 or popup.property("y") + popup.property("height") > overlay.property("height") - 16:
                        print("DROPDOWN SMOKE FAILED: menu extends outside the window",flush=True)
                        app.exit(2)
                        return
                    if scroll.property("width") - choice.property("width") < 24:
                        print("SCROLL GUTTER SMOKE FAILED: settings controls overlap the scrollbar",flush=True)
                        app.exit(2)
                        return
                    print(f"DROPDOWN SMOKE: y={popup.property('y')} height={popup.property('height')}",flush=True)
                    query = popup.findChild(QObject,"fontSearch")
                    results = popup.findChild(QObject,"fontResults")
                    if query is None or results is None:
                        print("FONT SEARCH SMOKE FAILED: missing search controls",flush=True);app.exit(2);return
                    query.setProperty("text","JetBrains")
                    def verify_search():
                        model = results.property("model")
                        names = model.toVariant() if hasattr(model,"toVariant") else model
                        if not names or any("jetbrains" not in str(name).lower() for name in names) or choice.property("value") != "Manrope":
                            print(f"FONT SEARCH SMOKE FAILED: results={names}, value={choice.property('value')}",flush=True);app.exit(2);return
                        print(f"FONT SEARCH SMOKE PASSED: {len(names)} filtered families, unchanged selection",flush=True)
                        capture("font-search")
                    QTimer.singleShot(100,verify_search)
                at(15500,capture_dropdown)
                at(16000,lambda:studio.setting("theme",'"dark"'))
                at(17000,lambda:capture("dark-settings"))
                def narrow():
                    changed = window.setProperty("settingsOpen",False)
                    window.setWidth(800)
                    studio.setting("theme",'"black"')
                    print(f"NARROW SMOKE: settingsChanged={changed} settingsOpen={window.property('settingsOpen')} theme={studio.settings['theme']}",flush=True)
                at(17500,narrow)
                at(19000,lambda:capture("black-narrow"))
                def verify_nested_popup_closed():
                    popup=window.findChild(QObject,"readingFontChoicePopup")
                    if popup is not None and popup.property("visible"):
                        print("FONT POPUP SMOKE FAILED: picker outlived Settings",flush=True);app.exit(2)
                at(19500,verify_nested_popup_closed)
                def matplotlib_view():
                    window.setWidth(1320)
                    studio.setting("theme",'"system"')
                    QTimer.singleShot(500,lambda:QMetaObject.invokeMethod(window,"runDocumentScript",Q_ARG("QVariant","document.querySelector('.python-cell')?.scrollIntoView({block:'center',behavior:'instant'})")))
                at(20000,matplotlib_view)
                at(21500,lambda:capture("matplotlib-code"))
                report = studio.data/"native-render.pdf"
                at(22000,lambda:studio.exportTo(str(report),"pdf"))
                at(24000,lambda:studio.setMode("editor"))
                def source_capture():
                    dialog = window.findChild(QObject,"settingsDialog")
                    capture("source")
                    if window.property("settingsOpen") or dialog.property("visible"):
                        print(f"SOURCE SMOKE FAILED: settingsOpen={window.property('settingsOpen')} dialogVisible={dialog.property('visible')} theme={studio.settings['theme']}",flush=True)
                        app.exit(2)
                at(25500,source_capture)
                at(26000,lambda:QMetaObject.invokeMethod(window,"showExport",Q_ARG("QVariant",False)))
                def export_capture(name):
                    capture(name)
                    panel = window.findChild(QObject,"exportPdfControls")
                    numbers = panel.findChild(QObject,"pdfPageNumbers") if panel else None
                    if panel is None or not panel.property("visible") or panel.property("width") < 200 or numbers is None or not numbers.property("visible"):
                        print(f"PDF OPTIONS SMOKE FAILED: panel={panel} numbers={numbers}",flush=True)
                        app.exit(2)
                at(27500,lambda:export_capture("export-options"))
                at(28000,lambda:QMetaObject.invokeMethod(window,"hideExport"))
                at(29000,lambda:QMetaObject.invokeMethod(window,"showExport",Q_ARG("QVariant",True)))
                at(30500,lambda:export_capture("share-options"))
                def pdf_result():
                    if studio.message == "Exported native-render.pdf" and report.exists() and report.stat().st_size>10000:
                        print(f"PDF SMOKE PASSED: {report}",flush=True)
                        QMetaObject.invokeMethod(window,"hideExport")
                        studio.setMode("reader")
                        window.showFullScreen()
                        geometry = {}
                        def fullscreen_shown():
                            reader = window.findChild(QObject, "documentReader")
                            window.setProperty("chromeAwake",True)
                            if reader is not None: geometry.update(width=reader.property("width"),height=reader.property("height"))
                            # Announce navigation intent so a pending mode-position
                            # restore cannot undo this deliberate test scroll.
                            script="window.supermdNativeWheel?.(0,0,{x:400,y:300},false);document.querySelector('.android-reading').scrollTop=0;requestAnimationFrame(()=>window.SuperMD.post('chrome-smoke','export_failed',JSON.stringify({error:'CHROME:'+JSON.stringify({inset:parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--native-chrome-inset')),title:document.querySelector('h1').getBoundingClientRect().top})})))"
                            QMetaObject.invokeMethod(window,"runDocumentScript",Q_ARG("QVariant",script))
                            # Move only the isolated test window's synthetic
                            # pointer away from the toolbar, not the user's cursor.
                            from PySide6.QtCore import QPoint
                            from PySide6.QtTest import QTest
                            QTest.mouseMove(window,QPoint(window.width()//2,window.height()//2))
                        def fullscreen_hidden():
                            reader = window.findChild(QObject, "documentReader")
                            toolbar=window.findChild(QObject,"studyToolbar")
                            capture("fullscreen-hidden")
                            stable=reader is not None and reader.property("width")==geometry.get("width") and reader.property("height")==geometry.get("height")
                            import json
                            clearance=json.loads(studio.message.removeprefix("CHROME:")) if studio.message.startswith("CHROME:") else {}
                            if toolbar is None or toolbar.property("height")!=56 or toolbar.property("shown") or not stable or clearance.get("inset")!=56 or clearance.get("title",0)<56:
                                print(f"FULLSCREEN OVERLAY SMOKE FAILED: stable={stable} height={toolbar.property('height') if toolbar else None} shown={toolbar.property('shown') if toolbar else None} clearance={clearance}",flush=True);app.exit(2);return
                            print("FULLSCREEN OVERLAY SMOKE PASSED: compact bar hides without resizing the reader",flush=True)
                            original=studio._current()['content']
                            studio.openThemeGuide()
                            script="""(()=>{let tries=0;const check=()=>{const guide=document.querySelector('.theme-guide-dialog');const copy=guide&&[...guide.querySelectorAll('button')].find(b=>b.textContent==='Copy guide');if(!copy||copy.disabled){if(++tries<40)setTimeout(check,150);return;}copy.click();};check();})()"""
                            QMetaObject.invokeMethod(window,"runDocumentScript",Q_ARG("QVariant",script))
                            def verify_guide(attempt=0):
                                copied=QGuiApplication.clipboard().text()
                                if copied.startswith('# Custom themes') and 'pythonSourceMaxHeight' in copied:
                                    capture('theme-guide')
                                    QMetaObject.invokeMethod(window,"runDocumentScript",Q_ARG("QVariant","window.supermdDismiss?.()"))
                                    if studio._current()['content']!=original:
                                        print('THEME GUIDE SMOKE FAILED: changed note',flush=True);app.exit(2);return
                                    print('THEME GUIDE SMOKE PASSED: offline rendering and native clipboard',flush=True);app.exit(0)
                                elif attempt<40:QTimer.singleShot(200,lambda:verify_guide(attempt+1))
                                else:
                                    capture('theme-guide-failed')
                                    QMetaObject.invokeMethod(window,"runDocumentScript",Q_ARG("QVariant","window.SuperMD.post('guide-failed','export_failed',JSON.stringify({error:'GUIDE:'+JSON.stringify({api:typeof window.supermdThemeGuide,dialog:document.querySelector('.theme-guide-dialog')?.textContent.slice(0,500)})}))"))
                                    def failed():
                                        print(f'THEME GUIDE SMOKE FAILED: {studio.message}; clipboard={copied[:80]!r}',flush=True);app.exit(2)
                                    QTimer.singleShot(150,failed)
                            QTimer.singleShot(200,verify_guide)
                        QTimer.singleShot(600,fullscreen_shown)
                        QTimer.singleShot(1000,lambda:capture("fullscreen-bar"))
                        QTimer.singleShot(1300,lambda:studio.chromeRequested.emit("hide"))
                        QTimer.singleShot(1800,fullscreen_hidden)
                    else:
                        print(f"PDF SMOKE FAILED: {studio.message}",flush=True)
                        app.exit(2)
                at(32000,pdf_result)
        if note:
            studio.openPath(str(note))
        return studio
    external_router = ExternalOpenRouter(studios, lambda note=None: create_window(note), app=app)
    app.aboutToQuit.connect(lambda:setattr(session,"quitting",True))
    def open_from_service(note=None):
        if note:
            external_router.open_requested(note)
            return
        hidden=next((studio for studio in studios if not studio.retired and getattr(studio,"host_window",None) is not None and not studio.host_window.isVisible()),None)
        if hidden is not None:
            ensure_reader_profile()
            hidden._defer_reader_activation = False
            remembered = session.settings.get("window") or {}
            if isinstance(remembered, dict) and remembered.get("maximized"):
                hidden.host_window.showMaximized()
            else:
                hidden.host_window.show()
            hidden.host_window.raise_();hidden.host_window.requestActivate()
            if note:hidden.openPath(str(note))
            return
        create_window(note)
    from background_service import BackgroundService
    try:
        session.background=BackgroundService(app,session,ROOT,open_from_service,force=args.background)
        session.background._cli_started_agent_access = cli_started_agent_access
        create_window(args.note,show_window=not args.background)
        if not args.note and not args.smoke and session.settings.get("startup") == "restore":
            while session.has_pending_startup_windows():
                create_window(None, show_window=not args.background)
        if session.settings.get("agentAccessEnabled"):
            try:
                session.agent_bridge.start()
            except Exception as error:
                if args.background and args.agent_access:
                    raise
                session.settings["agentAccessEnabled"] = False
                for studio in studios:
                    studio._agent_error = f"Could not enable live agent access ({type(error).__name__})."
                    studio._emit(False)
        if broker:
            app.aboutToQuit.connect(broker.stop_accepting)
            broker.requested.connect(lambda note: open_from_service(note or None))
            broker.set_service_handler(session.background.handle_service_request)
            broker.start_listening()
    except BaseException:
        if broker:
            broker.close()
        raise
    app.openRequested.connect(open_from_service)
    app.reopenRequested.connect(
        lambda: open_from_service(None)
        if getattr(session, "background", None) is not None and session.background.enabled and not session.background.forced and not session.background.quitting and not session.quitting and not session.background.visible_windows()
        else None
    )
    if args.quit_after:
        QTimer.singleShot(args.quit_after, app.quit)
    status = app.exec()
    _run_teardown(
        app,
        session,
        studios,
        engines,
        asset_handler,
        broker,
        bundle_handler=bundle_handler,
        reader_profile_initialized=reader_profile_ready["initialized"],
    )
    return status


_TEARDOWN_COMPLETED = False
_DARWIN_EXIT_ANCHOR = []


def _exit_process(status: int) -> None:
    sys.stdout.flush()
    sys.stderr.flush()
    if sys.platform == "darwin" and _TEARDOWN_COMPLETED:
        os._exit(int(status))
    else:
        sys.exit(status)


def _run_teardown(app, session, studios, engines, asset_handler, broker, *, bundle_handler=None, reader_profile_initialized=False):
    global _TEARDOWN_COMPLETED
    session.agent_bridge.stop()
    for studio in list(studios):
        studio.stop()
        studio.pool.shutdown(wait=False, cancel_futures=True)
        studio._search_pool.shutdown(wait=False, cancel_futures=True)
    # Don't cancel a user's pending save or final recovery write.
    session.writes.shutdown(wait=True)
    if getattr(session, "background", None) is not None:
        session.background._clear_quit_handlers()
        session.background.open_window = None
        if session.background.tray is not None:
            session.background.tray.hide()
    if sys.platform == "darwin":
        # On macOS, destroying QQuickWebEngineView / WebEngineContext during
        # rapid headless start->stop transitions can block indefinitely waiting
        # on a mid-spawn QtWebEngineProcess Mach port. Flush all Python/disk
        # state and release the broker lock first, keep Qt/WebEngine wrappers
        # anchored against GC, and let _exit_process terminate via os._exit
        # (which atomically releases native-instance.lifecycle in the kernel).
        if broker:
            broker.close()
            broker.set_service_handler(None)
        _DARWIN_EXIT_ANCHOR[:] = [app, session, list(studios), list(engines), asset_handler, bundle_handler, broker]
        _TEARDOWN_COMPLETED = True
        return
    for engine in list(engines):
        for root_obj in engine.rootObjects():
            try:
                root_obj.setProperty("intentionalShutdown", True)
                root_obj.setProperty("closingAllowed", True)
                root_obj.close()
            except RuntimeError:
                pass
        engine.deleteLater()
    engines.clear()
    app.sendPostedEvents(None, QEvent.Type.DeferredDelete)
    if reader_profile_initialized:
        try:
            QWebEngineProfile.defaultProfile().removeUrlSchemeHandler(asset_handler)
            if bundle_handler is not None:
                QWebEngineProfile.defaultProfile().removeUrlSchemeHandler(bundle_handler)
        except RuntimeError:
            pass
    asset_handler.deleteLater()
    if bundle_handler is not None:
        bundle_handler.deleteLater()
    for studio in list(studios):
        studio.host_window = None
    studios.clear()
    if getattr(session, "background", None) is not None:
        session.background.deleteLater()
        session.background = None
    if broker:
        broker.close()
        broker.set_service_handler(None)
        broker.deleteLater()
    for sig_name in ("aboutToQuit", "openRequested", "reopenRequested"):
        sig = getattr(app, sig_name, None)
        if sig is not None:
            try:
                sig.disconnect()
            except (RuntimeError, TypeError):
                pass
    app.sendPostedEvents(None, QEvent.Type.DeferredDelete)
    _TEARDOWN_COMPLETED = True


if __name__ == "__main__":
    _exit_process(main())
