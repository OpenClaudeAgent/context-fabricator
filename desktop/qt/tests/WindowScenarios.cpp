#include "AnswerResult.h"
#include "Answers.h"
#include "HubCatalog.h"
#include "Session.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QElapsedTimer>
#include <QtCore/QFile>
#include <QtCore/QJsonDocument>
#include <QtCore/QJsonObject>
#include <QtCore/QSettings>
#include <QtCore/QTemporaryFile>
#include <QtCore/QTimer>
#include <QtCore/QUrl>
#include <QtCore/QtMath>
#include <QtGui/QGuiApplication>
#include <QtGui/QImage>
#include <QtGui/QStyleHints>
#include <QtNetwork/QNetworkAccessManager>
#include <QtNetwork/QNetworkProxy>
#include <QtNetwork/QNetworkReply>
#include <QtQml/QQmlListReference>
#include <QtQuick/QQuickItem>
#include <QtQuick/QQuickWindow>
#include <QtTest/QSignalSpy>
#include <QtTest/QTest>

#include <algorithm>

namespace {

template <typename Probe> auto await(Probe probe, const char *description, int limit = 18000) {
    QElapsedTimer elapsed;
    elapsed.start();
    do {
        if (auto value = probe())
            return value;
        QTest::qWait(20);
    } while (elapsed.elapsed() < limit);
    qFatal("Expected %s", description);
}

QQuickItem *find(QQuickItem *root, const QString &name) {
    if (!root->isVisible())
        return nullptr;
    if (root->objectName() == name)
        return root;
    for (auto *child : root->childItems())
        if (auto *match = find(child, name))
            return match;
    return nullptr;
}

QQuickItem *item(QQuickWindow &window, const char *name) {
    return await([&] { return find(window.contentItem(), QString::fromUtf8(name)); }, name);
}

void click(QQuickWindow &window, const char *name) {
    auto *control = item(window, name);
    QPointF point;
    await(
        [&] {
            point = control->mapToScene(QPointF(control->width() / 2, control->height() / 2));
            return control->isEnabled() && control->width() > 0 && control->height() > 0 &&
                   QRectF(0, 0, window.width(), window.height()).contains(point);
        },
        name);
    QTest::mouseClick(&window, Qt::LeftButton, Qt::NoModifier, point.toPoint());
}

void capture(QQuickWindow &window, const char *filename) {
    QTest::qWait(130);
    const auto path =
        qEnvironmentVariable("CTXFAB_WINDOW_EVIDENCE") + '/' + QString::fromUtf8(filename);
    const auto frame = window.grabWindow();
    if (!frame.save(path))
        qFatal("Could not capture %s", filename);

    // Sample the drawn surfaces. Small bright areas are expected for text and icons.
    const auto sample = frame.scaled(160, 160, Qt::KeepAspectRatio);
    int bright = 0;
    for (int y = 0; y < sample.height(); ++y) {
        for (int x = 0; x < sample.width(); ++x) {
            bright += qGray(sample.pixel(x, y)) >= 160;
        }
    }
    const int pixels = sample.width() * sample.height();
    if (bright * 10 > pixels || bright == 0)
        qFatal("%s must show visible content on dark surfaces (%d/%d bright pixels)", filename,
               bright, pixels);
}

QRectF sceneBounds(QQuickItem &item) {
    return item.mapRectToScene(QRectF(0, 0, item.width(), item.height()));
}

void requireCentered(QQuickItem &panel, QQuickItem &content) {
    await(
        [&] {
            const auto bounds = sceneBounds(panel);
            const auto delta = sceneBounds(content).center() - bounds.center();
            return bounds.height() > 64 && content.height() > 0 && qAbs(delta.x()) < 2 &&
                   qAbs(delta.y()) < 2;
        },
        "placeholder centered in the available panel");
}

void verifySetupEmbeddingAlignment(QQuickWindow &window) {
    click(window, "setupAnswersFromLibrary");
    auto *toggle = item(window, "setupOptionalEmbedding");
    auto *row = item(window, "setupSemanticSearchRow");
    auto *review = item(window, "reviewInferenceSetup");
    auto *dialog =
        await([&] { return window.findChild<QObject *>("inferenceSetupDialog"); }, "setup dialog");
    // The right-to-left footer Flow can still be laying out after the dialog opens.
    await(
        [&] {
            const auto right = dialog->property("x").toReal() + dialog->property("width").toReal() -
                               dialog->property("rightPadding").toReal();
            return dialog->property("opened").toBool() && review->width() > 0 &&
                   qAbs(sceneBounds(*review).right() - right) <= 1;
        },
        "setup footer aligned against the right margin");
    await(
        [&] {
            return row->width() > 0 && toggle->width() > 0 &&
                   qAbs(sceneBounds(*toggle).right() - sceneBounds(*row).right()) <= 2;
        },
        "right-aligned semantic search switch");
    const auto footer = sceneBounds(*review);
    click(window, "setupOptionalEmbedding");
    item(window, "setupAutomaticEmbedding");
    await([&] { return toggle->property("checked").toBool(); }, "semantic search enabled");
    capture(window, "09d-model-setup-semantic-search.png");
    if (sceneBounds(*review) != footer)
        qFatal("Enabling semantic search moved the setup footer");
    QTest::keyClick(&window, Qt::Key_Escape);
    await([&] { return !find(window.contentItem(), "setupOptionalEmbedding"); }, "closed setup");
}

void type(QQuickWindow &window, const QByteArray &text) {
    for (char key : text)
        QTest::keyClick(&window, key);
}

void ask(QQuickWindow &window, const QByteArray &question) {
    click(window, "answersTab");
    click(window, "answerQuestion");
    auto *editor = item(window, "answerQuestion");
    if (!QMetaObject::invokeMethod(editor, "selectAll"))
        qFatal("Could not select the previous question");
    type(window, question);
    click(window, "askLocally");
}

void assertTraceOpened(QQuickWindow &window) {
    auto *requests = window.property("answerRequests").value<QObject *>();
    auto *inspector = window.property("traceInspector").value<QObject *>();
    const auto trace = requests->property("latestTraceId").toString();
    if (trace.size() != 32)
        qFatal("The latest request has no trace");
    click(window, "viewLatestAnswerTrace");
    await([&] { return inspector->property("traceId").toString() == trace; }, "exact latest trace");
    item(window, "traceInspectorId");
}

void verifyTraceLookup(QQuickWindow &window) {
    auto *requests = window.property("answerRequests").value<QObject *>();
    auto *inspector = window.property("traceInspector").value<QObject *>();
    const auto trace = requests->property("latestTraceId").toString();
    click(window, "openDiagnosticTrace");
    auto *input = item(window, "diagnosticTraceId");
    auto *confirm = item(window, "confirmOpenDiagnosticTrace");
    if (confirm->isEnabled())
        qFatal("Empty trace ID can be submitted");
    input->setProperty("text", QStringLiteral(" ") + trace.toUpper() + QStringLiteral(" "));
    click(window, "confirmOpenDiagnosticTrace");
    await([&] { return inspector->property("traceId").toString() == trace; },
          "normalized trace ID");
    item(window, "traceInspectorId");
    click(window, "traceInspectorClose");
}

void verifyDiagnosticRequests(QQuickWindow &window) {
    click(window, "diagnosticsTab");
    click(window, "diagnosticUsageTab");
    auto *usageState = item(window, "diagnosticsPanelState");
    requireCentered(*usageState, *item(window, "diagnosticsPanelStateContent"));
    capture(window, "32-diagnostics-usage-empty.png");
    click(window, "diagnosticRequestsTab");
    click(window, "overviewTab");
    click(window, "askQuestionFromOverview");
    item(window, "answerQuestion");
    ask(window, "What is the retry delay?");
    const auto *answer = item(window, "answerResultText");
    await([answer] { return answer->property("text").toString().contains("47 seconds"); },
          "answer from the fixture corpus");
    capture(window, "18b-answers-wide.png");
    click(window, "diagnosticsTab");
    if (item(window, "diagnosticLatestAnswerQuestion")->property("text").toString() !=
        "What is the retry delay?")
        qFatal("Latest request lost its question");
    capture(window, "01-latest.png");
    assertTraceOpened(window);
    capture(window, "02-exact-trace.png");
    click(window, "traceInspectorClose");
    verifyTraceLookup(window);

    ask(window, "Hold retry cooldown");
    requireCentered(*item(window, "answerPanelState"), *item(window, "answerPanelStateContent"));
    capture(window, "36-answers-loading.png");
    click(window, "diagnosticsTab");
    item(window, "diagnosticAnswerInProgress");
    if (find(window.contentItem(), "latestAnswerRequest"))
        qFatal("A stale request is shown while the new question is pending");
    capture(window, "03-pending.png");
    click(window, "answersTab");
    click(window, "cancelAnswer");
    click(window, "diagnosticsTab");
    await(
        [&] {
            auto *question = find(window.contentItem(), "diagnosticLatestAnswerQuestion");
            return question && question->property("text").toString() == "Hold retry cooldown";
        },
        "cancelled latest request");

    ask(window, "orbitalzebramarker");
    item(window, "answerResultText");
    click(window, "diagnosticsTab");
    auto *requests = window.property("answerRequests").value<QObject *>();
    await([&] { return requests->property("latestAbstained").toBool(); },
          "abstained latest request");
    capture(window, "04-abstained-and-history.png");
}

void verifyCompactDiagnostics(QQuickWindow &window) {
    auto *language = window.property("appLanguage").value<QObject *>();
    if (!language->setProperty("selection", 2))
        qFatal("Could not apply French to Diagnostics");
    window.resize(460, 650);
    capture(window, "05-compact-fr-dark.png");
    auto *tabs = item(window, "diagnosticTabs");
    const auto *requestsTab = item(window, "diagnosticRequestsTab");
    auto *usageTab = item(window, "diagnosticUsageTab");
    const auto usageCorner =
        usageTab->mapToItem(tabs, QPointF(usageTab->width(), usageTab->height()));
    if (usageCorner.x() > tabs->width() + 1 || usageCorner.y() > tabs->height() ||
        usageTab->mapToScene(QPointF()).y() <= requestsTab->mapToScene(QPointF()).y())
        qFatal("The translated tabs do not fit inside two rows.");
    click(window, "diagnosticUsageTab");
    await([tabs] { return tabs->property("currentIndex").toInt() == 5; },
          "second-row Answer Usage tab");
    usageTab->forceActiveFocus();
    QTest::keyClick(&window, Qt::Key_Right);
    await([tabs] { return tabs->property("currentIndex").toInt() == 0; },
          "keyboard tab navigation");
    if (!requestsTab->property("checked").toBool())
        qFatal("Requests is missing its selected state after keyboard navigation");
    item(window, "diagnosticLatestAnswerQuestion");
    assertTraceOpened(window);
    capture(window, "06-compact-fr-trace.png");
    click(window, "traceInspectorClose");
    window.resize(400, 650);
    const QQmlListReference sections(tabs, "sections");
    if (!sections.isValid() || sections.count() != 6)
        qFatal("The tab bar lost a diagnostic section");
    const auto languages = language->property("options").toStringList();
    if (languages.size() != 9)
        qFatal("Expected system selection and eight interface languages");
    for (int locale = 1; locale < languages.size(); ++locale) {
        if (!language->setProperty("selection", locale) ||
            language->property("selection").toInt() != locale)
            qFatal("Could not switch to interface locale %d", locale);
        QTest::qWait(120);
        QList<QRectF> occupied;
        const QRectF bounds(-0.5, -0.5, tabs->width() + 1, tabs->height() + 1);
        for (qsizetype index = 0; index < sections.count(); ++index) {
            const auto *section = qobject_cast<QQuickItem *>(sections.at(index));
            const auto paintedArea =
                section->mapRectToItem(tabs, QRectF(0, 0, section->width(), section->height()));
            if (!bounds.contains(paintedArea))
                qFatal("A tab clips at 400 px for locale %d: %s", locale,
                       qUtf8Printable(section->property("text").toString()));
            for (const auto &other : occupied)
                if (other.intersects(paintedArea))
                    qFatal("Translated tabs overlap for locale %d", locale);
            occupied.append(paintedArea);
        }
        qInfo() << "All diagnostic tabs fit at 400 px" << languages.at(locale);
    }
}

void verifySettingsLayout(QQuickWindow &window) {
    auto *language = window.property("appLanguage").value<QObject *>();
    if (!language->setProperty("selection", 1))
        qFatal("Could not apply English to the settings window");
    window.resize(1280, 820);
    click(window, "settingsTab");
    const auto *answerLanguage = item(window, "answerLanguage");
    await([answerLanguage] { return answerLanguage->isEnabled(); }, "loaded settings");
    const auto *page = item(window, "settingsPage");
    const auto *column = item(window, "settingsColumn");
    capture(window, "07-settings-wide.png");
    click(window, "answerLanguage");
    const auto *search = item(window, "answerLanguageSearch");
    await([search] { return search->hasActiveFocus(); }, "focused language filter");
    type(window, "japan");
    const auto *preferences = window.property("preferences").value<QObject *>();
    await(
        [preferences] {
            return preferences->property("languageChoices").toStringList().size() == 1;
        },
        "one matching answer language");
    capture(window, "08-settings-language.png");
    QTest::keyClick(&window, Qt::Key_Escape);
    await([&] { return !find(window.contentItem(), "answerLanguageSearch"); }, "dismissed picker");
    const auto center = column->mapToItem(page, QPointF(column->width() / 2, 0));
    if (qAbs(column->width() - 760) > 1 || qAbs(center.x() - page->width() / 2) > 1)
        qFatal("Expected a centered 760 px settings column, found %.1f px wide", column->width());

    if (!language->setProperty("selection", 2))
        qFatal("Could not apply French to the settings window");
    window.resize(460, 650);
    capture(window, "09-settings-compact-fr-dark.png");
    if (qAbs(column->width() - page->property("availableWidth").toReal()) > 1)
        qFatal("The compact settings column does not fill the available space");
    if (find(window.contentItem(), "appearance"))
        qFatal("Settings still shows the obsolete appearance selector");

    click(window, "settingsManageModels");
    item(window, "modelLibraryFilter");
    capture(window, "09b-model-library.png");
    QTest::keyClick(&window, Qt::Key_Escape);
    await([&] { return !find(window.contentItem(), "modelLibraryFilter"); }, "closed library");
    if (!language->setProperty("selection", 1))
        qFatal("Could not apply English to the model library");
    window.resize(1180, 820);
    click(window, "settingsManageModels");
    auto *modelFilter = item(window, "modelLibraryFilter");
    capture(window, "09c-model-library-wide.png");
    click(window, "modelLibraryFilter");
    type(window, "model outside the catalog");
    requireCentered(*item(window, "modelLibraryEmptyState"),
                    *item(window, "modelLibraryEmptyStateContent"));
    capture(window, "33-model-library-empty.png");
    if (!QMetaObject::invokeMethod(modelFilter, "selectAll"))
        qFatal("Could not select the model filter");
    QTest::keyClick(&window, Qt::Key_Backspace);
    verifySetupEmbeddingAlignment(window);
    QTest::keyClick(&window, Qt::Key_Escape);
    await([&] { return !find(window.contentItem(), "modelLibraryFilter"); }, "closed wide library");
}

void openGitHub(QQuickWindow &window) {
    auto *language = window.property("appLanguage").value<QObject *>();
    if (!language->setProperty("selection", 1))
        qFatal("Could not set the connector interface to English");
    window.resize(1280, 820);
    click(window, "connectorsTab");
    auto *provider = item(window, "githubManage");
    if (find(window.contentItem(), QStringLiteral("githubToken")))
        qFatal("The account token field must stay inside the GitHub account dialog");
    const auto *directory = item(window, "connectorDirectoryColumn");
    await([directory] { return qAbs(directory->width() - 760) <= 1; },
          "centered connector directory");
    capture(window, "10-connectors.png");
    provider->forceActiveFocus();
    QTest::keyClick(&window, Qt::Key_Space);
    item(window, "githubConnect");
    const auto *workspace = item(window, "githubWorkspaceColumn");
    await([workspace] { return qAbs(workspace->width() - 760) <= 1; }, "centered GitHub workspace");
    capture(window, "11-github-disconnected.png");
}

void connectGitHubAccount(QQuickWindow &window) {
    click(window, "githubConnect");
    item(window, "githubToken");
    capture(window, "12-github-account.png");
    click(window, "githubToken");
    type(window, "github_pat_fixture_primary");
    click(window, "githubAuthorize");
    auto *github = window.property("github").value<QObject *>();
    await([github] { return github->property("login").toString() == "fixture-user"; },
          "connected GitHub fixture account");
    click(window, "githubAccountDone");
    await([&] { return !find(window.contentItem(), QStringLiteral("githubToken")); },
          "dismissed account dialog");
}

void addGitHubRepositories(QQuickWindow &window) {
    click(window, "githubAddRepository");
    item(window, "githubCandidate/fixture/alpha");
    click(window, "githubMoreCandidates");
    item(window, "githubCandidate/fixture/beta");
    const auto *privateMarker =
        find(window.contentItem(), QStringLiteral("githubCandidateVisibility/fixture/alpha"));
    if (!privateMarker || !privateMarker->property("privateRepository").toBool())
        qFatal("The candidate picker must identify a private repository");
    const auto *publicMarker = item(window, "githubCandidateVisibility/fixture/beta");
    if (publicMarker->property("privateRepository").toBool())
        qFatal("The candidate picker marked a public repository as private");
    click(window, "githubCandidateSearch");
    QTest::keyClick(&window, Qt::Key_Down);
    const auto *alpha = item(window, "githubCandidate/fixture/alpha");
    await([alpha] { return alpha->property("highlighted").toBool(); },
          "keyboard selection in the repository picker");
    capture(window, "13-github-picker.png");
    QTest::keyClick(&window, Qt::Key_Return);
    if (item(window, "githubRepository")->property("text").toString() != "fixture/alpha")
        qFatal("The picker opened the wrong repository");
    click(window, "githubSaveRepository");
    item(window, "githubConfigured/fixture/alpha");

    click(window, "githubAddRepository");
    const auto *more = item(window, "githubMoreCandidates");
    await([more] { return more->isEnabled(); }, "loaded first repository page");
    if (find(window.contentItem(), QStringLiteral("githubCandidate/fixture/alpha")))
        qFatal("A configured repository is still offered in the picker");
    click(window, "githubCandidateUrlMode");
    click(window, "githubCandidateUrl");
    type(window, "fixture/beta");
    capture(window, "14-github-url-entry.png");
    click(window, "githubContinueRepository");
    if (!item(window, "githubActionsFeature")->property("checked").toBool())
        click(window, "githubActionsFeature");
    click(window, "githubSaveRepository");
    item(window, "githubConfigured/fixture/beta");
    if (item(window, "githubConfiguredBranch/fixture/beta")->property("text").toString() != "trunk")
        qFatal("The configured repository row lost its tracked branch");
    if (item(window, "githubConfiguredWarning/fixture/beta")->property("text").toString() !=
        "Actions access unverified")
        qFatal("The configured repository row lost its Actions permission warning");
    await([&] { return !find(window.contentItem(), QStringLiteral("githubRepository")); },
          "closed repository dialog after saving");
}

void verifyConfiguredRepositoryFilter(QQuickWindow &window) {
    window.requestActivate();
    await([&] { return window.isActive(); }, "active GitHub window after closing its dialog");
    auto *back = item(window, "githubBack");
    back->forceActiveFocus();
    await([back] { return back->hasActiveFocus(); }, "focus inside the GitHub workspace");
    QTest::keySequence(&window, QKeySequence::Find);
    const auto *filter = item(window, "githubConfiguredFilter");
    await([filter] { return filter->hasActiveFocus(); },
          "Find shortcut for configured repositories");
    type(window, "BETA");
    if (find(window.contentItem(), QStringLiteral("githubConfigured/fixture/alpha")))
        qFatal("The filter left a nonmatching repository visible");
    capture(window, "15-github-filtered.png");
    click(window, "githubConfigured/fixture/beta");
    const auto *repository = item(window, "githubRepository");
    if (repository->property("text").toString() != "fixture/beta")
        qFatal("The filtered row opened a different repository");
    const auto *sourceSection = item(window, "githubSourcesSection");
    const auto sourceRight = [&] {
        return sourceSection->mapToScene(QPointF(sourceSection->width(), 0)).x() -
               sourceSection->property("rightPadding").toReal();
    };
    const auto alignedRight = [](QQuickItem &control, qreal right) {
        return control.width() > 0 && qAbs(sceneBounds(control).right() - right) < 2;
    };
    await(
        [&] {
            const auto right = sourceRight();
            return alignedRight(*item(window, "githubBranchFilesFeature"), right) &&
                   alignedRight(*item(window, "githubHistoryFeature"), right) &&
                   alignedRight(*item(window, "githubActionsFeature"), right) &&
                   alignedRight(*item(window, "githubGraphFeature"), right) &&
                   alignedRight(*item(window, "githubRepositoryManageToken"), right) &&
                   alignedRight(*item(window, "githubRepositoryCheckAccess"), right);
        },
        "repository source switches and access actions at the right edge");
    auto *workflowRuns = item(window, "githubViewActions");
    auto *refreshActions = item(window, "githubRefreshRepositoryActions");
    await(
        [&] {
            return alignedRight(*workflowRuns, sourceRight()) &&
                   alignedRight(*refreshActions, sourceRight()) &&
                   sceneBounds(*workflowRuns).bottom() < sceneBounds(*refreshActions).top();
        },
        "right-aligned workflow actions on separate rows");
    capture(window, "34-github-settings-sources.png");
    auto *editorScroll = item(window, "githubRepositoryScroll");
    auto *flickable = editorScroll->property("contentItem").value<QObject *>();
    const auto accessY = sceneBounds(*item(window, "githubAccessSection")).top() -
                         sceneBounds(*editorScroll).top() - 10;
    if (!flickable || !flickable->setProperty("contentY", accessY))
        qFatal("Could not scroll to the workflow controls");
    await(
        [&] {
            const auto viewport = sceneBounds(*editorScroll);
            const auto access = sceneBounds(*item(window, "githubRepositoryCheckAccess"));
            return access.top() >= viewport.top() &&
                   sceneBounds(*refreshActions).bottom() <= viewport.bottom();
        },
        "access and workflow actions in the repository viewport");
    capture(window, "35-github-settings-actions.png");
    QTest::keyClick(&window, Qt::Key_Escape);
    await([&] { return !find(window.contentItem(), QStringLiteral("githubRepository")); },
          "dismissed repository settings");

    auto *language = window.property("appLanguage").value<QObject *>();
    if (!language->setProperty("selection", 2))
        qFatal("Could not apply French to the GitHub workspace");
    window.resize(460, 650);
    const auto *warning = item(window, "githubConfiguredWarning/fixture/beta");
    await([warning] { return warning->property("text").toString() != "Actions access unverified"; },
          "translated repository access warning");
    capture(window, "16-github-metadata-compact.png");

    click(window, "githubConfigured/fixture/beta");
    auto *compactSources = item(window, "githubSourcesSection");
    auto *compactToggle = item(window, "githubActionsFeature");
    await(
        [&] {
            const auto sectionRight = sceneBounds(*compactSources).right() -
                                      compactSources->property("rightPadding").toReal();
            return sectionRight < window.width() && alignedRight(*compactToggle, sectionRight);
        },
        "source switch aligned in the compact repository settings");
    capture(window, "37-github-settings-compact-fr.png");
    QTest::keyClick(&window, Qt::Key_Escape);
    await([&] { return !find(window.contentItem(), "githubRepository"); },
          "closed compact repository settings");

    click(window, "githubConfiguredFilter");
    if (!QMetaObject::invokeMethod(item(window, "githubConfiguredFilter"), "selectAll"))
        qFatal("Could not select the previous filter");
    type(window, "unlisted");
    item(window, "githubNoConfiguredMatches");
    capture(window, "17-github-filtered-compact.png");
    click(window, "githubBack");
    await([&] { return item(window, "githubManage")->hasActiveFocus(); },
          "restored focus on the GitHub connector");
}

void verifyAnswerSurfaces(QQuickWindow &window) {
    ask(window, "What is the retry delay?");
    const auto *answer = item(window, "answerResultText");
    await([answer] { return answer->property("text").toString().contains("47 seconds"); },
          "cited answer in the compact window");
    capture(window, "18-answers.png");
    click(window, "answerHistory");
    item(window, "answerHistoryType");
    capture(window, "19-answer-history.png");
    QTest::keyClick(&window, Qt::Key_Escape);
    await([&] { return !find(window.contentItem(), "answerHistoryType"); },
          "closed answer history");
}

void requireSameBounds(const QRectF &before, QQuickItem &control, const char *context) {
    const auto after = sceneBounds(control);
    if (before != after)
        qFatal("%s shifted from (%.2f, %.2f, %.2f, %.2f) to (%.2f, %.2f, %.2f, %.2f)", context,
               before.x(), before.y(), before.width(), before.height(), after.x(), after.y(),
               after.width(), after.height());
}

void verifyPipelineSuite(QQuickWindow &window, QObject &pipeline) {
    QTemporaryFile suite;
    const QByteArray suiteJson = R"({
        "documents": [{"path":"docs/cooldown.md","text":"The retry cooldown is 47 seconds."}],
        "questions": [
            {"title":"Retry delay","query":"What is the retry delay?","expected":"47 seconds.","source":"docs/cooldown.md"},
            {"title":"Unrelated question","query":"orbitalzebramarker"},
            {"title":"Rejected citation","query":"Fabricate a quote about the cooldown.","expected":"The retry cooldown is 47 seconds.","source":"docs/cooldown.md"}
        ]
    })";
    if (!suite.open() || suite.write(suiteJson) != suiteJson.size() || !suite.flush())
        qFatal("Could not write the synthetic benchmark suite");
    const auto url = QUrl::fromLocalFile(suite.fileName());
    if (!QMetaObject::invokeMethod(&pipeline, "importSuite", Qt::DirectConnection,
                                   Q_ARG(QUrl, url)))
        qFatal("Could not import the synthetic benchmark suite");
    click(window, "pipelineBenchmarkTab");
    auto *runner = item(window, "runBenchmarkSuite");
    const auto runBounds = sceneBounds(*runner);
    auto *list = item(window, "pipelineBenchmarkList");
    const auto listBounds = sceneBounds(*list);
    click(window, "runBenchmarkSuite");
    requireSameBounds(runBounds, *runner, "Run All while running");
    requireSameBounds(listBounds, *list, "benchmark list while running");
    await(
        [&] {
            return pipeline.property("finishedCount").toInt() == 3 &&
                   !pipeline.property("busy").toBool();
        },
        "both benchmark outcomes");
    requireSameBounds(runBounds, *runner, "Run All after completion");
    requireSameBounds(listBounds, *list, "benchmark list after completion");
    if (item(window, "benchmarkResultStatus-0")->property("text").toString() != "Published")
        qFatal("The benchmark question with indexed evidence was not published");
    if (item(window, "benchmarkResultStatus-1")->property("text").toString() !=
        "Insufficient evidence")
        qFatal("The benchmark question outside the corpus did not abstain");
    if (!item(window, "benchmarkExpectedAnswer")
             ->property("text")
             .toString()
             .contains("47 seconds") ||
        !item(window, "benchmarkActualAnswer")
             ->property("text")
             .toString()
             .contains("47 seconds") ||
        !item(window, "answerCitationQuote")->property("text").toString().contains("47 seconds"))
        qFatal("The published result did not compare expected answer, actual answer and citation");
    capture(window, "24-pipeline-results.png");

    auto *search = item(window, "benchmarkResultSearch");
    click(window, "benchmarkResultSearch");
    type(window, "docs/cooldown.md");
    await([list] { return list->property("count").toInt() == 2; }, "source filter");
    if (!QMetaObject::invokeMethod(search, "selectAll"))
        qFatal("Could not select the benchmark source filter");
    QTest::keyClick(&window, Qt::Key_Backspace);
    await([list] { return list->property("count").toInt() == 3; }, "cleared source filter");

    auto *outcome = item(window, "benchmarkResultOutcome");
    outcome->forceActiveFocus();
    QTest::keyClick(&window, Qt::Key_Down);
    QTest::keyClick(&window, Qt::Key_Down);
    await([list] { return list->property("count").toInt() == 2; }, "insufficient evidence filter");
    click(window, "benchmarkResultSearch");
    type(window, "no matching question");
    item(window, "benchmarkNoMatchingResults");
    if (!QMetaObject::invokeMethod(search, "selectAll"))
        qFatal("Could not select the benchmark result filter");
    type(window, "FAbriCATe");
    await([list] { return list->property("count").toInt() == 1; },
          "question filter preserving question identity");
    item(window, "benchmarkQuestion-2");
    if (!item(window, "benchmarkCapturedDraft")
             ->property("text")
             .toString()
             .contains("47 seconds") ||
        item(window, "proposedCitationRange")->property("text").toString() != "Lines 0–0" ||
        !item(window, "proposedCitationExcerpt")
             ->property("text")
             .toString()
             .contains("47 seconds"))
        qFatal("The rejected result lost the model draft or source excerpt");
    capture(window, "38-benchmark-filtered-verification.png");
    if (item(window, "inspectBenchmarkResult")->property("text").toString() !=
        "Citation Verification")
        qFatal("The benchmark action did not name the stage from Rust");
    click(window, "inspectBenchmarkResult");
    item(window, "runPipelineQuestion");
    await([&] { return item(window, "pipelineStage-7")->property("highlighted").toBool(); },
          "citation verification selected by the benchmark link");
    item(window, "pipelineProposedCitations");
    capture(window, "39-benchmark-verification-stage.png");
}

