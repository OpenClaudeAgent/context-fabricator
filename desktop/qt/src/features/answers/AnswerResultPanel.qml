pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ColumnLayout {
    id: panel

    required property answerResult result
    required property string traceId
    property string citationsTitle: qsTr("Sources")
    property bool showProposed: false
    signal traceRequested(string traceId)

    spacing: 8

    RowLayout {
        Layout.fillWidth: true
        Label {
            Layout.fillWidth: true
            text: qsTr("Answer")
            color: Theme.text
            font.weight: Font.DemiBold
            Accessible.role: Accessible.Heading
        }
        ActionButton {
            visible: panel.traceId !== ""
            objectName: "viewAnswerTrace"
            text: qsTr("View Trace")
            onClicked: panel.traceRequested(panel.traceId)
        }
    }
    TextArea {
        Layout.fillWidth: true
        objectName: "answerResultText"
        padding: 0
        readOnly: true
        text: panel.result.text
        textFormat: TextEdit.PlainText
        wrapMode: TextEdit.Wrap
        background: null
    }
    AnswerCitations {
        Layout.fillWidth: true
        result: panel.result
        verifiedTitle: panel.citationsTitle
        showProposed: panel.showProposed
    }
}
