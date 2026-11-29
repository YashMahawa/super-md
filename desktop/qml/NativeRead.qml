import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

FocusScope {
    id: surface
    objectName: "nativeDocumentReader"
    required property string markdown
    required property string tabId
    required property var viewState
    required property real chromeInset
    property real restoredTop: 0
    property real restoredSourceOffset: 0
    property string headingToken: ""
    property bool restoring: true
    property bool editing: false
    property bool initialized: false
    property bool sourceBound: false
    property bool findVisible: false
    property bool replaceVisible: false
    property bool matchFound: false
    property bool preparing: false
    property var formulaCopy: null
    readonly property color textColor: viewState.colors.text
    readonly property bool textFocused: body.activeFocus
    readonly property real fontSize: Math.max(7, (viewState.settings.size || 18) * viewState.zoom / 100)
    readonly property real lineHeight: viewState.settings.lineHeight || 1.65
    signal documentReady(string tabId, var document, real size, real lineHeight)
    signal scrolled(string tabId, real top, int offset)
    signal sourceAttached(string tabId, var document)
    signal sourceEdited(string tabId, var document)
    signal sourceReplaceRequested(string tabId, int start, int end, string text)
    signal linkRequested(string tabId, string href)
    signal fullReaderRequested()

    function focusText() { body.forceActiveFocus() }
    function editAction(action) {
        if (action === "copy") {
            if (editing || !formulaCopy || !formulaCopy(body.textDocument, body.selectionStart, body.selectionEnd))
                body.copy()
        }
        else if (action === "select_all") { focusText(); body.selectAll() }
        else if (editing) {
            if (action === "cut") body.cut()
            if (action === "paste") body.paste()
            if (action === "undo") body.undo()
            if (action === "redo") body.redo()
        }
    }
    function savePosition() {
        scrollTimer.stop()
        if (!restoring) scrolled(tabId, viewport.contentY, editing ? body.cursorPosition : 0)
    }
    function restorePosition() {
        restoring = true
        positionTimer.restart()
    }

    function jumpTo(position) {
        const rect = body.positionToRectangle(position)
        const top = body.y + rect.y - surface.chromeInset - 16
        viewport.contentY = Math.max(0, Math.min(top, viewport.contentHeight - viewport.height))
    }

    function jumpToHeading(position) {
        positionTimer.stop()
        restoring = false
        jumpTo(position)
    }

    function showFind(replace) {
        replaceVisible = Boolean(replace) && editing
        findVisible = true
        query.forceActiveFocus()
        query.selectAll()
    }

    function hideFind() {
        if (!findVisible) return false
        findVisible = false
        query.clear()
        body.deselect()
        focusText()
        return true
    }

    function findStep(direction, restart) {
        if (!findVisible || !query.text.length) return
        const needle = query.text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
        const pattern = new RegExp(needle, "giu")
        const text = body.getText(0, body.length)
        let match
        if (direction < 0) {
            const before = body.selectionStart
            let last
            for (let hit; (hit = pattern.exec(text)); ) {
                last = hit
                if (hit.index < before) match = hit
                else if (match) break
            }
            match = match || last
        } else {
            pattern.lastIndex = restart ? 0 : body.selectionEnd
            match = pattern.exec(text)
            if (!match && !restart) match = pattern.exec(text)
        }
        matchFound = Boolean(match)
        if (match) {
            body.select(match.index, match.index + match[0].length)
            jumpTo(match.index)
        } else {
            body.deselect()
        }
    }

    function replaceMatch() {
        if (body.selectedText.toLowerCase() !== query.text.toLowerCase()) {
            findStep(1, true)
            return
        }
        const prefix = body.selectionStart
        surface.sourceReplaceRequested(surface.tabId, prefix, body.selectionEnd, replacement.text)
        body.cursorPosition = prefix + replacement.text.length
        findStep(1)
    }

    function attachSource() {
        // A TextEdit created inside a Loader briefly has width zero. Attaching
        // a long document then lays it out at one pixel before the real resize.
        if (!initialized || !editing || sourceBound || viewport.width < 80) return
        sourceAttached(tabId, body.textDocument)
        sourceBound = true
        restorePosition()
    }

    onTabIdChanged: {
        scrollTimer.stop()
        restorePosition()
        if (findVisible) hideFind()
        if (editing && initialized) {
            sourceBound = false
            attachSource()
        }
        else if (!editing) layoutTimer.restart()
    }
    onMarkdownChanged: if (!editing) layoutTimer.restart()
    onPreparingChanged: if (!editing && !preparing) layoutTimer.restart()
    onTextColorChanged: if (!editing) layoutTimer.restart()
    onHeadingTokenChanged: if (!editing && headingToken) layoutTimer.restart()
    onFontSizeChanged: if (!editing) layoutTimer.restart()
    onLineHeightChanged: if (!editing) layoutTimer.restart()
    Timer {
        id: layoutTimer
        interval: 0
        onTriggered: if (!surface.preparing) surface.documentReady(surface.tabId, body.textDocument, surface.fontSize, surface.lineHeight)
    }
    Timer { id: scrollTimer; interval: 160; onTriggered: surface.savePosition() }
    Component.onCompleted: {
        initialized = true
        if (editing) Qt.callLater(attachSource)
        else layoutTimer.restart()
        restorePosition()
    }
    Timer {
        id: positionTimer
        interval: 0
        onTriggered: {
            body.deselect()
            if (surface.editing) {
                body.cursorPosition = Math.min(surface.restoredSourceOffset, body.length)
                viewport.contentY = Math.max(0, Math.min(surface.restoredTop, viewport.contentHeight - viewport.height))
            } else if (surface.restoredSourceOffset > 0 && surface.markdown.length) {
                const position = Math.round(body.length * Math.min(1, surface.restoredSourceOffset / surface.markdown.length))
                surface.jumpTo(position)
            } else {
                viewport.contentY = Math.max(0, Math.min(surface.restoredTop, viewport.contentHeight - viewport.height))
            }
            surface.restoring = false
        }
    }

    Flickable {
        id: viewport
        anchors.fill: parent
        anchors.topMargin: surface.findVisible ? findBar.height : 0
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        flickableDirection: Flickable.VerticalFlick
        onWidthChanged: if (surface.editing && !surface.sourceBound) Qt.callLater(surface.attachSource)
        contentWidth: width
        contentHeight: body.y + body.height + height * 0.4
        onContentYChanged: if (!surface.restoring) scrollTimer.restart()
        onMovementEnded: surface.savePosition()
        ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

        TextEdit {
            id: body
            objectName: "nativeDocumentText"
            x: (viewport.width - width) / 2
            y: surface.chromeInset + 28
            width: Math.max(1, Math.min(viewport.width - 32,
                       viewport.width * (surface.viewState.settings.widthPercent || 90) / 100 - 24))
            height: implicitHeight
            text: surface.markdown
            textFormat: surface.editing ? TextEdit.PlainText : TextEdit.MarkdownText
            wrapMode: TextEdit.Wrap
            readOnly: !surface.editing || !surface.sourceBound
            selectByMouse: true
            persistentSelection: true
            color: surface.textColor
            selectionColor: surface.viewState.colors.primary
            selectedTextColor: surface.viewState.colors["on-primary"]
            onLinkActivated: href => surface.linkRequested(surface.tabId, href)
            font.family: surface.editing ? "monospace" : surface.viewState.settings.font || "Noto Sans"
            font.pixelSize: surface.fontSize
            font.weight: Font.Normal
            onTextChanged: if (surface.editing) surface.sourceEdited(surface.tabId, body.textDocument)
            onCursorRectangleChanged: {
                if (!surface.editing || surface.restoring || !activeFocus) return
                const cursorTop = y + cursorRectangle.y
                if (surface.viewState.settings.typewriterScroll) {
                    viewport.contentY = Math.max(0, Math.min(cursorTop - viewport.height * 0.45, viewport.contentHeight - viewport.height))
                } else if (cursorTop < viewport.contentY + surface.chromeInset) {
                    viewport.contentY = Math.max(0, cursorTop - surface.chromeInset)
                } else if (cursorTop + cursorRectangle.height > viewport.contentY + viewport.height - 12) {
                    viewport.contentY = Math.max(0, cursorTop + cursorRectangle.height - viewport.height + 12)
                }
                scrollTimer.restart()
            }

            Keys.onPressed: function(event) {
                if (surface.editing) return
                if (event.matches(StandardKey.Copy)) {
                    surface.editAction("copy")
                    event.accepted = true
                    return
                }
                let position
                switch (event.key) {
                case Qt.Key_PageDown: position = viewport.contentY + viewport.height * 0.88; break
                case Qt.Key_PageUp: position = viewport.contentY - viewport.height * 0.88; break
                case Qt.Key_Home: position = 0; break
                case Qt.Key_End: position = viewport.contentHeight - viewport.height; break
                default: return
                }
                if (event.modifiers & Qt.ShiftModifier) return
                viewport.contentY = Math.max(0, Math.min(position, viewport.contentHeight - viewport.height))
                event.accepted = true
            }
            TapHandler {
                acceptedButtons: Qt.RightButton
                onTapped: noteMenu.popup()
            }
            NoteContextMenu {
                id: noteMenu
                NoteMenuItem { text: "Cut"; actionVisible: surface.editing; enabled: Boolean(body.selectedText); onTriggered: body.cut() }
                NoteMenuItem { text: "Copy"; enabled: body.selectedText.length > 0; onTriggered: surface.editAction("copy") }
                NoteMenuItem { text: "Paste"; actionVisible: surface.editing; enabled: body.canPaste; onTriggered: body.paste() }
                NoteMenuItem { text: "Select all"; onTriggered: surface.editAction("select_all") }
                MenuSeparator {}
                NoteMenuItem { text: surface.editing ? "Open full editor" : "Open full reader"; onTriggered: surface.fullReaderRequested() }
            }
        }
    }

    MouseArea {
        anchors.fill: viewport
        acceptedButtons: Qt.NoButton
        onWheel: function(event) {
            event.accepted = false
            if (!event.pixelDelta.y || event.buttons || (event.modifiers & (Qt.ControlModifier | Qt.MetaModifier))) return
            const gain = (surface.viewState.settings.touchpadScrollSpeed ?? 125) / 100
            if (gain === 1) return
            const maximum = Math.max(0, viewport.contentHeight - viewport.height)
            viewport.cancelFlick()
            viewport.contentY = Math.max(0, Math.min(maximum, viewport.contentY - event.pixelDelta.y * gain))
            event.accepted = true
        }
    }

    Label {
        anchors.centerIn: parent
        visible: surface.preparing
        color: surface.viewState.colors.muted
        text: "Typesetting formulas…"
    }

    ToolBar {
        id: findBar
        objectName: "nativeFindBar"
        visible: surface.findVisible
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        padding: 8
        background: Rectangle { color: surface.viewState.colors["surface-high"] }
        contentItem: ColumnLayout {
          RowLayout {
            TextField {
                id: query
                objectName: "nativeFindQuery"
                Layout.fillWidth: true
                placeholderText: "Find in note"
                selectByMouse: true
                onTextChanged: {
                    if (text.length) surface.findStep(1, true)
                    else body.deselect()
                }
                Keys.onReturnPressed: (event) => surface.findStep(event.modifiers & Qt.ShiftModifier ? -1 : 1)
                Keys.onEscapePressed: surface.hideFind()
            }
            Label {
                visible: query.text.length > 0 && !surface.matchFound
                text: "No matches"
                color: surface.viewState.colors.muted
            }
            ActionButton { text: "Previous"; ToolTip.text: "Previous match"; enabled: surface.matchFound; onClicked: surface.findStep(-1) }
            ActionButton { text: "Next"; ToolTip.text: "Next match"; enabled: surface.matchFound; onClicked: surface.findStep(1) }
            ActionButton { glyph: "X"; ToolTip.text: "Close find"; onClicked: surface.hideFind() }
          }
          RowLayout {
            visible: surface.replaceVisible
            TextField {
                id: replacement
                objectName: "nativeFindReplacement"
                Layout.fillWidth: true
                placeholderText: "Replace with"
                onAccepted: if (surface.matchFound) surface.replaceMatch()
                Keys.onEscapePressed: surface.hideFind()
            }
            ActionButton { text: "Replace"; enabled: surface.matchFound; onClicked: surface.replaceMatch() }
          }
        }
    }
}