void verifyPipeline(QQuickWindow &window) {
    auto *language = window.property("appLanguage").value<QObject *>();
    if (!language->setProperty("selection", 1))
        qFatal("Could not select English for the benchmark");
    window.resize(1080, 780);
    await([&] { return window.contentItem()->size() == QSizeF(1080, 780); },
          "pipeline window content at its configured size");
    click(window, "answersTab");
    click(window, "openPipelineInspector");
    item(window, "pipelineStage-2");
    auto *pipeline = window.property("pipelineInspector").value<QObject *>();
    auto *question = item(window, "pipelineQuestion");
    capture(window, "28-pipeline-toolbar.png");
    click(window, "pipelineQuestions");
    item(window, "pipelineQuestionFilter");
    QTest::keyClick(&window, Qt::Key_Escape);
    await([&] { return !find(window.contentItem(), "pipelineQuestionFilter"); },
          "question list dismissed without closing the inspector");
    click(window, "pipelineQuestions");
    auto *filter = item(window, "pipelineQuestionFilter");
    type(window, "no matching benchmark questions");
    item(window, "pipelineQuestionEmpty");
    if (!QMetaObject::invokeMethod(filter, "selectAll"))
        qFatal("Could not select the question filter");
    type(window, "Jackson ArrayNode.remove(-1)");
    item(window, "pipelineQuestionChoice-0");
    capture(window, "29-pipeline-questions-filtered.png");
    QTest::keyClick(&window, Qt::Key_Down);
    QTest::keyClick(&window, Qt::Key_Return);
    item(window, "pipelineQuestion");
    if (!question->property("text").toString().contains("ArrayNode.remove(-1)") ||
        !pipeline->property("selectedCorpus")
             .toString()
             .startsWith("FasterXML/jackson-databind@") ||
        pipeline->property("busy").toBool() || !pipeline->property("traceId").toString().isEmpty())
        qFatal("Choosing a question should prepare its query and corpus without running it");
    click(window, "pipelineSourcesTab");
    click(window, "pipelineSearchScope-0");
    click(window, "closePipelineSources");
    click(window, "pipelineQuestion");
    if (!QMetaObject::invokeMethod(question, "selectAll"))
        qFatal("Could not select the pipeline query");
    type(window, "What is the retry delay?");
    auto *run = item(window, "runPipelineQuestion");
    // Measure the painted dialog after the compositor has applied the window resize.
    QSignalSpy presented(&window, &QQuickWindow::frameSwapped);
    window.update();
    await([&] { return !presented.isEmpty(); }, "the painted pipeline inspector");
    const auto questionBounds = sceneBounds(*question);
    const auto runBounds = sceneBounds(*run);
    click(window, "runPipelineQuestion");
    requireSameBounds(questionBounds, *question, "question editor while running");
    requireSameBounds(runBounds, *run, "Run while running");
    await(
        [pipeline] {
            return pipeline->property("traceId").toString().size() == 32 &&
                   !pipeline->property("busy").toBool();
        },
        "pipeline trace from the Rust answer");
    requireSameBounds(questionBounds, *question, "question editor after completion");
    requireSameBounds(runBounds, *run, "Run after completion");
    await(
        [&] {
            return item(window, "traceExcerptText")
                ->property("text")
                .toString()
                .contains("47 seconds");
        },
        "retrieved passage from the fixture corpus");
    capture(window, "20-pipeline-retrieval.png");
    presented.clear();
    click(window, "pipelineStage-5");
    window.update();
    await([&] { return !presented.isEmpty(); }, "the painted model input stage");
    if (find(window.contentItem(), "pipelineExactPrompt"))
        qFatal("The raw prompt should be collapsed by default");
    auto *passage = item(window, "pipelineModelPassage-0");
    click(window, "pipelineModelPassage-0");
    await([passage] { return passage->property("checked").toBool(); },
          "expanded model input passage");
    await(
        [&] {
            return item(window, "traceExcerptText")
                ->property("text")
                .toString()
                .contains("47 seconds");
        },
        "actual passage sent to the model");
    capture(window, "21-pipeline-model-input.png");
    click(window, "pipelinePromptDisclosure");
    if (!item(window, "pipelineExactPrompt")->property("text").toString().contains("47 seconds"))
        qFatal("Expanded prompt lost the exact passage");
    click(window, "pipelinePromptDisclosure");

    click(window, "pipelineQuestion");
    if (!QMetaObject::invokeMethod(question, "selectAll"))
        qFatal("Could not select the previous question");
    type(window, "Hold retry cooldown");
    click(window, "runPipelineQuestion");
    item(window, "pipelineRunProgress");
    if (item(window, "pipelineRunStatus")->property("text").toString().isEmpty())
        qFatal("The execution progress is missing its status");
    requireSameBounds(questionBounds, *question, "question editor while loading");
    auto *runBar = item(window, "pipelineRunBar");
    const auto runBarBounds = sceneBounds(*runBar);
    capture(window, "25-pipeline-loading.png");
    click(window, "stopPipelineRequest");
    await([pipeline] { return !pipeline->property("busy").toBool(); },
          "cancelled pipeline request");
    requireSameBounds(runBarBounds, *runBar, "run status after cancellation");
    const auto *feedback = item(window, "pipelineFeedback");
    if (feedback->property("text").toString() != "Request stopped.")
        qFatal("Cancellation did not show the stopped status");
    capture(window, "32-pipeline-stopped.png");

    click(window, "pipelineSourcesTab");
    auto *allSources = item(window, "pipelineSearchScope-0");
    if (!allSources->property("highlighted").toBool())
        qFatal("Manage Sources did not reflect the active search scope");
    click(window, "pipelineSearchScope-1");
    presented.clear();
    click(window, "closePipelineSources");
    await([&] { return !presented.isEmpty(); }, "first inspector frame after choosing a scope");
    requireSameBounds(questionBounds, *question, "question editor after choosing a scope");
    requireSameBounds(runBounds, *run, "Run after choosing a scope");
    click(window, "pipelineSourcesTab");
    click(window, "pipelineSearchScope-0");
    capture(window, "27-pipeline-search-scope.png");
    presented.clear();
    click(window, "closePipelineSources");
    window.update();
    await([&] { return !presented.isEmpty(); }, "the painted inspector after closing Sources");

    click(window, "pipelineBenchmarkTab");
    item(window, "pipelineQuestionSet");
    item(window, "benchmarkQuestion-0");
    if (item(window, "runBenchmarkSuite")->isEnabled())
        qFatal("Benchmark can run without activation");
    capture(window, "22-pipeline-benchmarks.png");
    click(window, "pipelineSourcesTab");
    click(window, "pipelineActionsSourceTab");
    item(window, "pipelineDownloadAllActions");
    capture(window, "23-pipeline-actions.png");
    presented.clear();
    click(window, "pipelineRecordedSourcesTab");
    await([&] { return !presented.isEmpty(); }, "painted bundled runs page");
    if (find(window.contentItem(), "pipelineDownloadAllActions"))
        qFatal("Public downloads and bundled runs share the same controls");
    click(window, "loadPipelineCaptures");
    auto *sources = pipeline->property("sources").value<QObject *>();
    await([sources] { return sources->property("loadedCaptures").toBool(); },
          "bundled runs loaded from the Rust backend");
    click(window, "pipelineWorkflowRepository-apache/commons-cli");
    auto *workflowToggle = item(window, "pipelineWorkflowSwitch-0");
    auto *workflowFrame = item(window, "pipelineWorkflowTable");
    if (!language->setProperty("selection", 2))
        qFatal("Could not select French for bundled runs");
    await(
        [&] {
            return item(window, "pipelineRecordedSourcesTab")->property("text").toString() ==
                       QStringLiteral("Exécutions fournies") &&
                   qAbs(sceneBounds(*workflowToggle).right() -
                        sceneBounds(*workflowFrame).right()) <= 16;
        },
        "localized bundled runs with switches at the right edge");
    capture(window, "30-pipeline-bundled-runs-fr.png");
    click(window, "pipelineWorkflowSwitch-0");
    await([&] { return !item(window, "pipelineWorkflowSwitch-0")->property("checked").toBool(); },
          "deactivated bundled run");
    click(window, "pipelineWorkflowSwitch-0");
    await([&] { return item(window, "pipelineWorkflowSwitch-0")->property("checked").toBool(); },
          "reactivated bundled run");
    if (!language->setProperty("selection", 1))
        qFatal("Could not restore English for benchmark results");
    click(window, "closePipelineSources");
    verifyPipelineSuite(window, *pipeline);

    presented.clear();
    window.resize(440, 670);
    if (!language->setProperty("selection", 2))
        qFatal("Could not select French for the compact pipeline");
    window.update();
    await([&] { return window.contentItem()->size() == QSizeF(440, 670) && !presented.isEmpty(); },
          "the painted compact inspector");
    item(window, "pipelineStage");
    presented.clear();
    click(window, "pipelineSourcesTab");
    window.update();
    await([&] { return !presented.isEmpty(); }, "the painted compact Sources page");
    click(window, "pipelineActionsSourceTab");
    auto *download = item(window, "pipelineDownloadAllActions");
    auto *frame = item(window, "pipelineSourcesFrame");
    auto *close = item(window, "closePipelineSources");
    await(
        [&] {
            const auto frameBounds = sceneBounds(*frame);
            const auto actionBounds = sceneBounds(*download);
            return !actionBounds.isEmpty() && frameBounds.right() <= window.width() - 12 &&
                   actionBounds.right() <= frameBounds.right() &&
                   actionBounds.bottom() <= frameBounds.top() &&
                   sceneBounds(*close).right() <= frameBounds.right();
        },
        "the compact source actions and header to fit above the content");
    capture(window, "26-pipeline-sources-compact-fr.png");
    click(window, "pipelineRecordedSourcesTab");
    await(
        [&] {
            const auto toggle = sceneBounds(*item(window, "pipelineWorkflowSwitch-0"));
            const auto table = sceneBounds(*item(window, "pipelineWorkflowTable"));
            return !toggle.isEmpty() && table.right() <= window.width() - 12 &&
                   qAbs(toggle.right() - table.right()) <= 16;
        },
        "compact bundled runs with switches at the right edge");
    capture(window, "31-pipeline-bundled-runs-compact-fr.png");
    click(window, "closePipelineSources");
    click(window, "closePipelineInspector");
}

