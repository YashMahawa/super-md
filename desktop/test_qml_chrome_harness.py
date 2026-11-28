"""Mount the production chrome bindings without a WebEngine reader."""

from pathlib import Path
import textwrap

MAIN_QML = Path(__file__).resolve().parent / "qml" / "Main.qml"


def _extract_qml_function(qml: str, signature: str) -> str:
    start = qml.index(signature)
    brace = qml.index("{", start)
    depth = 0
    for end in range(brace, len(qml)):
        if qml[end] == "{":
            depth += 1
        elif qml[end] == "}":
            depth -= 1
            if depth == 0:
                return textwrap.dedent(qml[start : end + 1]).rstrip()
    raise AssertionError(f"Could not extract QML function: {signature}")


def build_chrome_harness(*, width: int = 1040, sidebar_width: int = 260) -> bytes:
    qml = MAIN_QML.read_text(encoding="utf-8")
    tab_strip_start = qml.index("        TabStrip {\n")
    tab_strip_end = qml.index("        Rectangle { width: parent.width; height: 1; color: viewState.colors.outline", tab_strip_start)
    tab_strip_block = textwrap.dedent(qml[tab_strip_start:tab_strip_end]).rstrip()

    sidebar_start = qml.index("        WorkspaceSidebar {")
    sidebar_end = qml.index("        Item {\n            SplitView.fillWidth: true", sidebar_start)
    sidebar_pane = textwrap.dedent(qml[sidebar_start:sidebar_end]).rstrip()
    sidebar_pane = sidebar_pane.replace(
        "WorkspaceSidebar {",
        f"WorkspaceSidebar {{\n    Layout.preferredWidth: {sidebar_width}\n    Layout.fillHeight: true",
        1,
    )

    popup_start = qml.index("    ContentsPopup {")
    popup_end = qml.index("    AppDialog {\n        id: settingsDialog", popup_start)
    popup_block = textwrap.dedent(qml[popup_start:popup_end]).rstrip()
    state_start = qml.index("    property var viewState:")
    state_end = qml.index("\n", qml.index("    property var sidebarState:", state_start))
    state_bindings = qml[state_start:state_end]

    hint_fn = _extract_qml_function(qml, "    function hintWithShortcut(label, key, fallback)")
    focus_fn = _extract_qml_function(qml, "    function nativeTextEditorFocused()")
    enabled_fn = _extract_qml_function(qml, "    function shortcutEnabled(action)")
    activate_fn = _extract_qml_function(qml, "    function activateShortcut(action)")

    harness = f"""import QtQuick
import QtQuick.Controls
import QtQuick.Controls.Material
import QtQuick.Layouts

ApplicationWindow {{
    id: window
    width: {width}
    height: 680
    visible: true
    color: viewState.colors.surface
{state_bindings}
    property var shortcutBindings: JSON.parse(studio.shortcutBindings)
    property var shortcutLabels: JSON.parse(studio.shortcutLabels)
    property var reader: null
    property bool sidebar: true
    property bool settingsOpen: false
    property bool capturingShortcut: false
    property string sidebarSection: "folder"
    property bool chromeAwake: true
    property int contextMenuCount: 0
    property int modalDialogCount: 0
    property int viewStateEvaluations: 0
    property int tabsStateEvaluations: 0
    property int activeTabEvaluations: 0
    property int sidebarStateEvaluations: 0
    property string lastClosePromptName: ""
    property int closePromptCount: 0
    onViewStateChanged: viewStateEvaluations += 1
    onTabsStateChanged: tabsStateEvaluations += 1
    onActiveTabIdChanged: activeTabEvaluations += 1
    onSidebarStateChanged: sidebarStateEvaluations += 1
    function focusReader() {{}}
    function openFind() {{}}
    function runDocumentScript() {{}}
    function runDocumentScriptWithCallback() {{}}
    function nativeReaderEditAction() {{}}
    QtObject {{ id: openDialog; function open() {{}} }}
    QtObject {{ id: windowModes; property bool fullscreen: false; function setFullscreen(v) {{ fullscreen = v }} }}
    Connections {{
        target: studio
        function onCloseRequested(name) {{
            window.lastClosePromptName = name
            window.closePromptCount += 1
        }}
    }}
{textwrap.indent(hint_fn, "    ")}
{textwrap.indent(focus_fn, "    ")}
{textwrap.indent(enabled_fn, "    ")}
{textwrap.indent(activate_fn, "    ")}
    Material.theme: viewState.dark ? Material.Dark : Material.Light
    Material.primary: viewState.colors.primary
    Material.accent: viewState.colors.primary
    Material.background: viewState.colors.surface
    Material.foreground: viewState.colors["on-surface"]

    header: Column {{
        width: parent.width
{textwrap.indent(tab_strip_block, "        ")}
        Rectangle {{ width: parent.width; height: 1; color: viewState.colors.outline; opacity: .55 }}
    }}

    RowLayout {{
        anchors.fill: parent
        spacing: 0
{textwrap.indent(sidebar_pane, "        ")}
        Item {{ Layout.fillWidth: true; Layout.fillHeight: true }}
    }}
{textwrap.indent(popup_block, "    ")}
}}
"""
    return harness.encode("utf-8")
