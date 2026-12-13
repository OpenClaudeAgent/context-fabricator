pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ColumnLayout {
    id: panel

    required property answerResult result
    property string verifiedTitle: qsTr("Verified Citations")
    property bool showProposed: false

    spacing: 8

    SurfaceGroup {
        Layout.fillWidth: true
        Layout.topMargin: 8
        visible: panel.result.citations.length > 0
        title: panel.verifiedTitle

        contentItem: ColumnLayout {
            spacing: 8

            Repeater {
                model: panel.result.citations
                delegate: ColumnLayout {
                    id: source

                    required property answerCitation modelData
                    required property int index
                    Layout.fillWidth: true
                    spacing: 6

                    Rectangle {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 1
                        visible: source.index > 0
                        color: Theme.outline
                    }
                    Label {
                        Layout.fillWidth: true
                        visible: source.modelData.lines.toString() === ""
                        text: source.modelData.label
                        color: Theme.text
                        textFormat: Text.PlainText
                        font.family: Theme.fixedFont
                        wrapMode: Text.Wrap
                    }
                    ActionButton {
                        Layout.maximumWidth: source.width
                        visible: source.modelData.lines.toString() !== ""
                        text: source.modelData.label
                        Accessible.name: qsTr("Open the cited lines on GitHub") + " " + text
                        onClicked: Qt.openUrlExternally(source.modelData.lines)
                    }
                    Label {
                        Layout.fillWidth: true
                        visible: text !== ""
                        text: source.modelData.comparison || source.modelData.workflow
                        textFormat: Text.PlainText
                        color: Theme.muted
                        wrapMode: Text.Wrap
                    }
                    ActionButton {
                        visible: source.modelData.run.toString() !== ""
                        text: qsTr("View run")
                        onClicked: Qt.openUrlExternally(source.modelData.run)
                    }
                    TextArea {
                        Layout.fillWidth: true
                        objectName: "answerCitationQuote"
                        padding: 10
                        readOnly: true
                        text: source.modelData.quote
                        textFormat: TextEdit.PlainText
                        wrapMode: TextEdit.Wrap
                        background: Rectangle {
                            radius: Theme.controlRadius
                            color: Theme.raised
                        }
                    }
                }
            }
        }
    }

    SurfaceGroup {
        Layout.fillWidth: true
        visible: panel.showProposed && panel.result.proposedCitations.length > 0
        title: qsTr("Proposed Citations")
        objectName: "pipelineProposedCitations"

        contentItem: ColumnLayout {
            spacing: 10

            Repeater {
                model: panel.result.proposedCitations

                delegate: ColumnLayout {
                    id: proposal

                    required property proposedCitation modelData
                    Layout.fillWidth: true
                    spacing: 4

                    Label {
                        Layout.fillWidth: true
                        text: qsTr("Proposed citation · slot %1").arg(proposal.modelData.passage)
                        font.weight: Font.DemiBold
                    }
                    Label {
                        Layout.fillWidth: true
                        text: proposal.modelData.reference
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        color: Theme.muted
                        visible: text !== ""
                    }
                    Label {
                        Layout.fillWidth: true
                        visible: proposal.modelData.hasRange
                        objectName: "proposedCitationRange"
                        text: qsTr("Lines %1–%2").arg(proposal.modelData.startLine).arg(proposal.modelData.endLine)
                        font.family: Theme.fixedFont
                    }
                    TextArea {
                        Layout.fillWidth: true
                        visible: text !== ""
                        objectName: "proposedCitationQuote"
                        padding: 8
                        readOnly: true
                        text: proposal.modelData.quote
                        textFormat: TextEdit.PlainText
                        wrapMode: TextEdit.Wrap
                        font.family: Theme.fixedFont
                        background: Rectangle {
                            radius: Theme.controlRadius
                            color: Theme.raised
                        }
                    }
                    Label {
                        Layout.fillWidth: true
                        visible: proposal.modelData.excerpt !== ""
                        text: qsTr("Source excerpt")
                        color: Theme.muted
                    }
                    TextArea {
                        Layout.fillWidth: true
                        objectName: "proposedCitationExcerpt"
                        visible: text !== ""
                        padding: 8
                        readOnly: true
                        text: proposal.modelData.excerpt
                        textFormat: TextEdit.PlainText
                        wrapMode: TextEdit.Wrap
                        font.family: Theme.fixedFont
                        background: Rectangle {
                            radius: Theme.controlRadius
                            color: Theme.raised
                        }
                    }
                }
            }
        }
    }
}
