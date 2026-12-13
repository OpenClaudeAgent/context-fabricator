pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Item {
    id: panel

    required property string message
    property string detail: ""
    property bool loading: false
    implicitHeight: content.implicitHeight + 24
    implicitWidth: 160

    ColumnLayout {
        id: content
        objectName: panel.objectName === "" ? "" : panel.objectName + "Content"
        anchors.centerIn: parent
        width: Math.min(400, Math.max(0, parent.width - 16))
        spacing: 8

        BusyIndicator {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: 28
            Layout.preferredHeight: 28
            palette.dark: Theme.accent
            running: panel.visible && panel.loading
            visible: panel.loading
            Accessible.ignored: true
        }
        Label {
            Layout.fillWidth: true
            text: panel.message
            textFormat: Text.PlainText
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            color: Theme.muted
        }
        Label {
            Layout.fillWidth: true
            visible: text !== ""
            text: panel.detail
            textFormat: Text.PlainText
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            color: Theme.muted
        }
    }
}
