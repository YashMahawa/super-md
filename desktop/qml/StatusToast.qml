import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Rectangle {
    id: banner
    objectName: "statusToast"
    property bool busy: false
    property bool exporting: false
    property string message: ""
    property int messageRevision: 0
    property real maxWidth: 560
    property int dismissInterval: 4800
    property var colors: studio.palette
    property bool motion: studio.motionEnabled
    property bool showingMessage: false
    property int seenRevision: 0
    property bool initialized: false
    readonly property bool working: exporting || busy
    readonly property bool shown: working || (showingMessage && message.length > 0)
    readonly property string displayText: exporting ? "Typesetting PDF…" : busy ? "Preparing document…" : message
    signal cancelRequested()

    implicitWidth: Math.min(maxWidth, Math.max(204, contentRow.implicitWidth + 28))
    implicitHeight: Math.max(60, contentRow.implicitHeight + 16)
    width: implicitWidth
    height: implicitHeight
    radius: 22
    color: colors["surface-high"]
    border.width: 1
    border.color: colors.outline
    antialiasing: true
    visible: shown || opacity > 0
    opacity: shown ? 1 : 0
    scale: shown ? 1 : 0.96
    transformOrigin: Item.Bottom
    Behavior on opacity { enabled: banner.motion; NumberAnimation { duration: 150 } }
    Behavior on scale { enabled: banner.motion; NumberAnimation { duration: 190; easing.type: Easing.OutCubic } }

    Accessible.role: Accessible.StatusBar
    Accessible.name: banner.displayText

    function sync() {
        if (!initialized) return
        if (!message.length) {
            showingMessage = false
            dismissTimer.stop()
            return
        }
        if (messageRevision !== seenRevision) {
            seenRevision = messageRevision
            showingMessage = true
            if (!working) dismissTimer.restart()
        }
    }

    Component.onCompleted: {
        seenRevision = messageRevision
        initialized = true
    }
    onMessageChanged: Qt.callLater(sync)
    onMessageRevisionChanged: Qt.callLater(sync)
    onWorkingChanged: {
        if (working) dismissTimer.stop()
        else if (showingMessage && message.length) dismissTimer.restart()
    }

    Timer {
        id: dismissTimer
        interval: banner.dismissInterval
        repeat: false
        onTriggered: banner.showingMessage = false
    }

    RowLayout {
        id: contentRow
        anchors.fill: parent
        anchors.leftMargin: 14
        anchors.rightMargin: 14
        anchors.topMargin: 8
        anchors.bottomMargin: 8
        spacing: 10
        Rectangle {
            implicitWidth: 36
            implicitHeight: 36
            radius: 18
            color: banner.colors["primary-container"]
            Layout.alignment: Qt.AlignVCenter
            ExpressiveLoading {
                objectName: "statusToastSpinner"
                anchors.centerIn: parent
                running: banner.working
                motion: banner.motion
                ink: banner.colors["on-primary-container"]
                width: 20
                height: 20
            }
            ToolButton {
                anchors.centerIn: parent
                visible: !banner.working
                enabled: false
                Accessible.ignored: true
                padding: 0
                background: null
                icon.source: "../icons/CalloutInfo.svg"
                icon.color: banner.colors["on-primary-container"]
                icon.width: 20
                icon.height: 20
            }
        }
        Label {
            objectName: "statusToastLabel"
            textFormat: Text.PlainText
            text: banner.displayText
            color: banner.colors.text
            font.pixelSize: 16
            font.weight: Font.Medium
            elide: Text.ElideRight
            maximumLineCount: 3
            wrapMode: Text.Wrap
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignVCenter
        }
        ActionButton {
            objectName: "statusToastCancel"
            visible: banner.exporting
            text: "Cancel"
            font.pixelSize: 15
            colors: banner.colors
            onClicked: banner.cancelRequested()
        }
        ActionButton {
            objectName: "statusToastDismiss"
            visible: !banner.working
            glyph: "X"
            colors: banner.colors
            ToolTip.text: "Dismiss notification"
            onClicked: {
                dismissTimer.stop()
                banner.showingMessage = false
            }
        }
    }
}
