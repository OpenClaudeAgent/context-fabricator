pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ScrollView {
    id: page

    required property Overview overview
    required property Answers answers
    readonly property int gutter: width < 580 ? 16 : Theme.margin
    readonly property bool checking: overview.ready && !answers.readinessKnown && !answers.readinessUnavailable
    readonly property bool readyToAnswer: overview.ready && answers.readyToAnswer
    signal answersRequested

    padding: gutter
    contentWidth: availableWidth
    clip: true

    Timer {
        running: page.visible && page.answers.ready
        triggeredOnStart: true
        repeat: true
        interval: page.readyToAnswer ? 8000 : 2000
        onTriggered: {
            page.overview.refresh(); // qmllint disable compiler
            page.answers.refreshOverviewReadiness(); // qmllint disable compiler
        }
    }

    ColumnLayout {
        width: Math.min(Theme.workspaceWidth, page.availableWidth)
        x: (page.availableWidth - width) / 2
        spacing: Theme.gap

        RowLayout {
            Layout.fillWidth: true
            spacing: 12

            PageTitle {
                Layout.fillWidth: true
                text: qsTr("Overview")
            }

            ActionButton {
                Layout.alignment: Qt.AlignRight
                objectName: "askQuestionFromOverview"
                visible: page.overview.ready || page.overview.managed
                highlighted: true
                text: {
                    if (!page.overview.ready)
                        return qsTr("Restart backend");
                    if (page.answers.readinessUnavailable)
                        return qsTr("Retry");
                    return page.readyToAnswer ? qsTr("Ask a question") : qsTr("Continue in Answers");
                }
                enabled: page.overview.ready ? (page.answers.readinessKnown || page.answers.readinessUnavailable) : page.overview.canRestart
                onClicked: {
                    if (!page.overview.ready) {
                        page.overview.restart(); // qmllint disable compiler
                    } else if (page.answers.readinessUnavailable) {
                        page.answers.refreshOverviewReadiness(); // qmllint disable compiler
                    } else {
                        page.answersRequested();
                    }
                }
            }
        }

        SurfaceGroup {
            Layout.fillWidth: true

            contentItem: RowLayout {
                spacing: 12

                Item {
                    Layout.preferredWidth: 28
                    Layout.preferredHeight: 28
                    Accessible.ignored: true

                    BusyIndicator {
                        id: spinner
                        anchors.centerIn: parent
                        width: 26
                        height: 26
                        visible: (page.overview.busy && !page.overview.ready) || page.checking || (page.overview.ready && page.answers.readinessWaiting && page.answers.readinessProgress < 0)
                        running: visible
                    }
                    Label {
                        anchors.centerIn: parent
                        visible: !spinner.visible
                        text: page.readyToAnswer ? "✓" : "ⓘ"
                        color: page.readyToAnswer ? Theme.statusReady : Theme.statusWaiting
                        font.pixelSize: 21
                        Accessible.ignored: true
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 5

                    Label {
                        Layout.fillWidth: true
                        objectName: "overviewAnswerStatus"
                        text: {
                            if (!page.overview.ready)
                                return page.overview.serviceState;
                            if (page.readyToAnswer)
                                return qsTr("Ready to answer");
                            if (page.answers.readinessUnavailable)
                                return qsTr("Couldn’t check answer readiness.");
                            return page.answers.readinessMessage || qsTr("Checking answer readiness…");
                        }
                        font.weight: Font.DemiBold
                        font.pixelSize: 16
                        textFormat: Text.PlainText
                        wrapMode: Text.WordWrap
                    }
                    Label {
                        Layout.fillWidth: true
                        visible: page.overview.ready && text.length > 0
                        text: page.answers.selectedBranch && page.answers.readinessWaiting ? [page.answers.selectedBranch, page.answers.readinessDetail].filter(Boolean).join("\n") : page.answers.readinessDetail
                        textFormat: Text.PlainText
                        wrapMode: Text.WordWrap
                        color: Theme.muted
                    }
                    ProgressBar {
                        Layout.fillWidth: true
                        visible: page.overview.ready && page.answers.readinessProgress >= 0
                        value: Math.max(0, page.answers.readinessProgress)
                        Accessible.name: qsTr("Download progress")
                    }
                }
            }
        }

        SurfaceGroup {
            Layout.fillWidth: true
            visible: page.overview.ready && page.answers.searchableBranches.length > 0
            title: qsTr("Searchable branches")

            contentItem: ColumnLayout {
                spacing: 6

                Repeater {
                    model: page.answers.searchableBranches

                    ColumnLayout {
                        id: branchRow
                        required property string modelData
                        required property int index

                        Layout.fillWidth: true
                        spacing: 6

                        SurfaceDivider {
                            visible: branchRow.index > 0
                            Layout.fillWidth: true
                        }
                        Label {
                            Layout.fillWidth: true
                            objectName: "overviewSearchableBranch"
                            text: branchRow.modelData
                            textFormat: Text.PlainText
                            elide: Text.ElideMiddle
                        }
                    }
                }
            }
        }

        SurfaceGroup {
            Layout.fillWidth: true
            visible: page.overview.ready
            title: qsTr("Local corpus")

            contentItem: ColumnLayout {
                spacing: 8

                MetricRow {
                    title: qsTr("Searchable documents")
                    value: page.overview.indexedDocuments.toLocaleString(Qt.locale(), "f", 0)
                }
                SurfaceDivider {
                    visible: collected.visible
                }
                MetricRow {
                    id: collected
                    title: qsTr("Collected documents")
                    value: page.overview.collectedDocuments
                    visible: value.length > 0
                }
                SurfaceDivider {}
                MetricRow {
                    objectName: "backendState"
                    title: qsTr("Local backend")
                    value: qsTr("Connected")
                }
            }
        }
    }
}
