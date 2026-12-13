pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ScrollView {
    id: page

    required property Answers answers
    required property GitHubConnector github
    required property AnswerHistory history
    readonly property int gutter: width < 580 ? 16 : Theme.margin
    readonly property bool inlineSyncRecovery: answers.readinessWaiting && answers.readinessAction === "openRepository" && answers.sourceEntries.length === 1
    signal traceRequested(string traceId)
    signal historySettingsRequested
    signal modelLibraryRequested
    signal inferenceSetupRequested
    signal pipelineRequested
    signal gitHubResumeRequested(string action, string repository)

    function resume(): void {
        const action = answers.readinessAction;
        if (action === "chooseModel")
            inferenceSetupRequested();
        else if (action === "manageModels")
            modelLibraryRequested();
        else if (action === "chooseSources" && answers.selectedBranch.length > 0) {
            answers.clearBranch(); // qmllint disable compiler
        } else
            gitHubResumeRequested(action, answers.readinessRepository);
    }

    function recoveryLabel(action: string): string {
        switch (action) {
        case "connectGitHub":
            return qsTr("Connect to GitHub…");
        case "addRepository":
            return qsTr("Add Repository…");
        case "chooseModel":
            return qsTr("Choose a Model…");
        case "manageModels":
            return qsTr("Manage Models…");
        case "openRepository":
            return qsTr("Repository Settings…");
        default:
            return qsTr("Choose Source…");
        }
    }

    padding: gutter
    contentWidth: availableWidth
    clip: true
    onVisibleChanged: {
        if (visible) {
            answers.refreshReadiness(); // qmllint disable compiler
            answers.refreshModels(); // qmllint disable compiler
        }
    }

    Timer {
        running: page.visible && page.answers.ready
        interval: page.answers.readinessMessage.length > 0 || page.answers.sourcesUpdating > 0 ? 2000 : 5000
        repeat: true
        triggeredOnStart: true
        onTriggered: page.answers.refreshReadiness() // qmllint disable compiler
    }

    ColumnLayout {
        x: (page.availableWidth - width) / 2
        width: Math.min(Theme.workspaceWidth, page.availableWidth)
        height: Math.max(implicitHeight, page.availableHeight)
        spacing: Theme.gap

        RowLayout {
            Layout.fillWidth: true

            PageTitle {
                Layout.fillWidth: true
                text: qsTr("Answers")
            }
            ActionButton {
                text: qsTr("Inspect Pipeline")
                objectName: "openPipelineInspector"
                enabled: page.answers.ready && !page.answers.busy
                onClicked: page.pipelineRequested()
            }
            ActionButton {
                text: qsTr("History…")
                objectName: "answerHistory"
                enabled: page.answers.ready
                onClicked: historyDialog.open()
            }
            ActionButton {
                text: qsTr("Refresh")
                enabled: page.answers.ready && !page.answers.modelsBusy
                onClicked: page.answers.refreshModels() // qmllint disable compiler
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 4

            AnswerScopePicker {
                Layout.fillWidth: true
                answers: page.answers
                github: page.github
            }

            AnswerSourceFreshness {
                Layout.fillWidth: true
                answers: page.answers
                showsRepositorySettings: page.inlineSyncRecovery
                onRepositorySettingsRequested: page.resume()
            }
        }

        AnswerComposer {
            Layout.fillWidth: true
            answers: page.answers
            onModelLibraryRequested: page.modelLibraryRequested()
        }

        SurfaceGroup {
            id: readinessCard
            Layout.fillWidth: true

            objectName: "answerReadiness"
            visible: page.answers.ready && (page.answers.readinessMessage.length > 0 || fallback) && !page.inlineSyncRecovery
            readonly property bool fallback: page.answers.readinessMessage.length === 0 && !page.answers.modelsBusy && page.answers.activeModelIndex < 0 && page.answers.modelFeedback.length === 0
            contentItem: RowLayout {
                spacing: 12

                BusyIndicator {
                    Layout.preferredWidth: 26
                    Layout.preferredHeight: 26
                    visible: page.answers.readinessWaiting && page.answers.readinessProgress < 0
                    running: visible
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 4

                    Label {
                        Layout.fillWidth: true
                        objectName: "answerReadinessMessage"
                        text: page.answers.readinessMessage || qsTr("Set up a local model to start asking questions.")
                        textFormat: Text.PlainText
                        wrapMode: Text.WordWrap
                        font.weight: Font.DemiBold
                    }
                    Label {
                        Layout.fillWidth: true
                        text: page.answers.readinessDetail
                        textFormat: Text.PlainText
                        wrapMode: Text.WordWrap
                        visible: text.length > 0
                        color: Theme.muted
                    }
                    ProgressBar {
                        Layout.fillWidth: true
                        visible: page.answers.readinessProgress >= 0
                        value: Math.max(0, page.answers.readinessProgress)
                        Accessible.name: qsTr("Download progress")
                    }
                }
                ActionButton {
                    readonly property bool modelSetup: page.answers.readinessAction === "chooseModel" || readinessCard.fallback
                    visible: readinessCard.fallback || page.answers.readinessAction.length > 0
                    text: modelSetup ? qsTr("Choose a Model…") : page.recoveryLabel(page.answers.readinessAction)
                    highlighted: true
                    objectName: modelSetup ? "setUpAnswers" : "resumeAnswer"
                    onClicked: modelSetup ? page.inferenceSetupRequested() : page.resume()
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            visible: page.answers.feedback !== ""
            spacing: 8

            Label {
                Layout.fillWidth: true
                objectName: "answerFeedback"
                text: page.answers.feedback
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Theme.muted
            }
            ActionButton {
                visible: page.answers.traceId !== "" && !page.answers.busy
                text: qsTr("View Trace")
                onClicked: page.traceRequested(page.answers.traceId)
            }
        }

        AnswerResultPanel {
            Layout.fillWidth: true
            visible: page.answers.result.present
            result: page.answers.result
            traceId: page.answers.traceId
            onTraceRequested: function (id) {
                page.traceRequested(id);
            }
        }

        PanelState {
            Layout.fillWidth: true
            Layout.fillHeight: true
            objectName: "answerPanelState"
            readonly property bool waitingForModels: page.answers.modelsBusy && page.answers.activeModelIndex < 0
            readonly property bool awaitingQuestion: page.answers.activeModelIndex >= 0 && page.answers.readinessMessage.length === 0 && !page.answers.result.present && page.answers.feedback === ""
            visible: loading || awaitingQuestion
            loading: page.answers.busy || waitingForModels
            message: page.answers.busy ? page.answers.progressMessage : waitingForModels ? qsTr("Loading the model library") : qsTr("Ask about your corpus")
            detail: loading ? "" : qsTr("Answers appear here with citations from your local sources.")
        }
        Item {
            Layout.fillHeight: true
            visible: page.answers.result.present || (!page.answers.busy && (page.answers.activeModelIndex < 0 || page.answers.readinessMessage.length > 0 || page.answers.feedback !== ""))
        }
    }

    AnswerHistoryDialog {
        id: historyDialog

        history: page.history
        answers: page.answers
        github: page.github
        onHistorySettingsRequested: page.historySettingsRequested()
        onTraceRequested: function (traceId) {
            page.traceRequested(traceId);
        }
    }
}
