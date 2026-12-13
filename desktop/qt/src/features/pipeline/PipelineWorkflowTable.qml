pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ColumnLayout {
    id: table

    required property list<benchmarkWorkflowRow> rows
    required property bool busy
    property string selectedRepository: ""
    readonly property list<string> repositories: {
        const names = [];
        for (let index = 0; index < rows.length; ++index) {
            const name = rows[index].repository;
            if (!names.includes(name))
                names.push(name);
        }
        return names.sort();
    }
    readonly property int repositoryIndex: Math.max(0, repositories.indexOf(selectedRepository))
    readonly property list<benchmarkWorkflowRow> visibleRows: {
        const selected = repositories[repositoryIndex];
        const matches = [];
        for (let index = 0; index < rows.length; ++index) {
            const row = rows[index];
            if (row.repository === selected)
                matches.push(row);
        }
        return matches;
    }
    readonly property bool wide: width >= 690
    readonly property int runWidth: 150
    readonly property int commitWidth: 82
    readonly property int toggleWidth: 66
    signal workflowToggled(string key, bool active)

    spacing: 8

    LocalizedComboBox {
        visible: !table.wide
        Layout.fillWidth: true
        labels: table.repositories
        selectedIndex: table.repositoryIndex
        Accessible.name: qsTr("Repository")
        onActivated: table.selectedRepository = table.repositories[currentIndex]
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: 12

        SurfaceGroup {
            visible: table.wide
            title: qsTr("Repository")
            Layout.preferredWidth: Math.min(284, table.width * 0.28)
            Layout.alignment: Qt.AlignTop

            ColumnLayout {
                anchors.fill: parent
                spacing: 3

                Repeater {
                    model: table.repositories
                    delegate: ItemDelegate {
                        id: repository

                        required property int index
                        required property string modelData
                        Layout.fillWidth: true
                        implicitHeight: 34
                        objectName: "pipelineWorkflowRepository-" + modelData
                        highlighted: table.repositoryIndex === index
                        Accessible.selected: highlighted
                        text: modelData
                        hoverEnabled: true
                        ToolTip.visible: hovered && repositoryName.truncated
                        ToolTip.text: text
                        onClicked: table.selectedRepository = modelData

                        contentItem: Label {
                            id: repositoryName
                            text: repository.text
                            textFormat: Text.PlainText
                            elide: Text.ElideMiddle
                            verticalAlignment: Text.AlignVCenter
                        }
                        background: Rectangle {
                            radius: Theme.controlRadius
                            color: repository.highlighted ? Theme.selection : repository.hovered ? Theme.hovered : "transparent"
                            border.width: repository.visualFocus ? 2 : 0
                            border.color: Theme.accent
                        }
                    }
                }
            }
        }

        SurfaceGroup {
            objectName: "pipelineWorkflowTable"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            Layout.alignment: Qt.AlignTop

            ColumnLayout {
                anchors.fill: parent
                spacing: 0

                RowLayout {
                    Layout.fillWidth: true
                    Layout.bottomMargin: 8

                    Label {
                        Layout.fillWidth: true
                        text: qsTr("Workflow Runs")
                        font.weight: Font.DemiBold
                        elide: Text.ElideRight
                    }
                    Label {
                        visible: table.wide
                        Layout.preferredWidth: table.runWidth
                        text: qsTr("Run / attempt")
                        color: Theme.muted
                        elide: Text.ElideRight
                    }
                    Label {
                        visible: table.wide
                        Layout.preferredWidth: table.commitWidth
                        text: qsTr("Commit")
                        color: Theme.muted
                        elide: Text.ElideRight
                    }
                    Label {
                        Layout.preferredWidth: table.toggleWidth
                        horizontalAlignment: Text.AlignRight
                        text: qsTr("Status")
                        color: Theme.muted
                        elide: Text.ElideRight
                    }
                }

                Repeater {
                    model: table.visibleRows
                    delegate: ColumnLayout {
                        id: workflow

                        required property int index
                        required property benchmarkWorkflowRow modelData
                        Layout.fillWidth: true
                        spacing: 0

                        SurfaceDivider {}

                        RowLayout {
                            Layout.fillWidth: true
                            Layout.minimumHeight: 46

                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 2

                                Label {
                                    Layout.fillWidth: true
                                    text: workflow.modelData.workflow
                                    textFormat: Text.PlainText
                                    elide: Text.ElideRight
                                    ToolTip.visible: truncated && workflowHover.hovered
                                    ToolTip.text: text
                                    HoverHandler {
                                        id: workflowHover
                                    }
                                }
                                Label {
                                    visible: !table.wide
                                    Layout.fillWidth: true
                                    text: workflow.modelData.runAttempt + " · " + workflow.modelData.commit.slice(0, 8)
                                    textFormat: Text.PlainText
                                    elide: Text.ElideRight
                                    color: Theme.muted
                                    font.family: Theme.fixedFont
                                }
                            }
                            Label {
                                visible: table.wide
                                Layout.preferredWidth: table.runWidth
                                text: workflow.modelData.runAttempt
                                textFormat: Text.PlainText
                                color: Theme.muted
                                font.family: Theme.fixedFont
                                elide: Text.ElideRight
                                ToolTip.visible: truncated && runHover.hovered
                                ToolTip.text: text
                                HoverHandler {
                                    id: runHover
                                }
                            }
                            Label {
                                visible: table.wide
                                Layout.preferredWidth: table.commitWidth
                                text: workflow.modelData.commit.slice(0, 8)
                                textFormat: Text.PlainText
                                color: Theme.muted
                                font.family: Theme.fixedFont
                                ToolTip.visible: text.length > 0 && commitHover.hovered
                                ToolTip.text: workflow.modelData.commit
                                HoverHandler {
                                    id: commitHover
                                }
                            }
                            Item {
                                Layout.preferredWidth: table.toggleWidth
                                Layout.preferredHeight: activeSwitch.implicitHeight

                                Switch {
                                    id: activeSwitch
                                    objectName: "pipelineWorkflowSwitch-" + workflow.index
                                    anchors.right: parent.right
                                    anchors.verticalCenter: parent.verticalCenter
                                    checked: workflow.modelData.active
                                    enabled: !table.busy
                                    palette.dark: Theme.accent
                                    Accessible.name: workflow.modelData.title
                                    onToggled: table.workflowToggled(workflow.modelData.key, checked)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