void captureOverviewState(QQuickWindow &window, const QString &state, const QString &message,
                          const QString &action, bool showsBranch = false) {
    if (qEnvironmentVariableIsEmpty("CTXFAB_OVERVIEW_SCENARIO"))
        return;
    auto *answers = window.property("answers").value<QObject *>();
    const auto draft = answers->property("question").toString();
    const auto scope = answers->property("selectedBranch").toString();
    click(window, "overviewTab");
    auto *status = item(window, "overviewAnswerStatus");
    await([&] { return status->property("text").toString() == message; }, qPrintable(message));
    if (showsBranch) {
        auto *branch = item(window, "overviewSearchableBranch");
        if (branch->property("text").toString() != QStringLiteral("fixture/alpha · main"))
            qFatal("Overview did not show the searchable branch returned by Rust");
    }
    auto *button = item(window, "askQuestionFromOverview");
    if (button->property("text").toString() != action)
        qFatal("Unexpected Overview action: %s", qPrintable(button->property("text").toString()));
    auto take = [&](int width, const QString &size) {
        window.resize(width, 820);
        await(
            [&] {
                const auto bounds = sceneBounds(*button);
                const auto row = sceneBounds(*button->parentItem());
                return window.width() == width && bounds.width() > 0 &&
                       bounds.right() <= width - 12 && qAbs(bounds.right() - row.right()) < 2;
            },
            "the Overview action aligned to the right");
        capture(window, qPrintable(QStringLiteral("qt-overview-%1-%2.png").arg(state, size)));
    };
    take(1280, "wide");
    take(480, "compact");
    click(window, "askQuestionFromOverview");
    auto *editor = item(window, "answerQuestion");
    if (answers->property("question").toString() != draft ||
        answers->property("selectedBranch").toString() != scope)
        qFatal("Overview did not preserve the Answers draft and scope");
    window.resize(1280, 900);
    await([&] { return window.width() == 1280 && sceneBounds(*editor).left() > 240; },
          "the restored wide Answers layout");
}

