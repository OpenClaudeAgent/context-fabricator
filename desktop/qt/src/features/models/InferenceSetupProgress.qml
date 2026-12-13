pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

SurfaceGroup {
    id: status

    required property InferenceSetup workflow
    required property libraryModel model
    signal chooseArchive
    signal cancelWaitingRequested

    contentItem: ColumnLayout {
        spacing: 8
        Label {
            Layout.fillWidth: true
            objectName: "setupActiveModel"
            text: status.model.profile !== "" ? status.model.label : status.workflow.activeProfile
            visible: text !== ""
            textFormat: Text.PlainText
            font.weight: Font.DemiBold
            wrapMode: Text.Wrap
        }
        Label {
            Layout.fillWidth: true
            objectName: "setupPhase"
            text: status.workflow.statusText
            color: Theme.muted
            wrapMode: Text.Wrap
        }
        Label {
            Layout.fillWidth: true
            visible: status.workflow.transferring && status.model.profile !== ""
            objectName: "setupProgressBytes"
            text: qsTranslate("InferenceSetupDialog", "%1 of %2").arg(status.model.partialSize).arg(status.model.size)
            color: Theme.muted
            wrapMode: Text.Wrap
        }
        ProgressBar {
            Layout.fillWidth: true
            visible: status.workflow.inProgress && !status.workflow.waitingForArchive
            objectName: "setupProgress"
            value: status.model.progress
            indeterminate: !status.workflow.transferring || !status.model.determinate
            Accessible.name: status.workflow.statusText
        }
        SetupModelSource {
            model: status.model
        }
        Label {
            Layout.fillWidth: true
            visible: text !== ""
            text: status.workflow.statusError
            textFormat: Text.PlainText
            color: Theme.danger
            wrapMode: Text.Wrap
        }
        Flow {
            Layout.fillWidth: true
            visible: status.workflow.waitingForArchive
            spacing: 6
            ActionButton {
                text: qsTranslate("InferenceSetupDialog", "Choose Runtime ZIP…")
                onClicked: status.chooseArchive()
            }
            ActionButton {
                text: qsTranslate("InferenceSetupDialog", "Cancel Waiting Setup…")
                onClicked: status.cancelWaitingRequested()
            }
        }
    }
}
