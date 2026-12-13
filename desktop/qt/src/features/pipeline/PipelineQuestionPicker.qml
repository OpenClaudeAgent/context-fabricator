pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Popup {
    id: questionPicker

    required property list<pipelineQuestionRow> questions
    signal picked(int suite, int index, string query)

    readonly property list<pipelineQuestionRow> matches: {
        const terms = filter.text.toLowerCase().trim().split(/\s+/);
        return questions.filter(row => {
            const searchable = [row.title, row.query, row.source].join(" ").toLowerCase();
            return terms.every(term => searchable.includes(term));
        });
    }

    padding: 10
    modal: true
    dim: false
    focus: true
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
    onOpened: {
        filter.clear();
        filter.forceActiveFocus();
    }

    function pick(index: int): void {
        if (index < 0 || index >= matches.length)
            return;
        const row = matches[index];
        picked(row.suite, row.index, row.query);
        close();
    }

    background: Rectangle {
        color: Theme.raised
        radius: Theme.controlRadius
        border.color: Theme.outline
    }

    contentItem: ColumnLayout {
        spacing: 8

        SurfaceInput {
            id: filter
            objectName: "pipelineQuestionFilter"
            Layout.fillWidth: true
            placeholderText: qsTr("Search questions")
            Accessible.name: placeholderText
            Keys.onDownPressed: {
                if (choices.count > 0) {
                    choices.currentIndex = 0;
                    choices.forceActiveFocus();
                }
            }
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            Label {
                objectName: "pipelineQuestionEmpty"
                anchors.centerIn: parent
                visible: choices.count === 0
                text: qsTr("No matching questions")
                color: Theme.muted
            }

            ListView {
                id: choices
                anchors.fill: parent
                clip: true
                model: questionPicker.matches
                keyNavigationEnabled: true
                ScrollBar.vertical: ScrollBar {}

                Keys.onReturnPressed: questionPicker.pick(currentIndex)
                Keys.onEnterPressed: questionPicker.pick(currentIndex)

                delegate: ItemDelegate {
                    id: choice
                    required property int index
                    required property pipelineQuestionRow modelData
                    objectName: "pipelineQuestionChoice-" + index
                    width: ListView.view.width
                    implicitHeight: 72
                    rightPadding: 14
                    highlighted: choices.activeFocus && ListView.isCurrentItem
                    hoverEnabled: true
                    Accessible.name: modelData.query
                    ToolTip.visible: hovered && preview.truncated
                    ToolTip.text: modelData.query
                    onClicked: questionPicker.pick(index)

                    contentItem: ColumnLayout {
                        spacing: 3

                        RowLayout {
                            Layout.fillWidth: true
                            Label {
                                Layout.fillWidth: true
                                text: choice.modelData.title
                                textFormat: Text.PlainText
                                font.weight: Font.DemiBold
                                elide: Text.ElideRight
                            }
                            Label {
                                Layout.maximumWidth: choice.width * 0.44
                                text: choice.modelData.source
                                textFormat: Text.PlainText
                                color: Theme.muted
                                elide: Text.ElideMiddle
                            }
                        }

                        Label {
                            id: preview
                            Layout.fillWidth: true
                            Layout.preferredHeight: 36
                            text: choice.modelData.query
                            textFormat: Text.PlainText
                            color: Theme.muted
                            wrapMode: Text.Wrap
                            maximumLineCount: 2
                            elide: Text.ElideRight
                        }
                    }
                    background: Rectangle {
                        radius: Theme.controlRadius
                        color: choice.highlighted ? Theme.selection : choice.hovered ? Theme.hovered : "transparent"
                    }
                }
            }
        }
    }
}