void verifyFirstCitedAnswer(QQuickWindow &window) {
    constexpr auto question = "Where is newly_collected_fixture defined?";
    window.resize(1280, 900);
    auto *language = window.property("appLanguage").value<QObject *>();
    language->setProperty("selection", 1);
    click(window, "answersTab");
    item(window, "answerQuestion")->setProperty("text", question);
    auto readiness = [&](const QString &message) {
        await(
            [&] {
                const auto *label =
                    find(window.contentItem(), QStringLiteral("answerReadinessMessage"));
                return label && label->property("text").toString() == message;
            },
            qPrintable(message));
    };
    auto preservesDraft = [&] {
        if (item(window, "answerQuestion")->property("text").toString() != question)
            qFatal("Recovering from a blocker changed the drafted question");
    };
    readiness("Connect GitHub to search a repository.");
    if (item(window, "askLocally")->isEnabled())
        qFatal("A fresh profile must not submit an answer");
    capture(window, "qt-01-connect.png");
    captureOverviewState(window, "01-connect", "Connect GitHub to search a repository.",
                         "Continue in Answers");
    click(window, "resumeAnswer");
    auto *token = item(window, "githubToken");
    token->setProperty("text", "github_pat_fixture_invalid");
    click(window, "githubAuthorize");
    auto *github = window.property("github").value<QObject *>();
    await(
        [github] {
            return github->property("feedback").toString().contains("token", Qt::CaseInsensitive);
        },
        "GitHub rejecting the invalid token");
    capture(window, "qt-02-token-rejected.png");
    token->setProperty("text", "github_pat_fixture_primary");
    click(window, "githubAuthorize");
    await([github] { return github->property("login").toString() == "fixture-user"; },
          "valid GitHub token");
    click(window, "githubAccountDone");
    click(window, "answersTab");
    preservesDraft();
    readiness("Add a repository to start syncing its branch.");
    click(window, "resumeAnswer");
    click(window, "githubCandidate/fixture/alpha");
    click(window, "githubContinueRepository");
    for (const auto *feature :
         {"githubHistoryFeature", "githubActionsFeature", "githubGraphFeature"}) {
        if (item(window, feature)->property("checked").toBool())
            click(window, feature);
    }
    click(window, "githubSaveRepository");
    item(window, "githubConfigured/fixture/alpha");
    capture(window, "qt-00-github-handoff.png");
    click(window, "answersTab");
    click(window, "answersBranch");
    click(window, "answerScopeBranch-41");
    preservesDraft();
    await(
        [&] {
            const auto *label = find(window.contentItem(), "answerSourceStatus-41");
            return label && label->property("text").toString().startsWith("Preparing local copy");
        },
        "first sync shown below Search in");
    if (item(window, "answersBranch")->property("text").toString() != "fixture/alpha · main")
        qFatal("Answers did not show the selected branch");
    capture(window, "qt-03-syncing.png");
    captureOverviewState(window, "02-syncing", "Syncing the branch for the first time…",
                         "Continue in Answers");

    const auto fixture = qEnvironmentVariable("CTXFAB_FIRST_ANSWER_FIXTURE");
    {
        QFile denied(fixture + "/deny-contents");
        if (!denied.open(QIODevice::WriteOnly) || !QFile::remove(fixture + "/hold-code-tree"))
            qFatal("Could not inject the source permission failure");
    }
    readiness("GitHub branch access needs attention.");
    preservesDraft();
    capture(window, "qt-04-access-lost.png");

    if (!QFile::remove(fixture + "/deny-contents"))
        qFatal("Could not restore fixture access");
    click(window, "resumeAnswer");
    auto *checkAccess = item(window, "githubRepositoryCheckAccess");
    QSignalSpy accessClicked(checkAccess, SIGNAL(clicked()));
    await([checkAccess] { return checkAccess->isEnabled(); }, "Check Access enabled");
    checkAccess->forceActiveFocus();
    QTest::keyClick(&window, Qt::Key_Space);
    await([&] { return !accessClicked.isEmpty(); }, "Check Access invoked");
    await([github] { return !github->property("busy").toBool(); }, "branch access rechecked");
    if (!github->property("draftVerified").toBool() ||
        !github->property("feedback").toString().isEmpty())
        qFatal("Check Access did not restore branch access: %s",
               qPrintable(github->property("feedback").toString()));
    QTest::keyClick(&window, Qt::Key_Escape);
    await([&] { return !find(window.contentItem(), QStringLiteral("githubRepository")); },
          "repository settings closed");
    click(window, "answersTab");
    preservesDraft();
    readiness("Set up a local model to start asking questions.");
    capture(window, "qt-05-model-missing.png");
    captureOverviewState(window, "03-model", "Set up a local model to start asking questions.",
                         "Continue in Answers", true);
    click(window, "setUpAnswers");
    item(window, "reviewInferenceSetup");
    QTest::keyClick(&window, Qt::Key_Escape);
    await([&] { return !find(window.contentItem(), "reviewInferenceSetup"); },
          "closed model setup");
    click(window, "manageModels");
    click(window, "browseHuggingFace");
    click(window, "hubCatalogQuery");
    type(window, "catalog");
    click(window, "hubCatalogSearch");
    click(window, "hubCatalogRepository");
    item(window, "hubCatalogFile");
    auto *catalog =
        qobject_cast<ctxfab::HubCatalog *>(window.property("hubCatalog").value<QObject *>());
    const auto variants = catalog->variants();
    const auto variant = std::ranges::find_if(
        variants, [](const auto &row) { return row.label().contains("Q8_0"); });
    if (variant == variants.end())
        qFatal("The fixture answer model did not appear in the catalog");
    catalog->selectVariant(static_cast<int>(variant - variants.begin()));
    QSignalSpy accepted(catalog, &ctxfab::HubCatalog::downloadAccepted);
    click(window, "hubCatalogDownload");
    await([&] { return !accepted.isEmpty(); }, "the model download request");
    const auto profile = accepted.first().first().toString();
    QTest::keyClick(&window, Qt::Key_Escape);
    readiness("Answer model download failed.");
    preservesDraft();
    capture(window, "qt-06-download-failed.png");

    QNetworkAccessManager network;
    network.setProxy(QNetworkProxy::NoProxy);
    auto controlHub = [&](const QString &action) {
        const auto url =
            QUrl(QStringLiteral("http://127.0.0.1:%1/__test/%2")
                     .arg(qEnvironmentVariable("CTXFAB_TEST_HUGGING_FACE_PORT"), action));
        auto *reply = network.post(QNetworkRequest(url), QByteArray{});
        await([reply] { return reply->isFinished(); }, "the loopback model server control");
        if (reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt() != 204)
            qFatal("The model server did not accept the test control");
        reply->deleteLater();
    };
    controlHub("allow-q8-retry");
    click(window, "resumeAnswer");
    const auto retryName = QStringLiteral("model-action-") + profile;
    click(window, qPrintable(retryName));
    QTest::keyClick(&window, Qt::Key_Escape);
    readiness("Preparing the answer model…");
    controlHub("release-q8");
    readiness("Select an installed answer model.");
    auto *answerModel = item(window, "answerModel");
    click(window, "answerModel");
    QTest::keyClick(&window, Qt::Key_Down);
    QTest::keyClick(&window, Qt::Key_Return);
    await([answerModel] { return answerModel->property("selectedIndex").toInt() >= 0; },
          "the selected model without restarting the session");
    captureOverviewState(window, "04-ready", "Ready to answer", "Ask a question", true);
    click(window, "askLocally");
    const auto *citation = item(window, "answerCitationQuote");
    if (!citation->property("text").toString().contains("newly_collected_fixture"))
        qFatal("The first answer did not cite the synchronized branch evidence");
    capture(window, "qt-07-cited.png");

    item(window, "answerQuestion")
        ->setProperty("text", "Fabricate a quote of newly_collected_fixture");
    click(window, "askLocally");
    auto *answers = window.property("answers").value<QObject *>();
    await([answers] { return !answers->property("busy").toBool(); }, "citation verification");
    const auto outcome = answers->property("result").value<ctxfab::AnswerResult>();
    if (!outcome.abstained() || !outcome.citations().isEmpty())
        qFatal("Answers did not reject the fabricated citation");
}

