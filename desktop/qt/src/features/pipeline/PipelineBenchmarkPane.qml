pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ColumnLayout {
    id: pane

    required property PipelineInspector pipeline
    required property int rowIndex
    property int outcomeFilter: 0
    property benchmarkResultRow emptyRow
    readonly property string suiteSource: pipeline.suites[pipeline.selectedSuite] ?? ""
    readonly property list<benchmarkResultRow> visibleRows: {
        const term = resultSearch.text.trim().toLocaleLowerCase();
        return pipeline.rows.filter(row => {
            const matchesSource = term === "" || [row.query, row.source, row.reference.toString(), pane.suiteSource].some(value => value.toLocaleLowerCase().includes(term));
            if (!matchesSource)
                return false;
            switch (pane.outcomeFilter) {
            case 1:
                return row.outcome === "answered";
            case 2:
                return row.outcome === "insufficientEvidence";
            case 3:
                return row.error !== "";
            default:
                return true;
            }
        });
    }
    readonly property benchmarkResultRow selectedRow: visibleRows.find(row => row.questionIndex === pane.rowIndex) ?? visibleRows[0] ?? emptyRow
    readonly property int currentRow: selectedRow.questionIndex
    readonly property bool compact: width < 640
    signal rowPicked(int index)
    signal sourcesRequested
    signal inspectRequested(int index, string question, int stage)

    spacing: 8

    RowLayout {
        Layout.fillWidth: true

        Label {
            Layout.fillWidth: true
            text: qsTr("Benchmark Questions") + " · " + pane.pipeline.rows.length
            visible: !pane.compact
            elide: Text.ElideRight
            font.weight: Font.DemiBold
            color: Theme.text
        }
        Item {
            visible: pane.compact
            Layout.fillWidth: true
        }
        ActionButton {
            text: qsTr("Run Question")
            objectName: "runBenchmarkQuestion"
            highlighted: true
            enabled: pane.selectedRow.query !== "" && pane.pipeline.sourceReady && !pane.pipeline.busy
            onClicked: pane.pipeline.runQuestion(pane.currentRow) // qmllint disable compiler
        }
        ActionButton {
            text: qsTr("Run All")
            objectName: "runBenchmarkSuite"
            enabled: pane.pipeline.sourceReady && !pane.pipeline.busy && pane.pipeline.rows.length > 0
            onClicked: pane.pipeline.runAll() // qmllint disable compiler
        }
    }

    RowLayout {
        Layout.fillWidth: true
        Layout.minimumHeight: 36
        Label {
            visible: pane.pipeline.sourceReady
            Layout.fillWidth: true
            text: "✓  " + qsTr("Ready")
            color: Theme.statusReady
            Accessible.name: qsTr("Ready")
        }

        Label {
            Layout.fillWidth: true
            visible: !pane.pipeline.sourceReady
            text: pane.pipeline.sources.pendingCorpus !== "" ? qsTr("Loading…") : qsTr("Activate the source for this question set.")
            color: Theme.muted
            wrapMode: Text.Wrap
        }
        ActionButton {
            visible: !pane.pipeline.sourceReady
            text: qsTr("Sources…")
            enabled: !pane.pipeline.sources.busy
            onClicked: pane.sourcesRequested()
        }
    }

    GridLayout {
        Layout.fillWidth: true
        Layout.fillHeight: true
        columns: pane.compact ? 1 : 3
        columnSpacing: 10
        rowSpacing: 8

        ColumnLayout {
            Layout.fillHeight: !pane.compact
            Layout.fillWidth: pane.compact
            Layout.preferredHeight: pane.compact ? 200 : -1
            Layout.preferredWidth: pane.width * 0.42
            Layout.minimumWidth: 200
            spacing: 6

            SurfaceInput {
                id: resultSearch
                Layout.fillWidth: true
                objectName: "benchmarkResultSearch"
                placeholderText: qsTr("Filter by question or source…")
            }

            RowLayout {
                Layout.fillWidth: true

                Label {
                    Layout.fillWidth: true
                    text: qsTr("Outcome")
                    color: Theme.muted
                    elide: Text.ElideRight
                }
                LocalizedComboBox {
                    Layout.minimumWidth: 100
                    Layout.preferredWidth: 204
                    objectName: "benchmarkResultOutcome"
                    labels: [qsTr("All outcomes"), qsTr("Published"), qsTr("Insufficient evidence"), qsTr("Error")]
                    selectedIndex: pane.outcomeFilter
                    Accessible.name: qsTr("Outcome")
                    onActivated: pane.outcomeFilter = currentIndex
                }
            }

            Item {
                Layout.fillWidth: true
                Layout.fillHeight: true

                PanelState {
                    anchors.fill: parent
                    visible: pane.visibleRows.length === 0
                    objectName: "benchmarkNoMatchingResults"
                    message: qsTr("No matching results")
                }

                ListView {
                    id: cases

                    anchors.fill: parent
                    objectName: "pipelineBenchmarkList"
                    model: pane.visibleRows
                    clip: true
                    spacing: 4
                    ScrollBar.vertical: ScrollBar {}

                    delegate: ItemDelegate {
                        id: entry

                        required property benchmarkResultRow modelData
                        objectName: "benchmarkQuestion-" + modelData.questionIndex
                        width: cases.width
                        highlighted: modelData.questionIndex === pane.currentRow
                        Accessible.name: modelData.query
                        onClicked: pane.rowPicked(modelData.questionIndex)
                        verticalPadding: 7
                        contentItem: ColumnLayout {
                            spacing: 3
                            Label {
                                Layout.fillWidth: true
                                text: entry.modelData.query
                                textFormat: Text.PlainText
                                wrapMode: Text.Wrap
                                maximumLineCount: 2
                                elide: Text.ElideRight
                            }
                            RowLayout {
                                Layout.fillWidth: true
                                Layout.preferredHeight: 18
                                Label {
                                    Layout.fillWidth: true
                                    Layout.preferredHeight: 16
                                    text: entry.modelData.source
                                    textFormat: Text.PlainText
                                    color: Theme.muted
                                    elide: Text.ElideRight
                                }
                                Label {
                                    id: outcome
                                    objectName: "benchmarkResultStatus-" + entry.modelData.questionIndex
                                    Layout.preferredHeight: 16
                                    Layout.alignment: Qt.AlignRight
                                    Layout.maximumWidth: entry.width * 0.56
                                    elide: Text.ElideRight
                                    opacity: entry.modelData.complete || entry.modelData.activity.length > 0 ? 1 : 0
                                    Accessible.ignored: opacity === 0
                                    color: !entry.modelData.complete ? Theme.muted : entry.modelData.error !== "" ? Theme.danger : entry.modelData.outcome === "answered" ? Theme.statusReady : Theme.statusWaiting
                                    Accessible.name: text
                                    text: !entry.modelData.complete ? entry.modelData.activity : entry.modelData.error !== "" ? qsTr("Error") : entry.modelData.outcome === "answered" ? qsTr("Published") : qsTr("Insufficient evidence")
                                    leftPadding: 17
                                    Label {
                                        anchors.left: parent.left
                                        anchors.verticalCenter: parent.verticalCenter
                                        text: !entry.modelData.complete ? "·" : entry.modelData.error !== "" ? "×" : entry.modelData.outcome === "answered" ? "✓" : "!"
                                        color: outcome.color
                                        font.bold: true
                                        Accessible.ignored: true
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        Rectangle {
            visible: !pane.compact
            Layout.fillHeight: true
            Layout.preferredWidth: 1
            color: Theme.outline
        }

        ScrollView {
            id: panelScroll

            Layout.fillHeight: true
            Layout.fillWidth: true
            clip: true
            contentWidth: availableWidth

            ColumnLayout {
                width: panelScroll.availableWidth
                height: pane.selectedRow.query === "" ? panelScroll.availableHeight : implicitHeight
                spacing: 10

                PanelState {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    visible: pane.selectedRow.query === ""
                    message: qsTr("Select a question")
                }
                RowLayout {
                    Layout.fillWidth: true
                    visible: pane.currentRow >= 0

                    Label {
                        Layout.fillWidth: true
                        text: pane.selectedRow.query
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        font.weight: Font.DemiBold
                    }
                    ActionButton {
                        Layout.alignment: Qt.AlignTop | Qt.AlignRight
                        text: {
                            switch (pane.selectedRow.failureStage) {
                            case 2:
                                return qsTr("Retrieval");
                            case 5:
                                return qsTr("Model Input");
                            case 6:
                                return qsTr("Model Output");
                            case 7:
                                return qsTr("Citation Verification");
                            default:
                                return qsTr("Inspect Result");
                            }
                        }
                        objectName: "inspectBenchmarkResult"
                        visible: pane.selectedRow.answerResult.present
                        enabled: !pane.pipeline.busy
                        onClicked: pane.inspectRequested(pane.currentRow, pane.selectedRow.query, pane.selectedRow.failureStage >= 0 ? pane.selectedRow.failureStage : 2)
                    }
                }
                RowLayout {
                    Layout.fillWidth: true
                    visible: pane.selectedRow.reference.toString() !== "" || pane.selectedRow.source !== ""

                    Label {
                        Layout.fillWidth: true
                        text: pane.selectedRow.source
                        textFormat: Text.PlainText
                        color: Theme.muted
                        elide: Text.ElideMiddle
                    }
                    ActionButton {
                        visible: pane.selectedRow.reference.toString() !== ""
                        text: qsTr("Reference source")
                        Accessible.role: Accessible.Link
                        onClicked: Qt.openUrlExternally(pane.selectedRow.reference)
                    }
                }
                SurfaceGroup {
                    Layout.fillWidth: true
                    visible: pane.currentRow >= 0
                    title: qsTr("Expected Answer")
                    contentItem: Label {
                        objectName: "benchmarkExpectedAnswer"
                        text: pane.selectedRow.expected || qsTr("No expected answer")
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                    }
                }
                SurfaceGroup {
                    Layout.fillWidth: true
                    visible: pane.currentRow >= 0
                    title: pane.selectedRow.error ? qsTr("Error") : qsTr("Model Answer")
                    contentItem: Label {
                        objectName: "benchmarkActualAnswer"
                        text: pane.selectedRow.error || (pane.selectedRow.answerResult.abstained ? qsTr("No answer was published") : pane.selectedRow.answer || qsTr("Run this question to see an answer."))
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                    }
                }
                SurfaceGroup {
                    Layout.fillWidth: true
                    visible: pane.selectedRow.answerResult.abstained && pane.selectedRow.answerResult.draft !== ""
                    title: qsTr("Captured Draft")
                    contentItem: Label {
                        objectName: "benchmarkCapturedDraft"
                        text: pane.selectedRow.answerResult.draft
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                    }
                }
                Label {
                    Layout.fillWidth: true
                    visible: pane.selectedRow.answerResult.abstained
                    text: pane.selectedRow.answer
                    color: Theme.muted
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                }
                AnswerCitations {
                    Layout.fillWidth: true
                    result: pane.selectedRow.answerResult
                    showProposed: true
                }
            }
        }
    }
}
