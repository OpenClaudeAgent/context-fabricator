pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ColumnLayout {
    id: detail

    required property savedAnswer entry
    required property Answers answers
    required property GitHubConnector github
    required property bool sessionEntry
    signal traceRequested(string traceId)

    readonly property string sourceName: {
        if (entry.repositoryId === "")
            return qsTr("All sources");
        let name = entry.repositoryName;
        const repositories = github.answerBranches;
        for (let index = 0; name === "" && index < repositories.length; ++index) {
            const repository = repositories[index];
            if (repository.identifier === entry.repositoryId)
                name = repository.name;
        }
        if (name === "")
            name = qsTr("Repository %1").arg(entry.repositoryId);
        return entry.branch === "" ? name : name + " · " + entry.branch;
    }

    readonly property real actionHeight: resume.implicitHeight
    readonly property real actionWidth: Math.min(Math.max(0, Math.floor((width - 6) / 2)), Math.max(156, Math.ceil(sourceTitle.advanceWidth + 52), resume.implicitWidth, cancel.implicitWidth, keep.implicitWidth, replace.implicitWidth))

    component HistoryAction: ActionButton {
        Layout.preferredWidth: detail.actionWidth
        Layout.preferredHeight: detail.actionHeight
    }

    spacing: 8

    GridLayout {
        id: actionToolbar

        Layout.fillWidth: true
        objectName: "historyResumeControls"
        columns: detail.width >= 2 * detail.actionWidth + 222 ? 2 : 1
        columnSpacing: 8
        rowSpacing: 6

        Label {
            id: resumeMessage

            Layout.fillWidth: true
            visible: text !== ""
            text: {
                switch (detail.answers.resumeStage) {
                case "confirm":
                    return qsTr("Replace the current draft?");
                case "chooseSource":
                    return qsTr("The original source is no longer available.");
                default:
                    return detail.answers.resumeFeedback;
                }
            }
            objectName: "historyResumeFeedback"
            color: detail.answers.resumeFeedback !== "" ? Theme.danger : Theme.text
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
        }
        Item {
            Layout.fillWidth: true
            visible: actionToolbar.columns === 2 && !resumeMessage.visible
        }
        RowLayout {
            Layout.alignment: Qt.AlignRight | Qt.AlignVCenter
            spacing: 6

            BusyIndicator {
                Layout.preferredWidth: 22
                Layout.preferredHeight: 22
                visible: detail.answers.resumeStage === "checking"
                running: visible
                Accessible.name: qsTr("Checking source…")
            }
            HistoryAction {
                id: cancel

                visible: detail.answers.resumeStage === "checking" || detail.answers.resumeStage === "chooseSource"
                text: qsTr("Cancel")
                objectName: "historyCancelResume"
                onClicked: detail.answers.cancelResume() // qmllint disable compiler
            }
            LocalizedComboBox {
                id: sources

                visible: detail.answers.resumeStage === "chooseSource"
                Layout.preferredWidth: detail.actionWidth
                Layout.preferredHeight: detail.actionHeight
                font.weight: Font.Medium
                labels: [qsTr("All sources")].concat(detail.answers.resumeSourceLabels)
                selectedIndex: -1
                displayText: qsTr("Choose Source…")
                objectName: "historyChooseSource"
                onActivated: function (index) {
                    detail.answers.chooseResumeSource(index); // qmllint disable compiler
                }

                TextMetrics {
                    id: sourceTitle

                    text: sources.displayText
                    font: sources.font
                }
            }
            HistoryAction {
                id: keep

                visible: detail.answers.resumeStage === "confirm"
                text: qsTr("Keep Draft")
                objectName: "historyKeepDraft"
                onClicked: detail.answers.cancelResume() // qmllint disable compiler
            }
            HistoryAction {
                id: replace

                visible: detail.answers.resumeStage === "confirm"
                highlighted: true
                text: qsTr("Replace Draft")
                objectName: "historyReplaceDraft"
                onClicked: detail.answers.replaceDraft() // qmllint disable compiler
            }
            HistoryAction {
                id: resume

                visible: detail.answers.resumeStage === "idle"
                enabled: !detail.answers.busy
                highlighted: true
                text: qsTr("Resume Question")
                objectName: "historyResumeQuestion"
                onClicked: detail.answers.prepareResume(detail.entry) // qmllint disable compiler
            }
        }
    }

    SurfaceDivider {
        Layout.fillWidth: true
    }

    ScrollView {
        id: scroll

        Layout.fillWidth: true
        Layout.fillHeight: true
        padding: 1
        contentWidth: availableWidth
        clip: true

        ColumnLayout {
            width: scroll.availableWidth
            spacing: 8

            TextArea {
                Layout.fillWidth: true
                objectName: detail.sessionEntry ? "sessionAnswerQuestion" : "savedAnswerQuestion"
                padding: 0
                readOnly: true
                text: detail.entry.question
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.Wrap
                font.pixelSize: 16
                font.weight: Font.DemiBold
                background: null
            }
            Label {
                Layout.fillWidth: true
                text: detail.sourceName
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.muted
            }
            Label {
                Layout.fillWidth: true
                visible: text !== ""
                text: detail.entry.completedAt
                color: Theme.muted
            }
            Repeater {
                model: detail.entry.scope.slice((detail.entry.repositoryId === "" ? 0 : 1) + (detail.entry.branch === "" ? 0 : 1))

                delegate: Label {
                    required property string modelData
                    Layout.fillWidth: true
                    text: modelData
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    color: Theme.muted
                }
            }
            AnswerResultPanel {
                Layout.fillWidth: true
                Layout.topMargin: 8
                visible: detail.entry.result.present
                result: detail.entry.result
                traceId: detail.entry.traceId
                onTraceRequested: function (traceId) {
                    detail.traceRequested(traceId);
                }
            }
            Label {
                Layout.fillWidth: true
                visible: !detail.entry.result.present
                text: detail.entry.feedback || qsTr("Request ended")
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.muted
            }
            ActionButton {
                Layout.alignment: Qt.AlignRight
                visible: !detail.entry.result.present && detail.entry.traceId !== ""
                text: qsTr("View Trace")
                onClicked: detail.traceRequested(detail.entry.traceId)
            }
        }
    }
}
