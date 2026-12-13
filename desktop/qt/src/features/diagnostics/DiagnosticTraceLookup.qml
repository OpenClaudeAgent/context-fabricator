pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls

SurfaceDialog {
    id: lookup

    signal traceSelected(string traceId)

    property string pendingId
    readonly property string normalizedId: traceInput.text.trim().toLowerCase()
    readonly property bool validId: /^[a-f0-9]{32}$/.test(normalizedId)

    function submit(): void {
        if (validId) {
            pendingId = normalizedId;
            accept();
        }
    }

    parent: Overlay.overlay
    anchors.centerIn: parent
    width: Math.min(320, parent.width - 32)
    modal: true
    closePolicy: Popup.CloseOnEscape
    horizontalPadding: 14
    topPadding: 0
    bottomPadding: 0
    title: qsTr("Open Trace")
    objectName: "diagnosticTraceLookup"

    onAboutToShow: {
        traceInput.clear();
        pendingId = "";
    }
    onOpened: traceInput.forceActiveFocus()
    onClosed: {
        if (pendingId !== "")
            lookup.traceSelected(pendingId);
    }

    header: Label {
        text: lookup.title
        color: Theme.text
        font.pixelSize: 16
        font.weight: Font.DemiBold
        padding: 14
        bottomPadding: 8
        Accessible.role: Accessible.Heading
    }

    background: Rectangle {
        color: Theme.surface
        border.color: Theme.outline
        radius: 16
    }

    contentItem: SurfaceInput {
        id: traceInput

        objectName: "diagnosticTraceId"
        placeholderText: qsTr("Trace ID")
        Accessible.name: placeholderText
        inputMethodHints: Qt.ImhNoAutoUppercase | Qt.ImhNoPredictiveText | Qt.ImhPreferLatin
        onAccepted: lookup.submit()
    }

    footer: DialogActions {
        padding: 14
        topPadding: 10
        background: null

        ActionButton {
            objectName: "cancelDiagnosticTrace"
            text: qsTr("Cancel")
            DialogButtonBox.buttonRole: DialogButtonBox.ActionRole
            onClicked: lookup.reject()
        }

        ActionButton {
            objectName: "confirmOpenDiagnosticTrace"
            text: qsTr("Open")
            highlighted: true
            enabled: lookup.validId
            DialogButtonBox.buttonRole: DialogButtonBox.ActionRole
            onClicked: lookup.submit()
        }
    }
}