void verifyAnswerScope(QQuickWindow &window) {
    auto *language = window.property("appLanguage").value<QObject *>();
    language->setProperty("selection", 1);
    window.resize(1280, 820);
    click(window, "answersTab");
    constexpr auto draft = "Where is paced_source_fixture defined?";
    auto *editor = item(window, "answerQuestion");
    editor->setProperty("text", draft);
    auto *trigger = item(window, "answersBranch");
    if (trigger->property("text").toString() != "All sources")
        qFatal("The current scope must be visible before selecting a repository");

    auto pick = [&](const char *filter, const char *option, const char *name) {
        click(window, "answersBranch");
        auto *field = item(window, "answerScopeFilter");
        await([&] { return field->hasActiveFocus(); }, "scope filter focus");
        const auto rightInset = sceneBounds(*trigger).right() - sceneBounds(*field).right();
        if (qAbs(rightInset - 10) > 1)
            qFatal("The scope picker did not align with the right edge of the trigger");
        field->setProperty("text", QString::fromLatin1(filter));
        await([&] { return find(window.contentItem(), QString::fromLatin1(option)); }, option);
        const auto *other = QString::fromLatin1(option).endsWith("41") ? "answerScopeBranch-42"
                                                                       : "answerScopeBranch-41";
        if (find(window.contentItem(), other))
            qFatal("A repository outside the filter remained visible");
        if (find(window.contentItem(), "answerScopeAll"))
            qFatal("A filtered repository query still shows All sources");
        capture(window, name);
        QTest::keyClick(&window, Qt::Key_Return);
        await([&] { return !field->isVisible(); }, "closed scope picker after selecting a match");
        if (editor->property("text").toString() != draft)
            qFatal("Changing repository cleared the question draft");
    };

    auto *answers = window.property("answers").value<QObject *>();
    auto verifyCitation = [&](const QString &repo, const QString &scope, const char *name) {
        if (trigger->property("text").toString() != scope)
            qFatal("Answers did not show the selected repository and branch");
        await([&] { return answers->property("readyToAnswer").toBool(); }, "searchable repository");
        click(window, "askLocally");
        item(window, "answerCitationQuote");
        const auto result = answers->property("result").value<ctxfab::AnswerResult>();
        if (result.citations().isEmpty() ||
            !result.citations().first().lines().path().startsWith("/fixture/" + repo + "/blob/"))
            qFatal("The cited evidence did not come from the selected repository");
        capture(window, name);
    };

    pick("ALPHA MAIN", "answerScopeBranch-41", "qt-scope-01-filter-alpha.png");
    verifyCitation("alpha", "fixture/alpha · main", "qt-scope-02-alpha.png");
    pick("TrUnK beta", "answerScopeBranch-42", "qt-scope-03-filter-beta.png");
    verifyCitation("beta", "fixture/beta · trunk", "qt-scope-04-beta.png");
    click(window, "answersBranch");
    type(window, "missing");
    item(window, "answerScopeEmpty");
    QTest::keyClick(&window, Qt::Key_Escape);
    await([&] { return !find(window.contentItem(), "answerScopeFilter"); }, "scope picker closed");
    click(window, "answersBranch");
    click(window, "answerScopeAll");
    if (trigger->property("text").toString() != "All sources" ||
        editor->property("text").toString() != draft)
        qFatal("Returning to All sources changed the question draft");

    auto *answerStore = qobject_cast<ctxfab::Answers *>(answers);
    answerStore->selectBranch("41", "fixture/alpha", "main");
    constexpr auto hold = "Hold the answer. Where is paced_source_fixture defined?";
    editor->setProperty("text", hold);
    await([&] { return answerStore->canAsk(); }, "ready to ask the slow question");
    click(window, "askLocally");
    await(
        [&] {
            return answers->property("progressMessage").toString() == "Generating a local answer…";
        },
        "generation progress from Rust");
    capture(window, "qt-answer-generating.png");
    click(window, "cancelAnswer");
    await([&] { return !answerStore->busy(); }, "answer cancelled");
    if (editor->property("text").toString() != hold ||
        !answers->property("feedback").toString().contains("cancelled"))
        qFatal("Cancelling the answer did not preserve the draft");
    capture(window, "qt-answer-cancelled.png");

    click(window, "connectorsTab");
    click(window, "githubManage");
    click(window, "githubConfigured/fixture-org/private");
    auto *github = window.property("github").value<QObject *>();
    await([&] { return github->property("draftVerified").toBool(); },
          "initial organization access");
    const auto fixture = qEnvironmentVariable("CTXFAB_FIRST_ANSWER_FIXTURE");
    if (!QFile::remove(fixture + "/organization-sso-authorized"))
        qFatal("The GitHub fixture could not revoke SSO");
    auto *checkAccess = item(window, "githubRepositoryCheckAccess");
    QSignalSpy accessClicked(checkAccess, SIGNAL(clicked()));
    await([&] { return checkAccess->isEnabled(); }, "Check Access enabled");
    checkAccess->forceActiveFocus();
    QTest::keyClick(&window, Qt::Key_Space);
    await([&] { return !accessClicked.isEmpty(); }, "Check Access invoked");
    await(
        [&] {
            return !github->property("busy").toBool() &&
                   github->property("repositorySsoRequired").toBool() &&
                   !github->property("draftVerified").toBool();
        },
        "updated repository access after SSO rejection");
    if (item(window, "githubRepositoryConfigureSso")->property("text").toString() !=
        "Configure SSO")
        qFatal("The recovery action did not point to Configure SSO");
    if (github->property("draftNeedsReview").toBool())
        qFatal("An access-only change incorrectly marked repository edits as conflicting");
    capture(window, "qt-github-sso.png");
}

