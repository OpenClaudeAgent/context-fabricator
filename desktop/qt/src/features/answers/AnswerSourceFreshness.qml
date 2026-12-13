pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ColumnLayout {
    id: group

    required property Answers answers
    required property bool showsRepositorySettings
    signal repositorySettingsRequested
    property double now: Date.now()
    readonly property list<answerSourceEntry> sources: answers.sourceEntries
    property answerSourceEntry emptySource

    visible: answers.ready && sources.length > 0
    spacing: 4

    Timer {
        running: group.visible
        interval: 30000
        repeat: true
        onTriggered: group.now = Date.now()
    }

    Loader {
        Layout.fillWidth: true
        Layout.minimumHeight: 32
        active: group.sources.length === 1
        visible: active
        sourceComponent: AnswerSourceStatusRow {
            source: group.sources.length === 1 ? group.sources[0] : group.emptySource
            nameVisible: group.answers.selectedBranch === ""
            retryPending: group.answers.sourceRefreshPending
            showsRepositorySettings: group.showsRepositorySettings
            now: group.now
            onRepositorySettingsRequested: group.repositorySettingsRequested()
            onRetryRequested: (identifier, branch) => {
                group.answers.retrySource(identifier, branch); // qmllint disable compiler
            }
        }
    }

    RowLayout {
        Layout.fillWidth: true
        visible: group.sources.length > 1
        spacing: 10

        Label {
            Layout.fillWidth: true
            objectName: "answerSourceSummary"
            color: Theme.muted
            wrapMode: Text.Wrap
            font.pixelSize: 13
            text: {
                const parts = [qsTr("GitHub branches") + " · " + group.sources.length.toLocaleString(Qt.locale(), "f", 0)];
                if (group.answers.sourcesUpdating > 0)
                    parts.push(qsTr("Refreshing") + " · " + group.answers.sourcesUpdating.toLocaleString(Qt.locale(), "f", 0));
                if (group.answers.sourcesNeedingAttention > 0)
                    parts.push(qsTr("Needs attention") + " · " + group.answers.sourcesNeedingAttention.toLocaleString(Qt.locale(), "f", 0));
                return parts.join(" / ");
            }
        }
        ActionButton {
            id: details

            objectName: "answerSourceDetails"
            text: qsTr("Source Details…")
            onClicked: panel.open()

            Popup {
                id: panel

                parent: details
                width: Math.min(480, Overlay.overlay.width - 24)
                height: Math.min(group.sources.length * 42 + 12, 300, Overlay.overlay.height - 24)
                margins: 12
                x: details.width - width
                y: details.height + 4
                padding: 10
                modal: true
                dim: false
                focus: true
                closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside

                background: Rectangle {
                    color: Theme.raised
                    border.color: Theme.outline
                    radius: Theme.controlRadius
                }
                contentItem: ListView {
                    id: rows

                    objectName: "answerSourceDetailsList"
                    model: panel.visible ? group.sources : []
                    spacing: 8
                    clip: true
                    ScrollBar.vertical: ScrollBar {}

                    delegate: AnswerSourceStatusRow {
                        required property answerSourceEntry modelData

                        width: rows.width
                        source: modelData
                        nameVisible: true
                        retryPending: group.answers.sourceRefreshPending
                        now: group.now
                        onRetryRequested: (identifier, branch) => {
                            panel.close();
                            group.answers.retrySource(identifier, branch); // qmllint disable compiler
                        }
                    }
                }
            }
        }
    }

    Label {
        Layout.fillWidth: true
        text: group.answers.sourceRefreshFeedback
        textFormat: Text.PlainText
        visible: text !== ""
        color: Theme.danger
        wrapMode: Text.Wrap
    }
}
