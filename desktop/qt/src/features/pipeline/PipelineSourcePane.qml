pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ColumnLayout {
    id: pane

    required property BenchmarkSources sources
    required property PipelineInspector pipeline
    signal scopeChanged
    signal importFilesRequested
    signal importSuiteRequested
    enum Section {
        Scope,
        Corpora,
        PublicRuns,
        ConnectedRuns,
        BundledRuns
    }

    property int section: PipelineSourcePane.Scope
    readonly property bool publicRuns: section === PipelineSourcePane.PublicRuns
    readonly property bool connectedRuns: section === PipelineSourcePane.ConnectedRuns
    readonly property bool bundledRuns: section === PipelineSourcePane.BundledRuns
    readonly property list<benchmarkWorkflowRow> workflowRows: connectedRuns ? sources.connectedWorkflows : bundledRuns ? sources.recordedWorkflows : sources.downloadedWorkflows
    readonly property bool loadingList: sources.loadingOverview || (sources.busy && sources.pendingCorpus === "")
    readonly property bool compact: width < 760

    spacing: 8

    Flow {
        Layout.minimumWidth: 0
        Layout.fillWidth: true
        spacing: 4

        SegmentTab {
            objectName: "pipelineSearchScopeTab"
            text: qsTr("Search in")
            checked: pane.section === PipelineSourcePane.Scope
            onClicked: pane.section = PipelineSourcePane.Scope
        }
        SegmentTab {
            text: qsTr("Benchmark Corpora")
            checked: pane.section === PipelineSourcePane.Corpora
            onClicked: pane.section = PipelineSourcePane.Corpora
        }
        SegmentTab {
            objectName: "pipelineActionsSourceTab"
            text: qsTr("Public Downloads")
            checked: pane.publicRuns
            onClicked: pane.section = PipelineSourcePane.PublicRuns
        }
        SegmentTab {
            objectName: "pipelineConnectedSourcesTab"
            text: qsTr("Connected Repositories")
            checked: pane.connectedRuns
            onClicked: pane.section = PipelineSourcePane.ConnectedRuns
        }
        SegmentTab {
            objectName: "pipelineRecordedSourcesTab"
            text: qsTr("Bundled Runs")
            checked: pane.bundledRuns
            onClicked: pane.section = PipelineSourcePane.BundledRuns
        }
    }

    Flow {
        Layout.minimumWidth: 0
        Layout.minimumHeight: 34
        Layout.fillWidth: true
        layoutDirection: Qt.RightToLeft
        spacing: 5

        ActionButton {
            visible: pane.section === PipelineSourcePane.Corpora
            text: qsTr("Download & Activate All")
            enabled: pane.sources.canActivateCorpora
            onClicked: pane.sources.activateAllCorpora() // qmllint disable compiler
        }
        ActionButton {
            visible: pane.section === PipelineSourcePane.Scope
            text: qsTr("Import Corpus…")
            enabled: !pane.sources.busy
            onClicked: pane.importFilesRequested()
        }
        ActionButton {
            visible: pane.section === PipelineSourcePane.Corpora
            text: qsTr("Import Benchmark…")
            enabled: !pane.sources.busy
            onClicked: pane.importSuiteRequested()
        }
        LocalizedComboBox {
            visible: pane.section === PipelineSourcePane.Scope && pane.pipeline.hybridAvailable
            width: 110
            labels: [qsTr("Hybrid"), qsTr("BM25")]
            selectedIndex: pane.pipeline.hybrid ? 0 : 1
            enabled: !pane.sources.busy
            Accessible.name: qsTr("Search mode")
            onActivated: pane.pipeline.hybrid = currentIndex === 0
        }
        ActionButton {
            visible: pane.section === PipelineSourcePane.Scope && pane.pipeline.selectedCorpus !== "" && !pane.pipeline.sourceReady
            text: pane.pipeline.selectedCorpusSaved ? qsTr("Activate") : qsTr("Download Corpus")
            enabled: !pane.sources.busy
            onClicked: pane.sources.setActive(pane.pipeline.selectedCorpus, true) // qmllint disable compiler
        }
        ActionButton {
            visible: pane.publicRuns
            text: qsTr("Download All Actions")
            objectName: "pipelineDownloadAllActions"
            enabled: !pane.sources.busy
            onClicked: pane.sources.downloadAllActions() // qmllint disable compiler
        }
        ActionButton {
            visible: pane.connectedRuns
            text: qsTr("Refresh")
            enabled: !pane.sources.busy
            onClicked: pane.sources.loadConnectedSources() // qmllint disable compiler
        }
        ActionButton {
            visible: pane.bundledRuns
            text: qsTr("Load Bundled Runs")
            objectName: "loadPipelineCaptures"
            enabled: !pane.sources.busy && !pane.sources.loadedCaptures
            onClicked: pane.sources.loadRecordedCaptures() // qmllint disable compiler
        }
    }

    Item {
        Layout.fillWidth: true
        Layout.fillHeight: true
        objectName: "pipelineSourcesFrame"

        ScrollView {
            id: panelScroll

            anchors.fill: parent
            visible: !pane.loadingList
            contentWidth: availableWidth
            clip: true

            ColumnLayout {
                width: panelScroll.availableWidth
                spacing: 10

                ColumnLayout {
                    Layout.fillWidth: true
                    visible: pane.section === PipelineSourcePane.Scope
                    objectName: "pipelineScopeChoices"
                    spacing: 4

                    Repeater {
                        model: pane.pipeline.searchScopes
                        delegate: ItemDelegate {
                            id: choice

                            required property int index
                            required property string modelData
                            objectName: "pipelineSearchScope-" + index
                            Layout.fillWidth: true
                            implicitHeight: 34
                            text: modelData
                            highlighted: pane.pipeline.selectedSearchScope === index
                            enabled: !pane.sources.busy
                            Accessible.selected: highlighted
                            onClicked: {
                                pane.pipeline.selectSearchScope(index); // qmllint disable compiler
                                pane.scopeChanged();
                            }

                            contentItem: RowLayout {
                                Label {
                                    Layout.fillWidth: true
                                    text: choice.text
                                    textFormat: Text.PlainText
                                    color: Theme.text
                                    elide: Text.ElideMiddle
                                }
                                Label {
                                    text: "✓"
                                    opacity: choice.highlighted ? 1 : 0
                                    color: Theme.accent
                                    Accessible.ignored: true
                                }
                            }
                            background: Rectangle {
                                radius: Theme.controlRadius
                                color: choice.highlighted ? Theme.selection : choice.hovered ? Theme.hovered : "transparent"
                                border.width: choice.visualFocus ? 2 : 0
                                border.color: Theme.accent
                            }
                        }
                    }
                }

                SurfaceGroup {
                    Layout.fillWidth: true
                    visible: pane.section === PipelineSourcePane.Corpora || pane.publicRuns
                    title: pane.publicRuns ? qsTr("Public Downloads") : qsTr("Benchmark Corpora")

                    ColumnLayout {
                        anchors.fill: parent

                        Repeater {
                            model: pane.sources.corpora
                            delegate: ColumnLayout {
                                id: corpus
                                required property int index
                                required property benchmarkCorpusRow modelData
                                Layout.fillWidth: true
                                SurfaceDivider {
                                    visible: corpus.index > 0
                                }
                                RowLayout {
                                    id: corpusControls
                                    Layout.fillWidth: true
                                    Layout.minimumHeight: 44
                                    readonly property string runCountText: !pane.publicRuns || !corpus.modelData.hasActions ? "" : corpus.modelData.runCount === 0 ? qsTr("No runs found") : corpus.modelData.runCount === 1 ? qsTr("1 run") : qsTr("%1 runs").arg(corpus.modelData.runCount)

                                    ColumnLayout {
                                        Layout.fillWidth: true
                                        spacing: 3

                                        Label {
                                            Layout.fillWidth: true
                                            text: corpus.modelData.repository
                                            textFormat: Text.PlainText
                                            elide: Text.ElideMiddle
                                        }
                                        Label {
                                            text: corpus.modelData.revision + (pane.compact && corpusControls.runCountText !== "" ? " · " + corpusControls.runCountText : "")
                                            Layout.fillWidth: true
                                            elide: Text.ElideRight
                                            textFormat: Text.PlainText
                                            font.family: Theme.fixedFont
                                            color: Theme.muted
                                        }
                                    }
                                    Label {
                                        visible: pane.publicRuns && !pane.compact
                                        Layout.preferredWidth: 100
                                        horizontalAlignment: Text.AlignRight
                                        elide: Text.ElideRight
                                        text: corpusControls.runCountText
                                        color: Theme.muted
                                    }
                                    Item {
                                        Layout.preferredWidth: 22
                                        Layout.preferredHeight: 22

                                        BusyIndicator {
                                            anchors.fill: parent
                                            visible: running
                                            palette.dark: Theme.accent
                                            running: pane.sources.pendingCorpus === corpus.modelData.key
                                        }
                                    }
                                    ActionButton {
                                        visible: pane.publicRuns || !corpus.modelData.saved
                                        objectName: (pane.publicRuns ? "downloadPipelineActions-" : "downloadPipelineCorpus-") + corpus.modelData.key
                                        text: pane.publicRuns && corpus.modelData.hasActions ? qsTr("Refresh") : qsTr("Download")
                                        enabled: !pane.sources.busy
                                        // qmllint disable compiler
                                        onClicked: {
                                            if (pane.publicRuns)
                                                pane.sources.downloadActions(corpus.modelData.key);
                                            else
                                                pane.sources.setActive(corpus.modelData.key, true);
                                        }
                                        // qmllint enable compiler
                                    }
                                    Switch {
                                        visible: !pane.publicRuns && corpus.modelData.saved
                                        objectName: "activatePipelineCorpus-" + corpus.modelData.key
                                        checked: corpus.modelData.active
                                        enabled: !pane.sources.busy
                                        Accessible.name: corpus.modelData.repository
                                        onToggled: pane.sources.setActive(corpus.modelData.key, checked) // qmllint disable compiler
                                    }
                                }
                            }
                        }
                    }
                }

                PipelineWorkflowTable {
                    Layout.fillWidth: true
                    visible: pane.workflowRows.length > 0 && (pane.publicRuns || pane.connectedRuns || pane.bundledRuns)
                    rows: pane.workflowRows
                    busy: pane.sources.busy
                    onWorkflowToggled: (key, active) => {
                        pane.sources.setWorkflowActive(key, active); // qmllint disable compiler
                    }
                }
            }
        }
        PanelState {
            anchors.fill: parent
            loading: pane.loadingList
            visible: loading || (!pane.publicRuns && (pane.connectedRuns || pane.bundledRuns) && pane.workflowRows.length === 0)
            message: loading ? qsTr("Loading sources…") : pane.bundledRuns ? qsTr("Replay benchmark runs using data included with the app.") : pane.sources.connectedLoaded ? qsTr("No workflow runs have been collected.") : qsTr("Refresh to load workflow runs.")
        }
    }
}