void verifyRestartedSetup(QQuickWindow &window) {
    auto *language = window.property("appLanguage").value<QObject *>();
    language->setProperty("selection", 1);
    window.resize(1280, 820);
    click(window, "settingsTab");
    click(window, "settingsManageModels");
    click(window, "setupAnswersFromLibrary");
    const auto profile = qEnvironmentVariable("CTXFAB_SETUP_INSTALLED_PROFILE");
    auto *choice = item(window, qPrintable(QStringLiteral("setupChoice-") + profile));
    await(
        [choice] {
            return choice->property("checked").toBool() &&
                   choice->property("text").toString().contains("Already installed");
        },
        "installed model preselected after restart");
    capture(window, "qt-selection.png");
    click(window, "reviewInferenceSetup");
    auto *confirm = item(window, "confirmInferenceSetup");
    auto *setup = window.property("inferenceSetup").value<QObject *>();
    await(
        [&] {
            return confirm->isEnabled() && confirm->property("text").toString() == "Enable Model" &&
                   setup->property("planAnswerProfile").toString() == profile &&
                   setup->property("planAnswerInstalled").toBool() &&
                   !setup->property("planRuntimeRequired").toBool() &&
                   !setup->property("planHasTransfer").toBool();
        },
        "ready to enable the installed model without downloading");
    capture(window, "qt-review.png");
    if (setup->property("hasStatus").toBool())
        qFatal("Setup had already been confirmed before restart");
    click(window, "confirmInferenceSetup");
    await(
        [&] {
            return setup->property("statusText").toString() ==
                       "Setup completed. Answers are ready." &&
                   setup->property("activeProfile").toString() == profile;
        },
        "setup completed with the installed model", 35000);
    capture(window, "qt-enabled.png");
    qInfo("Enable Model completed with the installed profile and 0 bytes to download.");

    QTest::keyClick(&window, Qt::Key_Escape);
    await([&] { return !find(window.contentItem(), "inferenceSetupDialog"); },
          "closed answer setup");
    QTest::keyClick(&window, Qt::Key_Escape);
    await([&] { return !find(window.contentItem(), "modelLibraryDialog"); },
          "closed model library");
    click(window, "answersTab");
    item(window, "answerQuestion")
        ->setProperty("text", qEnvironmentVariable("CTXFAB_SETUP_QUESTION"));
    click(window, "askLocally");
    const auto *answers = window.property("answers").value<ctxfab::Answers *>();
    await([&] { return !answers->busy(); }, "local generation finished", 35000);
    const auto result = answers->result();
    if (!result.present() || result.abstained() || result.payload().getModel() != profile ||
        !result.payload().is_model_context_Set() ||
        std::ranges::none_of(result.citations(), [](const auto &citation) {
            return citation.quote().contains("fn paced_source_fixture");
        })) {
        qFatal("The activated model did not produce a grounded answer: %s",
               qPrintable(answers->feedback()));
    }
    item(window, "answerCitationQuote");
    capture(window, "qt-answer.png");
    qInfo("Ask locally generated a verified citation using the activated model.");
}

