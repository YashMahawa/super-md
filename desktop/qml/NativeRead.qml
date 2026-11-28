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
    property bool restoring: true
    property bool findVisible: false
    property bool matchFound: false
    readonly property real fontSize: Math.max(7, (viewState.settings.size || 18) * viewState.zoom / 100)
    readonly property real lineHeight: viewState.settings.lineHeight || 1.65
    signal documentReady(string tabId, var document, real size, real lineHeight)
    signal scrolled(string tabId, real top)
    signal fullReaderRequested()

    function focusText() { body.forceActiveFocus() }
    function editAction(action) {
        if (action === "copy") body.copy()
        else if (action === "select_all") { focusText(); body.selectAll() }
    }
    function savePosition() {
        scrollTimer.stop()
        if (!restoring) scrolled(tabId, viewport.contentY)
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

    function showFind() {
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

    onTabIdChanged: {
        scrollTimer.stop()
        restorePosition()
        if (findVisible) hideFind()
        layoutTimer.restart()
    }
    onMarkdownChanged: layoutTimer.restart()
    onFontSizeChanged: layoutTimer.restart()
    onLineHeightChanged: layoutTimer.restart()
    Timer {
        id: layoutTimer
        interval: 0
        onTriggered: surface.documentReady(surface.tabId, body.textDocument, surface.fontSize, surface.lineHeight)
    }
    Timer { id: scrollTimer; interval: 160; onTriggered: surface.savePosition() }
    Component.onCompleted: {
        layoutTimer.restart()
        restorePosition()
    }
    Timer {
        id: positionTimer
        interval: 0
        onTriggered: {
            body.deselect()
            if (surface.restoredSourceOffset > 0 && surface.markdown.length) {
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
            textFormat: TextEdit.MarkdownText
            wrapMode: TextEdit.Wrap
            readOnly: true
            selectByMouse: true
            persistentSelection: true
            color: surface.viewState.colors.text
            selectionColor: surface.viewState.colors.primary
            selectedTextColor: surface.viewState.colors["on-primary"]
            font.family: surface.viewState.settings.font || "Noto Sans"
            font.pixelSize: surface.fontSize
            font.weight: Font.Normal

            Keys.onPressed: function(event) {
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
                NoteMenuItem { text: "Copy"; enabled: body.selectedText.length > 0; onTriggered: body.copy() }
                NoteMenuItem { text: "Select all"; onTriggered: surface.editAction("select_all") }
                MenuSeparator {}
                NoteMenuItem { text: "Open full reader"; onTriggered: surface.fullReaderRequested() }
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

    ToolBar {
        id: findBar
        objectName: "nativeFindBar"
        visible: surface.findVisible
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        padding: 8
        background: Rectangle { color: surface.viewState.colors["surface-high"] }
        contentItem: RowLayout {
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
    }
}
