pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import QtQuick.Layouts

SurfaceDialog {
    id: dialog

    required property PipelineInspector pipeline
    property int page: 0
    property int pageBeforeSources: 0
    property int questionRow: -1
    property string question: ""

    objectName: "pipelineInspector"
    title: page === 2 ? qsTr("Manage Sources") : qsTr("Inspect Pipeline")
    width: Math.min(1060, parent.width - 24)
    height: Math.min(740, parent.height - 24)
    x: (parent.width - width) / 2
    y: (parent.height - height) / 2
    modal: true
    closePolicy: pipeline.busy || pipeline.sources.busy || page === 2 ? Popup.NoAutoClose : Popup.CloseOnEscape

    function openFor(text: string) {
        question = text;
        questionRow = -1;
        page = 0;
        pipeline.open(); // qmllint disable compiler
        open();
    }

    function showBenchmarks() {
        if (pipeline.selectedSuite < 0)
            questionRow = -1;
        pipeline.selectDefaultBenchmark(); // qmllint disable compiler
        page = 1;
    }

    function manageSources() {
        pageBeforeSources = page;
        sourcesPane.section = page === 1 ? PipelineSourcePane.Corpora : PipelineSourcePane.Scope;
        page = 2;
    }

    Connections {
        target: dialog.pipeline.sources
        function onSuitesChanged() {
            dialog.questionRow = -1;
        }
    }

    Shortcut {
        sequence: "Escape"
        enabled: dialog.visible && dialog.page === 2 && !dialog.pipeline.sources.busy
        onActivated: dialog.page = dialog.pageBeforeSources
    }

    header: Pane {
        padding: Theme.dialogMargin
        bottomPadding: 10
        background: Item {}

        contentItem: RowLayout {
            Label {
                Layout.fillWidth: true
                text: dialog.title
                font.pixelSize: 20
                font.weight: Font.DemiBold
                color: Theme.text
                wrapMode: Text.WordWrap
                Accessible.role: Accessible.Heading
            }
            Label {
                Layout.maximumWidth: Math.min(290, dialog.width * 0.28)
                visible: dialog.page === 0 && dialog.width >= 610
                text: dialog.pipeline.suites[dialog.pipeline.selectedSuite] ?? dialog.pipeline.searchScopes[0]
                textFormat: Text.PlainText
                elide: Text.ElideMiddle
                color: Theme.muted
            }
            ActionButton {
                text: qsTr("Sources…")
                objectName: "pipelineSourcesTab"
                visible: dialog.page !== 2
                enabled: !dialog.pipeline.busy
                onClicked: dialog.manageSources()
            }
            ActionButton {
                text: qsTr("Done")
                objectName: dialog.page === 2 ? "closePipelineSources" : "closePipelineInspector"
                enabled: !dialog.pipeline.busy && !dialog.pipeline.sources.busy
                onClicked: {
                    if (dialog.page === 2)
                        dialog.page = dialog.pageBeforeSources;
                    else
                        dialog.close();
                }
            }
        }
    }

    contentItem: ColumnLayout {
        spacing: 10

        RowLayout {
            visible: dialog.page !== 2
            Layout.fillWidth: true
            spacing: 6

            SegmentTab {
                text: qsTr("Inspect")
                checked: dialog.page === 0
                enabled: !dialog.pipeline.busy
                objectName: "pipelineInspectTab"
                onClicked: dialog.page = 0
            }
            SegmentTab {
                text: qsTr("Benchmarks")
                checked: dialog.page === 1
                enabled: !dialog.pipeline.busy
                objectName: "pipelineBenchmarkTab"
                onClicked: dialog.showBenchmarks()
            }
            Item {
                Layout.fillWidth: true
            }
        }

        RowLayout {
            Layout.fillWidth: true
            visible: dialog.page === 1

            Label {
                text: qsTr("Question Set")
                Layout.maximumWidth: dialog.width < 480 ? 98 : 170
                elide: Text.ElideRight
                color: Theme.muted
            }
            LocalizedComboBox {
                objectName: "pipelineQuestionSet"
                Layout.fillWidth: true
                Layout.minimumWidth: 95
                labels: [qsTr("All sources")].concat(dialog.pipeline.suites)
                selectedIndex: dialog.pipeline.selectedSuite + 1
                enabled: !dialog.pipeline.busy && !dialog.pipeline.sources.busy
                onActivated: {
                    dialog.questionRow = -1;
                    dialog.pipeline.selectSuite(currentIndex - 1); // qmllint disable compiler
                }
            }
            LocalizedComboBox {
                objectName: "pipelineRetrievalMode"
                Layout.minimumWidth: 88
                Layout.preferredWidth: dialog.width < 480 ? 96 : 140
                visible: dialog.pipeline.hybridAvailable
                labels: [qsTr("Hybrid"), qsTr("BM25")]
                selectedIndex: dialog.pipeline.hybrid ? 0 : 1
                enabled: !dialog.pipeline.busy
                Accessible.name: qsTr("Search mode")
                onActivated: dialog.pipeline.hybrid = currentIndex === 0
            }
        }

        StackLayout {
            Layout.minimumWidth: 0
            Layout.fillWidth: true
            Layout.fillHeight: true
            currentIndex: dialog.page

            PipelineDetailPane {
                id: detailPane
                Layout.minimumWidth: 0
                pipeline: dialog.pipeline
                question: dialog.question
                onQuestionEdited: text => dialog.question = text
                onQuestionPicked: function (suite, index, text) {
                    dialog.pipeline.selectQuestion(suite, index); // qmllint disable compiler
                    dialog.questionRow = index;
                    dialog.question = text;
                }
            }
            PipelineBenchmarkPane {
                Layout.minimumWidth: 0
                pipeline: dialog.pipeline
                rowIndex: dialog.questionRow
                onRowPicked: index => dialog.questionRow = index
                onSourcesRequested: dialog.manageSources()
                onInspectRequested: function (index, text, stage) {
                    dialog.questionRow = index;
                    dialog.question = text;
                    dialog.pipeline.inspectResult(index); // qmllint disable compiler
                    detailPane.stage = stage;
                    dialog.page = 0;
                }
            }
            PipelineSourcePane {
                id: sourcesPane

                Layout.minimumWidth: 0
                pipeline: dialog.pipeline
                sources: dialog.pipeline.sources
                onScopeChanged: dialog.questionRow = -1
                onImportFilesRequested: inputFiles.open()
                onImportSuiteRequested: suiteFile.open()
            }
        }

        SurfaceDivider {
            Layout.fillWidth: true
        }

        RowLayout {
            id: runBar

            objectName: "pipelineRunBar"
            Layout.fillWidth: true
            Layout.minimumHeight: 42
            Layout.maximumHeight: 42
            spacing: 12

            ColumnLayout {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                spacing: 2

                Label {
                    id: stateLabel

                    objectName: "pipelineRunStatus"
                    Layout.fillWidth: true
                    text: dialog.page === 2 ? "" : dialog.pipeline.runStatus
                    textFormat: Text.PlainText
                    color: Theme.text
                    font.weight: Font.Medium
                    elide: Text.ElideRight
                    visible: text.length > 0
                }
                Label {
                    id: feedback

                    Layout.fillWidth: true
                    objectName: "pipelineFeedback"
                    text: dialog.page === 2 ? dialog.pipeline.sources.feedback : dialog.page === 0 && dialog.pipeline.selectedQuestionUnavailable ? qsTr("The selected workflow run is unavailable. Choose another question or re-enable the run in Sources.") : dialog.pipeline.feedback
                    textFormat: Text.PlainText
                    color: dialog.pipeline.busy ? Theme.statusWaiting : Theme.muted
                    font.pixelSize: stateLabel.visible ? 11 : 13
                    elide: Text.ElideRight
                    visible: text.length > 0
                    ToolTip.visible: feedbackHover.hovered && feedback.truncated
                    ToolTip.text: text
                    HoverHandler {
                        id: feedbackHover
                    }
                }
            }

            Item {
                Layout.preferredWidth: Math.min(130, dialog.width * 0.2)
                Layout.preferredHeight: meter.implicitHeight

                ProgressBar {
                    id: meter

                    anchors.fill: parent
                    objectName: "pipelineRunProgress"
                    visible: dialog.page !== 2 && dialog.pipeline.busy
                    from: 0
                    to: dialog.pipeline.preparing ? Math.max(1, dialog.pipeline.indexTotal) : Math.max(1, dialog.pipeline.totalCount)
                    value: dialog.pipeline.preparing ? dialog.pipeline.indexed : dialog.pipeline.finishedCount
                    indeterminate: dialog.pipeline.preparing ? dialog.pipeline.indexTotal === 0 : dialog.page === 0
                    Accessible.name: stateLabel.text
                }
            }

            Item {
                Layout.preferredWidth: Math.max(stop.implicitWidth, alternate.implicitWidth)
                Layout.preferredHeight: Math.max(stop.implicitHeight, alternate.implicitHeight)

                ActionButton {
                    id: stop

                    anchors.right: parent.right
                    visible: dialog.page !== 2 && dialog.pipeline.busy
                    text: qsTr("Stop")
                    objectName: "stopPipelineRequest"
                    enabled: !dialog.pipeline.stopping
                    onClicked: dialog.pipeline.stop() // qmllint disable compiler
                }
                ActionButton {
                    id: alternate

                    anchors.right: parent.right
                    visible: dialog.page !== 2 && !dialog.pipeline.busy && dialog.pipeline.hybridProblem && dialog.pipeline.hybrid
                    text: qsTr("Use BM25")
                    onClicked: dialog.pipeline.hybrid = false
                }
            }
        }
    }

    FileDialog {
        id: inputFiles
        title: qsTr("Import Corpus")
        fileMode: FileDialog.OpenFiles
        onAccepted: dialog.pipeline.importFiles(selectedFiles) // qmllint disable compiler
    }
    FileDialog {
        id: suiteFile
        title: qsTr("Import Benchmark…")
        nameFilters: ["JSON (*.json)"]
        onAccepted: dialog.pipeline.importSuite(selectedFile) // qmllint disable compiler
    }
}
