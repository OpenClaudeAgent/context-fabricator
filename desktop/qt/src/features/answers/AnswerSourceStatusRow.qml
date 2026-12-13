pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

RowLayout {
    id: row

    required property answerSourceEntry source
    required property bool nameVisible
    required property bool retryPending
    property bool showsRepositorySettings: false
    required property double now
    signal retryRequested(string identifier, string branch)
    signal repositorySettingsRequested
    readonly property color indicator: {
        switch (source.state) {
        case "ready":
            return Theme.statusReady;
        case "failed":
        case "unavailable":
        case "empty":
            return Theme.statusWaiting;
        default:
            return Theme.muted;
        }
    }

    spacing: 10
    function status(): string {
        switch (source.state) {
        case "preparing":
            return qsTr("Preparing local copy");
        case "ready":
            return qsTr("Local copy indexed");
        case "refreshing":
            return qsTr("Refreshing");
        case "waiting":
            return qsTr("Retry scheduled");
        case "failed":
            return qsTr("Refresh failed");
        case "unavailable":
            return qsTr("Read access required");
        case "empty":
            return qsTr("This branch has no searchable files.");
        default:
            return "";
        }
    }

    function age(publishedAt: double): string {
        const minutes = Math.max(0, Math.floor((now - publishedAt) / 60000));
        if (minutes === 0)
            return qsTr("Just now");
        if (minutes < 60)
            return qsTr("%1 min ago").arg(minutes.toLocaleString(Qt.locale(), "f", 0));
        if (minutes < 1440)
            return qsTr("%1 hr ago").arg(Math.floor(minutes / 60).toLocaleString(Qt.locale(), "f", 0));
        return qsTr("%1 d ago").arg(Math.floor(minutes / 1440).toLocaleString(Qt.locale(), "f", 0));
    }

    function detail(): string {
        if (source.commit !== "") {
            const hash = source.commit.slice(0, 10);
            if (source.state !== "ready")
                return " · " + qsTr("Using local copy") + " " + hash;
            return " · " + hash + (source.publishedAt >= 0 ? " · " + age(source.publishedAt) : "");
        }
        if (source.stagedFiles > 0)
            return " · " + qsTr("Files prepared") + " " + source.stagedFiles.toLocaleString(Qt.locale(), "f", 0);
        return "";
    }

    Rectangle {
        Layout.preferredWidth: 7
        Layout.preferredHeight: 7
        radius: 4
        color: row.indicator
        Accessible.ignored: true
    }
    ColumnLayout {
        Layout.fillWidth: true
        spacing: 2

        Label {
            Layout.fillWidth: true
            visible: row.nameVisible
            text: row.source.name + " · " + row.source.branch
            textFormat: Text.PlainText
            elide: Text.ElideMiddle
            font.weight: Font.Medium
        }
        Label {
            Layout.fillWidth: true
            objectName: "answerSourceStatus-" + row.source.identifier
            text: row.status() + row.detail()
            textFormat: Text.PlainText
            color: row.indicator
            wrapMode: Text.Wrap
            font.pixelSize: 13
        }
    }
    ActionButton {
        visible: row.source.canRetry || row.showsRepositorySettings
        enabled: !row.retryPending
        objectName: row.source.canRetry ? "answerSourceRetry-" + row.source.identifier : "resumeAnswer"
        text: row.source.canRetry ? qsTr("Retry") : qsTr("Repository Settings…")
        onClicked: {
            if (row.source.canRetry)
                row.retryRequested(row.source.identifier, row.source.branch);
            else
                row.repositorySettingsRequested();
        }
    }
}
