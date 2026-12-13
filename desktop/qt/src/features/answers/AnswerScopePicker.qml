pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

RowLayout {
    id: picker

    required property Answers answers
    required property GitHubConnector github

    spacing: 12

    Label {
        text: qsTr("Search in")
        color: Theme.muted
    }
    Item {
        Layout.fillWidth: true
    }
    ActionButton {
        id: trigger

        Layout.maximumWidth: Math.max(0, picker.width - 90)
        objectName: "answersBranch"
        text: picker.answers.selectedBranch || qsTr("All sources")
        enabled: picker.answers.ready && !picker.answers.busy
        Accessible.name: qsTr("Search in")
        Accessible.description: text
        ToolTip.text: text
        ToolTip.visible: hovered && (repositoryName.truncated || branchName.truncated)
        onClicked: options.open()

        contentItem: RowLayout {
            spacing: 6

            Label {
                id: repositoryName
                Layout.fillWidth: true
                text: picker.answers.scopeRepositoryName || qsTr("All sources")
                textFormat: Text.PlainText
                elide: Text.ElideMiddle
                color: trigger.enabled ? Theme.text : Theme.disabled
            }
            Label {
                text: "·"
                visible: branchName.visible
                color: Theme.muted
                Accessible.ignored: true
            }
            Label {
                id: branchName
                Layout.maximumWidth: Math.max(72, trigger.width * 0.44)
                text: picker.answers.scopeBranchName
                visible: text.length > 0
                textFormat: Text.PlainText
                elide: Text.ElideMiddle
                color: Theme.muted
            }
            Label {
                text: "⌄"
                color: Theme.muted
                Accessible.ignored: true
            }
        }

        Popup {
            id: options

            parent: trigger
            width: Math.min(360, Overlay.overlay.width - 24)
            height: Math.min(256, Overlay.overlay.height - 24)
            margins: 12
            x: trigger.width - width
            y: trigger.height + 4
            padding: 10
            modal: true
            dim: false
            focus: true
            closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside

            readonly property list<string> terms: filter.text.toLowerCase().trim().split(/\s+/)
            readonly property bool showsAll: terms.every(term => qsTr("All sources").toLowerCase().includes(term))
            readonly property list<gitHubRepositoryEntry> matches: picker.github.answerBranches.filter(entry => {
                const label = (entry.name + " " + entry.branch).toLowerCase();
                return options.terms.every(term => label.includes(term));
            })

            function choose(entry: gitHubRepositoryEntry): void {
                picker.answers.selectBranch(entry.identifier, entry.name, entry.branch); // qmllint disable compiler
                close();
            }

            function chooseAll(): void {
                picker.answers.clearBranch(); // qmllint disable compiler
                close();
            }

            onOpened: {
                filter.clear();
                choices.currentIndex = -1;
                filter.forceActiveFocus();
                picker.github.reload(); // qmllint disable compiler
            }

            background: Rectangle {
                color: Theme.raised
                border.color: Theme.outline
                radius: Theme.controlRadius
            }

            contentItem: ColumnLayout {
                spacing: 6

                SurfaceInput {
                    id: filter

                    Layout.fillWidth: true
                    objectName: "answerScopeFilter"
                    placeholderText: qsTr("Filter repositories and branches")
                    Accessible.name: placeholderText
                    onAccepted: {
                        if (options.showsAll && options.matches.length === 0)
                            options.chooseAll();
                        else if (!options.showsAll && options.matches.length === 1)
                            options.choose(options.matches[0]);
                    }
                    Keys.onDownPressed: {
                        if (choices.count > 0) {
                            choices.currentIndex = 0;
                            choices.forceActiveFocus();
                        }
                    }
                }

                ActionButton {
                    Layout.fillWidth: true
                    visible: options.showsAll
                    objectName: "answerScopeAll"
                    text: qsTr("All sources")
                    highlighted: picker.answers.selectedBranch.length === 0
                    onClicked: options.chooseAll()
                }

                Item {
                    Layout.fillWidth: true
                    Layout.fillHeight: true

                    PanelState {
                        anchors.fill: parent
                        visible: options.matches.length === 0
                        objectName: "answerScopeEmpty"
                        loading: picker.github.busy
                        message: {
                            if (loading)
                                return qsTr("Loading repositories…");
                            if (!picker.github.ready)
                                return qsTr("Couldn’t load repositories.");
                            return filter.text.trim().length === 0 ? qsTr("No repositories added") : qsTr("No matching branches");
                        }
                    }

                    ListView {
                        id: choices

                        anchors.fill: parent
                        clip: true
                        model: options.matches
                        keyNavigationEnabled: true
                        ScrollBar.vertical: ScrollBar {}

                        Keys.onReturnPressed: {
                            if (currentIndex >= 0)
                                options.choose(options.matches[currentIndex]);
                        }
                        Keys.onEnterPressed: {
                            if (currentIndex >= 0)
                                options.choose(options.matches[currentIndex]);
                        }

                        delegate: ItemDelegate {
                            id: choice

                            required property gitHubRepositoryEntry modelData
                            readonly property bool selected: modelData.identifier === picker.answers.scopeRepositoryId && modelData.branch === picker.answers.scopeBranchName
                            objectName: "answerScopeBranch-" + modelData.identifier
                            width: ListView.view.width
                            highlighted: selected || (choices.activeFocus && ListView.isCurrentItem)
                            hoverEnabled: true
                            Accessible.name: modelData.name
                            Accessible.description: modelData.branch
                            Accessible.selected: selected
                            ToolTip.text: modelData.name + " · " + modelData.branch
                            ToolTip.visible: hovered
                            onClicked: options.choose(modelData)

                            contentItem: RowLayout {
                                spacing: 8

                                Label {
                                    Layout.preferredWidth: 14
                                    text: choice.selected ? "✓" : ""
                                    color: Theme.accent
                                    Accessible.ignored: true
                                }
                                Label {
                                    Layout.fillWidth: true
                                    text: choice.modelData.name
                                    textFormat: Text.PlainText
                                    elide: Text.ElideMiddle
                                }
                                Label {
                                    Layout.maximumWidth: choice.width * 0.42
                                    text: choice.modelData.branch
                                    textFormat: Text.PlainText
                                    color: Theme.muted
                                    elide: Text.ElideMiddle
                                }
                            }
                            background: Rectangle {
                                color: choice.highlighted ? Theme.selection : choice.hovered ? Theme.hovered : "transparent"
                                radius: Theme.controlRadius
                            }
                        }
                    }
                }
            }
        }
    }
}
