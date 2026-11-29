import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

FocusScope {
    id: surface
    objectName: "nativeLiveDocument"
    required property string tabId
    required property var viewState
    required property real chromeInset
    property real restoredTop: 0
    property var snapshot: null
    property int activeBlock: -1
    property int requestedCaret: 0
    property real heldHeight: 0
    property var activeText: null
    property string draft: ""
    property var lastReadText: null
    property bool restoring: true
    property bool applyingHistory: false
    property int foundBlock: -1
    readonly property bool textFocused: Boolean(activeText && activeText.activeFocus)
    signal fullReaderRequested()

    function scrollStart() { return viewport.originY - (viewport.headerItem ? viewport.headerItem.height : 0) }
    function scrollOffset() { return Math.max(0, viewport.contentY - scrollStart()) }
    function refresh() {
        if (!tabId || activeBlock >= 0) return
        const updated = studio.nativeLiveSnapshot(tabId)
        if (updated.ready) {
            if (snapshot && snapshot.source === updated.source && snapshot.error === updated.error) return
            // Preserve the viewport when recompiling the same note after an
            // edit. Fresh tabs restore their own saved position.
            const previousTop = restoring ? restoredTop : scrollOffset()
            snapshot = updated
            Qt.callLater(function() {
                if (activeBlock < 0) {
                    if (previousTop <= 0) viewport.positionViewAtBeginning()
                    else viewport.contentY = scrollStart() + Math.min(previousTop, Math.max(0, viewport.contentHeight - viewport.height))
                }
                restoring = false
            })
        }
    }
    function rawBlock(block) {
        return snapshot.source.slice(block.start, block.end)
    }
    function begin(index, block, view, x, y, height) {
        if (index === activeBlock) return
        if (activeBlock >= 0) {
            finish()
            return
        }
        if (!studio.beginNativeLiveEdit(tabId, index)) return
        const raw = rawBlock(block)
        const plain = view.getText(0, view.length)
        const at = x < 0 ? 0 : Math.max(0, view.positionAt(x, y))
        // The Qt selection is UTF-16. Prefer exact text; formatted spans can
        // hide characters, so only use a matching, unambiguous local context.
        requestedCaret = 0
        if (raw === plain) requestedCaret = at
        else {
            for (let radius = 16; radius > 0; radius /= 2) {
                const start = Math.max(0, at - radius)
                const fragment = plain.slice(start, Math.min(plain.length, at + radius))
                const found = fragment && raw.indexOf(fragment)
                if (fragment && found >= 0 && raw.indexOf(fragment, found + 1) < 0) {
                    requestedCaret = found + at - start
                    break
                }
            }
        }
        heldHeight = height
        draft = raw
        foundBlock = -1
        activeBlock = index
    }
    function finish() {
        if (activeBlock < 0) return
        activeBlock = -1
        activeText = null
        studio.endNativeLiveEdit(tabId)
        refresh()
    }
    function focusText() {
        if (activeText) activeText.forceActiveFocus()
        else viewport.forceActiveFocus()
    }
    function editAction(action) {
        if (action === "undo" || action === "redo") studio.nativeLiveHistory(action)
        const area = activeText || lastReadText
        if (!area) return
        if (action === "copy") {
            if (activeText || !studio.copyNativeReadFormulas(area.textDocument, area.selectionStart, area.selectionEnd))
                area.copy()
        }
        else if (action === "select_all") area.selectAll()
        else if (activeText && action === "cut") area.cut()
        else if (activeText && action === "paste") area.paste()
    }
    function savePosition() {
        if (!restoring) studio.saveNativeReadPosition(tabId, scrollOffset(), 0)
    }
    function jumpToHeading(position) {
        if (position >= 0 && position < viewport.count) viewport.positionViewAtIndex(position, ListView.Beginning)
    }
    function showFind(replace) {
        if (replace) {
            fullReaderRequested()
            return
        }
        searchBar.visible = true
        query.forceActiveFocus()
        query.selectAll()
    }
    function hideFind() {
        if (searchBar.visible) {
            searchBar.visible = false
            foundBlock = -1
            focusText()
            return true
        }
        if (activeBlock >= 0) {
            finish()
            focusText()
            return true
        }
        return false
    }
    function findStep(direction) {
        if (!snapshot || !query.text.trim()) return
        const needle = query.text.toLowerCase()
        const count = snapshot.blocks.length
        const start = foundBlock < 0 ? (direction > 0 ? -1 : 0) : foundBlock
        for (let i = 1; i <= count; ++i) {
            const index = (start + i * direction + count) % count
            if (rawBlock(snapshot.blocks[index]).toLowerCase().includes(needle)) {
                foundBlock = index
                viewport.positionViewAtIndex(index, ListView.Contain)
                return
            }
        }
        foundBlock = -1
    }

    onTabIdChanged: {
        activeBlock = -1
        activeText = null
        lastReadText = null
        snapshot = null
        restoring = true
        Qt.callLater(refresh)
    }
    Component.onCompleted: refresh()
    Connections {
        target: studio
        function onNativeLiveLayoutReady(id) { if (id === surface.tabId) surface.refresh() }
        function onChanged() { if (surface.activeBlock < 0) refreshTimer.restart() }
        function onNativeLiveDraftChanged(id, markdown) {
            if (id !== surface.tabId) return
            surface.draft = markdown
            if (!surface.activeText) return
            const position = surface.activeText.cursorPosition
            surface.applyingHistory = true
            surface.activeText.text = markdown
            surface.activeText.cursorPosition = Math.min(position, surface.activeText.length)
            surface.applyingHistory = false
        }
    }
    Timer { id: refreshTimer; interval: 70; onTriggered: surface.refresh() }
    Timer { id: saveTimer; interval: 180; onTriggered: surface.savePosition() }

    readonly property real fontSize: Math.max(7, (viewState.settings.size || 18) * viewState.zoom / 100)
    ListView {
        id: viewport
        anchors.fill: parent
        anchors.topMargin: searchBar.visible ? searchBar.height : 0
        model: surface.snapshot ? surface.snapshot.blocks : null
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        cacheBuffer: 360
        header: Item { height: surface.chromeInset + 28 }
        footer: Item { height: viewport.height * 0.4 }
        onContentYChanged: if (!surface.restoring) saveTimer.restart()
        ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }
        delegate: Item {
            id: row
            required property int index
            required property var modelData
            readonly property string raw: surface.rawBlock(modelData)
            readonly property bool editing: index === surface.activeBlock
            readonly property real gutter: Math.min(viewport.width - 32, viewport.width * (surface.viewState.settings.widthPercent || 90) / 100 - 24)
            width: viewport.width
            height: editing ? surface.heldHeight : Math.max(read.implicitHeight, surface.fontSize * 1.5) + surface.fontSize * 0.75

            Rectangle {
                anchors.fill: read
                visible: row.index === surface.foundBlock
                color: surface.viewState.colors["surface-high"]
                radius: 4
            }
            TextEdit {
                id: read
                objectName: "nativeLiveRenderedBlock"
                x: (row.width - width) / 2
                width: Math.max(1, row.gutter)
                height: implicitHeight
                visible: !row.editing
                text: row.modelData.presentation || row.raw || "Click to start writing"
                textFormat: TextEdit.MarkdownText
                color: row.raw ? surface.viewState.colors.text : surface.viewState.colors.muted
                font.family: surface.viewState.settings.font || "Noto Sans"
                font.pixelSize: surface.fontSize
                readOnly: true
                selectByMouse: true
                wrapMode: TextEdit.Wrap
                onActiveFocusChanged: if (activeFocus) surface.lastReadText = read
                onLinkActivated: href => studio.openNativeReaderLink(surface.tabId, href)
                onTextChanged: if (row.modelData.presentation && text.includes("SMDNativeFormula")) formulaTimer.restart()
                onFontChanged: if (row.modelData.presentation) formulaTimer.restart()
                onColorChanged: if (row.modelData.presentation) formulaTimer.restart()
                Component.onCompleted: if (row.modelData.presentation) formulaTimer.restart()
                Timer {
                    id: formulaTimer
                    interval: 0
                    onTriggered: studio.prepareNativeLiveBlock(surface.tabId, row.index, read.textDocument, surface.fontSize)
                }
                Keys.onPressed: event => {
                    if (event.matches(StandardKey.Copy)) {
                        if (!studio.copyNativeReadFormulas(textDocument, selectionStart, selectionEnd)) copy()
                        event.accepted = true
                    }
                }
                Keys.onReturnPressed: surface.begin(row.index, row.modelData, read, -1, -1, row.height)
                TapHandler {
                    onTapped: point => {
                        if (!read.linkAt(point.position.x, point.position.y) && !read.selectedText.length)
                            surface.begin(row.index, row.modelData, read, point.position.x, point.position.y, row.height)
                    }
                }
            }
            Loader {
                x: (row.width - width) / 2
                width: Math.max(1, row.gutter)
                height: row.height
                active: row.editing
                sourceComponent: ScrollView {
                    id: activeScroll
                    ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
                    TextArea {
                        id: input
                        objectName: "nativeLiveText"
                        property bool started: false
                        leftPadding: 0
                        rightPadding: 0
                        topPadding: 0
                        bottomPadding: 0
                        textFormat: TextEdit.PlainText
                        wrapMode: TextEdit.Wrap
                        selectByMouse: true
                        color: surface.viewState.colors.text
                        font.family: surface.viewState.settings.font || "Noto Sans"
                        font.pixelSize: surface.fontSize
                        background: null
                        Component.onCompleted: {
                            surface.activeText = input
                            text = surface.draft
                            cursorPosition = Math.min(surface.requestedCaret, length)
                            forceActiveFocus()
                            started = true
                        }
                        Component.onDestruction: if (surface.activeText === input) surface.activeText = null
                        onTextChanged: if (started && !surface.applyingHistory) {
                            surface.draft = text
                            studio.commitNativeLiveEdit(surface.tabId, text)
                        }
                        onActiveFocusChanged: if (started && !activeFocus) Qt.callLater(function() {
                            if (surface.activeText === input && !input.activeFocus && !searchBar.visible) surface.finish()
                        })
                        Keys.onEscapePressed: surface.hideFind()
                        Keys.onPressed: event => {
                            if (!(event.modifiers & (Qt.ControlModifier | Qt.MetaModifier))) return
                            if (event.key === Qt.Key_Z || event.key === Qt.Key_Y) {
                                event.accepted = true
                                studio.nativeLiveHistory(event.key === Qt.Key_Y || event.modifiers & Qt.ShiftModifier ? "redo" : "undo")
                            }
                        }
                    }
                }
            }
        }
    }
    ToolBar {
        id: searchBar
        visible: false
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        RowLayout {
            anchors.fill: parent
            TextField {
                id: query
                Layout.fillWidth: true
                placeholderText: "Find in note"
                onTextChanged: { surface.foundBlock = -1; surface.findStep(1) }
                onAccepted: surface.findStep(1)
                Keys.onEscapePressed: surface.hideFind()
            }
            ActionButton { text: "Previous"; onClicked: surface.findStep(-1) }
            ActionButton { text: "Next"; onClicked: surface.findStep(1) }
            ActionButton { glyph: "X"; ToolTip.text: "Close find"; onClicked: surface.hideFind() }
        }
    }
    Label {
        anchors.centerIn: parent
        visible: !surface.snapshot
        text: "Preparing note…"
    }
    ActionButton {
        anchors.centerIn: parent
        visible: Boolean(surface.snapshot && surface.snapshot.error)
        text: "Open full Live"
        onClicked: surface.fullReaderRequested()
    }
}