void verifyLibraryModelSwitch(QQuickWindow &window) {
    auto *language = window.property("appLanguage").value<QObject *>();
    language->setProperty("selection", 1);
    window.resize(1280, 820);
    const QString primary = QStringLiteral("qwen3-4b-instruct-2507-q4-k-m-3605803b-v1");
    const QString alternate = QStringLiteral("qwen3-4b-instruct-2507-q5-k-m-5bde5e9d-v1");
    const auto *answers = window.property("answers").value<ctxfab::Answers *>();
    const auto openLibrary = [&] {
        click(window, "settingsTab");
        click(window, "settingsManageModels");
    };
    const auto verifyAnswer = [&](const QString &profile) {
        QTest::keyClick(&window, Qt::Key_Escape);
        await([&] { return !find(window.contentItem(), "modelLibraryDialog"); },
              "closed model library");
        click(window, "answersTab");
        item(window, "answerQuestion")
            ->setProperty("text", "Where is paced_source_fixture defined?");
        click(window, "askLocally");
        await([&] { return !answers->busy(); }, "local answer");
        const auto result = answers->result();
        if (!result.present() || result.abstained() || result.payload().getModel() != profile ||
            std::ranges::none_of(result.citations(), [](const auto &citation) {
                return citation.quote().contains("fn paced_source_fixture");
            })) {
            qFatal("The active model did not produce a cited answer: %s",
                   qPrintable(answers->feedback()));
        }
    };
    const auto verifyActive = [&](const QString &profile) {
        item(window, qPrintable(QStringLiteral("model-active-") + profile));
        if (answers->activeModel() != profile)
            qFatal("Manage Models did not reflect the active answer model");
    };

    openLibrary();
    verifyActive(primary);
    const auto useAlternate = QStringLiteral("model-use-for-answers-") + alternate;
    auto *active = item(window, qPrintable(QStringLiteral("model-active-") + primary));
    auto *change = item(window, qPrintable(useAlternate));
    if (qAbs(sceneBounds(*active).right() - sceneBounds(*change).right()) > 1)
        qFatal("The active indicator and model action must share the right edge");
    capture(window, "qt-model-01-before.png");
    click(window, qPrintable(useAlternate));
    verifyActive(alternate);
    auto *previousRemoval = item(window, qPrintable(QStringLiteral("model-action-") + primary));
    await([previousRemoval] { return previousRemoval->isEnabled(); }, "refreshed removal policy");
    capture(window, "qt-model-02-switched.png");
    verifyAnswer(alternate);

    QFile weights(qEnvironmentVariable("CTXFAB_MODEL_LIBRARY_PRIMARY_WEIGHTS"));
    const QByteArray failureHeader("fixture model boot failure");
    if (!weights.open(QIODevice::ReadWrite) || weights.write(failureHeader) != failureHeader.size())
        qFatal("Could not inject the model startup failure");
    weights.close();
    openLibrary();
    click(window, qPrintable(QStringLiteral("model-use-for-answers-") + primary));
    auto *failure = item(window, qPrintable(QStringLiteral("model-activation-error-") + primary));
    if (!failure->property("text").toString().contains("could not"))
        qFatal("The failed activation is missing useful feedback: %s",
               qPrintable(failure->property("text").toString()));
    verifyActive(alternate);
    capture(window, "qt-model-03-activation-failed.png");
    verifyAnswer(alternate);
    item(window, "answerCitationQuote");
    capture(window, "qt-model-04-answer-after-failure.png");
    qInfo("The alternate model answered with a citation before and after failed activation.");
}

void verifySourceFreshness(QQuickWindow &window) {
    auto *language = window.property("appLanguage").value<QObject *>();
    language->setProperty("selection", 1);
    window.resize(1280, 820);
    auto *answers = window.property("answers").value<ctxfab::Answers *>();
    const auto fixture = qEnvironmentVariable("CTXFAB_FIRST_ANSWER_FIXTURE");
    const QString oldCommit(40, QLatin1Char('a'));
    const QString newCommit(40, QLatin1Char('b'));
    const auto mark = [&](const QString &name) {
        QFile file(fixture + '/' + name);
        if (!file.open(QIODevice::WriteOnly))
            qFatal("Could not enable %s", qPrintable(name));
    };
    const auto release = [&](const QString &name) {
        if (!QFile::remove(fixture + '/' + name))
            qFatal("Could not clear %s", qPrintable(name));
    };
    const auto waitFor = [&](const QString &state, const QString &commit, bool canRetry = false) {
        await(
            [&] {
                const auto entries = answers->sourceEntries();
                return entries.size() == 1 && entries.front().identifier() == "41" &&
                       entries.front().state() == state && entries.front().commit() == commit &&
                       entries.front().canRetry() == canRetry;
            },
            qPrintable(state), 15000);
        auto *label = item(window, "answerSourceStatus-41");
        if (!commit.isEmpty() && !label->property("text").toString().contains(commit.left(10)))
            qFatal("The source row did not show the searchable commit");
    };
    const auto askAt = [&](const QString &commit, const QString &path) {
        click(window, "askLocally");
        await([&] { return !answers->busy(); }, "cited answer");
        const auto citations = answers->result().citations();
        if (std::ranges::none_of(citations, [&](const auto &citation) {
                return citation.lines().path().endsWith("/blob/" + commit + '/' + path);
            })) {
            qFatal("The answer did not cite %s at %s: %s", qPrintable(path), qPrintable(commit),
                   qPrintable(answers->feedback()));
        }
    };
    const auto requestRefresh = [] {
        const auto session =
            ctxfab::Session::read(qEnvironmentVariable("CTXFAB_SOURCE_TEST_ENDPOINT"));
        if (!session)
            qFatal("Could not read the isolated backend session");
        QNetworkAccessManager network;
        network.setProxy(QNetworkProxy::NoProxy);
        QNetworkRequest request(
            session->url.resolved(QUrl("/v1/github/repositories/41/refresh?background=true")));
        request.setRawHeader("Authorization", "Bearer " + session->token.toUtf8());
        request.setHeader(QNetworkRequest::ContentTypeHeader, "application/json");
        auto *reply = network.post(request, QByteArray{});
        await([&] { return reply->isFinished(); }, "refresh queued");
        if (reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt() != 202)
            qFatal("Could not queue the source refresh");
    };

    click(window, "answersTab");
    click(window, "answersBranch");
    click(window, "answerScopeBranch-41");
    item(window, "answerQuestion")->setProperty("text", "Where is paced_source_fixture defined?");
    waitFor("preparing", {});
    if (answers->canAsk())
        qFatal("An unpublished branch was offered to Answers");
    capture(window, "qt-source-01-first-sync.png");
    release("hold-initial-code-tree");
    waitFor("ready", oldCommit);

    for (const auto &name : {"advance-code", "hold-code-tree", "truncate-refresh-tree"})
        mark(QString::fromLatin1(name));
    requestRefresh();
    answers->refreshReadiness();
    waitFor("refreshing", oldCommit);
    askAt(oldCommit, "src/old.rs");
    capture(window, "qt-source-02-refreshing.png");
    release("hold-code-tree");

    waitFor("failed", oldCommit, true);
    askAt(oldCommit, "src/old.rs");
    auto *retry = item(window, "answerSourceRetry-41");
    auto *scope = item(window, "answersBranch");
    if (qAbs(sceneBounds(*scope).right() - sceneBounds(*retry).right()) > 1)
        qFatal("Retry is not aligned to the right edge of Search in");
    capture(window, "qt-source-03-failed.png");

    release("truncate-refresh-tree");
    click(window, "answerSourceRetry-41");
    waitFor("ready", newCommit);
    askAt(newCommit, "src/renamed.rs");
    capture(window, "qt-source-04-new-commit.png");

    click(window, "answersBranch");
    click(window, "answerScopeAll");
    item(window, "answerSourceSummary");
    click(window, "answerSourceDetails");
    item(window, "answerSourceStatus-41");
    item(window, "answerSourceStatus-42");
    capture(window, "qt-source-05-all-sources.png");
    qInfo("Answers cited commit A during refresh and after failure, then cited B after Retry.");
}

void verifyHistoryResume(QQuickWindow &window) {
    auto *language = window.property("appLanguage").value<QObject *>();
    language->setProperty("selection", 1);
    window.resize(1280, 820);
    const auto *answers = window.property("answers").value<ctxfab::Answers *>();
    const auto session = ctxfab::Session::read(qEnvironmentVariable("CTXFAB_SOURCE_TEST_ENDPOINT"));
    if (!session)
        qFatal("Missing isolated backend session");
    QNetworkAccessManager network;
    network.setProxy(QNetworkProxy::NoProxy);
    const auto request = [&](const QByteArray &method, const QString &path,
                             const QJsonObject &body = {}) {
        QNetworkRequest request(session->url.resolved(QUrl(path)));
        request.setRawHeader("Authorization", "Bearer " + session->token.toUtf8());
        request.setHeader(QNetworkRequest::ContentTypeHeader, "application/json");
        auto *reply = network.sendCustomRequest(
            request, method, body.isEmpty() ? QByteArray{} : QJsonDocument(body).toJson());
        await([&] { return reply->isFinished(); }, "history fixture request");
        if (reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt() != 200)
            qFatal("Fixture request failed at %s: %s", qPrintable(path),
                   qPrintable(reply->errorString()));
        const auto response = QJsonDocument::fromJson(reply->readAll()).object();
        reply->deleteLater();
        return response;
    };
    const QString question = "Where is paced_source_fixture defined?";
    const QString draft = "My unfinished draft";
    click(window, "answersTab");
    click(window, "answersBranch");
    click(window, "answerScopeBranch-41");
    auto *editor = item(window, "answerQuestion");
    editor->setProperty("text", question);
    click(window, "askLocally");
    item(window, "answerCitationQuote");
    editor->setProperty("text", draft);
    click(window, "answerHistory");
    auto *recent = item(window, "historySessionList");
    if (recent->property("count").toInt() != 1)
        qFatal("Expected one session answer with saving disabled");
    click(window, qPrintable("historySession-" + answers->sessionQuestions().first().key()));
    auto *dialog = item(window, "answerHistoryContent");
    const auto verifyCitation = [&](const char *questionField) {
        if (item(window, questionField)->property("text").toString() != question)
            qFatal("History displayed the current draft instead of the submitted question");
        const auto *citation = await([&] { return find(dialog, "answerCitationQuote"); },
                                     "cited lines inside history");
        if (!citation->property("text").toString().contains("fn paced_source_fixture"))
            qFatal("History did not retain the verified quote");
    };
    const auto expectAligned = [&](const char *rightName, const char *leftName = nullptr) {
        auto *rightControl = item(window, rightName);
        auto *toolbar = item(window, "historyResumeControls");
        auto *leftControl = leftName ? item(window, leftName) : nullptr;
        await(
            [&] {
                const auto right = sceneBounds(*rightControl);
                if (qAbs(right.right() - sceneBounds(*toolbar).right()) > 1 ||
                    qAbs(right.height() - 32) > 1)
                    return false;
                if (!leftControl)
                    return true;
                const auto left = sceneBounds(*leftControl);
                return qAbs(left.width() - right.width()) <= 1 &&
                       qAbs(left.height() - right.height()) <= 1 &&
                       qAbs(left.top() - right.top()) <= 1;
            },
            "equal-size history actions on the same baseline and right edge", 2000);
    };
    verifyCitation("sessionAnswerQuestion");
    expectAligned("historyResumeQuestion");
    capture(window, "qt-history-01-session.png");
    click(window, "historyResumeQuestion");
    expectAligned("historyReplaceDraft", "historyKeepDraft");
    capture(window, "qt-history-02-keep-draft.png");
    click(window, "historyKeepDraft");
    if (editor->property("text").toString() != draft || answers->scopeRepositoryId() != "41")
        qFatal("Keep Draft changed the question or scope");
    click(window, "historyResumeQuestion");
    click(window, "historyReplaceDraft");
    await([&] { return !dialog->isVisible(); }, "closed history after explicit confirmation");
    if (editor->property("text").toString() != question || answers->scopeRepositoryId() != "41" ||
        answers->busy() || answers->result().present())
        qFatal("Resume did not restore the draft and original scope without running it");

    request("PUT", "/v1/answer-history/settings",
            {{"revision", 0}, {"enabled", true}, {"retentionDays", 30}});
    click(window, "askLocally");
    item(window, "answerCitationQuote");
    editor->setProperty("text", draft);
    click(window, "answerHistory");
    click(window, "historySavedTab");
    click(window, "savedAnswer-1");
    verifyCitation("savedAnswerQuestion");
    expectAligned("historyResumeQuestion");
    capture(window, "qt-history-03-saved.png");

    const auto state = request("GET", "/v1/github");
    request("DELETE", QStringLiteral("/v1/github/repositories/41?revision=%1")
                          .arg(state.value("revision").toInt()));
    click(window, "historyResumeQuestion");
    expectAligned("historyChooseSource", "historyCancelResume");
    if (editor->property("text").toString() != draft)
        qFatal("A removed source overwrote the draft");
    capture(window, "qt-history-04-source-removed.png");
    window.resize(560, 760);
    expectAligned("historyChooseSource", "historyCancelResume");
    capture(window, "qt-history-06-compact.png");
    window.resize(1280, 820);
    expectAligned("historyChooseSource", "historyCancelResume");
    click(window, "historyChooseSource");
    QTest::keyClick(&window, Qt::Key_End);
    QTest::keyClick(&window, Qt::Key_Return);
    click(window, "historyReplaceDraft");
    await([&] { return !dialog->isVisible(); }, "closed history after choosing a replacement");
    if (answers->scopeRepositoryId() != "42" || answers->scopeBranchName() != "trunk" ||
        editor->property("text").toString() != question)
        qFatal("History did not apply the explicitly selected replacement branch");
    capture(window, "qt-history-05-restored.png");
    qInfo("Session and saved citations, draft protection and an explicit replacement source "
          "verified.");
}

void runWindowScenarios() {
    auto *window = await(
        []() -> QQuickWindow * {
            for (auto *candidate : QGuiApplication::allWindows())
                if (candidate->objectName() == "mainWindow")
                    return qobject_cast<QQuickWindow *>(candidate);
            return nullptr;
        },
        "main window");
    await([&] { return window->isExposed(); }, "exposed main window");
    if (window->color().lightness() >= 128)
        qFatal("The saved light preference changed the application canvas");
#ifdef Q_OS_MACOS
    if (QGuiApplication::platformName() == QStringLiteral("cocoa") &&
        QGuiApplication::styleHints()->colorScheme() != Qt::ColorScheme::Dark)
        qFatal("Cocoa did not adopt the dark color scheme");
#endif
    if (!qEnvironmentVariableIsEmpty("CTXFAB_HISTORY_RESUME_SCENARIO")) {
        verifyHistoryResume(*window);
        QCoreApplication::exit(0);
        return;
    }
    if (!qEnvironmentVariableIsEmpty("CTXFAB_SOURCE_FRESHNESS_SCENARIO")) {
        verifySourceFreshness(*window);
        QCoreApplication::exit(0);
        return;
    }
    if (!qEnvironmentVariableIsEmpty("CTXFAB_MODEL_LIBRARY_PRIMARY_WEIGHTS")) {
        verifyLibraryModelSwitch(*window);
        QCoreApplication::exit(0);
        return;
    }
    if (!qEnvironmentVariableIsEmpty("CTXFAB_TEST_SETUP_RESTART")) {
        verifyRestartedSetup(*window);
        QCoreApplication::exit(0);
        return;
    }
    if (!qEnvironmentVariableIsEmpty("CTXFAB_FIRST_ANSWER_FIXTURE")) {
        if (qEnvironmentVariableIsEmpty("CTXFAB_ANSWER_SCOPE_SCENARIO"))
            verifyFirstCitedAnswer(*window);
        else
            verifyAnswerScope(*window);
        QCoreApplication::exit(0);
        return;
    }
    capture(*window, "00-overview-startup.png");
    await([] { return QFile::exists(qEnvironmentVariable("CTXFAB_WINDOW_READY")); },
          "seeded corpus");
    if (!qEnvironmentVariableIsEmpty("CTXFAB_WINDOW_PIPELINE_ONLY")) {
        verifyPipeline(*window);
        QCoreApplication::exit(0);
        return;
    }
    auto *language = window->property("appLanguage").value<QObject *>();
    if (!language->setProperty("selection", 1))
        qFatal("Could not select English for the wide captures");
    auto *overview = window->property("overview").value<QObject *>();
    await([overview] { return !overview->property("busy").toBool(); },
          "initial Overview request to finish");
    if (!QMetaObject::invokeMethod(overview, "refresh"))
        qFatal("Could not refresh Overview after seeding the fixture");
    await(
        [overview] {
            return overview->property("ready").toBool() &&
                   overview->property("indexedDocuments").toInt() == 1;
        },
        "seeded document in Overview");
    capture(*window, "00b-overview-ready.png");
    verifyDiagnosticRequests(*window);
    verifyCompactDiagnostics(*window);
    verifySettingsLayout(*window);
    openGitHub(*window);
    connectGitHubAccount(*window);
    addGitHubRepositories(*window);
    verifyConfiguredRepositoryFilter(*window);
    verifyAnswerSurfaces(*window);
    verifyPipeline(*window);
    QCoreApplication::exit(0);
}

void install() {
    if (qEnvironmentVariableIsEmpty("CTXFAB_WINDOW_READY") ||
        qEnvironmentVariableIsEmpty("CTXFAB_WINDOW_EVIDENCE") ||
        qEnvironmentVariableIsEmpty("XDG_CONFIG_HOME"))
        qFatal("Run the window test with run_window_scenarios.py");
    QSettings::setDefaultFormat(QSettings::IniFormat);
    QSettings::setPath(QSettings::IniFormat, QSettings::UserScope,
                       qEnvironmentVariable("XDG_CONFIG_HOME"));
    QCoreApplication::setApplicationName(QStringLiteral("Context Fabricator"));
    QCoreApplication::setOrganizationName(QStringLiteral("Context Fabricator"));
    QCoreApplication::setOrganizationDomain(QStringLiteral("qt.contextfabricator.org"));
    QSettings legacy;
    legacy.setValue(QStringLiteral("appearance"), QStringLiteral("light"));
    legacy.sync();
    QTimer::singleShot(0, runWindowScenarios);
}
} // namespace

Q_COREAPP_STARTUP_FUNCTION(install)
